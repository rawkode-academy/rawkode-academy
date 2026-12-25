//! The extension API: the packages the forge makes available, listing and calling a
//! repository's installations, and the UI they contribute (spec: extension-contributions).
//! Packages come only from the modules the deployment configuration lists, and installations
//! only from the configuration committed in repositories; there is no publish or install route.

use axum::Json;
use axum::extract::State;
use axum::routing::get;
use futures_util::{StreamExt, stream};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tartan_extensions::contributions::{Right, SlotKind, SlotScope};
use tartan_extensions::{Contributes, Held, SLOT_CATALOGUE};
use tartan_forge::{
    Act, Badges, CallReply, CallTool, Caller, InstallationInfo, InstallationQuery,
    ListInstallations, ListPackages, NodeInfo, PackageInfo, PackageQuery, ProjectInfo, Render,
    ViewContext, ViewEntity, extension_handle, forge_handle, repo_handle,
};

use crate::ApiError;
use crate::access::{Principal, PrincipalKind};
use crate::gateway::GatewayState;
use tartan_identity_api::{TokenRequest, TokenScope, ToolGrant};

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

/// Project resolution already read the enabled installations in the same snapshot.
/// Only repository-scoped requests need a separate trip to the repository actor.
pub(crate) async fn list_on_repo(
    state: &GatewayState,
    repo: &NodeInfo,
    project: Option<ProjectInfo>,
) -> Result<Json<Vec<InstallationInfo>>, ApiError> {
    if let Some(project) = project {
        return Ok(Json(project.installations));
    }
    Ok(Json(
        repo_handle(&state.client, &repo.id, repo.pool.clone())?
            .send(ListInstallations {
                project: String::new(),
            })
            .await?,
    ))
}

/// Read an installed package's immutable manifest, shared by contribution discovery and
/// participation checks. The caller must still resolve the current installation first.
pub(crate) async fn installed_manifest(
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
    // Never advertise a tool from a package that isn't the installed binary.
    if package.digest != installation.digest {
        return Err(ApiError::Conflict(
            "installed package digest changed".to_owned(),
        ));
    }
    state
        .access
        .manifests
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(key, manifest.clone());
    Ok(Some(manifest))
}

/// What somebody with `rights` ([`Principal::told`]) may do in the extension of `manifest`.
fn held(rights: &[String], installation: &InstallationInfo, manifest: &Value) -> Held {
    let declared = manifest["access"]
        .as_object()
        .into_iter()
        .flat_map(|all| all.keys());
    Held::of(rights, &installation.extension_id, declared)
}

pub(crate) fn pin_of(installation: &InstallationInfo) -> String {
    format!("{}.{}", installation.installation_id, installation.digest)
}

/// Validate against the live installation when the owner explicitly creates a tool
/// token. An unrecognized pin may be an upgrade, so never silently substitute it.
pub(crate) async fn validate_grant(
    state: &GatewayState,
    principal: &Principal,
    request: &TokenRequest,
    grant: &ToolGrant,
) -> Result<(), ApiError> {
    if !principal.rights.write || principal.session_id().is_none() {
        return Err(ApiError::Forbidden(
            "only a writer's session can grant a tool".into(),
        ));
    }
    let Some([path]) = request.repos.as_deref() else {
        return Err(ApiError::BadRequest(
            "a tool grant needs one exact repository".into(),
        ));
    };
    if request.scopes != [TokenScope::Read] {
        return Err(ApiError::BadRequest(
            "a tool grant requires read scope only".into(),
        ));
    }
    let path = path
        .parse()
        .map_err(|_| ApiError::BadRequest("a tool grant needs an exact repository path".into()))?;
    let repo = state.tree.repo(&state.client, &path).await?;
    let project = if grant.project.is_empty() {
        None
    } else {
        Some(crate::project_routes::project(state, &repo, &grant.project).await?)
    };
    let Json(available) = tools(state, principal, &repo, project).await?;
    let tool = available
        .iter()
        .find(|entry| entry["extension"] == grant.extension && entry["name"] == grant.tool)
        .ok_or_else(|| ApiError::BadRequest("unknown tool in this repository or project".into()))?;
    if tool["access"] == "read" {
        return Err(ApiError::BadRequest(
            "read tools need no extra grant".into(),
        ));
    }
    if tool["pin"] != grant.pin {
        return Err(ApiError::Conflict(
            "installation changed, review the tool again".into(),
        ));
    }
    Ok(())
}

fn grant_for<'a>(
    principal: &'a Principal,
    repo: &NodeInfo,
    installation: &InstallationInfo,
    name: &str,
) -> Option<&'a ToolGrant> {
    let PrincipalKind::Token {
        repos: Some(repos),
        tool_grant: Some(grant),
        ..
    } = &principal.kind
    else {
        return None;
    };
    (principal.rights.read
        && matches!(repos.as_slice(), [path] if *path == repo.path.to_string())
        && grant.project == installation.project
        && grant.extension == installation.extension_id
        && grant.tool == name)
        .then_some(grant)
}

/// Discover tools only from enabled installations in this scope. Reuse the actor's
/// access rules, including the conservative default for tools without an access declaration.
pub(crate) async fn tools(
    state: &GatewayState,
    principal: &Principal,
    repo: &NodeInfo,
    project: Option<ProjectInfo>,
) -> Result<Json<Vec<Value>>, ApiError> {
    let Json(installations) = list_on_repo(state, repo, project).await?;
    let rights = principal.told();
    let mut result = Vec::new();
    for installation in installations {
        let Some(manifest) = installed_manifest(state, &installation).await? else {
            continue;
        };
        let Some(tools) = manifest["contributes"]["tools"].as_array() else {
            continue;
        };
        let held = held(&rights, &installation, &manifest);
        for tool in tools {
            let access = Right::tool_access(tool);
            let granted = tool["name"]
                .as_str()
                .and_then(|name| grant_for(principal, repo, &installation, name))
                .is_some_and(|grant| grant.pin == pin_of(&installation));
            if held.allows(access, &Contributes::tool_allow(tool)) || granted {
                result.push(json!({
                    "extension": installation.extension_id,
                    "version": installation.version,
                    "pin": pin_of(&installation),
                    "name": tool["name"],
                    "description": tool["description"],
                    "access": access.as_str(),
                    "input": tool["input"],
                    "output": tool["output"],
                }));
            }
        }
    }
    Ok(Json(result))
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

/// A manifest entry to invoke. External tool callers can bind the operation to the
/// installation they discovered. The actor checks the pin under the execution lock.
pub(crate) struct Operation<'a> {
    pub kind: &'a str,
    pub name: String,
    pub pin: Option<String>,
    /// Only a direct tool request can consume an agent grant.
    pub allow_grant: bool,
    pub opening: Option<tartan_forge::provenance::McpOpening>,
}

impl Operation<'static> {
    /// An internal call to a tool on the current installation.
    pub fn tool(name: &str) -> Self {
        Self {
            kind: "tools",
            name: name.into(),
            pin: None,
            allow_grant: false,
            opening: None,
        }
    }
}

/// Calls the `read` tool `tool` of `installation` for `principal`, whose other rights it doesn't
/// get, so the call only reads whatever they may do.
pub(crate) async fn call_read_tool(
    state: &GatewayState,
    target: (&NodeInfo, &InstallationInfo),
    (tool, args): (&str, Value),
    viewer: Caller,
) -> Result<CallReply, ApiError> {
    let (repo, installation) = target;
    let handle = extension_handle(
        &state.client,
        &installation.installation_id,
        repo.pool.clone(),
    )?;
    Ok(handle
        .send(CallTool {
            plan: Some(installation.plan(&repo.id)),
            pin: None,
            granted: false,
            opening: None,
            tool: tool.to_owned(),
            args,
            viewer,
            rights: vec![Right::Read.as_str().to_owned()],
        })
        .await?)
}

/// Calls a tool, renderer or action on a repository or project installation.
pub(crate) async fn call_extension(
    state: &GatewayState,
    repo: &NodeInfo,
    project: &str,
    extension: &str,
    operation: Operation<'_>,
    input: Value,
    principal: &Principal,
) -> Result<Json<Value>, ApiError> {
    let Operation {
        kind: call,
        name,
        mut pin,
        allow_grant,
        opening,
    } = operation;
    if pin.is_some() && call != "tools" {
        return Err(ApiError::BadRequest(
            "only tool calls accept tool_pin".to_owned(),
        ));
    }
    // The extension actor runs a tool only when its declared access is within the caller's
    // rights, or they have one of the permissions it allows: someone who may only read calls
    // `read` tools, run read-only, and a participant also `participate` tools (design D4,
    // *Rights*).
    let viewer = principal.caller();
    let rights = principal.told();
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
    let mut granted = false;
    if call == "tools"
        && allow_grant
        && let Some(grant) = grant_for(principal, repo, &installation, &name)
    {
        if grant.pin != pin_of(&installation) || pin.as_ref().is_some_and(|p| p != &grant.pin) {
            return Err(ApiError::Conflict(
                "the granted installation or package changed".into(),
            ));
        }
        // The actor rechecks this pin while holding the execution lock. Apply only
        // the tool's declared right to this call, including direct HTTP clients.
        pin = Some(grant.pin.clone());
        match declared_access(state, &installation, call, &name).await? {
            Some(Right::Write | Right::Participate) => granted = true,
            _ => {
                return Err(ApiError::Forbidden(
                    "the granted mutation is no longer available".into(),
                ));
            }
        }
    }
    let participant = principal.rights.participate && !principal.rights.write;
    if participant && matches!(call, "tools" | "actions") {
        let declared = declared_access(state, &installation, call, &name).await?;
        if declared == Some(Right::Participate) {
            limit_participation(state, principal)?;
        }
    }
    let plan = Some(installation.plan(&repo.id));
    let handle = extension_handle(
        &state.client,
        &installation.installation_id,
        repo.pool.clone(),
    )?;
    let reply = match call {
        "tools" => {
            handle
                .send(CallTool {
                    plan,
                    pin,
                    granted,
                    opening,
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
                    plan,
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
                    plan,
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
        CallReply::Failed {
            kind,
            message,
            stale_pin,
        } => Err(ApiError::Extension {
            kind,
            message,
            stale_pin,
        }),
    }
}

/// `GET …/contributions`: the UI the repository's enabled installations contribute, merged in
/// installation order and filtered to what the caller's rights allow.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ContributionsView {
    /// The slot catalogue the slots are from.
    catalogue: &'static str,
    /// The caller's rights and permissions in the repository.
    rights: Vec<String>,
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
    /// The globs an entity's changed files are matched with, for a view that names any.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    paths: Vec<String>,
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
    project: Option<ProjectInfo>,
) -> Result<Json<ContributionsView>, ApiError> {
    let Json(installations) = list_on_repo(state, repo, project).await?;
    let rights = principal.told();
    // Each installation has its own actor. Bound the number of concurrent badge
    // calls while retaining the installation order used for tabs and aliases.
    let read = async |installation: InstallationInfo| -> Result<_, ApiError> {
        let Some(manifest) = installed_manifest(state, &installation).await? else {
            return Ok(None);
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
        let badges = if contributes.has_badges() && principal.rights.read {
            let reply = extension_handle(
                &state.client,
                &installation.installation_id,
                repo.pool.clone(),
            )?
            .send(Badges {
                plan: Some(installation.plan(&repo.id)),
                viewer: principal.caller(),
                rights: rights.clone(),
            })
            .await;
            match reply {
                Ok(CallReply::Ok(values)) => values,
                Ok(CallReply::Failed { kind, message, .. }) => {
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
        Ok(Some(Installed {
            held: held(&rights, &installation, &manifest),
            installation,
            name,
            contributes,
            badges,
        }))
    };
    let mut results = stream::iter(installations).map(read).buffered(4);
    let mut installed = Vec::new();
    while let Some(result) = results.next().await {
        installed.extend(result?);
    }
    Ok(Json(merge_contributions(principal.told(), &installed)))
}

/// An installation, with what the caller may do in it.
struct Installed {
    installation: InstallationInfo,
    /// The extension's name.
    name: String,
    held: Held,
    contributes: Contributes,
    /// The values of its badges, by name.
    badges: Value,
}

/// Merges installations' contributions, keeping what the caller may use; `rights` is what the
/// view says they have.
fn merge_contributions(rights: Vec<String>, installed: &[Installed]) -> ContributionsView {
    let mut view = ContributionsView {
        catalogue: SLOT_CATALOGUE,
        rights,
        contributions: Vec::new(),
        actions: Vec::new(),
        commands: Vec::new(),
    };
    for Installed {
        installation,
        name,
        held,
        contributes,
        badges,
    } in installed
    {
        let extension = &installation.extension_id;
        for slot in &contributes.slots {
            let Ok(parsed) = tartan_extensions::contributions::Slot::parse(&slot.slot) else {
                continue;
            };
            if parsed.spec.scope != SlotScope::Repo || !held.allows(slot.right, &slot.allow) {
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
                paths: slot.paths.clone(),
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
            if !held.allows(action.right, &action.allow) {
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
            if !held.allows(right, contributes.command_allow(command)) {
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

    fn installed(rights: &[&str], id: &str, contributes: Value, badges: Value) -> Installed {
        let declared = ["arrange".to_owned()];
        Installed {
            held: Held::of(rights, id, declared.iter()),
            installation: InstallationInfo {
                installation_id: format!("{id}-inst"),
                extension_id: id.to_owned(),
                version: "1.0.0".to_owned(),
                digest: "d".to_owned(),
                revision: 1,
                project: String::new(),
            },
            name: id.to_uppercase(),
            contributes: Contributes::parse(Some(&contributes)).expect("valid"),
            badges,
        }
    }

    fn seen(rights: &[&str]) -> ContributionsView {
        let installed = [
            installed(
                rights,
                "kanban.example",
                json!({
                    "pages": [{"id": "board", "route": "boards/:board?", "title": "Boards"}],
                    "slots": [
                        {"slot": "repo.tab", "id": "boards", "page": "board", "badge": "open"},
                        {"slot": "settings.repo", "id": "settings", "right": "admin"},
                        {"slot": "org.dashboard.widget", "id": "org-widget"},
                    ],
                    "actions": [{"id": "move", "invalidates": ["board"], "allow": ["arrange"]},
                                {"id": "reset", "right": "admin"}],
                    "commands": [{"id": "new", "title": "New", "action": "move"}],
                }),
                json!({"open": 3}),
            ),
            installed(
                rights,
                "issues.example",
                json!({
                    "slots": [{"slot": "entity.panel:issue", "id": "panel", "render": "panel"}],
                }),
                Value::Null,
            ),
        ];
        let rights = rights.iter().map(|right| (*right).to_owned()).collect();
        merge_contributions(rights, &installed)
    }

    #[test]
    fn a_reader_sees_read_contributions_only() {
        let view = seen(&["read"]);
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
        let writer = seen(&["read", "write"]);
        let actions: Vec<&str> = writer.actions.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(actions, vec!["move"]);
        assert_eq!(writer.commands.len(), 1);
        let arranges = seen(&["read", "kanban.arrange"]);
        assert_eq!((arranges.actions.len(), arranges.commands.len()), (1, 1));
        assert_eq!(seen(&["read", "issues.arrange"]).actions.len(), 0);
        let owner = seen(&["read", "write", "admin"]);
        assert_eq!(owner.contributions.len(), 3);
        assert_eq!(owner.actions.len(), 2);
        let none = seen(&[]);
        assert!(none.contributions.is_empty() && none.actions.is_empty());
        assert_eq!(none.catalogue, SLOT_CATALOGUE);
    }
}
