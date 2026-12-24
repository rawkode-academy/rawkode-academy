pub(crate) mod webhooks;

use anyhow::Result;
use rivetkit::prelude::*;
use rivetkit::{ColumnValue, SqliteDb, SqliteTransaction};
use serde::{Deserialize, Serialize};

use crate::Envelope;
use crate::sql::{
    integer, now_ms, optional_text, param_integer, param_optional_text, param_text, text,
};

/// The tables every event source keeps: its log, how far each subscriber has been sent, and who
/// still has to be told of what (see [`crate::deliveries`]).
pub(crate) const EVENT_LOG_SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS _tartan_events (
        seq INTEGER PRIMARY KEY,
        id TEXT NOT NULL UNIQUE,
        type TEXT NOT NULL,
        at_ms INTEGER NOT NULL,
        data TEXT NOT NULL,
        traceparent TEXT,
        tracestate TEXT
    );
    CREATE TABLE IF NOT EXISTS _tartan_deliveries (
        subscriber TEXT PRIMARY KEY,
        seq INTEGER NOT NULL
    );
    CREATE TABLE IF NOT EXISTS _tartan_notify (
        recipient TEXT PRIMARY KEY,
        through INTEGER NOT NULL,
        pool TEXT,
        revision INTEGER NOT NULL DEFAULT 0,
        attempts INTEGER NOT NULL DEFAULT 0,
        next_at INTEGER NOT NULL DEFAULT 0
    );
";

/// The most events returned by one read.
pub(crate) const READ_LIMIT: u32 = 500;

/// The most event bytes one read returns, counted as the stored JSON of each event. A read
/// stops before the event that would pass it, but always returns at least one. Reads travel as
/// actor messages (`ReadEvents` replies, outbox `Deliver` calls), and Rivet refuses a message
/// over its size limit (64 KiB incoming by default), which wedges the reader or delivery for
/// good: a repository with a long import history has far more than that in 500 events.
pub(crate) const READ_BYTES: usize = 48 * 1024;

/// The project an event concerns, from the first of `paths` (JSON paths into its data) it has.
pub(crate) fn project_sql(data: &str, paths: &[&str]) -> String {
    let paths: String = paths
        .iter()
        .map(|path| format!("json_extract({data}, '{path}'), "))
        .collect();
    // COALESCE takes two values at least.
    format!("CAST(COALESCE({paths}NULL, NULL) AS TEXT)")
}

/// The statements that [`index`] runs.
pub(crate) fn index_sql(paths: &[&str]) -> [String; 2] {
    [
        "CREATE TABLE IF NOT EXISTS _tartan_event_index (
             seq INTEGER PRIMARY KEY,
             type TEXT NOT NULL,
             at_ms INTEGER NOT NULL,
             bytes INTEGER NOT NULL,
             project TEXT
         )"
        .to_owned(),
        format!(
            "CREATE TRIGGER IF NOT EXISTS _tartan_index_event AFTER INSERT ON _tartan_events
             BEGIN
                 INSERT INTO _tartan_event_index (seq, type, at_ms, bytes, project)
                 VALUES (NEW.seq, NEW.type, NEW.at_ms, octet_length(NEW.data), {});
             END",
            project_sql("NEW.data", paths)
        ),
    ]
}

/// Keeps an index of the events recorded from now on, with the project each concerns: the first of
/// `paths` its data has. Looking for one project's events in a log of large ones then reads only
/// those. A trigger does it, so that recording an event stays one statement, also for an older
/// version of the forge. Events recorded earlier are not in it.
pub(crate) async fn index(db: &SqliteDb, paths: &[&str]) -> Result<()> {
    let statements = index_sql(paths);
    crate::sql::run_tx(db, "index_events", move |tx| async move {
        for statement in &statements {
            tx.execute(statement, None).await?;
        }
        Ok(())
    })
    .await
}

/// Reads a source's events after `after`, at most `limit` of them.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ReadEvents {
    /// The sequence number to read after; 0 reads from the start.
    pub after: u64,
    /// The most events to return; capped at 500.
    pub limit: u32,
}

impl Action for ReadEvents {
    type Output = Vec<Envelope>;

    const NAME: &'static str = "readEvents";
}

/// Reads a source's events newest first: those before `before` (all, when `None`), at most
/// `limit` of them. An activity feed pages back through the log with it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ReadRecentEvents {
    /// The sequence number to read before; `None` reads from the newest.
    #[serde(default)]
    pub before: Option<u64>,
    /// The most events to return; capped at 500.
    pub limit: u32,
}

impl Action for ReadRecentEvents {
    type Output = Vec<Envelope>;

    const NAME: &'static str = "readRecentEvents";
}

/// Appends an event in `transaction`, so it commits or rolls back with the change it records.
pub(crate) async fn append(
    transaction: &SqliteTransaction,
    source: &str,
    kind: &str,
    data: serde_json::Value,
) -> Result<Envelope> {
    let id = ulid::Ulid::new().to_string().to_lowercase();
    let at_ms = now_ms();
    let (traceparent, tracestate) = tartan_telemetry::current_trace_headers();
    let result = transaction
        .execute(
            "INSERT INTO _tartan_events (id, type, at_ms, data, traceparent, tracestate)
             VALUES (?, ?, ?, ?, ?, ?) RETURNING seq",
            Some(vec![
                param_text(id.clone()),
                param_text(kind),
                param_integer(at_ms),
                param_text(data.to_string()),
                param_optional_text(traceparent.clone()),
                param_optional_text(tracestate.clone()),
            ]),
        )
        .await?;
    let row = result
        .rows
        .first()
        .ok_or_else(|| anyhow!("event insert returned no seq"))?;
    Ok(Envelope {
        id,
        source: source.to_owned(),
        seq: u64::try_from(integer(row, 0)?)?,
        kind: kind.to_owned(),
        at_ms,
        data,
        traceparent,
        tracestate,
    })
}

/// Appends events, type and data, in order: [`append`] for many at once.
pub(crate) async fn append_all(
    transaction: &SqliteTransaction,
    events: Vec<(String, serde_json::Value)>,
) -> Result<()> {
    let at_ms = now_ms();
    let (traceparent, tracestate) = tartan_telemetry::current_trace_headers();
    let rows = events
        .into_iter()
        .map(|(kind, data)| {
            serde_json::json!({
                "id": ulid::Ulid::new().to_string().to_lowercase(),
                "type": kind,
                "at_ms": at_ms,
                "data": data.to_string(),
                "traceparent": traceparent,
                "tracestate": tracestate,
            })
        })
        .collect();
    crate::sql::insert_json(
        transaction,
        "INSERT INTO _tartan_events (id, type, at_ms, data, traceparent, tracestate)
         SELECT value ->> 'id', value ->> 'type', value ->> 'at_ms', value ->> 'data',
                value ->> 'traceparent', value ->> 'tracestate'
         FROM json_each(?) ORDER BY key",
        rows,
    )
    .await
}

/// The events before `before` (or the newest), newest first.
pub(crate) async fn read_recent(
    db: &SqliteDb,
    source: &str,
    before: Option<u64>,
    limit: u32,
) -> Result<Vec<Envelope>> {
    let limit = limit.clamp(1, READ_LIMIT);
    let before = match before {
        Some(seq) => i64::try_from(seq)?,
        None => i64::MAX,
    };
    let result = db
        .query(
            "SELECT seq, id, type, at_ms, data, traceparent, tracestate FROM _tartan_events WHERE seq < ?
             ORDER BY seq DESC LIMIT ?",
            Some(vec![param_integer(before), param_integer(i64::from(limit))]),
        )
        .await?;
    envelopes(&result.rows, source)
}

/// The events after `after`, oldest first.
pub(crate) async fn read(
    db: &SqliteDb,
    source: &str,
    after: u64,
    limit: u32,
) -> Result<Vec<Envelope>> {
    let limit = limit.clamp(1, READ_LIMIT);
    let result = db
        .query(
            "SELECT seq, id, type, at_ms, data, traceparent, tracestate FROM _tartan_events WHERE seq > ? ORDER BY seq LIMIT ?",
            Some(vec![
                param_integer(i64::try_from(after)?),
                param_integer(i64::from(limit)),
            ]),
        )
        .await?;
    envelopes(&result.rows, source)
}

/// `rows` as events, up to [`READ_BYTES`] of them.
pub(crate) fn envelopes(rows: &[Vec<ColumnValue>], source: &str) -> Result<Vec<Envelope>> {
    let mut envelopes = Vec::new();
    let mut bytes = 0_usize;
    for row in rows {
        let id = text(row, 1)?;
        let kind = text(row, 2)?;
        let data = text(row, 4)?;
        let traceparent = if row.len() > 5 {
            optional_text(row, 5)?
        } else {
            None
        };
        let tracestate = if row.len() > 6 {
            optional_text(row, 6)?
        } else {
            None
        };
        bytes += id.len()
            + kind.len()
            + source.len()
            + data.len()
            + traceparent.as_ref().map_or(0, String::len)
            + tracestate.as_ref().map_or(0, String::len);
        if bytes > READ_BYTES && !envelopes.is_empty() {
            break;
        }
        envelopes.push(Envelope {
            seq: u64::try_from(integer(row, 0)?)?,
            id,
            kind,
            at_ms: integer(row, 3)?,
            data: serde_json::from_str(&data)?,
            source: source.to_owned(),
            traceparent,
            tracestate,
        });
    }
    Ok(envelopes)
}

#[cfg(test)]
mod tests {
    use rivetkit::ColumnValue;

    use super::{READ_BYTES, envelopes};

    fn row(seq: i64, data_bytes: usize) -> Vec<ColumnValue> {
        vec![
            ColumnValue::Integer(seq),
            ColumnValue::Text(format!("e{seq}")),
            ColumnValue::Text("ref.updated".to_owned()),
            ColumnValue::Integer(0),
            ColumnValue::Text(serde_json::json!({ "pad": "x".repeat(data_bytes) }).to_string()),
        ]
    }

    #[test]
    fn a_read_stops_at_its_byte_budget() {
        let rows: Vec<_> = (1..=10).map(|seq| row(seq, READ_BYTES / 4)).collect();
        let read = envelopes(&rows, "repo:r").expect("envelopes");
        assert_eq!(read.iter().map(|e| e.seq).collect::<Vec<_>>(), [1, 2, 3]);
    }

    #[test]
    fn a_read_returns_one_event_larger_than_its_budget() {
        let rows = vec![row(1, READ_BYTES * 2), row(2, 10)];
        let read = envelopes(&rows, "repo:r").expect("envelopes");
        assert_eq!(read.iter().map(|e| e.seq).collect::<Vec<_>>(), [1]);
    }

    #[test]
    fn small_events_all_fit() {
        let rows: Vec<_> = (1..=500).map(|seq| row(seq, 20)).collect();
        assert_eq!(envelopes(&rows, "repo:r").expect("envelopes").len(), 500);
    }
}
