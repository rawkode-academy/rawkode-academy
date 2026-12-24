//! Scheduled runs that fail, reported as events for whoever wants to act on them, such as Issues.
//! Only with the setting `scheduleIssues`. An event names the pipeline, the outcome and the run,
//! and has nothing that the run printed.

use tartan_ext::serde_json::json;
use tartan_ext::sql::{self, params};
use tartan_ext::{EntityRef, Error, Event, effects, host};

use crate::run::{Outcome, Run, RunRecord, status};

/// Runs that ended longer ago than this are history, not news: an installation gets the runs from
/// before it was installed too.
const NEWS_MS: u64 = 24 * 60 * 60 * 1000;

/// The outcome of a scheduled run that the forge refused to start.
const NOT_STARTED: &str = "not_started";

fn wanted() -> bool {
    host::config()["scheduleIssues"] == true
}

/// One report about a pipeline.
struct Report<'a> {
    project: &'a str,
    pipeline: &'a str,
    outcome: &'a str,
    at_ms: i64,
    run: Option<&'a RunRecord>,
}

fn emit(name: &str, report: &Report<'_>) -> Result<(), Error> {
    let run_id = report.run.map(|run| run.run_id.as_str());
    effects::emit(
        name,
        run_id
            .map(|id| EntityRef {
                kind: "run".into(),
                id: id.to_owned(),
            })
            .as_ref(),
        &json!({
            "project": report.project,
            "pipeline": report.pipeline,
            "outcome": report.outcome,
            "at_ms": report.at_ms,
            "run_id": run_id,
        }),
    )
}

fn failed(report: &Report<'_>) -> Result<(), Error> {
    sql::execute(
        "INSERT INTO failing_schedules (project, pipeline, ref_name) VALUES (?, ?, ?)
         ON CONFLICT (project, pipeline) DO UPDATE
           SET ref_name = coalesce(excluded.ref_name, failing_schedules.ref_name)",
        &params![
            report.project,
            report.pipeline,
            report.run.map(|run| run.ref_name.as_str())
        ],
    )?;
    emit("schedule.failed", report)
}

/// Whether `run` has ended, and hadn't when the ledger last reported it.
fn just_ended(event: &Event, run: &RunRecord) -> Result<bool, Error> {
    if status(&run.state).active {
        return Ok(false);
    }
    let known = sql::first(
        "SELECT seq, state, json_extract(snapshot, '$.run.latest_attempt') AS attempt
         FROM builds WHERE run_id = ?",
        &params![&run.run_id],
    )?;
    Ok(known.is_none_or(|row| {
        let newer = i64::try_from(event.seq).unwrap_or(i64::MAX) > row.int("seq").unwrap_or(-1);
        let same = row.text("state") == Some(run.state.as_str())
            && row.int("attempt") == Some(i64::from(run.latest_attempt));
        newer && !same
    }))
}

/// Reports a run that has just ended, if a schedule's or one that follows a failed schedule.
/// Called before the run is stored.
pub fn on_run(event: &Event, snapshot: &Run) -> Result<(), Error> {
    let run = &snapshot.run;
    let old = event.time_ms.saturating_add(NEWS_MS) < host::now_ms();
    if old || !wanted() || !just_ended(event, run)? {
        return Ok(());
    }
    let report = Report {
        project: &run.project_name,
        pipeline: &run.pipeline_name,
        outcome: &run.state,
        at_ms: run.updated_at_ms,
        run: Some(run),
    };
    let passed = Outcome::Passed
        .states()
        .is_some_and(|states| states.contains(&run.state.as_str()));
    if !passed {
        return match run.trigger() {
            "schedule" => failed(&report),
            _ => Ok(()),
        };
    }
    // The forge starts what has an origin on the default branch. A failed start has no run that
    // says which one that is, so the last such run of any pipeline does.
    let fixed = sql::execute(
        "DELETE FROM failing_schedules WHERE project = ?1 AND pipeline = ?2
           AND (?3 OR ?4 = coalesce(ref_name, (SELECT ref_name FROM builds
             WHERE json_extract(snapshot, '$.run.origin') IS NOT NULL ORDER BY n DESC LIMIT 1)))",
        &params![
            &run.project_name,
            &run.pipeline_name,
            i64::from(run.origin.is_some()),
            &run.ref_name
        ],
    )?;
    if fixed == 0 {
        return Ok(());
    }
    emit("schedule.passed", &report)
}

/// Reports a scheduled start, named by its `job`, that gave no run.
pub fn not_started(job: &str) -> Result<(), Error> {
    if !wanted() {
        return Ok(());
    }
    let start = sql::first(
        "SELECT project, pipeline, at_ms FROM starts WHERE job = ? AND started_by IS NULL",
        &params![job],
    )?;
    let Some(start) = start else {
        return Ok(());
    };
    failed(&Report {
        project: start.text("project").unwrap_or_default(),
        pipeline: start.text("pipeline").unwrap_or_default(),
        outcome: NOT_STARTED,
        at_ms: start.int("at_ms").unwrap_or_default(),
        run: None,
    })
}
