//! The extension API: the packages the forge makes available, listing and calling a
//! repository's installations, and the UI they contribute (spec: extension-contributions).
//! Packages come only from the modules the deployment configuration lists, and installations
//! only from the configuration committed in repositories; there is no publish or install route.

use axum::Json;
use axum::extract::State;
use axum::routing::get;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tartan_extensions::contributions::{Right, SlotKind, SlotScope};
use tartan_extensions::{Contributes, SLOT_CATALOGUE};
use tartan_forge::{
    Act, Badges, CallReply, CallTool, InstallationInfo, InstallationQuery, ListInstallations,
    ListPackages, NodeInfo, PackageInfo, PackageQuery, Render, ViewContext, ViewEntity,
    extension_handle, forge_handle, repo_handle,
};

use crate::ApiError;
use crate::access::Principal;
use crate::gateway::GatewayState;

/// The extension routes, relative to `/-/api`. A repository's installations, contributions and
/// calls are tree resources (`/-/api/tree/<repo path>/-/…`, see `tree_routes`).
pub(crate) fn routes() -> axum::Router<GatewayState> {
    axum::Router::new().route("/packages", get(list_packages))
}

async fn list_packages(
    State(state): State<GatewayState>,
) -> Result<Json<Vec<PackageInfo>>, ApiError> {
    Ok(Json(
        forge_handle(&state.client)?.send(ListPackages {}).await?,
    ))
}

/// `GET …/-/extensions`: the repository's installations, or with `project` a project's
/// (`""` is the repository).
pub(crate) async fn list_on_repo(
    state: &GatewayState,
    repo: &NodeInfo,
    project: &str,
) -> Result<Json<Vec<InstallationInfo>>, ApiError> {
    Ok(Json(
        repo_handle(&state.client, &repo.id, repo.pool.clone())?
            .send(ListInstallations {
                project: project.to_owned(),
            })
            .await?,
    ))
}

/// Read an installed package's immutable manifest, shared by contribution discovery and
/// participation checks. The caller must still resolve the current installation first.
async fn installed_manifest(
    state: &GatewayState,
    installation: &InstallationInfo,
) -> Result<Option<std::sync::Arc<Value>>, ApiError> {
    let key = (
        installation.extension_id.clone(),
        installation.version.clone(),
        installation.digest.clone(),
    );
    if let Some(manifest) = state
        .access
        .manifests
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&key)
        .cloned()
    {
        return Ok(Some(manifest));
    }

    let Some(package) = forge_handle(&state.client)?
        .send(PackageQuery {
            id: installation.extension_id.clone(),
            version: installation.version.clone(),
        })
        .await?
    else {
        // Do not cache missing versions.
        return Ok(None);
    };
    let manifest = std::sync::Arc::new(package.manifest);
    // Only reuse a manifest proven to match this installation's package.
    if package.digest == installation.digest {
        state
            .access
            .manifests
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(key, manifest.clone());
    }
    Ok(Some(manifest))
}

/// The access an installation's manifest declares for the tool or action `name`: a tool's
/// `access`, an action's `right`; `None` when the manifest declares no such tool or action (the
/// extension actor then refuses the call).
async fn declared_access(
    state: &GatewayState,
    installation: &InstallationInfo,
    call: &str,
    name: &str,
) -> Result<Option<Right>, ApiError> {
    let Some(manifest) = installed_manifest(state, installation).await? else {
        return Ok(None);
    };
    Ok(match call {
        "tools" => manifest["contributes"]["tools"]
            .as_array()
            .and_then(|tools| tools.iter().find(|tool| tool["name"] == name))
            .map(Right::tool_access),
        _ => Contributes::parse(manifest.get("contributes"))
            .ok()
            .and_then(|contributes| contributes.action(name).map(|action| action.right)),
    })
}

/// Takes one `participate` call from the caller's budget and the forge-wide one (spec
/// forge-access, *Participation is rate-limited*); owners are never limited.
fn limit_participation(state: &GatewayState, principal: &Principal) -> Result<(), ApiError> {
    let limited = |retry_after| ApiError::TooManyRequests {
        message: "too many issues and comments for now; try again later".to_owned(),
        retry_after,
    };
    state
        .access
        .participation
        .take(&principal.account)
        .map_err(limited)?;
    state
        .access
        .participation_total
        .take("forge")
        .map_err(limited)
}

/// The body of a `render` call: the props, and where the view is shown.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RenderBody {
    #[serde(default)]
    props: Option<Value>,
    #[serde(default)]
    route: Option<String>,
    #[serde(default, rename = "ref")]
    git_ref: Option<String>,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    entity: Option<ViewEntity>,
}

/// The body of an `actions` call: the payload, and the view it came from.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ActBody {
    #[serde(default)]
    payload: Option<Value>,
    #[serde(default)]
    contribution: Option<String>,
    #[serde(default)]
    route: Option<String>,
    #[serde(default, rename = "ref")]
    git_ref: Option<String>,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    entity: Option<ViewEntity>,
}

fn body<T: for<'de> Deserialize<'de>>(input: Value, call: &str) -> Result<T, ApiError> {
    serde_json::from_value(input)
        .map_err(|error| ApiError::BadRequest(format!("the {call} body: {error}")))
}

/// Calls an installation of the repository (`project` `""`) or of one of its projects: `call`
/// is `tools`, `render` or `actions`, and `name` the tool, the contribution (page or slot
/// contribution) or the action.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn call_extension(
    state: &GatewayState,
    repo: &NodeInfo,
    project: &str,
    extension: &str,
    call: &str,
    name: String,
    input: Value,
    principal: &Principal,
) -> Result<Json<Value>, ApiError> {
    // The extension actor runs a tool only when its declared access is within the caller's
    // rights: someone who may only read calls `read` tools, run read-only, and a participant
    // also `participate` tools (design D4, *Rights*).
    let viewer = principal.caller();
    let rights: Vec<String> = principal
        .rights
        .names()
        .into_iter()
        .map(str::to_owned)
        .collect();
    let installation = repo_handle(&state.client, &repo.id, repo.pool.clone())?
        .send(InstallationQuery {
            project: project.to_owned(),
            extension_id: extension.to_owned(),
        })
        .await?
        .ok_or_else(|| match project {
            "" => ApiError::NotFound(format!("extension {extension} on {}", repo.path)),
            project => ApiError::NotFound(format!(
                "extension {extension} on project {project} of {}",
                repo.path
            )),
        })?;
    let participant = principal.rights.participate && !principal.rights.write;
    if participant && matches!(call, "tools" | "actions") {
        let declared = declared_access(state, &installation, call, &name).await?;
        if declared == Some(Right::Participate) {
            limit_participation(state, principal)?;
        }
    }
    let handle = extension_handle(
        &state.client,
        &installation.installation_id,
        repo.pool.clone(),
    )?;
    let reply = match call {
        "tools" => {
            handle
                .send(CallTool {
                    tool: name,
                    args: input,
                    viewer,
                    rights,
                })
                .await?
        }
        "render" => {
            let RenderBody {
                props,
                route,
                git_ref,
                path,
                entity,
            } = body(input, "render")?;
            let context = ViewContext {
                route,
                git_ref,
                path,
                entity,
            };
            handle
                .send(Render {
                    contribution: name,
                    props: props.unwrap_or_else(|| Value::Object(Default::default())),
                    context,
                    viewer,
                    rights,
                })
                .await?
        }
        "actions" => {
            let ActBody {
                payload,
                contribution,
                route,
                git_ref,
                path,
                entity,
            } = body(input, "actions")?;
            let context = ViewContext {
                route,
                git_ref,
                path,
                entity,
            };
            handle
                .send(Act {
                    action: name,
                    payload: payload.unwrap_or_else(|| Value::Object(Default::default())),
                    contribution,
                    context,
                    viewer,
                    rights,
                })
                .await?
        }
        other => {
            return Err(ApiError::NotFound(format!(
                "{other} of extension {extension}"
            )));
        }
    };
    match reply {
        CallReply::Ok(value) => Ok(Json(value)),
        CallReply::Failed { kind, message } => Err(ApiError::Extension { kind, message }),
    }
}

/// `GET …/contributions`: the UI the repository's enabled installations contribute, merged in
/// installation order and filtered to what the caller's rights allow.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ContributionsView {
    /// The slot catalogue the slots are from.
    catalogue: &'static str,
    /// The caller's rights.
    rights: Vec<&'static str>,
    /// Pages and slot contributions.
    contributions: Vec<ContributionView>,
    /// Actions the caller may run.
    actions: Vec<ActionView>,
    /// Commands the caller may run.
    commands: Vec<CommandView>,
}

/// A page or slot contribution, as the web shows it.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ContributionView {
    extension: String,
    extension_name: String,
    id: String,
    slot: String,
    /// `page` (opens `page`) or `render` (renders in place).
    kind: SlotKind,
    title: Option<String>,
    icon: Option<String>,
    right: Right,
    page: Option<PageView>,
    /// The name to post to `…/extensions/{extension}/render/{render}`.
    render: String,
    /// The value of the declared badge; absent when none is declared.
    #[serde(skip_serializing_if = "Option::is_none")]
    badge: Option<Value>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PageView {
    id: String,
    route: String,
    title: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ActionView {
    extension: String,
    id: String,
    right: Right,
    invalidates: Vec<String>,
    events: Vec<String>,
    input: Option<Value>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CommandView {
    extension: String,
    id: String,
    title: String,
    action: String,
    icon: Option<String>,
    right: Right,
}

/// `GET …/-/contributions`: the UI the repository's installations contribute, or with
/// `project` a project's.
pub(crate) async fn contributions_on_repo(
    state: &GatewayState,
    principal: &Principal,
    repo: &NodeInfo,
    project: &str,
) -> Result<Json<ContributionsView>, ApiError> {
    let installations = repo_handle(&state.client, &repo.id, repo.pool.clone())?
        .send(ListInstallations {
            project: project.to_owned(),
        })
        .await?;
    let rights: Vec<String> = principal
        .rights
        .names()
        .into_iter()
        .map(str::to_owned)
        .collect();
    // Each installation's manifest and badges are independent actor calls: ask them all at
    // once, so the listing takes as long as the slowest rather than the sum.
    let can_read = Right::set(&rights).contains(&Right::Read);
    let lookups = installations.into_iter().map(|installation| {
        let rights = rights.clone();
        async move {
            let Some(manifest) = installed_manifest(state, &installation).await? else {
                return Ok::<_, ApiError>(None);
            };
            // Registered manifests were checked; one that no longer parses contributes nothing.
            let contributes = match Contributes::parse(manifest.get("contributes")) {
                Ok(contributes) => contributes,
                Err(error) => {
                    tracing::warn!(extension = %installation.extension_id, %error,
                        "a registered manifest's contributions do not parse");
                    return Ok(None);
                }
            };
            let badges = if contributes.has_badges() && can_read {
                let reply = extension_handle(
                    &state.client,
                    &installation.installation_id,
                    repo.pool.clone(),
                )?
                .send(Badges {
                    viewer: principal.caller(),
                    rights,
                })
                .await;
                match reply {
                    Ok(CallReply::Ok(values)) => values,
                    Ok(CallReply::Failed { kind, message }) => {
                        tracing::warn!(extension = %installation.extension_id, %kind, %message,
                            "badges failed");
                        Value::Null
                    }
                    Err(error) => {
                        tracing::warn!(extension = %installation.extension_id, error = %format!("{error:#}"),
                            "badges failed");
                        Value::Null
                    }
                }
            } else {
                Value::Null
            };
            let name = manifest["name"]
                .as_str()
                .unwrap_or(&installation.extension_id)
                .to_owned();
            Ok(Some((installation, name, contributes, badges)))
        }
    });
    let installed: Vec<_> = futures_util::future::try_join_all(lookups)
        .await?
        .into_iter()
        .flatten()
        .collect();
    Ok(Json(merge_contributions(
        principal.rights.names(),
        &installed,
    )))
}

/// Merges installations' contributions, keeping what `rights` allow; each entry is an
/// installation, the extension's name, its contributions and its badge values.
pub(crate) fn merge_contributions(
    rights: Vec<&'static str>,
    installed: &[(InstallationInfo, String, Contributes, Value)],
) -> ContributionsView {
    let held = Right::set(&rights);
    let mut view = ContributionsView {
        catalogue: SLOT_CATALOGUE,
        rights,
        contributions: Vec::new(),
        actions: Vec::new(),
        commands: Vec::new(),
    };
    for (installation, name, contributes, badges) in installed {
        let extension = &installation.extension_id;
        for slot in &contributes.slots {
            let Ok(parsed) = tartan_extensions::contributions::Slot::parse(&slot.slot) else {
                continue;
            };
            if parsed.spec.scope != SlotScope::Repo || !held.contains(&slot.right) {
                continue;
            }
            let page = slot
                .page
                .as_ref()
                .and_then(|id| contributes.pages.iter().find(|p| &p.id == id));
            view.contributions.push(ContributionView {
                extension: extension.clone(),
                extension_name: name.clone(),
                id: slot.id.clone(),
                slot: slot.slot.clone(),
                kind: parsed.spec.kind,
                title: slot.title.clone().or_else(|| page.map(|p| p.title.clone())),
                icon: slot.icon.clone(),
                right: slot.right,
                page: page.map(|p| PageView {
                    id: p.id.clone(),
                    route: p.route.clone(),
                    title: p.title.clone(),
                }),
                render: page.map_or_else(|| slot.id.clone(), |p| p.id.clone()),
                badge: slot
                    .badge
                    .as_ref()
                    .map(|key| badges.get(key).cloned().unwrap_or(Value::Null)),
            });
        }
        for action in &contributes.actions {
            if !held.contains(&action.right) {
                continue;
            }
            view.actions.push(ActionView {
                extension: extension.clone(),
                id: action.id.clone(),
                right: action.right,
                invalidates: action.invalidates.clone(),
                events: action.events.clone(),
                input: action.input.clone(),
            });
        }
        for command in &contributes.commands {
            let right = contributes.command_right(command);
            if !held.contains(&right) {
                continue;
            }
            view.commands.push(CommandView {
                extension: extension.clone(),
                id: command.id.clone(),
                title: command.title.clone(),
                action: command.action.clone(),
                icon: command.icon.clone(),
                right,
            });
        }
    }
    view
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn installed(
        id: &str,
        contributes: Value,
        badges: Value,
    ) -> (InstallationInfo, String, Contributes, Value) {
        (
            InstallationInfo {
                installation_id: format!("{id}-inst"),
                extension_id: id.to_owned(),
                version: "1.0.0".to_owned(),
                digest: "d".to_owned(),
                project: String::new(),
            },
            id.to_uppercase(),
            Contributes::parse(Some(&contributes)).expect("valid"),
            badges,
        )
    }

    fn fixture() -> Vec<(InstallationInfo, String, Contributes, Value)> {
        vec![
            installed(
                "kanban.example",
                json!({
                    "pages": [{"id": "board", "route": "boards/:board?", "title": "Boards"}],
                    "slots": [
                        {"slot": "repo.tab", "id": "boards", "page": "board", "badge": "open"},
                        {"slot": "settings.repo", "id": "settings", "right": "admin"},
                        {"slot": "org.dashboard.widget", "id": "org-widget"},
                    ],
                    "actions": [{"id": "move", "invalidates": ["board"]},
                                {"id": "reset", "right": "admin"}],
                    "commands": [{"id": "new", "title": "New", "action": "move"}],
                }),
                json!({"open": 3}),
            ),
            installed(
                "issues.example",
                json!({
                    "slots": [{"slot": "entity.panel:issue", "id": "panel", "render": "panel"}],
                }),
                Value::Null,
            ),
        ]
    }

    #[test]
    fn a_reader_sees_read_contributions_only() {
        let view = merge_contributions(vec!["read"], &fixture());
        let ids: Vec<&str> = view.contributions.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(
            ids,
            vec!["boards", "panel"],
            "no admin settings, no org slots"
        );
        assert!(view.actions.is_empty());
        assert!(view.commands.is_empty());
        let tab = serde_json::to_value(&view.contributions[0]).expect("json");
        assert_eq!(tab["title"], "Boards");
        assert_eq!(tab["kind"], "page");
        assert_eq!(tab["render"], "board");
        assert_eq!(tab["badge"], 3);
        assert_eq!(tab["page"]["route"], "boards/:board?");
        let panel = serde_json::to_value(&view.contributions[1]).expect("json");
        assert_eq!(panel["render"], "panel");
        assert!(panel.get("badge").is_none());
    }

    #[test]
    fn a_writer_gets_actions_and_commands_and_an_owner_everything() {
        let writer = merge_contributions(vec!["read", "write"], &fixture());
        let actions: Vec<&str> = writer.actions.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(actions, vec!["move"]);
        assert_eq!(writer.commands.len(), 1);
        let owner = merge_contributions(vec!["read", "write", "admin"], &fixture());
        assert_eq!(owner.contributions.len(), 3);
        assert_eq!(owner.actions.len(), 2);
        let none = merge_contributions(vec![], &fixture());
        assert!(none.contributions.is_empty() && none.actions.is_empty());
        assert_eq!(none.catalogue, SLOT_CATALOGUE);
    }
}
