//! Keeps the ledger's database from filling up.
//!
//! The engine refuses every write that would make an actor's database larger than 256 MiB, and
//! then no build can be recorded or finished. What a build prints is most of what a ledger
//! stores, so once the database is larger than [`TRIM_ABOVE`], the ledger deletes what it no
//! longer needs, oldest first, until it is below [`TRIM_TO`]:
//!
//! 1. the raw results of finished attempts, whose reports are stored elsewhere;
//! 2. `ci.attempt.events`, what a build printed: extensions that show it keep their own copy;
//! 3. `ci.run.updated` of a run that has a newer one.
//!
//! Before it deletes anything, it writes it to the object store under [`ARCHIVE`], and deletes
//! nothing that it could not write there. Nothing reads those objects: they are for people who
//! have to look something up, or put it back.
//!
//! Deleted pages are used again, so the file never has to shrink. This works in a database that is
//! full already, so it must write nothing to it before it has deleted something.

use anyhow::{Context as _, Result};
use object_store::path::Path;
use object_store::{ObjectStore, ObjectStoreExt as _};
use rivetkit::{ColumnValue, SqliteDb};
use serde_json::{Value, json};

use crate::sql::{integer, optional_text, param_integer, param_text, text};

/// Where deleted rows are kept: `<ARCHIVE>/<repo id>/events/<first>-<last>.jsonl` and
/// `<ARCHIVE>/<repo id>/results/<attempt id>.json`.
const ARCHIVE: &str = "ci-ledger-archive";

const MIB: i64 = 1024 * 1024;

/// How much a ledger stores before it is trimmed: half of what the engine allows.
const TRIM_ABOVE: i64 = 128 * MIB;

/// How much is left after that, so that a ledger is not trimmed all the time.
const TRIM_TO: i64 = 96 * MIB;

/// Events younger than this always stay: an extension may not have read them yet.
const KEEP_MS: i64 = 60 * 60 * 1000;

/// The most one statement deletes, unless a single row is larger. A transaction may change
/// 128 MiB and take 30 seconds, and nothing else is recorded meanwhile.
const BATCH_BYTES: i64 = 8 * MIB;

/// The most events one statement looks at.
const STEP: i64 = 1000;

/// The most raw results one statement clears; each is at most about 1 MiB.
const RESULTS: i64 = 8;

/// The raw results of finished attempts, the oldest first.
const RESULTS_SQL: &str = "
    SELECT attempt_id, runner_result FROM ci_attempts
    WHERE runner_result IS NOT NULL
      AND state NOT IN ('queued', 'dispatching', 'running', 'cancelling')
    ORDER BY created_at_ms LIMIT ?1";

const CLEAR_RESULTS_SQL: &str = "
    UPDATE ci_attempts SET runner_result = NULL
    WHERE attempt_id IN (SELECT value FROM json_each(?1))";

const EVENTS_SQL: &str = "
    SELECT seq, id, type, at_ms, data, traceparent, tracestate FROM _tartan_events
    WHERE seq IN (SELECT value FROM json_each(?1)) ORDER BY seq";

/// What fills the log: the events and bytes of each type.
const TYPES_SQL: &str = "
    SELECT json_group_object(type, json_array(events, bytes)) FROM (
        SELECT type, COUNT(*) AS events, SUM(octet_length(data)) AS bytes
        FROM _tartan_events GROUP BY type)";

/// The attempts whose raw results are stored, and their bytes.
const STORED_RESULTS_SQL: &str = "
    SELECT json_array(COUNT(*), COALESCE(SUM(octet_length(runner_result)), 0))
    FROM ci_attempts WHERE runner_result IS NOT NULL";

/// What a build printed.
const OUTPUT: &str = "e.type = 'ci.attempt.events'";

/// A run as it was before its last change: every change to a run is followed by a snapshot.
const OUTDATED: &str = "e.type = 'ci.run.updated' AND EXISTS (
    SELECT 1 FROM ci_runs AS r
    WHERE r.run_id = json_extract(e.data, '$.run.run_id')
      AND r.updated_at_ms > json_extract(e.data, '$.run.updated_at_ms'))";

/// Finds events that `which` names among the [`STEP`] after `?1`, recorded before `?2`: the first
/// [`BATCH_BYTES`] of them as a JSON array, and the last event looked at, if there was one. The
/// log's newest event is never found, because the next one is numbered after it.
fn find_sql(which: &str) -> String {
    format!(
        "WITH step AS (
             SELECT seq FROM _tartan_events WHERE seq > ?1 ORDER BY seq LIMIT {STEP}),
         found AS (
             SELECT e.seq AS seq, octet_length(e.data) AS bytes FROM _tartan_events AS e
             WHERE e.seq IN (SELECT seq FROM step)
               AND e.seq < (SELECT MAX(seq) FROM _tartan_events)
               AND e.at_ms < ?2 AND {which}),
         placed AS (
             SELECT seq, SUM(bytes) OVER (ORDER BY seq) - bytes AS begins FROM found)
         SELECT COALESCE((SELECT json_group_array(seq) FROM placed WHERE begins < {BATCH_BYTES}), '[]'),
                COALESCE((SELECT MIN(seq) - 1 FROM placed WHERE begins >= {BATCH_BYTES}),
                         (SELECT MAX(seq) FROM step), 0)"
    )
}

const DELETE_SQL: [&str; 2] = [
    "DELETE FROM _tartan_events WHERE seq IN (SELECT value FROM json_each(?1))",
    "DELETE FROM _tartan_event_index WHERE seq IN (SELECT value FROM json_each(?1))",
];

/// What a trim did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Trimmed {
    pub(super) before: i64,
    pub(super) after: i64,
}

/// Trims the ledger of `repo_id` if it has grown too large; `None` when it has not.
pub(super) async fn trim(
    db: &SqliteDb,
    archive: &dyn ObjectStore,
    repo_id: &str,
    now: i64,
) -> Result<Option<Trimmed>> {
    let before = stored(db).await?;
    if before <= TRIM_ABOVE {
        return Ok(None);
    }
    let (events, results) = (
        first_text(db, TYPES_SQL).await,
        first_text(db, STORED_RESULTS_SQL).await,
    );
    tracing::info!(%repo_id, before, ?events, ?results, "the CI ledger is large: deleting old build output");
    let archive = Archive {
        store: archive,
        repo_id,
    };
    let mut after = before;
    while after > TRIM_TO && clear_results(db, &archive).await? {
        after = stored(db).await?;
    }
    for which in [OUTPUT, OUTDATED] {
        let find = find_sql(which);
        let mut place = 0;
        while after > TRIM_TO {
            let result = db
                .query(
                    &find,
                    Some(vec![param_integer(place), param_integer(now - KEEP_MS)]),
                )
                .await?;
            let Some(row) = result.rows.first() else {
                break;
            };
            let (found, last) = (text(row, 0)?, integer(row, 1)?);
            if last == 0 {
                break;
            }
            place = last;
            if found != "[]" {
                archive.events(db, &found).await?;
                delete(db, found).await?;
                after = stored(db).await?;
            }
        }
    }
    Ok(Some(Trimmed { before, after }))
}

/// Clears a few raw results of finished attempts; `false` when there are none.
async fn clear_results(db: &SqliteDb, archive: &Archive<'_>) -> Result<bool> {
    let rows = db
        .query(RESULTS_SQL, Some(vec![param_integer(RESULTS)]))
        .await?
        .rows;
    let mut attempts = Vec::with_capacity(rows.len());
    for row in &rows {
        let attempt = text(row, 0)?;
        archive
            .put(&format!("results/{attempt}.json"), text(row, 1)?)
            .await?;
        attempts.push(attempt);
    }
    if attempts.is_empty() {
        return Ok(false);
    }
    db.execute(
        CLEAR_RESULTS_SQL,
        Some(vec![param_text(serde_json::to_string(&attempts)?)]),
    )
    .await?;
    Ok(true)
}

/// Where a ledger's deleted rows are kept.
struct Archive<'a> {
    store: &'a dyn ObjectStore,
    repo_id: &'a str,
}

impl Archive<'_> {
    /// Writes the events that `found`, a JSON array, numbers: a line for each row.
    async fn events(&self, db: &SqliteDb, found: &str) -> Result<()> {
        let rows = db
            .query(EVENTS_SQL, Some(vec![param_text(found)]))
            .await?
            .rows;
        let numbers: Vec<i64> = serde_json::from_str(found)?;
        anyhow::ensure!(
            rows.len() == numbers.len(),
            "read {} of {} events",
            rows.len(),
            numbers.len()
        );
        let (first, last) = (
            numbers.first().context("no events")?,
            numbers.last().context("no events")?,
        );
        let mut lines = String::new();
        for row in &rows {
            lines.push_str(&event_line(row)?.to_string());
            lines.push('\n');
        }
        self.put(&format!("events/{first:012}-{last:012}.jsonl"), lines)
            .await
    }

    async fn put(&self, name: &str, body: String) -> Result<()> {
        let path = Path::from(format!("{ARCHIVE}/{}/{name}", self.repo_id));
        self.store
            .put(&path, body.into())
            .await
            .with_context(|| format!("could not store {path}"))?;
        Ok(())
    }
}

/// A row of the log with each column as it is stored, so that it can be inserted again.
fn event_line(row: &[ColumnValue]) -> Result<Value> {
    Ok(json!({
        "seq": integer(row, 0)?,
        "id": text(row, 1)?,
        "type": text(row, 2)?,
        "at_ms": integer(row, 3)?,
        "data": text(row, 4)?,
        "traceparent": optional_text(row, 5)?,
        "tracestate": optional_text(row, 6)?,
    }))
}

/// Deletes the events that `found`, a JSON array, numbers.
async fn delete(db: &SqliteDb, found: String) -> Result<()> {
    crate::sql::run_tx(db, "trim_ci_events", move |tx| async move {
        for statement in DELETE_SQL {
            tx.execute(statement, Some(vec![param_text(found.as_str())]))
                .await?;
        }
        Ok(())
    })
    .await
}

/// The text that `sql` answers, for the log: a failure is no reason not to go on.
async fn first_text(db: &SqliteDb, sql: &str) -> Option<String> {
    let result = db.query(sql, None).await.ok()?;
    text(result.rows.first()?, 0).ok()
}

/// How many bytes the database stores, without the pages that are free to be used again.
async fn stored(db: &SqliteDb) -> Result<i64> {
    let result = db.query(STORED_SQL, None).await?;
    let row = result
        .rows
        .first()
        .ok_or_else(|| anyhow::anyhow!("the database has no size"))?;
    integer(row, 0)
}

const STORED_SQL: &str = "
    SELECT (pages.page_count - free.freelist_count) * size.page_size
    FROM pragma_page_count AS pages, pragma_freelist_count AS free, pragma_page_size AS size";

#[cfg(test)]
mod tests {
    use rusqlite::{Connection, params};

    use super::*;
    use crate::event_log::{EVENT_LOG_SCHEMA, index_sql};

    const NOW: i64 = 10 * KEEP_MS;

    fn ledger() -> Connection {
        let db = Connection::open_in_memory().expect("a database");
        db.execute_batch(EVENT_LOG_SCHEMA).expect("the schema");
        for statement in index_sql(&["$.run.project_name", "$.project_name"]) {
            db.execute(&statement, []).expect("the schema");
        }
        db.execute_batch(
            "CREATE TABLE ci_runs (run_id TEXT PRIMARY KEY, updated_at_ms INTEGER NOT NULL);
             CREATE TABLE ci_attempts (attempt_id TEXT PRIMARY KEY, state TEXT NOT NULL,
                                       created_at_ms INTEGER NOT NULL, runner_result TEXT);",
        )
        .expect("the schema");
        db
    }

    fn record(db: &Connection, kind: &str, at_ms: i64, data: &str) -> rusqlite::Result<usize> {
        db.execute(
            "INSERT INTO _tartan_events (id, type, at_ms, data)
             VALUES (lower(hex(randomblob(13))), ?, ?, ?)",
            params![kind, at_ms, data],
        )
    }

    fn output(bytes: usize) -> String {
        format!(r#"{{"project_name":"web","pad":"{}"}}"#, "x".repeat(bytes))
    }

    fn find(db: &Connection, which: &str, after: i64) -> (String, i64) {
        db.query_row(&find_sql(which), params![after, NOW - KEEP_MS], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .expect("finds")
    }

    fn delete(db: &Connection, found: &str) {
        for statement in DELETE_SQL {
            db.execute(statement, [found]).expect("deletes");
        }
    }

    fn stored(db: &Connection) -> i64 {
        db.query_row(STORED_SQL, [], |row| row.get(0))
            .expect("a number")
    }

    #[test]
    fn only_old_output_is_found_and_never_the_newest_event() {
        let db = ledger();
        for (kind, at_ms) in [
            ("ci.attempt.events", 0),
            ("ci.attempt.passed", 0),
            ("ci.attempt.events", NOW),
            ("ci.attempt.events", 0),
        ] {
            record(&db, kind, at_ms, "{}").expect("records");
        }
        assert_eq!(find(&db, OUTPUT, 0), ("[1]".to_owned(), 4));
        assert_eq!(find(&db, OUTPUT, 4), ("[]".to_owned(), 0));
        delete(&db, "[1]");
        let left: i64 = db
            .query_row("SELECT COUNT(*) FROM _tartan_event_index", [], |r| r.get(0))
            .expect("counts");
        assert_eq!(left, 3);
    }

    #[test]
    fn a_batch_is_bounded_and_the_next_one_goes_on_after_it() {
        let db = ledger();
        let half = output(usize::try_from(BATCH_BYTES / 2).expect("fits"));
        for _ in 0..4 {
            record(&db, "ci.attempt.events", 0, &half).expect("records");
        }
        assert_eq!(find(&db, OUTPUT, 0), ("[1,2]".to_owned(), 2));
        assert_eq!(find(&db, OUTPUT, 2), ("[3]".to_owned(), 4));
    }

    #[test]
    fn a_runs_newest_snapshot_stays() {
        let db = ledger();
        db.execute("INSERT INTO ci_runs VALUES ('a', 2), ('b', 1)", [])
            .expect("runs");
        for (run, updated) in [("a", 1), ("b", 1), ("a", 2)] {
            let data = format!(r#"{{"run":{{"run_id":"{run}","updated_at_ms":{updated}}}}}"#);
            record(&db, "ci.run.updated", 0, &data).expect("records");
        }
        record(&db, "ci.run.updated", 0, "{}").expect("records");
        assert_eq!(find(&db, OUTDATED, 0), ("[1]".to_owned(), 4));
    }

    #[test]
    fn only_finished_attempts_lose_their_raw_result() {
        let db = ledger();
        db.execute(
            "INSERT INTO ci_attempts VALUES ('a', 'passed', 1, 'r'), ('b', 'running', 2, 'r')",
            [],
        )
        .expect("runs");
        let next = || {
            db.query_row(RESULTS_SQL, [RESULTS], |row| row.get::<_, String>(0))
                .ok()
        };
        assert_eq!(next().as_deref(), Some("a"));
        db.execute(CLEAR_RESULTS_SQL, [r#"["a"]"#]).expect("clears");
        assert_eq!(next(), None, "the running one keeps its result");
    }

    #[test]
    fn what_fills_the_log_is_told_by_type() {
        let db = ledger();
        for data in ["{}", "{}"] {
            record(&db, "ci.attempt.events", 0, data).expect("records");
        }
        let types: String = db
            .query_row(TYPES_SQL, [], |row| row.get(0))
            .expect("types");
        assert_eq!(types, r#"{"ci.attempt.events":[2,4]}"#);
        let results: String = db
            .query_row(STORED_RESULTS_SQL, [], |row| row.get(0))
            .expect("results");
        assert_eq!(results, "[0,0]");
    }

    /// The engine's limit is `max_page_count`; this one is smaller to be quick.
    #[test]
    fn a_full_ledger_can_be_trimmed_and_records_again() {
        let db = ledger();
        db.query_row("PRAGMA max_page_count = 4096", [], |_| Ok(()))
            .expect("a limit");
        let batch = output(20_000);
        let mut recorded = 0;
        while record(&db, "ci.attempt.events", 0, &batch).is_ok() {
            recorded += 1;
        }
        assert!(recorded > 500, "{recorded}");
        let full = stored(&db);
        let (found, _) = find(&db, OUTPUT, 0);
        delete(&db, &found);
        assert!(stored(&db) < full - BATCH_BYTES / 2);
        for _ in 0..100 {
            record(&db, "ci.attempt.events", 0, &batch).expect("records again");
        }
    }
}
