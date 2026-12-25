//! Opens drafts in the Pull requests extension for the hosted MCP's `open_draft_pull_request`.
//! Only the gateway supplies the caller's identity.
use axum::Json;
use serde::Deserialize;
use serde_json::{Value, json};
use tartan_forge::NodeInfo;

use crate::{
    ApiError,
    access::Principal,
    extension_routes::{Operation, call_extension},
    gateway::GatewayState,
};

/// The extension that keeps pull requests.
pub(crate) const EXTENSION: &str = "pulls.tartan.rawkode.academy";

/// A draft to open.
pub(crate) struct Proposal {
    pub(crate) base: String,
    pub(crate) head: String,
    pub(crate) title: String,
    pub(crate) body: String,
}

/// An opened draft: what the extension answers of it that the caller needs.
#[derive(Debug, Deserialize)]
pub(crate) struct Opened {
    pub(crate) number: i64,
    pub(crate) base: String,
    pub(crate) head: String,
    pub(crate) base_sha: String,
    pub(crate) head_sha: String,
}

impl Opened {
    /// Its page, under the repository's `/-/`.
    pub(crate) fn page(&self) -> String {
        format!("x/{EXTENSION}/{}", self.number)
    }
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

/// Opens `proposal` as a draft on `repo`, which must have the extension.
pub(crate) async fn propose(
    state: &GatewayState,
    repo: &NodeInfo,
    principal: &Principal,
    proposal: Proposal,
    client: Option<&crate::mcp_oauth::ReportedClient>,
) -> Result<Opened, ApiError> {
    let Json(mut reply) = call_extension(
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
        json!({
            "base": proposal.base,
            "head": proposal.head,
            "title": proposal.title,
            "body": proposal.body,
            "draft": true,
        }),
        principal,
    )
    .await?;
    record_opening(repo, &reply, client).await;
    opened(reply["pull"].take())
}

/// Older extensions don't provide a creation flag. A retry may return a
/// different current tip, so only take evidence from a confirmed new opening.
pub(crate) async fn record_opening(
    repo: &NodeInfo,
    reply: &Value,
    client: Option<&crate::mcp_oauth::ReportedClient>,
) {
    if !tartan_forge::provenance::enabled() {
        return;
    }
    let Some(location) = repo.git_location.as_deref() else {
        return;
    };
    let Some((sha, event)) = opening_event(reply, client) else {
        return;
    };
    let id = event.id;
    if let Err(error) = tartan_forge::provenance::record_opening(location, sha, &event).await {
        tracing::warn!(repo=%repo.id, pull=id, %error,"opening provenance needs reconciliation");
    }
}

/// Only the response that created the PR can supply opening evidence.
/// A replay may come from another client after the branch has moved.
pub(crate) fn opening_event<'a>(
    reply: &'a Value,
    client: Option<&crate::mcp_oauth::ReportedClient>,
) -> Option<(&'a str, tartan_forge::provenance::Observation)> {
    let pull = &reply["pull"];
    if reply["created"] != true || !pull["source"].is_null() {
        return None;
    }
    let sha = pull["head_sha"].as_str()?;
    let id = pull["number"].as_u64()?;
    let at_ms = pull["created_ms"].as_i64()?;
    let event = tartan_forge::provenance::Observation {
        kind: "pull_open".into(),
        id,
        at_ms,
        source: "mcp_oauth".into(),
        client: client.map(|c| c.name.clone()),
        version: client.and_then(|c| c.version.clone()),
    };
    Some((sha, event))
}

fn opened(pull: Value) -> Result<Opened, ApiError> {
    serde_json::from_value(pull)
        .map_err(|_| ApiError::Upstream("the pull request extension answered no draft".into()))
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
        let read = opened(pull.clone()).expect("a pull request");
        assert_eq!(read.number, 22);
        assert_eq!(read.head, "topic");
        assert_eq!(read.page(), "x/pulls.tartan.rawkode.academy/22");
        pull["number"] = Value::Null;
        assert!(opened(pull).is_err());
    }

    #[test]
    fn only_short_branch_paths() {
        assert!(is_valid_branch("feature/a-1.2"));
        for name in [
            "", ".hidden", "a/../b", "a//b", "a.lock", "-option", "a?query", "a%2fb", "a#frag",
            "a\\b", "a..b",
        ] {
            assert!(!is_valid_branch(name), "{name}");
        }
    }
}
