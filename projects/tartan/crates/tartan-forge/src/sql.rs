//! Typed access to rows returned by the actor's SQLite database.

use std::future::Future;

use anyhow::{Result, anyhow};
use rivetkit::{
    BindParam, ColumnValue, SqliteDb, SqliteDbExt, SqliteTransaction, SqliteTransactionOptions,
};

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

/// Runs `f` inside a named SQLite transaction on `db`.
pub(crate) async fn run_tx<T, F, Fut>(db: &SqliteDb, name: &'static str, f: F) -> Result<T>
where
    T: Send + 'static,
    F: FnOnce(SqliteTransaction) -> Fut + Send + 'static,
    Fut: Future<Output = Result<T>> + Send + 'static,
{
    db.transaction(
        f,
        SqliteTransactionOptions {
            name: Some(name),
            timeout: None,
        },
    )
    .await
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
