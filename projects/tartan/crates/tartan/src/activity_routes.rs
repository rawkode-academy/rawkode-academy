//! A repository's activity: its event log, newest first, for people to read.
//!
//! `GET <repo>/-/activity?before=<seq>&n=<count>` answers `{ events, more }`. The log is the
//! one subscribers are sent (pushes, ref updates, signature checks, configuration changes);
//! the feed trims what only a machine needs, such as every object a signature check judged,
//! to counts, so a page stays small.

use axum::Json;
use axum::extract::Query;
use serde::Deserialize;
use serde_json::{Value, json};
use tartan_forge::{
    Envelope, InstallationQuery, NodeInfo, ReadEvents, ReadRecentEvents, extension_handle,
    repo_handle,
};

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

/// Resume from the last processed event or start from a recent window.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Cursor {
    #[serde(default)]
    after: u64,
    source: Option<String>,
    n: Option<u32>,
    #[serde(default)]
    latest: bool,
}

impl Cursor {
    fn validate(&self, source: &str) -> Result<(), ApiError> {
        if self.after > i64::MAX as u64
            || (self.after > 0 && (self.source.is_none() || self.latest))
        {
            return Err(ApiError::BadRequest(
                "resume with source and after, or start with latest=true".to_owned(),
            ));
        }
        if self.source.as_deref().is_some_and(|s| s != source) {
            return Err(ApiError::Conflict(
                "event source changed; start a new cursor".to_owned(),
            ));
        }
        Ok(())
    }
}

/// An ordered, replayable page for automation. Only resolve an enabled installation in
/// the requested scope. Never accept an actor id from the caller as an address.
pub(crate) async fn events(
    state: &GatewayState,
    repo: &NodeInfo,
    project: &str,
    extension: Option<&str>,
    query: Option<&str>,
) -> Result<Json<Value>, ApiError> {
    let uri: axum::http::Uri = format!("/?{}", query.unwrap_or_default())
        .parse()
        .map_err(|_| ApiError::BadRequest("invalid event cursor".to_owned()))?;
    let Query(cursor) = Query::<Cursor>::try_from_uri(&uri)
        .map_err(|error| ApiError::BadRequest(error.to_string()))?;
    let n = cursor.n.unwrap_or(PAGE).clamp(1, PAGE_MAX);
    let limit = n + 1;
    let recent = ReadRecentEvents {
        before: None,
        limit,
    };
    let forward = ReadEvents {
        after: cursor.after,
        limit,
    };
    let handle = repo_handle(&state.client, &repo.id, repo.pool.clone())?;
    let (source, rows) = if let Some(id) = extension {
        let installation = handle
            .send(InstallationQuery {
                project: project.to_owned(),
                extension_id: id.to_owned(),
            })
            .await?
            .ok_or_else(|| ApiError::NotFound(format!("extension {id}")))?;
        let source = format!("extension:{}", installation.installation_id);
        cursor.validate(&source)?;
        let actor = extension_handle(
            &state.client,
            &installation.installation_id,
            repo.pool.clone(),
        )?;
        let rows = if cursor.latest {
            actor.send(recent).await?
        } else {
            actor.send(forward).await?
        };
        (source, rows)
    } else {
        let source = format!("repo:{}", repo.id);
        cursor.validate(&source)?;
        let rows = if cursor.latest {
            handle.send(recent).await?
        } else {
            handle.send(forward).await?
        };
        (source, rows)
    };
    Ok(Json(event_page(
        &source,
        cursor,
        n,
        rows,
        extension.is_none(),
    )))
}

fn event_page(
    source: &str,
    cursor: Cursor,
    n: u32,
    mut rows: Vec<Envelope>,
    repository: bool,
) -> Value {
    let extra = rows.len() > n as usize;
    rows.truncate(n as usize);
    if cursor.latest {
        rows.reverse();
    }
    let next = rows.last().map_or(cursor.after, |row| row.seq);
    let events: Vec<Value> = rows.into_iter().map(|event| {
        if repository {
            feed_item(event)
        } else {
            // Installed extensions can put private fields in event data. Subscribers learn
            // that something changed and fetch the public state through a declared read tool.
            json!({ "id": event.id, "seq": event.seq, "type": event.kind, "at_ms": event.at_ms })
        }
    }).collect();
    json!({
        "source": source, "after": next, "events": events,
        "more": extra && !cursor.latest, "skipped": extra && cursor.latest,
    })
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
            traceparent: None,
            tracestate: None,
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
    fn cursors_are_source_bound_and_in_range() {
        let mut cursor = Cursor {
            after: 1,
            ..Cursor::default()
        };
        assert!(cursor.validate("repo:r").is_err());
        cursor.source = Some("repo:r".to_owned());
        assert!(cursor.validate("repo:r").is_ok());
        assert!(matches!(
            cursor.validate("repo:replacement"),
            Err(ApiError::Conflict(_))
        ));
        cursor.after = u64::MAX;
        assert!(cursor.validate("repo:r").is_err());
    }

    #[test]
    fn event_pages_preserve_order_and_cursor_without_exposing_private_effects() {
        let rows = |seqs: &[u64]| {
            seqs.iter()
                .map(|seq| Envelope {
                    seq: *seq,
                    ..envelope("x.changed", json!({"secret": "hidden"}))
                })
                .collect()
        };
        let first = event_page("extension:a", Cursor::default(), 2, rows(&[1, 2, 3]), false);
        assert_eq!(first["more"], true);
        assert_eq!(first["after"], 2);
        assert!(first["events"][0].get("data").is_none());
        let latest = event_page(
            "repo:r",
            Cursor {
                latest: true,
                ..Cursor::default()
            },
            2,
            rows(&[3, 2, 1]),
            true,
        );
        assert_eq!(latest["skipped"], true);
        assert_eq!(latest["more"], false);
        assert_eq!(latest["events"][0]["seq"], 2);
        assert_eq!(latest["after"], 3);
        let empty = event_page(
            "repo:r",
            Cursor {
                after: 3,
                ..Cursor::default()
            },
            2,
            vec![],
            true,
        );
        assert_eq!(empty["after"], 3);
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
