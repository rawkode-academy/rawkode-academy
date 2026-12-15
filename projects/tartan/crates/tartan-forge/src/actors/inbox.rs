//! The inbox actor: one per forge. It receives every event of every source (as a built-in
//! recipient, like a subscriber with the pattern `>`) and files a notification for each person
//! an event concerns:
//!
//! - the pusher of a ref update, when the signature check of that update fails
//!   (`ref.signatures.checked` not compliant, or `ref.signature.violation`);
//! - the pusher of the configuration commit, when the forge applies or refuses it
//!   (`config.applied`, `config.refused`);
//! - every account or DID an event lists in its data's `notify`, which is how an extension
//!   tells someone they were assigned or mentioned.
//!
//! Pushers are known since the gateway names the person who pushed with a Tartan token
//! (`ref.updated`'s `pusher`); pushes made with the Git host's own token concern no one. A
//! person is never notified of their own action (an event whose data's `actor` is them).

use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use rivetkit::prelude::*;
use rivetkit::{Handler, SqliteTransaction, action};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::Envelope;
use crate::actors::apply_schema;
use crate::actors::subscriber::Deliver;
use crate::sql::{integer, param_integer, param_optional_text, param_text, text};

/// The inbox actor.
#[derive(Debug)]
pub struct Inbox;

const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS cursors (
        source TEXT PRIMARY KEY,
        seq INTEGER NOT NULL
    );
    CREATE TABLE IF NOT EXISTS pushes (
        source TEXT NOT NULL,
        host_seq INTEGER NOT NULL,
        ref_name TEXT NOT NULL,
        new TEXT NOT NULL,
        pusher TEXT NOT NULL,
        PRIMARY KEY (source, host_seq, ref_name)
    );
    CREATE INDEX IF NOT EXISTS pushes_by_commit ON pushes (source, new);
    CREATE TABLE IF NOT EXISTS repos (
        source TEXT PRIMARY KEY,
        path TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS notifications (
        n INTEGER PRIMARY KEY AUTOINCREMENT,
        recipient TEXT NOT NULL,
        source TEXT NOT NULL,
        seq INTEGER NOT NULL,
        type TEXT NOT NULL,
        at_ms INTEGER NOT NULL,
        data TEXT NOT NULL,
        reason TEXT NOT NULL,
        repo_path TEXT,
        read INTEGER NOT NULL DEFAULT 0,
        UNIQUE (recipient, source, seq)
    );
    CREATE INDEX IF NOT EXISTS notifications_by_recipient ON notifications (recipient, n);
";

/// The most notifications one read returns.
const PAGE_MAX: u32 = 100;
/// The most recipients an event's `notify` names that are filed.
pub(super) const NOTIFY_MAX: usize = 50;

/// Why a notification was filed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reason {
    /// A signature check of a ref update failed: tell its pusher.
    SignatureFailed,
    /// Commits break the signing rule: tell the pusher.
    SignatureViolation,
    /// The configuration commit was applied: tell its pusher.
    ConfigApplied,
    /// The configuration commit was refused: tell its pusher.
    ConfigRefused,
    /// The event names the recipient.
    Named,
}

impl Reason {
    fn as_str(self) -> &'static str {
        match self {
            Self::SignatureFailed => "signature_failed",
            Self::SignatureViolation => "signature_violation",
            Self::ConfigApplied => "config_applied",
            Self::ConfigRefused => "config_refused",
            Self::Named => "named",
        }
    }
}

/// Whom an event concerns, before pushers are looked up.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Concern {
    /// The pusher of the ref update `(host_seq, ref_name)`.
    UpdatePusher {
        host_seq: i64,
        ref_name: String,
        reason: Reason,
    },
    /// The pusher of the commit `sha`.
    CommitPusher { sha: String, reason: Reason },
}

/// Whom `event` concerns as a pusher, if anyone.
fn pusher_concern(event: &Envelope) -> Option<Concern> {
    let data = &event.data;
    let str_of = |key: &str| data.get(key).and_then(Value::as_str).map(str::to_owned);
    let update = |reason| {
        Some(Concern::UpdatePusher {
            host_seq: data.get("host_seq").and_then(Value::as_i64)?,
            ref_name: str_of("ref_name")?,
            reason,
        })
    };
    match event.kind.as_str() {
        "ref.signatures.checked" => {
            let failed = data.get("compliant") == Some(&Value::Bool(false))
                || data.get("problem").is_some_and(|p| !p.is_null());
            if failed {
                update(Reason::SignatureFailed)
            } else {
                None
            }
        }
        "ref.signature.violation" => update(Reason::SignatureViolation),
        "config.applied" => Some(Concern::CommitPusher {
            sha: str_of("sha")?,
            reason: Reason::ConfigApplied,
        }),
        "config.refused" => Some(Concern::CommitPusher {
            sha: str_of("sha")?,
            reason: Reason::ConfigRefused,
        }),
        _ => None,
    }
}

/// An installation's raw event stays private. Only its host-created notice
/// is eligible for delivery, with the recipient list removed before filing.
fn notice(event: &Envelope) -> &Value {
    if event.source.starts_with("extension:") {
        &event.data["notice"]
    } else {
        &event.data
    }
}

/// The accounts and DIDs an event's data names in `notify`, at most [`NOTIFY_MAX`].
fn named(event: &Envelope) -> Vec<String> {
    let mut out: Vec<String> = notice(event)
        .get("notify")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .filter(|id| is_person(id))
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out.dedup();
    out.truncate(NOTIFY_MAX);
    out
}

/// Whether `id` names a person: a forge account or a DID. A Git host principal such as the
/// forge's own (`tartan`) or `anon` does not.
fn is_person(id: &str) -> bool {
    id.starts_with("acct_") || id.starts_with("did:")
}

/// One notification.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Notification {
    /// Its position in the inbox, increasing as notifications are filed.
    pub n: u64,
    /// The account or DID it was filed for.
    pub recipient: String,
    /// The source of the event.
    pub source: String,
    /// The event's position in its source.
    pub seq: u64,
    /// The event's type.
    #[serde(rename = "type")]
    pub kind: String,
    /// When the event was recorded, in milliseconds since the Unix epoch.
    pub at_ms: i64,
    /// The event's data.
    pub data: Value,
    /// Why: `signature_failed`, `signature_violation`, `config_applied`, `config_refused` or
    /// `named`.
    pub reason: String,
    /// The path of the repository the event is from, when the inbox knows it.
    pub repo_path: Option<String>,
    /// Whether the recipient has read it.
    pub read: bool,
}

/// A person's notifications, newest first.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ListNotifications {
    /// The person's account id and linked DID: notifications filed for any of them.
    pub recipients: Vec<String>,
    /// Only notifications before this position; `None` starts at the newest.
    #[serde(default)]
    pub before: Option<u64>,
    /// The most to return; capped at 100.
    pub limit: u32,
    /// Only unread ones.
    #[serde(default)]
    pub unread: bool,
}

impl Action for ListNotifications {
    type Output = Vec<Notification>;

    const NAME: &'static str = "listNotifications";
}

/// How many of a person's notifications are unread.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UnreadCount {
    /// The person's account id and linked DID.
    pub recipients: Vec<String>,
}

impl Action for UnreadCount {
    type Output = u64;

    const NAME: &'static str = "unreadCount";
}

/// Marks a person's notifications read: those at positions `ns`, or all when `ns` is `None`.
/// Answers how many changed.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MarkRead {
    /// The person's account id and linked DID; only their notifications change.
    pub recipients: Vec<String>,
    /// The positions to mark; `None` marks every one.
    #[serde(default)]
    pub ns: Option<Vec<u64>>,
}

impl Action for MarkRead {
    type Output = u64;

    const NAME: &'static str = "markRead";
}

/// The inbox's actions. Not an `action_set!`: no org-based forge had an inbox to seed.
pub(crate) type InboxActions = (Deliver, ListNotifications, UnreadCount, MarkRead);

#[async_trait]
impl Actor for Inbox {
    type Input = ();
    type Actions = InboxActions;
    type Events = ();
    type ConnParams = ();
    type Action = action::Raw;

    async fn create(ctx: &Ctx<Self>) -> Result<Self> {
        apply_schema(ctx.sql(), SCHEMA).await?;
        Ok(Self)
    }
}

/// `?, ?, …` for `n` parameters.
fn placeholders(n: usize) -> String {
    vec!["?"; n].join(", ")
}

async fn file(
    tx: &SqliteTransaction,
    event: &Envelope,
    recipient: &str,
    reason: Reason,
) -> Result<()> {
    let mut data = notice(event).clone();
    if data.get("actor").and_then(Value::as_str) == Some(recipient) {
        return Ok(());
    }
    let mut repo_path = None;
    if event.source.starts_with("extension:") {
        if let Some(fields) = data.as_object_mut() {
            fields.remove("notify");
        }
        repo_path = event.data["path"].as_str().map(str::to_owned);
    }
    tx.execute(
        "INSERT OR IGNORE INTO notifications
         (recipient, source, seq, type, at_ms, data, reason, repo_path)
         VALUES (?, ?, ?, ?, ?, ?, ?, COALESCE(?, (SELECT path FROM repos WHERE source = ?)))",
        Some(vec![
            param_text(recipient),
            param_text(event.source.as_str()),
            param_integer(i64::try_from(event.seq)?),
            param_text(event.kind.as_str()),
            param_integer(event.at_ms),
            param_text(data.to_string()),
            param_text(reason.as_str()),
            param_optional_text(repo_path),
            param_text(event.source.as_str()),
        ]),
    )
    .await?;
    Ok(())
}

async fn receive(tx: &SqliteTransaction, event: &Envelope) -> Result<()> {
    let data = &event.data;
    let str_of = |key: &str| data.get(key).and_then(Value::as_str).unwrap_or_default();
    match event.kind.as_str() {
        "repo.ready" => {
            tx.execute(
                "INSERT INTO repos (source, path) VALUES (?, ?)
                 ON CONFLICT (source) DO UPDATE SET path = excluded.path",
                Some(vec![
                    param_text(event.source.as_str()),
                    param_text(str_of("path")),
                ]),
            )
            .await?;
        }
        "ref.updated" if is_person(str_of("pusher")) => {
            let Some(host_seq) = data.get("host_seq").and_then(Value::as_i64) else {
                return Ok(());
            };
            tx.execute(
                "INSERT OR IGNORE INTO pushes (source, host_seq, ref_name, new, pusher)
                 VALUES (?, ?, ?, ?, ?)",
                Some(vec![
                    param_text(event.source.as_str()),
                    param_integer(host_seq),
                    param_text(str_of("ref_name")),
                    param_text(str_of("new")),
                    param_text(str_of("pusher")),
                ]),
            )
            .await?;
        }
        _ => {}
    }
    if let Some(concern) = pusher_concern(event) {
        let (query, params, reason) = match concern {
            Concern::UpdatePusher {
                host_seq,
                ref_name,
                reason,
            } => (
                "SELECT pusher FROM pushes WHERE source = ? AND host_seq = ? AND ref_name = ?",
                vec![
                    param_text(event.source.as_str()),
                    param_integer(host_seq),
                    param_text(ref_name),
                ],
                reason,
            ),
            Concern::CommitPusher { sha, reason } => (
                "SELECT pusher FROM pushes WHERE source = ? AND new = ?
                 ORDER BY host_seq DESC LIMIT 1",
                vec![param_text(event.source.as_str()), param_text(sha)],
                reason,
            ),
        };
        let found = tx.execute(query, Some(params)).await?;
        if let Some(row) = found.rows.first() {
            file(tx, event, &text(row, 0)?, reason).await?;
        }
    }
    for recipient in named(event) {
        file(tx, event, &recipient, Reason::Named).await?;
    }
    Ok(())
}

impl Handler<Deliver> for Inbox {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: Deliver) -> Result<()> {
        ctx.sql()
            .transaction(
                move |tx| async move {
                    let current = tx
                        .execute(
                            "SELECT seq FROM cursors WHERE source = ?",
                            Some(vec![param_text(action.source.as_str())]),
                        )
                        .await?;
                    let cursor = match current.rows.first() {
                        Some(row) => u64::try_from(integer(row, 0)?)?,
                        None => 0,
                    };
                    for event in action.events.iter().filter(|event| event.seq > cursor) {
                        receive(&tx, event).await?;
                    }
                    tx.execute(
                        "INSERT INTO cursors (source, seq) VALUES (?, ?)
                         ON CONFLICT (source) DO UPDATE SET seq = MAX(seq, excluded.seq)",
                        Some(vec![
                            param_text(action.source.as_str()),
                            param_integer(i64::try_from(action.through)?),
                        ]),
                    )
                    .await?;
                    Ok(())
                },
                SqliteTransactionOptions {
                    name: Some("inbox_deliver"),
                    timeout: None,
                },
            )
            .await
    }
}

impl Handler<ListNotifications> for Inbox {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: ListNotifications,
    ) -> Result<Vec<Notification>> {
        if action.recipients.is_empty() {
            return Ok(Vec::new());
        }
        let before = match action.before {
            Some(n) => i64::try_from(n)?,
            None => i64::MAX,
        };
        let limit = action.limit.clamp(1, PAGE_MAX);
        let mut params: Vec<_> = action
            .recipients
            .iter()
            .map(|r| param_text(r.as_str()))
            .collect();
        params.push(param_integer(before));
        params.push(param_integer(i64::from(limit)));
        let unread = if action.unread { "AND read = 0" } else { "" };
        let sql = format!(
            "SELECT n, recipient, source, seq, type, at_ms, data, reason, repo_path, read
             FROM notifications WHERE recipient IN ({}) AND n < ? {unread}
             ORDER BY n DESC LIMIT ?",
            placeholders(action.recipients.len())
        );
        let result = ctx.sql().query(&sql, Some(params)).await?;
        result
            .rows
            .iter()
            .map(|row| {
                Ok(Notification {
                    n: u64::try_from(integer(row, 0)?)?,
                    recipient: text(row, 1)?,
                    source: text(row, 2)?,
                    seq: u64::try_from(integer(row, 3)?)?,
                    kind: text(row, 4)?,
                    at_ms: integer(row, 5)?,
                    data: serde_json::from_str(&text(row, 6)?)?,
                    reason: text(row, 7)?,
                    repo_path: text(row, 8).ok(),
                    read: integer(row, 9)? != 0,
                })
            })
            .collect()
    }
}

impl Handler<UnreadCount> for Inbox {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: UnreadCount) -> Result<u64> {
        if action.recipients.is_empty() {
            return Ok(0);
        }
        let params: Vec<_> = action
            .recipients
            .iter()
            .map(|r| param_text(r.as_str()))
            .collect();
        let sql = format!(
            "SELECT COUNT(*) FROM notifications WHERE recipient IN ({}) AND read = 0",
            placeholders(action.recipients.len())
        );
        let result = ctx.sql().query(&sql, Some(params)).await?;
        match result.rows.first() {
            Some(row) => Ok(u64::try_from(integer(row, 0)?)?),
            None => Ok(0),
        }
    }
}

impl Handler<MarkRead> for Inbox {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: MarkRead) -> Result<u64> {
        if action.recipients.is_empty() {
            return Ok(0);
        }
        let mut params: Vec<_> = action
            .recipients
            .iter()
            .map(|r| param_text(r.as_str()))
            .collect();
        let mut sql = format!(
            "UPDATE notifications SET read = 1 WHERE read = 0 AND recipient IN ({})",
            placeholders(action.recipients.len())
        );
        if let Some(ns) = &action.ns {
            if ns.is_empty() {
                return Ok(0);
            }
            sql.push_str(&format!(" AND n IN ({})", placeholders(ns.len())));
            for n in ns {
                params.push(param_integer(i64::try_from(*n)?));
            }
        }
        let result = ctx.sql().execute(&sql, Some(params)).await?;
        Ok(u64::try_from(result.changes)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn event(kind: &str, data: Value) -> Envelope {
        Envelope {
            id: "e".to_owned(),
            source: "repo:r".to_owned(),
            seq: 1,
            kind: kind.to_owned(),
            at_ms: 0,
            data,
        }
    }

    #[test]
    fn failed_signature_checks_concern_the_updates_pusher() {
        let failed = event(
            "ref.signatures.checked",
            json!({"ref_name": "refs/heads/main", "host_seq": 7, "compliant": false}),
        );
        assert_eq!(
            pusher_concern(&failed),
            Some(Concern::UpdatePusher {
                host_seq: 7,
                ref_name: "refs/heads/main".to_owned(),
                reason: Reason::SignatureFailed
            })
        );
        let passed = event(
            "ref.signatures.checked",
            json!({"ref_name": "refs/heads/main", "host_seq": 7, "compliant": true, "problem": null}),
        );
        assert_eq!(pusher_concern(&passed), None);
        let refused = event("config.refused", json!({"sha": "abc", "problems": ["x"]}));
        assert_eq!(
            pusher_concern(&refused),
            Some(Concern::CommitPusher {
                sha: "abc".to_owned(),
                reason: Reason::ConfigRefused
            })
        );
        assert_eq!(pusher_concern(&event("ref.updated", json!({}))), None);
    }

    #[test]
    fn extension_payloads_cannot_supply_inbox_routing_themselves() {
        let mut assignment = event(
            "x.reviews.created",
            json!({
                "data":{"notify":["acct_wrong"],"notice":{"notify":["acct_wrong"]}}
            }),
        );
        assignment.source = "extension:installation".into();
        assert!(named(&assignment).is_empty());
        assignment.data["notice"] = json!({"notify":["acct_right"]});
        assert_eq!(named(&assignment), ["acct_right"]);
    }

    #[test]
    fn events_name_people_in_notify() {
        let assigned = event(
            "x.issues.issue.assigned",
            json!({"notify": ["acct_1", "did:plc:abc", "acct_1", "tartan", 3]}),
        );
        assert_eq!(named(&assigned), ["acct_1", "did:plc:abc"]);
        assert!(named(&event("x", json!({}))).is_empty());
    }
}
