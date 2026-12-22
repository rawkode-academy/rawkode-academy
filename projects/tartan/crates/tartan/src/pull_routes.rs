//! Same-repository draft pulls. Only the gateway supplies identity and commit IDs.
use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::{Value, json};
use tartan_forge::{
    DRAFTS_PAGE_MAX, Draft, InstallationQuery, ListDrafts, NodeInfo, OpenDraft, ReadDraft,
    git_host_browse, repo_handle,
};

use crate::{
    ApiError,
    access::Principal,
    code_routes::{is_full_sha, location},
    extension_routes::{Operation, call_extension},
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
pub(crate) fn is_valid_branch(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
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

fn branch(name: &str) -> bool {
    is_valid_branch(name)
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
    Json(fields(number, draft))
}

fn fields(number: i64, draft: Draft) -> Value {
    json!({
        "number": number, "draft": true,
        "author": draft.author, "title": draft.title, "body": draft.body,
        "base": draft.base, "head": draft.head,
        "base_sha": draft.base_sha, "head_sha": draft.head_sha,
    })
}

/// The extension that keeps pull requests where it is installed. Core keeps drafts only for
/// repositories without it.
const EXTENSION: &str = "pulls.tartan.rawkode.academy";

/// A draft and where its page is, under the repository's `/-/`.
pub(crate) struct Opened {
    pub(crate) number: i64,
    pub(crate) draft: Draft,
    pub(crate) page: String,
}

/// Opens a draft in the pull request extension, or in core where it is not installed.
pub(crate) async fn propose(
    state: &GatewayState,
    repo: &NodeInfo,
    principal: &Principal,
    base: String,
    head: String,
    title: String,
    body: String,
) -> Result<Opened, ApiError> {
    let installed = repo_handle(&state.client, &repo.id, repo.pool.clone())?
        .send(InstallationQuery {
            project: String::new(),
            extension_id: EXTENSION.to_owned(),
        })
        .await?;
    if installed.is_none() {
        let (number, draft) = open_draft(state, repo, principal, base, head, title, body).await?;
        return Ok(Opened {
            number,
            draft,
            page: format!("pulls/{number}"),
        });
    }
    let Json(reply) = call_extension(
        state,
        repo,
        "",
        EXTENSION,
        Operation {
            kind: "tools",
            name: "open".to_owned(),
            pin: None,
            allow_grant: false,
        },
        json!({"base": base, "head": head, "title": title, "body": body, "draft": true}),
        principal,
    )
    .await?;
    opened(&reply["pull"])
        .ok_or_else(|| ApiError::Upstream("the pull request extension answered no draft".into()))
}

fn opened(pull: &Value) -> Option<Opened> {
    let text = |key: &str| pull[key].as_str().map(str::to_owned);
    let number = pull["number"].as_i64()?;
    Some(Opened {
        number,
        draft: Draft {
            author: pull["author"]["account"].as_str()?.to_owned(),
            title: text("title")?,
            body: text("body")?,
            base: text("base")?,
            head: text("head")?,
            base_sha: text("base_sha")?,
            head_sha: text("head_sha")?,
        },
        page: format!("x/{EXTENSION}/{number}"),
    })
}

async fn open_draft(
    state: &GatewayState,
    repo: &NodeInfo,
    principal: &Principal,
    base: String,
    head: String,
    title: String,
    body: String,
) -> Result<(i64, Draft), ApiError> {
    if !principal.rights.read || !principal.rights.write {
        return Err(ApiError::Forbidden("drafts require read and write".into()));
    }
    if !branch(&base)
        || !branch(&head)
        || head == base
        || title.trim().is_empty()
        || title.len() > 256
        || title.contains(char::is_control)
        || body.len() > 16384
    {
        return Err(ApiError::BadRequest(
            "invalid draft fields or branch pair".into(),
        ));
    }
    let (base_sha, head_sha) = tokio::try_join!(tip(repo, &base), tip(repo, &head))?;
    if base_sha == head_sha {
        return Err(ApiError::BadRequest(
            "branches point to the same commit".into(),
        ));
    }
    let draft = Draft {
        author: principal.account.clone(),
        base,
        head,
        title,
        body,
        base_sha,
        head_sha,
    };
    let (number, existing, _) = repo_handle(&state.client, &repo.id, repo.pool.clone())?
        .send(OpenDraft(draft.clone()))
        .await?;
    if existing != draft {
        return Err(ApiError::Conflict(format!(
            "draft #{number} already exists for these branches"
        )));
    }
    Ok((number, existing))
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
    let Opened { number, draft, .. } = propose(
        state, repo, principal, req.base, req.head, req.title, req.body,
    )
    .await?;
    Ok((StatusCode::CREATED, view(number, draft)).into_response())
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

/// A page of drafts, newest first: `{pulls, next_before}`, where `next_before` names the
/// cursor of the next page, or is null on the last one.
pub(crate) async fn list(
    state: &GatewayState,
    repo: &NodeInfo,
    before: Option<u64>,
    n: Option<u32>,
) -> Result<Response, ApiError> {
    let n = n.map_or(30, i64::from).clamp(1, DRAFTS_PAGE_MAX);
    let before = before.map(|b| i64::try_from(b).unwrap_or(i64::MAX));
    let drafts = repo_handle(&state.client, &repo.id, repo.pool.clone())?
        .send(ListDrafts { before, n })
        .await?;
    let next_before = (i64::try_from(drafts.len()).unwrap_or(i64::MAX) == n)
        .then(|| drafts.last().map(|(number, _)| *number))
        .flatten();
    let pulls: Vec<Value> = drafts
        .into_iter()
        .map(|(number, draft)| fields(number, draft))
        .collect();
    Ok(Json(json!({ "pulls": pulls, "next_before": next_before })).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_extension_s_answer() {
        let mut pull = json!({
            "number": 22, "state": "draft", "title": "Add letters", "body": "",
            "author": {"account": "acct_1", "agent": "agent_1"},
            "base": "main", "head": "topic",
            "base_sha": "a".repeat(40), "head_sha": "b".repeat(40),
        });
        let read = opened(&pull).expect("a pull request");
        assert_eq!(read.number, 22);
        assert_eq!(read.draft.author, "acct_1");
        assert_eq!(read.page, "x/pulls.tartan.rawkode.academy/22");
        pull["number"] = Value::Null;
        assert!(opened(&pull).is_none());
    }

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
