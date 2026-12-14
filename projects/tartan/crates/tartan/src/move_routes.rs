//! Moving an issue between the Issues installations of a repository and its projects (spec
//! issues-extension, *Moving an issue to another installation*):
//! `POST /-/api/tree/<repo>/-/[projects/<name>/]issues/<number>/move` with `{"to": "<project>"}`
//! (`""` for the repository's own Issues).
//!
//! The kernel moves it with Issues' own tools, as the caller: `export` from the source, `import`
//! into the target with the source `tartan` (the next free number, the same authors and
//! comments, and a `movedFrom` marker), then `moved` on the source, which comments a link to the
//! new issue, closes it and emits `issue.moved`. A failed import leaves the source as it was, and
//! a retry after a later failure finds the issue it imported before through its marker.

use axum::Json;
use serde::Deserialize;
use serde_json::{Value, json};
use tartan_forge::{InstallationQuery, NodeInfo, repo_handle};

use crate::ApiError;
use crate::access::Principal;
use crate::gateway::GatewayState;

const ISSUES: &str = "issues.tartan.rawkode.academy";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MoveBody {
    /// The target project's name, `""` for the repository.
    to: String,
}

/// How a scope is named to people: `the repository` or `project <name>`.
fn place(scope: &str) -> String {
    match scope {
        "" => "the repository".to_owned(),
        name => format!("project {name}"),
    }
}

/// The web path of issue `number` in `scope` of `repo`.
fn issue_path(repo: &NodeInfo, scope: &str, number: u64) -> String {
    match scope {
        "" => format!("/{}/-/x/{ISSUES}/{number}", repo.path),
        name => format!("/{}/-/p/{name}/x/{ISSUES}/{number}", repo.path),
    }
}

async fn require_issues(
    state: &GatewayState,
    repo: &NodeInfo,
    scope: &str,
) -> Result<(), ApiError> {
    repo_handle(&state.client, &repo.id, repo.pool.clone())?
        .send(InstallationQuery {
            project: scope.to_owned(),
            extension_id: ISSUES.to_owned(),
        })
        .await?
        .map(|_| ())
        .ok_or_else(|| ApiError::NotFound(format!("Issues on {} of {}", place(scope), repo.path)))
}

async fn tool(
    state: &GatewayState,
    repo: &NodeInfo,
    scope: &str,
    name: &str,
    args: Value,
    principal: &Principal,
) -> Result<Value, ApiError> {
    crate::extension_routes::call_extension(
        state,
        repo,
        scope,
        ISSUES,
        crate::extension_routes::Operation::tool(name),
        args,
        principal,
    )
    .await
    .map(|Json(value)| value)
}

/// Moves issue `number` from `scope` of `repo` to the scope the body names.
pub(crate) async fn move_issue(
    state: &GatewayState,
    principal: &Principal,
    repo: &NodeInfo,
    scope: &str,
    number: u32,
    body: Value,
) -> Result<Json<Value>, ApiError> {
    let MoveBody { to } = serde_json::from_value(body)
        .map_err(|error| ApiError::BadRequest(format!("the move body: {error}")))?;
    if to == scope {
        return Err(ApiError::BadRequest(format!(
            "issue #{number} is already in {}",
            place(scope)
        )));
    }
    if !to.is_empty() {
        crate::project_routes::project(state, repo, &to).await?;
    }
    require_issues(state, repo, scope).await?;
    require_issues(state, repo, &to).await?;

    let exported = tool(
        state,
        repo,
        scope,
        "export",
        json!({ "number": number }),
        principal,
    )
    .await?;
    let mut issue = exported["issue"].clone();
    let Some(fields) = issue.as_object_mut() else {
        return Err(ApiError::Unavailable(anyhow::anyhow!(
            "Issues exported no issue"
        )));
    };
    fields.remove("number");
    fields.insert("movedFrom".to_owned(), json!(format!("{scope}#{number}")));
    let imported = tool(
        state,
        repo,
        &to,
        "import",
        json!({ "source": "tartan", "issues": [issue] }),
        principal,
    )
    .await?;
    let new_number = imported["imported"][0]
        .as_u64()
        .or_else(|| imported["skipped"][0].as_u64())
        .ok_or_else(|| ApiError::Unavailable(anyhow::anyhow!("Issues imported nothing")))?;
    let dropped: Vec<String> = imported["dropped"][new_number.to_string()]
        .as_array()
        .map(|names| {
            names
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();

    let target = format!("{} #{new_number}", place(&to));
    let link = issue_path(repo, &to, new_number);
    let mut note = format!("Moved to [{target}]({link}).");
    if !dropped.is_empty() {
        note.push_str(&format!(
            " {} does not define {}, so {} left behind.",
            place(&to),
            dropped.join(", "),
            if dropped.len() == 1 {
                "it was"
            } else {
                "they were"
            }
        ));
    }
    let marked = tool(
        state,
        repo,
        scope,
        "moved",
        json!({ "number": number, "to": target, "note": note }),
        principal,
    )
    .await?;
    Ok(Json(json!({
        "from": { "project": scope, "number": number },
        "to": { "project": to, "number": new_number, "path": link },
        "dropped": dropped,
        "changed": marked["changed"],
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_are_named_for_people() {
        assert_eq!(place(""), "the repository");
        assert_eq!(place("web"), "project web");
    }
}
