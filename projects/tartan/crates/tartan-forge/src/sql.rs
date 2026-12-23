//! Typed access to rows returned by the actor's SQLite database.

use std::future::Future;
use std::time::Instant;

use anyhow::{Result, anyhow};
use rivetkit::{
    BindParam, ColumnValue, SqliteDb, SqliteDbExt, SqliteTransaction, SqliteTransactionOptions,
};
use tracing::Instrument as _;

/// Maximum bind parameters per SQL `IN (?, ...)` chunk, safely below SQLite's variable limit.
pub(crate) const SQL_VAR_CHUNK: usize = 500;

/// Decodes a typed value from a SQLite result row.
pub(crate) trait FromRow: Sized {
    /// Parses `row` into `Self`.
    fn from_row(row: &[ColumnValue]) -> Result<Self>;
}

/// Decodes every row in `rows` using [`FromRow`].
pub(crate) fn decode_rows<T: FromRow>(rows: &[Vec<ColumnValue>]) -> Result<Vec<T>> {
    rows.iter().map(|row| T::from_row(row)).collect()
}

/// Decodes the first row in `rows` using [`FromRow`], or `None` when empty.
pub(crate) fn decode_first<T: FromRow>(rows: &[Vec<ColumnValue>]) -> Result<Option<T>> {
    rows.first().map(|row| T::from_row(row)).transpose()
}

/// Runs `f` inside a named SQLite transaction on `db`, recording a `sqlite.tx` span and the
/// `tartan.sqlite.tx.duration` histogram with zero extra heap allocations on the hot path.
pub(crate) async fn run_tx<T, F, Fut>(db: &SqliteDb, name: &'static str, f: F) -> Result<T>
where
    T: Send + 'static,
    F: FnOnce(SqliteTransaction) -> Fut + Send + 'static,
    Fut: Future<Output = Result<T>> + Send + 'static,
{
    let actor = crate::actors::current_actor();
    let started = Instant::now();
    let span = tracing::info_span!(
        "sqlite.tx",
        actor,
        tx_name = name,
        outcome = tracing::field::Empty,
        otel.status_code = tracing::field::Empty,
    );
    let result = db
        .transaction(
            f,
            SqliteTransactionOptions {
                name: Some(name),
                timeout: None,
            },
        )
        .instrument(span.clone())
        .await;
    let outcome = if result.is_ok() { "ok" } else { "error" };
    span.record("outcome", outcome);
    if result.is_err() {
        span.record("otel.status_code", "ERROR");
    }
    tartan_telemetry::metrics().record_sqlite_tx(actor, name, outcome, started.elapsed());
    result
}

/// Runs `insert` (an `INSERT ... VALUES` without its values) for `rows`, all of one length,
/// many rows to a statement. Each statement is a call to the actor engine, so a statement for
/// each of a thousand rows takes a slow engine longer than a transaction may last.
pub(crate) async fn insert_rows(
    tx: &SqliteTransaction,
    insert: &str,
    rows: Vec<Vec<BindParam>>,
) -> Result<()> {
    let Some(columns) = rows.first().map(Vec::len).filter(|columns| *columns > 0) else {
        return Ok(());
    };
    let tuple = format!("({})", placeholders(columns));
    let mut rows = rows.into_iter().peekable();
    while rows.peek().is_some() {
        let chunk: Vec<_> = rows
            .by_ref()
            .take((SQL_VAR_CHUNK / columns).max(1))
            .collect();
        let values = vec![tuple.as_str(); chunk.len()].join(", ");
        tx.execute(
            &format!("{insert} {values}"),
            Some(chunk.into_iter().flatten().collect()),
        )
        .await?;
    }
    Ok(())
}

/// The most JSON one statement of [`insert_json`] carries, unless a single row is larger.
const JSON_CHUNK: usize = 256 * 1024;

/// Runs `insert`, which reads its rows from `json_each(?)`, for `rows`: one statement, or a few
/// when they are large. An `INSERT ... VALUES` would need one for every few rows of many columns.
pub(crate) async fn insert_json(
    tx: &SqliteTransaction,
    insert: &str,
    rows: Vec<serde_json::Value>,
) -> Result<()> {
    for chunk in json_chunks(rows) {
        tx.execute(insert, Some(vec![param_text(chunk)])).await?;
    }
    Ok(())
}

/// JSON arrays holding `rows` in order, each at most [`JSON_CHUNK`] long or of one row.
fn json_chunks(rows: Vec<serde_json::Value>) -> Vec<String> {
    let mut chunks = Vec::new();
    let mut chunk = String::new();
    for row in rows {
        let row = row.to_string();
        if !chunk.is_empty() && chunk.len() + row.len() > JSON_CHUNK {
            chunks.push(format!("[{chunk}]"));
            chunk.clear();
        }
        if !chunk.is_empty() {
            chunk.push(',');
        }
        chunk.push_str(&row);
    }
    if !chunk.is_empty() {
        chunks.push(format!("[{chunk}]"));
    }
    chunks
}

/// Builds a comma-separated placeholder list `"?, ?, ?"` of length `count`.
pub(crate) fn placeholders(count: usize) -> String {
    if count == 0 {
        return String::new();
    }
    let mut out = String::with_capacity(count * 3);
    for i in 0..count {
        if i > 0 {
            out.push_str(", ");
        }
        out.push('?');
    }
    out
}

/// Column `index` of `row` as text.
pub(crate) fn text(row: &[ColumnValue], index: usize) -> Result<String> {
    match row.get(index) {
        Some(ColumnValue::Text(value)) => Ok(value.clone()),
        other => Err(anyhow!("column {index}: expected text, got {other:?}")),
    }
}

/// Column `index` of `row` as text, or `None` for NULL.
pub(crate) fn optional_text(row: &[ColumnValue], index: usize) -> Result<Option<String>> {
    match row.get(index) {
        Some(ColumnValue::Null) => Ok(None),
        _ => text(row, index).map(Some),
    }
}

/// Column `index` of `row` as an integer.
pub(crate) fn integer(row: &[ColumnValue], index: usize) -> Result<i64> {
    match row.get(index) {
        Some(ColumnValue::Integer(value)) => Ok(*value),
        other => Err(anyhow!(
            "column {index}: expected an integer, got {other:?}"
        )),
    }
}

/// A text parameter.
pub(crate) fn param_text(value: impl Into<String>) -> BindParam {
    BindParam::Text(value.into())
}

/// An optional text parameter: NULL for `None`.
pub(crate) fn param_optional_text(value: Option<String>) -> BindParam {
    value.map_or(BindParam::Null, BindParam::Text)
}

/// An integer parameter.
pub(crate) fn param_integer(value: i64) -> BindParam {
    BindParam::Integer(value)
}

/// A blob parameter.
pub(crate) fn param_blob(value: impl Into<Vec<u8>>) -> BindParam {
    BindParam::Blob(value.into())
}

/// Column `index` of `row` as an integer, or `None` for NULL.
pub(crate) fn optional_integer(row: &[ColumnValue], index: usize) -> Result<Option<i64>> {
    match row.get(index) {
        Some(ColumnValue::Null) => Ok(None),
        _ => integer(row, index).map(Some),
    }
}

/// Milliseconds since the Unix epoch, from the installed clock ([`crate::clock`]).
pub(crate) fn now_ms() -> i64 {
    crate::clock::now_ms()
}
