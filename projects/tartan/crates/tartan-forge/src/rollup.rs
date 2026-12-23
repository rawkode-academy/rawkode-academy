//! Open-issue counts, rolled up the tree (design: open-issue counts).
//!
//! Every node keeps one row per child, `(count, version)`, and a total: an installation's
//! children are its issues, a repository's are its installations and a group's are its groups
//! and repositories. A report from a child replaces its row only when its version is newer, so
//! reports may repeat or arrive out of order. When the sum changes, the node's total takes a new
//! version and is reported to its parent; a report that fails is retried by a scheduled
//! [`PushOpenIssues`], so every parent reaches the sum of its children.

use anyhow::Result;
use rivetkit::prelude::*;
use rivetkit::{SqliteDb, SqliteTransaction};
use serde::{Deserialize, Serialize};

use crate::clock::RetryPolicy;
use crate::sql::{integer, param_integer, param_text};

/// The rows of a node's children and its own total. `active` is 0 while an installation is
/// disabled: its issues stay recorded but count for nothing.
pub(crate) const ROLLUP_SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS _tartan_open_issues (
        child TEXT PRIMARY KEY,
        count INTEGER NOT NULL,
        version INTEGER NOT NULL
    );
    CREATE TABLE IF NOT EXISTS _tartan_open_total (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        count INTEGER NOT NULL,
        version INTEGER NOT NULL,
        reported INTEGER NOT NULL DEFAULT 0,
        active INTEGER NOT NULL DEFAULT 1
    );
    CREATE TABLE IF NOT EXISTS _tartan_rollup_retry (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        attempts INTEGER NOT NULL DEFAULT 0
    );
";

/// The version of a deleted child's last row: no report from it is newer, so it never counts
/// again.
pub(crate) const FINAL_VERSION: u64 = i64::MAX as u64;

/// A child's open-issue count, sent to its parent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportOpenIssues {
    /// The child: an installation id on a repository, a node id on a group.
    pub child: String,
    /// The child's open issues.
    pub count: u64,
    /// The count's version; only a newer version replaces the parent's row.
    pub version: u64,
}

impl Action for ReportOpenIssues {
    type Output = ();

    const NAME: &'static str = "reportOpenIssues";
}

/// Reports the node's total to its parent if the parent may not have it yet. Every node handles
/// it; a node schedules it to retry a failed report.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PushOpenIssues {}

impl Action for PushOpenIssues {
    type Output = ();

    const NAME: &'static str = "pushOpenIssues";
}

/// A node's total.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Total {
    pub(crate) count: u64,
    pub(crate) version: u64,
    pub(crate) reported: u64,
}

/// One child row to record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ChildCount {
    pub(crate) child: String,
    pub(crate) count: u64,
    pub(crate) version: u64,
}

fn to_i64(value: u64) -> Result<i64> {
    Ok(i64::try_from(value)?)
}

fn to_u64(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

/// Records child rows and recomputes the total inside `tx`. Returns whether the total changed.
pub(crate) async fn record_in(tx: &SqliteTransaction, rows: &[ChildCount]) -> Result<bool> {
    store_in(tx, rows).await?;
    recompute(tx).await
}

/// Records child rows inside `tx` and leaves the total, for a node whose first count is still to
/// come: that count may have read the log already, and adds up what is here.
pub(crate) async fn store_in(tx: &SqliteTransaction, rows: &[ChildCount]) -> Result<()> {
    for row in rows {
        tx.execute(
            "INSERT INTO _tartan_open_issues (child, count, version) VALUES (?, ?, ?)
             ON CONFLICT (child) DO UPDATE SET count = excluded.count, version = excluded.version
             WHERE excluded.version > _tartan_open_issues.version",
            Some(vec![
                param_text(row.child.as_str()),
                param_integer(to_i64(row.count)?),
                param_integer(to_i64(row.version)?),
            ]),
        )
        .await?;
    }
    Ok(())
}

/// Sets whether the node's children count, and recomputes the total. Returns whether the total
/// changed. A node never counted is left uncounted, so its first count still happens.
pub(crate) async fn set_active(db: &SqliteDb, active: bool) -> Result<bool> {
    if !counted(db).await? {
        return Ok(false);
    }
    db.transaction(
        move |tx| async move {
            tx.execute(
                "UPDATE _tartan_open_total SET active = ?",
                Some(vec![param_integer(i64::from(active))]),
            )
            .await?;
            recompute(&tx).await
        },
        SqliteTransactionOptions {
            name: Some("open_issues_active"),
            timeout: None,
        },
    )
    .await
}

/// Records child rows in a transaction of its own. Returns whether the total changed.
pub(crate) async fn record(db: &SqliteDb, rows: Vec<ChildCount>) -> Result<bool> {
    db.transaction(
        move |tx| async move { record_in(&tx, &rows).await },
        SqliteTransactionOptions {
            name: Some("open_issues"),
            timeout: None,
        },
    )
    .await
}

/// Forgets a child that moved to another parent. Unlike a deleted one it has no last version, so
/// it counts again if it comes back. Returns whether the total changed.
pub(crate) async fn remove_in(tx: &SqliteTransaction, child: &str) -> Result<bool> {
    tx.execute(
        "DELETE FROM _tartan_open_issues WHERE child = ?",
        Some(vec![param_text(child)]),
    )
    .await?;
    recompute(tx).await
}

/// Has the node report its total once more, for a parent that never heard it.
pub(crate) async fn report_again(tx: &SqliteTransaction) -> Result<()> {
    tx.execute("UPDATE _tartan_open_total SET reported = 0", None)
        .await?;
    Ok(())
}

async fn ensure_total(tx: &SqliteTransaction) -> Result<()> {
    tx.execute(
        "INSERT OR IGNORE INTO _tartan_open_total (id, count, version) VALUES (1, 0, 0)",
        None,
    )
    .await?;
    Ok(())
}

async fn recompute(tx: &SqliteTransaction) -> Result<bool> {
    ensure_total(tx).await?;
    let current = tx
        .execute(
            "SELECT count, version, active,
                    (SELECT COALESCE(SUM(count), 0) FROM _tartan_open_issues)
             FROM _tartan_open_total",
            None,
        )
        .await?;
    let Some(row) = current.rows.first() else {
        anyhow::bail!("the open-issue total vanished");
    };
    let (count, version, active, sum) = (
        integer(row, 0)?,
        integer(row, 1)?,
        integer(row, 2)?,
        integer(row, 3)?,
    );
    let next = if active == 0 { 0 } else { sum };
    if next == count {
        return Ok(false);
    }
    tx.execute(
        "UPDATE _tartan_open_total SET count = ?, version = ?",
        Some(vec![param_integer(next), param_integer(version + 1)]),
    )
    .await?;
    Ok(true)
}

/// Whether the node has a total yet: a node without one has not been counted.
pub(crate) async fn counted(db: &SqliteDb) -> Result<bool> {
    let result = db.query("SELECT 1 FROM _tartan_open_total", None).await?;
    Ok(!result.rows.is_empty())
}

/// The node's total; zero before anything was counted.
pub(crate) async fn total(db: &SqliteDb) -> Result<Total> {
    let result = db
        .query(
            "SELECT count, version, reported FROM _tartan_open_total",
            None,
        )
        .await?;
    match result.rows.first() {
        Some(row) => Ok(Total {
            count: to_u64(integer(row, 0)?),
            version: to_u64(integer(row, 1)?),
            reported: to_u64(integer(row, 2)?),
        }),
        None => Ok(Total::default()),
    }
}

/// Each child's count, by child.
pub(crate) async fn children(db: &SqliteDb) -> Result<std::collections::HashMap<String, u64>> {
    let result = db
        .query("SELECT child, count FROM _tartan_open_issues", None)
        .await?;
    result
        .rows
        .iter()
        .map(|row| Ok((crate::sql::text(row, 0)?, to_u64(integer(row, 1)?))))
        .collect()
}

/// The report the parent may not have yet, if any.
pub(crate) async fn pending(db: &SqliteDb, child: &str) -> Result<Option<ReportOpenIssues>> {
    let total = total(db).await?;
    Ok((total.version > total.reported).then(|| ReportOpenIssues {
        child: child.to_owned(),
        count: total.count,
        version: total.version,
    }))
}

/// Records that the parent has the total of `version`, and resets any consecutive retry backoff.
pub(crate) async fn mark_reported(db: &SqliteDb, version: u64) -> Result<()> {
    db.execute(
        "UPDATE _tartan_open_total SET reported = MAX(reported, ?)",
        Some(vec![param_integer(to_i64(version)?)]),
    )
    .await?;
    let _ = db.execute("DELETE FROM _tartan_rollup_retry", None).await;
    Ok(())
}

/// [`mark_reported`] for a node that `parent` heard from, unless the node has moved to another
/// parent since. `table` is where the node keeps its `parent_id`.
pub(crate) async fn mark_reported_to(
    db: &SqliteDb,
    version: u64,
    (table, parent): (&'static str, &str),
) -> Result<()> {
    let still = db
        .query(
            format!("SELECT 1 FROM {table} WHERE parent_id = ?"),
            Some(vec![param_text(parent)]),
        )
        .await?;
    if still.rows.is_empty() {
        return Ok(());
    }
    mark_reported(db, version).await
}

/// Schedules [`PushOpenIssues`] after a failed report using exponential backoff with jitter and a
/// circuit breaker so a permanently unreachable parent never causes an infinite retry storm.
pub(crate) async fn schedule_retry<A: Actor>(ctx: &Ctx<A>, node: &str) {
    let attempts = match next_retry_attempt(ctx.sql()).await {
        Ok(attempts) => attempts,
        Err(error) => {
            tracing::warn!(%node, %error, "could not record open-issue retry attempt");
            1
        }
    };
    let Some(delay) = RetryPolicy::delivery().delay_for_failure(attempts) else {
        tracing::error!(
            %node,
            attempts,
            "open-issue report circuit breaker tripped after repeated failures; waiting for next change or restart"
        );
        return;
    };
    let scheduled = match rivetkit::action::encode_positional(&PushOpenIssues {}) {
        Ok(args) => {
            ctx.schedule()
                .after(delay, PushOpenIssues::NAME, &args)
                .await
        }
        Err(error) => Err(error),
    };
    if let Err(error) = scheduled {
        tracing::error!(%node, %error, "could not schedule an open-issue report retry");
    }
}

async fn next_retry_attempt(db: &SqliteDb) -> Result<u32> {
    db.exec(
        "CREATE TABLE IF NOT EXISTS _tartan_rollup_retry (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            attempts INTEGER NOT NULL DEFAULT 0
        )",
    )
    .await?;
    let result = db
        .execute(
            "INSERT INTO _tartan_rollup_retry (id, attempts) VALUES (1, 1)
             ON CONFLICT (id) DO UPDATE SET attempts = attempts + 1
             RETURNING attempts",
            None,
        )
        .await?;
    let attempts = result
        .rows
        .first()
        .map(|row| integer(row, 0))
        .transpose()?
        .unwrap_or(1);
    Ok(u32::try_from(attempts.max(1)).unwrap_or(u32::MAX))
}
