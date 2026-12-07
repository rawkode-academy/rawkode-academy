//! A repository's activity: its event log, newest first, for people to read.
//!
//! `GET <repo>/-/activity?before=<seq>&n=<count>` answers `{ events, more }`. The log is the
//! one subscribers are sent (pushes, ref updates, signature checks, configuration changes);
//! the feed trims what only a machine needs, such as every object a signature check judged,
//! to counts, so a page stays small.

use axum::Json;
use serde_json::{Value, json};
use tartan_forge::{Envelope, NodeInfo, ReadRecentEvents, repo_handle};

use crate::ApiError;
use crate::gateway::GatewayState;

/// Events on a page when the caller names no count.
const PAGE: u32 = 30;
/// The most events on one page.
const PAGE_MAX: u32 = 100;

/// One page of `repo`'s activity, newest first, before `before` when given.
pub(crate) async fn activity(
    state: &GatewayState,
    repo: &NodeInfo,
    before: Option<u64>,
    n: Option<u32>,
) -> Result<Json<Value>, ApiError> {
    let n = n.unwrap_or(PAGE).clamp(1, PAGE_MAX);
    let mut events = repo_handle(&state.client, &repo.id, repo.pool.clone())?
        .send(ReadRecentEvents {
            before,
            limit: n + 1,
        })
        .await?;
    let more = events.len() > n as usize;
    events.truncate(n as usize);
    let events: Vec<Value> = events.into_iter().map(feed_item).collect();
    Ok(Json(json!({ "events": events, "more": more })))
}

/// An event as the feed shows it: its envelope, with lists only a machine reads cut to counts.
fn feed_item(event: Envelope) -> Value {
    let data = trimmed(event.data);
    json!({
        "id": event.id,
        "seq": event.seq,
        "type": event.kind,
        "at_ms": event.at_ms,
        "data": data,
    })
}

/// An event's data with lists only a machine reads, such as every object a signature check
/// judged, cut to counts (`objects` becomes `objects_count`).
pub(crate) fn trimmed(mut data: Value) -> Value {
    if let Some(fields) = data.as_object_mut() {
        for key in ["objects", "violations"] {
            if let Some(list) = fields.get(key).and_then(Value::as_array) {
                let count = list.len();
                fields.insert(format!("{key}_count"), json!(count));
                fields.remove(key);
            }
        }
    }
    data
}

#[cfg(test)]
mod tests {
    use super::*;

    fn envelope(kind: &str, data: Value) -> Envelope {
        Envelope {
            id: "01j".to_owned(),
            source: "repo:r".to_owned(),
            seq: 7,
            kind: kind.to_owned(),
            at_ms: 1,
            data,
        }
    }

    #[test]
    fn lists_only_machines_read_become_counts() {
        let item = feed_item(envelope(
            "ref.signatures.checked",
            json!({ "ref_name": "refs/heads/main", "objects": [1, 2, 3], "compliant": true }),
        ));
        assert_eq!(item["type"], "ref.signatures.checked");
        assert_eq!(item["seq"], 7);
        assert_eq!(item["data"]["objects_count"], 3);
        assert!(item["data"].get("objects").is_none());
        assert_eq!(item["data"]["ref_name"], "refs/heads/main");
        assert!(item.get("source").is_none());
    }

    #[test]
    fn other_events_pass_through() {
        let data = json!({ "ref_name": "refs/heads/main", "old": "0", "new": "a" });
        assert_eq!(
            feed_item(envelope("ref.updated", data.clone()))["data"],
            data
        );
    }
}
