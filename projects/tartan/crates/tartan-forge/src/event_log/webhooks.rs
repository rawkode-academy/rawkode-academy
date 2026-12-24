//! A small projection of the existing source logs. Do not send extension snapshots, build
//! output or user-authored text across the actor boundary. In particular, do not read today's
//! pull or run to guess what an earlier update meant.

use std::sync::Arc;

use anyhow::Result;
use rivetkit::{SqliteDb, prelude::*};
use serde::{Deserialize, Serialize};

use crate::actors::{CallerSpan, trace_actor_rpc};
use crate::sql::{integer, optional_text, param_integer, text};
use crate::{CiLedger, Envelope, Extension, Repo};

/// Read a bounded window after a sequence, or just the high-water mark on first subscription.
#[derive(Clone, Serialize, Deserialize)]
pub struct ReadWebhookEvents {
    /// Last consumed position on this actor's log.
    pub after: Option<u64>,
}

/// A window can contain no matching events and still advance the cursor.
#[derive(Clone, Serialize, Deserialize)]
pub struct WebhookPage {
    /// Sequence of the last row examined.
    pub through: u64,
    /// Only the fields used by the typed MCP events.
    pub events: Vec<Envelope>,
}

impl Action for ReadWebhookEvents {
    type Output = WebhookPage;
    const NAME: &'static str = "readWebhookEvents";
}

const WINDOW: i64 = 32;

const REFS: &str = "CASE WHEN type = 'ref.updated' THEN
    json_object('ref', data ->> '$.ref_name', 'commit', data ->> '$.new') END";

const PULLS: &str = "CASE WHEN type IN ('x.pulls.tartan.rawkode.academy.pull.created',
    'x.pulls.tartan.rawkode.academy.pull.updated') THEN
    json_object('number', data ->> '$.data.number', 'state', data ->> '$.data.state',
                'head_sha', data ->> '$.data.head_sha') END";

// Unlike ci.run.updated snapshots and attempt logs, these lifecycle records are retained by
// ledger trimming. The project is fixed at creation and keyed by the immutable run ID.
const BUILDS: &str = "CASE WHEN type IN ('ci.run.created', 'ci.attempt.completed') THEN
    json_object('run_id', e.data ->> '$.run_id', 'head_sha', e.data ->> '$.head_sha',
                'outcome', e.data ->> '$.state', 'attempt', e.data ->> '$.attempt_number',
                'project', (SELECT project_name FROM ci_runs WHERE run_id = (e.data ->> '$.run_id'))) END";

fn select(projection: &str) -> String {
    format!(
        "SELECT seq, id, type, at_ms, {projection}
             FROM _tartan_events e WHERE seq > ? ORDER BY seq LIMIT ?"
    )
}

async fn page(
    db: &SqliteDb,
    source: &str,
    action: ReadWebhookEvents,
    projection: &str,
) -> Result<WebhookPage> {
    let Some(after) = action.after else {
        let result = db
            .query("SELECT COALESCE(MAX(seq), 0) FROM _tartan_events", None)
            .await?;
        return Ok(WebhookPage {
            through: u64::try_from(integer(&result.rows[0], 0)?)?,
            events: Vec::new(),
        });
    };
    let rows = db
        .query(
            &select(projection),
            Some(vec![
                param_integer(i64::try_from(after)?),
                param_integer(WINDOW),
            ]),
        )
        .await?;
    let mut page = WebhookPage {
        through: after,
        events: Vec::new(),
    };
    for row in &rows.rows {
        page.through = u64::try_from(integer(row, 0)?)?;
        let Some(data) = optional_text(row, 4)? else {
            continue;
        };
        // Even an invalid, oversized extension field cannot wedge this reader or the actor RPC.
        if data.len() > 512 {
            continue;
        }
        page.events.push(Envelope {
            seq: page.through,
            id: text(row, 1)?,
            kind: text(row, 2)?,
            at_ms: integer(row, 3)?,
            source: source.to_owned(),
            data: serde_json::from_str(&data)?,
            traceparent: None,
            tracestate: None,
        });
    }
    Ok(page)
}

impl Handler<ReadWebhookEvents> for Repo {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: ReadWebhookEvents,
    ) -> Result<WebhookPage> {
        trace_actor_rpc(
            CallerSpan::of(&ctx),
            "repo",
            ReadWebhookEvents::NAME,
            page(ctx.sql(), &self.source(), action, REFS),
        )
        .await
    }
}

impl Handler<ReadWebhookEvents> for Extension {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: ReadWebhookEvents,
    ) -> Result<WebhookPage> {
        trace_actor_rpc(
            CallerSpan::of(&ctx),
            "extension",
            ReadWebhookEvents::NAME,
            page(ctx.sql(), &self.outbox_source(), action, PULLS),
        )
        .await
    }
}

impl Handler<ReadWebhookEvents> for CiLedger {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: ReadWebhookEvents,
    ) -> Result<WebhookPage> {
        trace_actor_rpc(
            CallerSpan::of(&ctx),
            "ci_ledger",
            ReadWebhookEvents::NAME,
            page(ctx.sql(), &self.source(), action, BUILDS),
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;
    use serde_json::{Value, json};

    #[test]
    fn projects_identifiers_from_the_original_snapshots_and_omits_sensitive_fields() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(crate::event_log::EVENT_LOG_SCHEMA)?;
        db.execute_batch(
            "CREATE TABLE ci_runs (run_id TEXT PRIMARY KEY, project_name TEXT);
            INSERT INTO ci_runs VALUES ('run_one', 'web'), ('run_two', 'api');",
        )?;
        let fixtures = [
            (
                "ref.updated",
                json!({"ref_name":"refs/heads/main","new":"sha","pusher":"private"}),
            ),
            (
                "x.pulls.tartan.rawkode.academy.pull.updated",
                json!({"data":{"number":36,"state":"open","head_sha":"old","body":"private"}}),
            ),
            (
                "x.pulls.tartan.rawkode.academy.pull.updated",
                json!({"data":{"number":36,"state":"merged","head_sha":"new","by":"private"}}),
            ),
            (
                "ci.run.created",
                json!({"run_id":"run_one","head_sha":"old","state":"queued"}),
            ),
            (
                "ci.attempt.completed",
                json!({"run_id":"run_two","head_sha":"new","state":"failed",
                "attempt_number":2,"summary":"private","report_object_key":"private"}),
            ),
            ("ci.attempt.log", json!({"log":"private"})),
        ];
        for (i, (kind, data)) in fixtures.iter().enumerate() {
            db.execute(
                "INSERT INTO _tartan_events (id,type,at_ms,data) VALUES (?,?,0,?)",
                [i.to_string(), kind.to_string(), data.to_string()],
            )?;
        }
        let read = |projection: &str, after: i64, limit: i64| -> Result<Vec<Value>> {
            let mut stmt = db.prepare(&select(projection))?;
            let rows = stmt.query_map([after, limit], |r| r.get::<_, Option<String>>(4))?;
            let mut events = Vec::new();
            for row in rows {
                if let Some(data) = row? {
                    events.push(serde_json::from_str(&data)?);
                }
            }
            Ok(events)
        };
        assert_eq!(
            read(REFS, 0, WINDOW)?,
            [json!({"ref":"refs/heads/main","commit":"sha"})]
        );
        assert_eq!(
            read(PULLS, 1, 1)?,
            [json!({"number":36,"state":"open","head_sha":"old"})]
        );
        assert_eq!(
            read(PULLS, 2, WINDOW)?,
            [json!({"number":36,"state":"merged","head_sha":"new"})]
        );
        assert_eq!(
            read(BUILDS, 0, WINDOW)?,
            [
                json!({"run_id":"run_one","project":"web","head_sha":"old","outcome":"queued","attempt":null}),
                json!({"run_id":"run_two","project":"api","head_sha":"new","outcome":"failed","attempt":2}),
            ]
        );
        Ok(())
    }
}
