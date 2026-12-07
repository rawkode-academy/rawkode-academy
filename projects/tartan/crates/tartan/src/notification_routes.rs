//! The caller's notifications: what the forge's inbox filed for their account and linked DID.
//!
//! - `GET /-/api/notifications?unread=true&before=<n>&n=<count>` answers
//!   `{ notifications, more, unread }`, newest first; `unread` in the answer counts every unread
//!   notification, whatever the page holds.
//! - `POST /-/api/notifications/read` with `{ "ns": [<n>, …] }` marks those read, or every one
//!   when `ns` is left out, and answers `{ marked, unread }`.
//!
//! A notification is filed when a signature check of someone's push fails, when the forge
//! applies or refuses a configuration commit they pushed, and when an event names them in its
//! data's `notify`. An access token limited to some repositories may not read them, since they
//! come from every repository.

use axum::extract::{Extension, Query, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use tartan_forge::{ListNotifications, MarkRead, Notification, UnreadCount, inbox_handle};

use crate::ApiError;
use crate::access::{Principal, PrincipalKind, RequestPrincipal};
use crate::activity_routes::trimmed;
use crate::gateway::GatewayState;

/// Notifications on a page when the caller names no count.
const PAGE: u32 = 30;
/// The most notifications on one page.
const PAGE_MAX: u32 = 100;

/// The notification routes, relative to `/-/api`.
pub(crate) fn routes() -> Router<GatewayState> {
    Router::new()
        .route("/notifications", get(list))
        .route("/notifications/read", post(mark_read))
}

/// The ids notifications are filed under for `principal`: its account and linked DID.
fn recipients(caller: &RequestPrincipal) -> Result<Vec<String>, ApiError> {
    let principal: &Principal = caller.0.as_ref().ok_or(ApiError::Unauthorized)?;
    if let PrincipalKind::Token { repos: Some(_), .. } = &principal.kind {
        return Err(ApiError::Forbidden(
            "a token limited to some repositories cannot read notifications".to_owned(),
        ));
    }
    let mut ids = vec![principal.account.clone()];
    ids.extend(principal.did.clone());
    Ok(ids)
}

#[derive(Debug, Default, Deserialize)]
struct ListQuery {
    #[serde(default)]
    unread: bool,
    before: Option<u64>,
    n: Option<u32>,
}

async fn list(
    State(state): State<GatewayState>,
    Extension(caller): Extension<RequestPrincipal>,
    Query(query): Query<ListQuery>,
) -> Result<Json<Value>, ApiError> {
    let recipients = recipients(&caller)?;
    let n = query.n.unwrap_or(PAGE).clamp(1, PAGE_MAX);
    let inbox = inbox_handle(&state.client)?;
    let mut page = inbox
        .send(ListNotifications {
            recipients: recipients.clone(),
            before: query.before,
            limit: n + 1,
            unread: query.unread,
        })
        .await?;
    let more = page.len() > n as usize;
    page.truncate(n as usize);
    let unread = inbox.send(UnreadCount { recipients }).await?;
    let notifications: Vec<Value> = page.into_iter().map(item).collect();
    Ok(Json(json!({
        "notifications": notifications,
        "more": more,
        "unread": unread,
    })))
}

/// A notification as the API shows it.
fn item(notification: Notification) -> Value {
    json!({
        "n": notification.n,
        "type": notification.kind,
        "reason": notification.reason,
        "at_ms": notification.at_ms,
        "source": notification.source,
        "seq": notification.seq,
        "repo_path": notification.repo_path,
        "read": notification.read,
        "data": trimmed(notification.data),
    })
}

#[derive(Debug, Default, Deserialize)]
struct MarkBody {
    ns: Option<Vec<u64>>,
}

async fn mark_read(
    State(state): State<GatewayState>,
    Extension(caller): Extension<RequestPrincipal>,
    body: Option<Json<MarkBody>>,
) -> Result<Json<Value>, ApiError> {
    let recipients = recipients(&caller)?;
    let ns = body.and_then(|Json(body)| body.ns);
    if ns.as_ref().is_some_and(|ns| ns.len() > PAGE_MAX as usize) {
        return Err(ApiError::BadRequest(format!(
            "mark at most {PAGE_MAX} notifications at once"
        )));
    }
    let inbox = inbox_handle(&state.client)?;
    let marked = inbox
        .send(MarkRead {
            recipients: recipients.clone(),
            ns,
        })
        .await?;
    let unread = inbox.send(UnreadCount { recipients }).await?;
    Ok(Json(json!({ "marked": marked, "unread": unread })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn items_trim_what_only_machines_read() {
        let value = item(Notification {
            n: 3,
            recipient: "acct_1".to_owned(),
            source: "repo:r".to_owned(),
            seq: 9,
            kind: "ref.signatures.checked".to_owned(),
            at_ms: 1,
            data: json!({"objects": [1, 2], "compliant": false}),
            reason: "signature_failed".to_owned(),
            repo_path: Some("acme/widgets".to_owned()),
            read: false,
        });
        assert_eq!(value["data"]["objects_count"], 2);
        assert_eq!(value["reason"], "signature_failed");
        assert_eq!(value["repo_path"], "acme/widgets");
        assert!(value.get("recipient").is_none());
    }
}
