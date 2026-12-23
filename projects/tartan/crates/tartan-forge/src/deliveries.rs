//! What a source still has to tell, and to whom.
//!
//! `_tartan_notify` holds one row for each recipient with events it has not been told about yet,
//! and one for the source itself, [`ROUTED`]: every event up to it was looked up, and has a row for
//! each recipient registered for it. Both change in one statement, so an event is either not
//! looked up yet or waits in the rows of all its recipients. A recipient has at most one row,
//! however many events wait for it.
//!
//! An extension's row goes once it was told. A subscriber's stays, and is done with when what was
//! delivered to it (`_tartan_deliveries`) reaches it: that is one write less for each event.
//! Sources write little and often, and too many small writes stall the engine.

use anyhow::Result;
use rivetkit::SqliteDb;
use serde::Serialize;

use crate::event_log::{READ_BYTES, envelopes, project_sql};
use crate::sql::{
    integer, optional_integer, optional_text, param_integer, param_optional_text, param_text, text,
};
use crate::{Envelope, EventPattern, RecordedKind, Registration};

/// The source's own row. Subscriber names are slugs, which cannot start with `_`.
const ROUTED: &str = "_routed";

/// The most entries a lookup names, so that it stays well below the engine's message limit.
const KINDS_MAX: usize = 200;

/// The most events one statement looks at. A log grows without end and a statement has 30 seconds,
/// so none may look at all of it.
const STEP: u32 = 1000;

/// [`STEP`] for a log whose events each concern a project, where that is only in their data (see
/// [`crate::event_log::index`]). The CI ledger's events are tens of kilobytes each.
const UNINDEXED_STEP: u32 = 100;

/// The first events a source recorded and has not looked up yet.
#[derive(Debug, Default)]
pub(crate) struct Pending {
    pub(crate) kinds: Vec<RecordedKind>,
    /// The newest of those events; 0 when there are none.
    pub(crate) through: u64,
    /// Whether there may be events after them.
    pub(crate) more: bool,
    /// Nothing was looked up before, in a log that was delivered from: everyone goes on from the
    /// place it had reached, and nobody has to read what was recorded until now to know that.
    pub(crate) everyone: bool,
}

impl Pending {
    pub(crate) fn is_empty(&self) -> bool {
        self.kinds.is_empty() && !self.everyone
    }
}

/// Whether anything was ever delivered.
const DELIVERED: &str = "EXISTS (SELECT 1 FROM _tartan_deliveries)";

/// The last event that was looked up. See [`Pending::everyone`] for a log that was delivered from
/// before anything was looked up.
fn routed_sql() -> String {
    format!(
        "COALESCE((SELECT through FROM _tartan_notify WHERE recipient = '{ROUTED}'),
                  CASE WHEN {DELIVERED} THEN (SELECT MAX(seq) FROM _tartan_events) END, 0)"
    )
}

/// The first row is without a type when everyone has to be told. An event that was recorded before
/// its log had an index may concern any project.
fn pending_sql(indexed: bool) -> String {
    let (project, join) = if indexed {
        (
            "i.project",
            "LEFT JOIN _tartan_event_index AS i ON i.seq = e.seq",
        )
    } else {
        ("NULL", "")
    };
    format!(
        "SELECT NULL, NULL, MAX(seq), 0 FROM _tartan_events
         WHERE {DELIVERED} AND NOT EXISTS (SELECT 1 FROM _tartan_notify WHERE recipient = '{ROUTED}')
         HAVING MAX(seq) IS NOT NULL
         UNION ALL
         SELECT type, project, MAX(seq), COUNT(*) FROM (
             SELECT e.type, {project} AS project, e.seq FROM _tartan_events AS e {join}
             WHERE e.seq > {routed} ORDER BY e.seq LIMIT {STEP})
         GROUP BY 1, 2",
        routed = routed_sql(),
    )
}

/// The first events the source recorded and has not looked up yet: there may be more after them.
pub(crate) async fn pending(db: &SqliteDb, indexed: bool) -> Result<Pending> {
    let result = db.query(&pending_sql(indexed), None).await?;
    let mut pending = Pending::default();
    let mut read = 0;
    for row in &result.rows {
        match optional_text(row, 0)? {
            Some(kind) => pending.kinds.push(RecordedKind {
                kind,
                project: optional_text(row, 1)?,
            }),
            None => pending.everyone = true,
        }
        pending.through = pending.through.max(u64::try_from(integer(row, 2)?)?);
        read += integer(row, 3)?;
    }
    pending.more = read >= i64::from(STEP);
    pending.kinds = bounded(pending.kinds);
    Ok(pending)
}

fn newcomers_sql() -> String {
    format!(
        "SELECT value, {routed} FROM json_each(?1)
         WHERE value NOT IN (SELECT subscriber FROM _tartan_deliveries)
           AND value NOT IN (SELECT recipient FROM _tartan_notify)",
        routed = routed_sql(),
    )
}

/// Which of `subscribers` this source has not delivered to or noted yet, and the last event that
/// was looked up. They receive what the log has for them, though nothing in it is new.
pub(crate) async fn newcomers(db: &SqliteDb, subscribers: &[String]) -> Result<(Vec<String>, u64)> {
    if subscribers.is_empty() {
        return Ok((Vec::new(), 0));
    }
    let list = param_text(serde_json::to_string(subscribers)?);
    let result = db.query(&newcomers_sql(), Some(vec![list])).await?;
    let (mut found, mut routed) = (Vec::new(), 0);
    for row in &result.rows {
        found.push(text(row, 0)?);
        routed = u64::try_from(integer(row, 1)?)?;
    }
    Ok((found, routed))
}

/// `kinds`, by type alone when they name too many projects: that finds more recipients than
/// necessary, and each still receives only what concerns it.
fn bounded(kinds: Vec<RecordedKind>) -> Vec<RecordedKind> {
    if kinds.len() <= KINDS_MAX {
        return kinds;
    }
    let types: std::collections::BTreeSet<_> = kinds.into_iter().map(|kind| kind.kind).collect();
    types
        .into_iter()
        .map(|kind| RecordedKind {
            kind,
            project: None,
        })
        .collect()
}

/// A recipient registered for events a source looked up.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Wanted {
    /// Its key, see [`crate::Recipient::delivery_key`].
    pub(crate) recipient: String,
    /// The pool of an extension's actor, which may not exist yet.
    pub(crate) pool: Option<String>,
    /// The revision of the repository's plan an extension was found in.
    pub(crate) revision: i64,
}

// `WHERE true` tells SQLite that `ON CONFLICT` is not a join constraint.
const NOTE_SQL: &str = "
    INSERT INTO _tartan_notify (recipient, through, pool, revision)
    SELECT json_extract(value, '$.recipient'), ?2, json_extract(value, '$.pool'),
           json_extract(value, '$.revision')
    FROM json_each(?1) WHERE true
    ON CONFLICT (recipient) DO UPDATE SET
        attempts = IIF(through > COALESCE((SELECT seq FROM _tartan_deliveries
                                           WHERE subscriber = _tartan_notify.recipient), 0),
                       attempts, 0),
        next_at = IIF(through > COALESCE((SELECT seq FROM _tartan_deliveries
                                          WHERE subscriber = _tartan_notify.recipient), 0),
                      next_at, 0),
        through = MAX(through, excluded.through), pool = excluded.pool,
        revision = MAX(revision, excluded.revision)";

/// Records in one statement that everything up to `through` was looked up, and who has to be told.
/// A recipient that is being retried keeps its delay; one that had everything before starts anew.
pub(crate) async fn note(db: &SqliteDb, mut wanted: Vec<Wanted>, through: u64) -> Result<()> {
    wanted.push(Wanted {
        recipient: ROUTED.to_owned(),
        pool: None,
        revision: 0,
    });
    db.execute(
        NOTE_SQL,
        Some(vec![
            param_text(serde_json::to_string(&wanted)?),
            param_integer(i64::try_from(through)?),
        ]),
    )
    .await?;
    Ok(())
}

/// A recipient that has to be told.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Waiting {
    pub(crate) recipient: String,
    /// The newest event it was found for.
    pub(crate) through: u64,
    pub(crate) pool: Option<String>,
    pub(crate) revision: i64,
    /// How often telling it failed.
    pub(crate) attempts: u32,
    /// When to tell it, in milliseconds.
    pub(crate) next_at: i64,
    /// The last event the source delivered to it; 0 for one that received none. The source no
    /// longer writes it for an extension, which keeps its own place.
    pub(crate) delivered: u64,
}

// An installation had a place for each of its patterns, `<key>:<pattern>`, before it had one: it
// goes on from the earliest. `;` is the character after `:`.
fn waiting_sql() -> String {
    format!(
        "SELECT * FROM (
             SELECT recipient, through, pool, revision, attempts, next_at, COALESCE(
                 (SELECT seq FROM _tartan_deliveries WHERE subscriber = recipient),
                 (SELECT MIN(seq) FROM _tartan_deliveries
                  WHERE subscriber > recipient || ':' AND subscriber < recipient || ';'),
                 0) AS delivered
             FROM _tartan_notify WHERE recipient != '{ROUTED}')
         WHERE through > delivered ORDER BY next_at"
    )
}

/// Everyone who has to be told, the longest due first.
pub(crate) async fn waiting(db: &SqliteDb) -> Result<Vec<Waiting>> {
    let result = db.query(&waiting_sql(), None).await?;
    result
        .rows
        .iter()
        .map(|row| {
            Ok(Waiting {
                recipient: text(row, 0)?,
                through: u64::try_from(integer(row, 1)?)?,
                pool: optional_text(row, 2)?,
                revision: integer(row, 3)?,
                attempts: u32::try_from(integer(row, 4)?)?,
                next_at: integer(row, 5)?,
                delivered: u64::try_from(integer(row, 6)?)?,
            })
        })
        .collect()
}

// Only a row whose events were all told goes: one for newer events has a greater `through`.
const TOLD_SQL: &str = "
    DELETE FROM _tartan_notify WHERE EXISTS (
        SELECT 1 FROM json_each(?1)
        WHERE json_extract(value, '$[0]') = recipient AND json_extract(value, '$[1]') >= through)";

/// Removes the rows of recipients that were told of everything up to the event beside them.
pub(crate) async fn told(db: &SqliteDb, told: &[(String, u64)]) -> Result<()> {
    if !told.is_empty() {
        db.execute(
            TOLD_SQL,
            Some(vec![param_text(serde_json::to_string(told)?)]),
        )
        .await?;
    }
    Ok(())
}

const DELAY_SQL: &str = "
    UPDATE _tartan_notify SET attempts = attempts + 1, next_at = delayed.next_at
    FROM (SELECT json_extract(value, '$[0]') AS recipient, json_extract(value, '$[1]') AS next_at
          FROM json_each(?1)) AS delayed
    WHERE _tartan_notify.recipient = delayed.recipient";

/// Has the recipients that could not be told wait until the time beside them.
pub(crate) async fn delay(db: &SqliteDb, delayed: &[(String, i64)]) -> Result<()> {
    if !delayed.is_empty() {
        db.execute(
            DELAY_SQL,
            Some(vec![param_text(serde_json::to_string(delayed)?)]),
        )
        .await?;
    }
    Ok(())
}

const ADVANCE_SQL: &str = "
    INSERT INTO _tartan_deliveries (subscriber, seq)
    SELECT json_extract(value, '$[0]'), json_extract(value, '$[1]') FROM json_each(?1) WHERE true
    ON CONFLICT (subscriber) DO UPDATE SET seq = MAX(seq, excluded.seq)";

/// Records what was delivered to each recipient.
pub(crate) async fn advance(db: &SqliteDb, delivered: &[(String, u64)]) -> Result<()> {
    if !delivered.is_empty() {
        db.execute(
            ADVANCE_SQL,
            Some(vec![param_text(serde_json::to_string(delivered)?)]),
        )
        .await?;
    }
    Ok(())
}

/// The part of a log a recipient receives.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Selection<'a> {
    pub(crate) registrations: &'a [Registration],
    /// The recipient's project; `""` receives the events of every project.
    pub(crate) project: &'a str,
    /// Where an event's data names the project it concerns; empty when none does.
    pub(crate) project_paths: &'a [&'a str],
    /// The first event looked at is the one after this.
    pub(crate) after: u64,
    /// The last event looked at.
    pub(crate) through: u64,
}

/// `pattern` for SQLite's `GLOB`, whose `*` also matches dots: it matches everything the pattern
/// does, and [`EventPattern::matches`] decides. Patterns hold no other character special to it.
fn glob(pattern: &EventPattern) -> String {
    pattern.as_str().replace('>', "*")
}

/// `registrations` as [`select_sql`] reads them: `[pattern, history, listed_at]`.
fn registered(registrations: &[Registration]) -> Result<String> {
    let list: Vec<_> = registrations
        .iter()
        .map(|r| (glob(&r.event), r.history, r.listed_at))
        .collect();
    Ok(serde_json::to_string(&list)?)
}

/// Where [`select_sql`] finds events.
#[derive(Clone, Copy, Debug)]
enum Search<'a> {
    /// In the log. With JSON paths, each event concerns the project that its data has at the first
    /// of them it has.
    Log(&'a [&'a str]),
    /// In the log's index.
    Index,
}

/// What does not fit in one answer is counted, not read: the last column says how many events
/// were found, and those that begin past [`READ_BYTES`] are left out.
fn select_sql(search: Search<'_>) -> String {
    let (table, bytes, project) = match search {
        Search::Log([]) => ("_tartan_events", "octet_length(data)", "NULL".to_owned()),
        Search::Log(paths) => (
            "_tartan_events",
            "octet_length(data)",
            project_sql("data", paths),
        ),
        Search::Index => ("_tartan_event_index", "bytes", "project".to_owned()),
    };
    // `json_each` has a column `type` of its own.
    format!(
        "WITH found AS (
             SELECT seq, {bytes} AS bytes FROM {table} AS log
             WHERE seq > ?1 AND seq <= ?2
               AND EXISTS (
                   SELECT 1 FROM json_each(?3)
                   WHERE log.type GLOB json_extract(value, '$[0]')
                     AND (json_extract(value, '$[1]') OR at_ms > json_extract(value, '$[2]')))
               AND (?4 IS NULL OR COALESCE({project}, ?4) = ?4)
             ORDER BY seq LIMIT ?5),
         placed AS (
             SELECT seq, SUM(bytes) OVER (ORDER BY seq) - bytes AS begins, COUNT(*) OVER () AS found
             FROM found)
         SELECT seq, id, type, at_ms, data, traceparent, tracestate, found
         FROM placed JOIN _tartan_events USING (seq)
         WHERE begins <= {READ_BYTES} ORDER BY seq",
    )
}

/// The first events that `selection` names, oldest first, at most `limit` of them, and the last
/// event looked at: `selection.through` when there are no more. It may find none and still not be
/// at the end. A wildcard may select an event that the registration does not name.
pub(crate) async fn select(
    db: &SqliteDb,
    source: &str,
    selection: Selection<'_>,
    limit: u32,
) -> Result<(Vec<Envelope>, u64)> {
    let project = Some(selection.project.to_owned()).filter(|project| !project.is_empty());
    let (search, step) = if project.is_none() || selection.project_paths.is_empty() {
        (Search::Log(&[]), STEP)
    } else if indexed_after(db, selection.after).await? {
        (Search::Index, STEP)
    } else {
        (Search::Log(selection.project_paths), UNINDEXED_STEP)
    };
    let end = selection
        .through
        .min(selection.after.saturating_add(step.into()));
    let result = db
        .query(
            &select_sql(search),
            Some(vec![
                param_integer(i64::try_from(selection.after)?),
                param_integer(i64::try_from(end)?),
                param_text(registered(selection.registrations)?),
                param_optional_text(project),
                param_integer(i64::from(limit)),
            ]),
        )
        .await?;
    let events = envelopes(&result.rows, source)?;
    let found = match result.rows.first() {
        Some(row) => usize::try_from(integer(row, 7)?)?,
        None => 0,
    };
    let more = events.len() < found || found >= limit as usize;
    let scanned = match events.last() {
        Some(last) if more => last.seq,
        _ => end,
    };
    Ok((events, scanned))
}

/// Whether every event after `seq` is in the log's index.
async fn indexed_after(db: &SqliteDb, seq: u64) -> Result<bool> {
    let result = db
        .query("SELECT MIN(seq) FROM _tartan_event_index", None)
        .await?;
    let first = match result.rows.first() {
        Some(row) => optional_integer(row, 0)?,
        None => None,
    };
    Ok(first.is_some_and(|first| u64::try_from(first).is_ok_and(|first| first <= seq + 1)))
}

/// The newest event of the log; 0 when it is empty.
pub(crate) async fn end(db: &SqliteDb) -> Result<u64> {
    let result = db
        .query("SELECT MAX(seq) FROM _tartan_events", None)
        .await?;
    let end = match result.rows.first() {
        Some(row) => optional_integer(row, 0)?,
        None => None,
    };
    Ok(u64::try_from(end.unwrap_or_default())?)
}

#[cfg(test)]
mod tests {
    use rusqlite::{Connection, params};

    use super::*;
    use crate::event_log::{EVENT_LOG_SCHEMA, index_sql};

    const PATHS: &[&str] = &["$.run.project_name", "$.project_name"];

    /// A log of `(type, data)`, numbered from 1 and recorded at 10, 20, 30 and so on.
    fn log(events: &[(&str, &str)]) -> Connection {
        let db = Connection::open_in_memory().expect("a database");
        db.execute_batch(EVENT_LOG_SCHEMA).expect("the schema");
        for statement in index_sql(PATHS) {
            db.execute(&statement, []).expect("the schema");
        }
        for (kind, data) in events {
            record(&db, kind, data);
        }
        db
    }

    fn record(db: &Connection, kind: &str, data: &str) {
        db.execute(
            "INSERT INTO _tartan_events (id, type, at_ms, data)
             SELECT COUNT(*), ?, (COUNT(*) + 1) * 10, ? FROM _tartan_events",
            params![kind, data],
        )
        .expect("an event");
    }

    /// What is pending; an empty type stands for everyone.
    fn pending(db: &Connection, indexed: bool) -> Vec<(String, Option<String>, i64)> {
        db.prepare(&format!("{} ORDER BY 3", pending_sql(indexed)))
            .expect("prepares")
            .query_map([], |row| {
                Ok((
                    row.get::<_, Option<_>>(0)?.unwrap_or_default(),
                    row.get(1)?,
                    row.get(2)?,
                ))
            })
            .expect("runs")
            .collect::<Result<_, _>>()
            .expect("rows")
    }

    fn note(db: &Connection, recipients: &[&str], through: u64) {
        let wanted: Vec<_> = recipients
            .iter()
            .chain([&ROUTED])
            .map(|recipient| Wanted {
                recipient: (*recipient).to_owned(),
                pool: None,
                revision: 1,
            })
            .collect();
        let wanted = serde_json::to_string(&wanted).expect("json");
        db.execute(NOTE_SQL, params![wanted, through])
            .expect("notes");
    }

    fn run(db: &Connection, sql: &str, rows: &[(&str, u64)]) {
        let rows = serde_json::to_string(rows).expect("json");
        db.execute(sql, [rows]).expect("runs");
    }

    /// The recipients waiting, with `through`, `attempts`, `next_at` and `delivered`.
    fn waiting(db: &Connection) -> Vec<(String, i64, i64, i64, i64)> {
        db.prepare(&waiting_sql())
            .expect("prepares")
            .query_map([], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                ))
            })
            .expect("runs")
            .collect::<Result<_, _>>()
            .expect("rows")
    }

    fn registration(event: &str, listed_at: Option<i64>) -> Registration {
        Registration {
            event: event.parse().expect("a pattern"),
            history: listed_at.is_none(),
            listed_at: listed_at.unwrap_or_default(),
        }
    }

    fn found(
        db: &Connection,
        search: Search<'_>,
        registrations: &[Registration],
        project: Option<&str>,
    ) -> Vec<i64> {
        let registrations = registered(registrations).expect("json");
        db.prepare(&select_sql(search))
            .expect("prepares")
            .query_map(params![0, 100, registrations, project, 100], |row| {
                row.get(0)
            })
            .expect("runs")
            .collect::<Result<_, _>>()
            .expect("rows")
    }

    /// What a search of the log finds, and one of its index.
    fn select(db: &Connection, registrations: &[Registration], project: Option<&str>) -> Vec<i64> {
        let events = found(db, Search::Log(PATHS), registrations, project);
        assert_eq!(events, found(db, Search::Index, registrations, project));
        events
    }

    #[test]
    fn only_what_was_recorded_since_the_last_lookup_is_pending() {
        let db = log(&[("ref.updated", "{}"), ("config.applied", "{}")]);
        assert_eq!(pending(&db, false).len(), 2, "the whole log, at first");
        note(&db, &[], 2);
        assert_eq!(pending(&db, false), []);
        record(&db, "ref.updated", "{}");
        assert_eq!(pending(&db, false), [("ref.updated".to_owned(), None, 3)]);
    }

    #[test]
    fn a_long_log_is_looked_up_in_steps() {
        let step = i64::from(STEP);
        let db = log(&vec![("a", "{}"); STEP as usize + 50]);
        assert_eq!(pending(&db, true), [("a".to_owned(), None, step)]);
        note(&db, &[], STEP.into());
        assert_eq!(pending(&db, true), [("a".to_owned(), None, step + 50)]);
    }

    #[test]
    fn an_event_recorded_before_its_log_had_an_index_may_concern_any_project() {
        let run = r#"{"run":{"project_name":"web"}}"#;
        let db = log(&[("ci.run.updated", run), ("ci.run.updated", run)]);
        db.execute("DELETE FROM _tartan_event_index WHERE seq = 1", [])
            .expect("runs");
        let kind = "ci.run.updated".to_owned();
        assert_eq!(
            pending(&db, true),
            [(kind.clone(), None, 1), (kind, Some("web".to_owned()), 2)]
        );
        let any = [registration(">", None)];
        assert_eq!(found(&db, Search::Log(PATHS), &any, Some("web")), [1, 2]);
        assert_eq!(found(&db, Search::Log(PATHS), &any, Some("api")), [0; 0]);
    }

    #[test]
    fn only_the_events_that_fit_in_an_answer_are_read() {
        let large = format!(r#"{{"pad":"{}"}}"#, "x".repeat(READ_BYTES * 2 / 3));
        let db = log(&[("a", &large), ("a", &large), ("a", &large)]);
        // The second is cut off by `envelopes`, which then knows that there are more.
        assert_eq!(select(&db, &[registration("a", None)], None), [1, 2]);
        let huge = format!(r#"{{"pad":"{}"}}"#, "x".repeat(READ_BYTES * 2));
        let db = log(&[("a", &huge), ("a", "{}")]);
        assert_eq!(select(&db, &[registration("a", None)], None), [1]);
    }

    #[test]
    fn everyone_goes_on_from_the_place_they_had_in_a_log_nobody_looked_up() {
        let db = log(&[("a", "{}"), ("b", "{}"), ("c", "{}")]);
        run(&db, ADVANCE_SQL, &[("_inbox", 3), ("installation:a", 1)]);
        assert_eq!(pending(&db, false), [(String::new(), None, 3)]);
        note(&db, &["installation:a"], 3);
        assert_eq!(waiting(&db), [("installation:a".to_owned(), 3, 0, 0, 1)]);
        assert_eq!(pending(&db, false), []);
        record(&db, "d", "{}");
        assert_eq!(pending(&db, false), [("d".to_owned(), None, 4)]);
    }

    #[test]
    fn pending_events_name_the_project_they_concern() {
        let db = log(&[
            ("ci.run.updated", r#"{"run":{"project_name":"web"}}"#),
            ("ci.run.updated", r#"{"run":{"project_name":"web"}}"#),
            ("ci.check.updated", r#"{"project_name":"api"}"#),
            ("ci.attempt.events", r#"{"attempt_id":"a"}"#),
        ]);
        assert_eq!(
            pending(&db, true),
            [
                ("ci.run.updated".to_owned(), Some("web".to_owned()), 2),
                ("ci.check.updated".to_owned(), Some("api".to_owned()), 3),
                ("ci.attempt.events".to_owned(), None, 4),
            ]
        );
    }

    #[test]
    fn a_lookup_names_types_alone_when_there_are_too_many_projects() {
        let kind = |project: Option<String>| RecordedKind {
            kind: "ci.run.updated".to_owned(),
            project,
        };
        let few = vec![kind(Some("web".to_owned()))];
        assert_eq!(bounded(few.clone()), few);
        let many = (0..=KINDS_MAX).map(|n| kind(Some(n.to_string()))).collect();
        assert_eq!(bounded(many), [kind(None)]);
    }

    #[test]
    fn a_recipient_waits_in_one_row_until_it_was_told_of_everything() {
        let db = log(&[]);
        run(&db, ADVANCE_SQL, &[("audit", 2)]);
        note(&db, &["audit", "installation:a"], 4);
        let row =
            |recipient: &str, through, delivered| (recipient.to_owned(), through, 0, 0, delivered);
        assert_eq!(
            waiting(&db),
            [row("audit", 4, 2), row("installation:a", 4, 0)]
        );
        // Newer events arrive while it is being told of the ones up to 4.
        note(&db, &["installation:a"], 6);
        run(&db, TOLD_SQL, &[("audit", 4), ("installation:a", 4)]);
        assert_eq!(waiting(&db), [row("installation:a", 6, 0)]);
        run(&db, TOLD_SQL, &[("installation:a", 6)]);
        assert_eq!(waiting(&db), []);
        assert_eq!(pending(&db, false), [], "the source keeps its own row");
    }

    #[test]
    fn a_recipient_that_failed_waits_longer_and_newer_events_do_not_hurry_it() {
        let db = log(&[]);
        note(&db, &["installation:a", "installation:b"], 1);
        run(&db, DELAY_SQL, &[("installation:a", 5000)]);
        note(&db, &["installation:a"], 2);
        assert_eq!(
            waiting(&db),
            [
                ("installation:b".to_owned(), 1, 0, 0, 0),
                ("installation:a".to_owned(), 2, 1, 5000, 0),
            ]
        );
    }

    #[test]
    fn an_installation_goes_on_from_the_earliest_of_its_old_places() {
        let db = log(&[]);
        run(
            &db,
            ADVANCE_SQL,
            &[
                ("installation:a:ref.>", 7),
                ("installation:a:config.*", 5),
                ("installation:ab", 1),
            ],
        );
        note(&db, &["installation:a"], 9);
        assert_eq!(waiting(&db)[0].4, 5);
    }

    #[test]
    fn a_place_only_moves_forward() {
        let db = log(&[]);
        run(&db, ADVANCE_SQL, &[("audit", 4)]);
        run(&db, ADVANCE_SQL, &[("audit", 3)]);
        note(&db, &["audit"], 9);
        assert_eq!(waiting(&db)[0].4, 4);
    }

    #[test]
    fn a_subscriber_is_new_until_the_source_noted_or_delivered_to_it() {
        let db = log(&[]);
        note(&db, &["audit"], 3);
        run(&db, ADVANCE_SQL, &[("old", 3)]);
        let mut query = db.prepare(&newcomers_sql()).expect("valid SQL");
        let new: Vec<(String, i64)> = query
            .query_map([r#"["audit", "old", "new"]"#], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .expect("newcomers")
            .collect::<Result<_, _>>()
            .expect("rows");
        assert_eq!(new, [("new".to_owned(), 3)]);
    }

    #[test]
    fn a_subscriber_is_done_once_it_has_everything_and_then_starts_anew() {
        let db = log(&[]);
        note(&db, &["audit"], 3);
        run(&db, DELAY_SQL, &[("audit", 5000)]);
        run(&db, ADVANCE_SQL, &[("audit", 3)]);
        assert_eq!(waiting(&db), []);
        note(&db, &["audit"], 4);
        assert_eq!(waiting(&db), [("audit".to_owned(), 4, 0, 0, 3)]);
    }

    #[test]
    fn a_recipient_reads_only_what_it_registered_for() {
        let db = log(&[
            ("ci.run.updated", r#"{"run":{"project_name":"web"}}"#),
            ("ci.run.created", r#"{"project_name":"web"}"#),
            ("ci.run.updated", r#"{"run":{"project_name":"api"}}"#),
            ("ci.attempt.events", r#"{"attempt_id":"a"}"#),
            ("ci.run.updated", r#"{"run":{"project_name":"web"}}"#),
        ]);
        let runs = registration("ci.run.updated", None);
        let logs = registration("ci.attempt.events", None);
        let build = [runs.clone(), logs.clone()];
        assert_eq!(select(&db, &build, Some("web")), [1, 4, 5]);
        assert_eq!(select(&db, &build, None), [1, 3, 4, 5]);
        assert_eq!(select(&db, &[registration(">", None)], None).len(), 5);
        assert_eq!(select(&db, &[registration("ref.>", None)], None), [0; 0]);
        assert_eq!(select(&db, &[], None), [0; 0]);
        // Without history, only what was recorded after it registered.
        let since = [registration("ci.run.updated", Some(30)), logs];
        assert_eq!(select(&db, &since, None), [4, 5]);
    }
}
