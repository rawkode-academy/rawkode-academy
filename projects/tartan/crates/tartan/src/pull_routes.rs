//! Same-repository draft pulls. Only the gateway supplies identity and commit IDs.
use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::{Value, json};
use tartan_forge::{Draft, NodeInfo, OpenDraft, ReadDraft, git_host_browse, repo_handle};

use crate::{
    ApiError,
    access::Principal,
    code_routes::{is_full_sha, location},
    gateway::GatewayState,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    base: String,
    head: String,
    title: String,
    #[serde(default)]
    body: String,
}

// A conservative subset of short branch names, safe in walgit's resolve path.
fn branch(name: &str) -> bool {
    name.len() <= 255
        && !name.starts_with('-')
        && !name.contains("..")
        && name.split('/').all(|part| {
            !part.is_empty()
                && !part.starts_with('.')
                && !part.ends_with('.')
                && !part.ends_with(".lock")
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        })
}

async fn tip(repo: &NodeInfo, branch: &str) -> Result<String, ApiError> {
    let (owner, name) = location(repo)?;
    let response = git_host_browse(&owner, &name, &format!("resolve/{branch}"), None, None).await?;
    let missing = || ApiError::BadRequest("base and head must be existing branches".into());
    if response.status == 404 {
        return Err(missing());
    }
    if response.status != 200 {
        return Err(ApiError::Upstream("cannot resolve branch".into()));
    }
    let value: Value = serde_json::from_slice(&response.body)
        .map_err(|_| ApiError::Upstream("invalid Git host response".into()))?;
    if value["kind"] != "branch" || value["ref"] != branch || value["path"] != "" {
        return Err(missing());
    }
    value["sha"]
        .as_str()
        .filter(|sha| is_full_sha(sha))
        .map(str::to_owned)
        .ok_or_else(missing)
}

fn view(number: i64, draft: Draft) -> Json<Value> {
    Json(json!({
        "number": number, "draft": true,
        "author": draft.author, "title": draft.title, "body": draft.body,
        "base": draft.base, "head": draft.head,
        "base_sha": draft.base_sha, "head_sha": draft.head_sha,
    }))
}

pub(crate) async fn open(
    state: &GatewayState,
    repo: &NodeInfo,
    principal: &Principal,
    body: &[u8],
) -> Result<Response, ApiError> {
    if !principal.rights.read || !principal.rights.write {
        return Err(ApiError::Forbidden("drafts require read and write".into()));
    }
    let req: Request = serde_json::from_slice(body)
        .map_err(|_| ApiError::BadRequest("invalid draft fields".into()))?;
    if !branch(&req.base)
        || !branch(&req.head)
        || req.head == req.base
        || req.title.trim().is_empty()
        || req.title.len() > 256
        || req.title.contains(char::is_control)
        || req.body.len() > 16384
    {
        return Err(ApiError::BadRequest(
            "invalid draft fields or branch pair".into(),
        ));
    }
    let (base_sha, head_sha) = tokio::try_join!(tip(repo, &req.base), tip(repo, &req.head))?;
    if base_sha == head_sha {
        return Err(ApiError::BadRequest(
            "branches point to the same commit".into(),
        ));
    }
    let draft = Draft {
        author: principal.account.clone(),
        base: req.base,
        head: req.head,
        title: req.title,
        body: req.body,
        base_sha,
        head_sha,
    };
    let (number, existing, created) = repo_handle(&state.client, &repo.id, repo.pool.clone())?
        .send(OpenDraft(draft.clone()))
        .await?;
    if existing != draft {
        return Err(ApiError::Conflict(format!(
            "draft #{number} already exists for these branches"
        )));
    }
    let status = if created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, view(number, existing)).into_response())
}

pub(crate) async fn read(
    state: &GatewayState,
    repo: &NodeInfo,
    number: i64,
) -> Result<Response, ApiError> {
    let draft = repo_handle(&state.client, &repo.id, repo.pool.clone())?
        .send(ReadDraft(number))
        .await?
        .ok_or_else(|| ApiError::NotFound("draft".into()))?;
    Ok(view(number, draft).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_short_branch_paths() {
        assert!(branch("feature/a-1.2"));
        for name in [
            "", ".hidden", "a/../b", "a//b", "a.lock", "-option", "a?query", "a%2fb", "a#frag",
            "a\\b", "a..b",
        ] {
            assert!(!branch(name), "{name}");
        }
    }
}
