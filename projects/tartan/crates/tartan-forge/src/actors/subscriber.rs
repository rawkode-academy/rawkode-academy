//! The subscriber actor: one per subscription. It stores what it receives and remembers, per
//! source, the last sequence number stored, so a repeated delivery is stored once.

use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use rivetkit::prelude::*;
use rivetkit::{Handler, action};
use serde::{Deserialize, Serialize};

use crate::Envelope;
use crate::actors::{apply_schema, trace_actor_rpc};
use crate::event_log::{READ_BYTES, READ_LIMIT};
use crate::sql::{integer, param_integer, param_text, text};

/// Maximum retained received event rows per subscriber before oldest rows are pruned.
const MAX_RECEIVED: i64 = 100_000;

/// The subscriber actor.
#[derive(Debug)]
pub struct Subscriber;

const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS cursors (
        source TEXT PRIMARY KEY,
        seq INTEGER NOT NULL
    );
    CREATE TABLE IF NOT EXISTS received (
        n INTEGER PRIMARY KEY AUTOINCREMENT,
        source TEXT NOT NULL,
        seq INTEGER NOT NULL,
        id TEXT NOT NULL,
        type TEXT NOT NULL,
        at_ms INTEGER NOT NULL,
        data TEXT NOT NULL,
        UNIQUE (source, seq)
    );
";

/// Events from one source. `events` are those of `(after, through]` that match the
/// subscriber's pattern; the source's cursor for this subscriber moves to `through` once this
/// returns.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Deliver {
    /// The source.
    pub source: String,
    /// The source's cursor for this subscriber before this delivery.
    pub after: u64,
    /// The last sequence number this delivery covers.
    pub through: u64,
    /// The matching events, in order.
    pub events: Vec<Envelope>,
}

impl Action for Deliver {
    type Output = ();

    const NAME: &'static str = "deliver";
}

/// Moves the cursor of source `from` to source `to`, for a source that was renamed (an org
/// migrated to a group). Repeating it changes nothing.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RenameSource {
    /// The old source name.
    pub from: String,
    /// The new source name.
    pub to: String,
}

impl Action for RenameSource {
    type Output = ();

    const NAME: &'static str = "renameSource";
}

/// The received events after position `after`, in the order received.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Received {
    /// The position to read after; 0 reads from the start.
    pub after: u64,
    /// The most events to return; capped at 500.
    pub limit: u32,
}

/// A received event and its position in the subscriber's store.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReceivedEvent {
    /// The position, increasing in the order events were received.
    pub position: u64,
    /// The event.
    pub event: Envelope,
}

impl Action for Received {
    type Output = Vec<ReceivedEvent>;

    const NAME: &'static str = "received";
}

crate::actors::action_set!(SubscriberActions = [Deliver, Received, RenameSource]);

#[async_trait]
impl Actor for Subscriber {
    type Input = ();
    type Actions = SubscriberActions;
    type Events = ();
    type ConnParams = ();
    type Action = action::Raw;

    async fn create(ctx: &Ctx<Self>) -> Result<Self> {
        apply_schema(ctx.sql(), SCHEMA).await?;
        Ok(Self)
    }
}

impl Handler<Deliver> for Subscriber {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: Deliver) -> Result<()> {
        trace_actor_rpc("subscriber", Deliver::NAME, async move {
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
                        if action.after > cursor {
                            tracing::warn!(source = %action.source, cursor, after = action.after,
                                "events between the subscriber's cursor and this delivery are missing");
                        }
                        let mut inserted_any = false;
                        for event in action.events.iter().filter(|event| event.seq > cursor) {
                            tx.execute(
                                "INSERT OR IGNORE INTO received (source, seq, id, type, at_ms, data)
                                 VALUES (?, ?, ?, ?, ?, ?)",
                                Some(vec![
                                    param_text(event.source.as_str()),
                                    param_integer(i64::try_from(event.seq)?),
                                    param_text(event.id.as_str()),
                                    param_text(event.kind.as_str()),
                                    param_integer(event.at_ms),
                                    param_text(event.data.to_string()),
                                ]),
                            )
                            .await?;
                            inserted_any = true;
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
                        if inserted_any {
                            tx.execute(
                                "DELETE FROM received WHERE n <= (
                                     SELECT n FROM received ORDER BY n DESC LIMIT 1 OFFSET ?
                                 )",
                                Some(vec![param_integer(MAX_RECEIVED)]),
                            )
                            .await?;
                        }
                        Ok(())
                    },
                    SqliteTransactionOptions {
                        name: Some("deliver"),
                        timeout: None,
                    },
                )
                .await
        })
        .await
    }
}

impl Handler<RenameSource> for Subscriber {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: RenameSource) -> Result<()> {
        ctx.sql()
            .transaction(
                move |tx| async move {
                    tx.execute(
                        "INSERT INTO cursors (source, seq)
                         SELECT ?, seq FROM cursors WHERE source = ?
                         ON CONFLICT (source) DO UPDATE SET seq = MAX(seq, excluded.seq)",
                        Some(vec![
                            param_text(action.to.as_str()),
                            param_text(action.from.as_str()),
                        ]),
                    )
                    .await?;
                    tx.execute(
                        "DELETE FROM cursors WHERE source = ?",
                        Some(vec![param_text(action.from.as_str())]),
                    )
                    .await?;
                    Ok(())
                },
                SqliteTransactionOptions {
                    name: Some("rename_source"),
                    timeout: None,
                },
            )
            .await
    }
}

impl Handler<Received> for Subscriber {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: Received,
    ) -> Result<Vec<ReceivedEvent>> {
        let limit = action.limit.clamp(1, READ_LIMIT);
        let result = ctx
            .sql()
            .query(
                "SELECT n, source, seq, id, type, at_ms, data FROM received
                 WHERE n > ? ORDER BY n LIMIT ?",
                Some(vec![
                    param_integer(i64::try_from(action.after)?),
                    param_integer(i64::from(limit)),
                ]),
            )
            .await?;
        decode_received_capped(&result.rows)
    }
}

fn decode_received_capped(rows: &[Vec<rivetkit::ColumnValue>]) -> Result<Vec<ReceivedEvent>> {
    let mut events = Vec::new();
    let mut bytes = 0_usize;
    for row in rows {
        let source = text(row, 1)?;
        let id = text(row, 3)?;
        let kind = text(row, 4)?;
        let data = text(row, 6)?;
        bytes = bytes.saturating_add(source.len() + id.len() + kind.len() + data.len());
        if bytes > READ_BYTES && !events.is_empty() {
            break;
        }
        events.push(ReceivedEvent {
            position: u64::try_from(integer(row, 0)?)?,
            event: Envelope {
                source,
                seq: u64::try_from(integer(row, 2)?)?,
                id,
                kind,
                at_ms: integer(row, 5)?,
                data: serde_json::from_str(&data)?,
                traceparent: None,
                tracestate: None,
            },
        });
    }
    Ok(events)
}

#[cfg(test)]
mod tests {
    use rivetkit::ColumnValue;

    use super::{READ_BYTES, decode_received_capped};

    fn row(n: i64, pad_bytes: usize) -> Vec<ColumnValue> {
        vec![
            ColumnValue::Integer(n),
            ColumnValue::Text("repo:r".to_owned()),
            ColumnValue::Integer(n),
            ColumnValue::Text(format!("e{n}")),
            ColumnValue::Text("ref.updated".to_owned()),
            ColumnValue::Integer(0),
            ColumnValue::Text(serde_json::json!({ "pad": "x".repeat(pad_bytes) }).to_string()),
        ]
    }

    #[test]
    fn received_enforces_read_bytes_budget_while_returning_at_least_one() {
        let rows: Vec<_> = (1..=10).map(|n| row(n, READ_BYTES / 4)).collect();
        let read = decode_received_capped(&rows).expect("decode");
        assert_eq!(
            read.iter().map(|e| e.position).collect::<Vec<_>>(),
            [1, 2, 3]
        );

        let huge = vec![row(1, READ_BYTES * 2), row(2, 10)];
        let one = decode_received_capped(&huge).expect("decode huge");
        assert_eq!(one.iter().map(|e| e.position).collect::<Vec<_>>(), [1]);
    }
}
