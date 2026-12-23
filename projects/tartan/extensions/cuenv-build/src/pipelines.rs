//! The pipelines the default branch declares: starting them when their schedule comes round or a
//! person asks, and the page that shows them.
//!
//! One timer covers every schedule and is set for the first that is due. A time that passed while
//! nothing ran starts its pipeline once, late.

use tartan_ext::builds::{self, Pipeline, StartRequest};
use tartan_ext::serde_json::{self, Value, json};
use tartan_ext::sql::{self, Row, params};
use tartan_ext::ui::{self, Tone};
use tartan_ext::{Error, Event, SlotContext, context, effects, host, may, parse_json};

use crate::{cron, installed_project};

/// The timer for the schedules.
pub const TIMER: &str = "schedules";
/// How long a schedule may be overdue before a new timer is set for it.
const LATE_MS: i64 = 10 * 60 * 1000;

fn now_ms() -> i64 {
    i64::try_from(host::now_ms()).unwrap_or(i64::MAX)
}

/// Reads the schedules again. One that is unchanged keeps the time it is due.
pub fn read_schedules() -> Result<(), Error> {
    let now = now_ms();
    let mut known = Vec::new();
    for pipeline in builds::pipelines()?
        .into_iter()
        .filter(|pipeline| !pipeline.schedules.is_empty())
    {
        let crons = json!(pipeline.schedules).to_string();
        let (next, problem) = match cron::next(&pipeline.schedules, now) {
            Ok(Some(next)) => (Some(next), None),
            Ok(None) => (None, Some("its schedule never comes round".to_owned())),
            Err(problem) => (None, Some(problem)),
        };
        sql::execute(
            "INSERT INTO schedules (project, pipeline, crons, next_ms, problem)
             VALUES (?, ?, ?, ?, ?)
             ON CONFLICT (project, pipeline) DO UPDATE SET crons = excluded.crons,
               next_ms = excluded.next_ms, problem = excluded.problem
             WHERE excluded.crons <> schedules.crons",
            &params![&pipeline.project, &pipeline.name, crons, next, problem],
        )?;
        known.push(json!([pipeline.project, pipeline.name]).to_string());
    }
    sql::execute(
        "DELETE FROM schedules
         WHERE json_array(project, pipeline) NOT IN (SELECT value FROM json_each(?))",
        &params![json!(known).to_string()],
    )?;
    sql::execute(
        "INSERT INTO schedules_read (id, at_ms) VALUES (1, ?)
         ON CONFLICT (id) DO UPDATE SET at_ms = excluded.at_ms",
        &params![now],
    )?;
    set_timer()
}

/// Sets the timer for the first schedule that is due, if there is one.
fn set_timer() -> Result<(), Error> {
    let first = sql::first("SELECT min(next_ms) AS next FROM schedules", &[])?;
    if let Some(next) = first.and_then(|row| row.int("next")) {
        effects::set_timer(TIMER, u64::try_from(next).unwrap_or_default());
    }
    Ok(())
}

/// Reads the schedules if that was never done, such as after an update of the extension, and sets
/// a new timer if the last one was lost.
pub fn keep_schedules() -> Result<(), Error> {
    if sql::first("SELECT 1 AS found FROM schedules_read", &[])?.is_none() {
        return read_schedules();
    }
    let overdue = sql::first(
        "SELECT 1 AS found FROM schedules WHERE next_ms < ?",
        &params![now_ms() - LATE_MS],
    )?;
    match overdue {
        Some(_) => set_timer(),
        None => Ok(()),
    }
}

/// Starts what is due.
pub fn on_timer() -> Result<(), Error> {
    let now = now_ms();
    for row in sql::query(
        "SELECT project, pipeline, crons, next_ms FROM schedules WHERE next_ms <= ?
         ORDER BY next_ms, project, pipeline",
        &params![now],
    )? {
        let (project, pipeline) = names(&row);
        let due = row.int("next_ms").unwrap_or_default();
        let crons: Vec<String> =
            serde_json::from_str(row.text("crons").unwrap_or_default()).unwrap_or_default();
        sql::execute(
            "UPDATE schedules SET next_ms = ? WHERE project = ? AND pipeline = ?",
            &params![cron::next(&crons, now).ok().flatten(), project, pipeline],
        )?;
        // The job names the time that is due, so that two installations of this extension, on a
        // project and on its repository, start one run.
        start(&Start {
            project,
            pipeline,
            by: None,
            at_ms: due,
        })?;
    }
    set_timer()
}

fn names(row: &Row) -> (&str, &str) {
    (
        row.text("project").unwrap_or_default(),
        row.text("pipeline").unwrap_or_default(),
    )
}

/// A pipeline to start now.
struct Start<'a> {
    project: &'a str,
    pipeline: &'a str,
    by: Option<&'a str>,
    at_ms: i64,
}

fn start(start: &Start<'_>) -> Result<(), Error> {
    let job = format!("{}/{}@{}", start.project, start.pipeline, start.at_ms);
    builds::start(&StartRequest {
        job: job.clone(),
        project: start.project.to_owned(),
        pipeline: start.pipeline.to_owned(),
    })?;
    sql::execute(
        "INSERT INTO starts (project, pipeline, job, started_by, at_ms) VALUES (?, ?, ?, ?, ?)
         ON CONFLICT (project, pipeline) DO UPDATE SET job = excluded.job,
           started_by = excluded.started_by, at_ms = excluded.at_ms, run_id = NULL, problem = NULL",
        &params![start.project, start.pipeline, job, start.by, start.at_ms],
    )?;
    Ok(())
}

/// Starts a pipeline for the person behind `ctx`, and answers its project and name.
pub fn start_for(ctx: &SlotContext, args: &Value) -> Result<(String, String), Error> {
    let (account, _) = context::attribution(ctx.viewer.as_ref())?;
    let installed = installed_project(ctx);
    let project = args["project"]
        .as_str()
        .or(installed.as_deref())
        .ok_or_else(|| Error::invalid("project required"))?;
    let pipeline = args["pipeline"]
        .as_str()
        .ok_or_else(|| Error::invalid("pipeline required"))?;
    let found = builds::pipelines()?
        .into_iter()
        .find(|p| p.project == project && p.name == pipeline)
        .ok_or_else(|| Error::not_found(format!("pipeline {project}/{pipeline}")))?;
    if !found.manual {
        return Err(Error::invalid(format!(
            "{project}/{pipeline} can't be started by hand: its `when` has no `manual`"
        )));
    }
    start(&Start {
        project,
        pipeline,
        by: Some(account),
        at_ms: now_ms(),
    })?;
    Ok((found.project, found.name))
}

/// Keeps what came of a start.
pub fn on_started(event: &Event) -> Result<(), Error> {
    let data = parse_json(&event.data)?;
    sql::execute(
        "UPDATE starts SET run_id = ?, problem = ? WHERE job = ?",
        &params![
            data["runId"].as_str(),
            data["message"].as_str(),
            data["job"].as_str()
        ],
    )?;
    Ok(())
}

/// One pipeline as the page and the tool show it.
struct Listed {
    pipeline: Pipeline,
    next_ms: Option<i64>,
    problem: Option<String>,
    last: Option<Row>,
}

fn listed() -> Result<Vec<Listed>, Error> {
    builds::pipelines()?
        .into_iter()
        .map(|pipeline| {
            let key = params![&pipeline.project, &pipeline.name];
            let schedule = sql::first(
                "SELECT next_ms, problem FROM schedules WHERE project = ? AND pipeline = ?",
                &key,
            )?;
            let last = sql::first(
                "SELECT started_by, at_ms, run_id, problem FROM starts
                 WHERE project = ? AND pipeline = ?",
                &key,
            )?;
            Ok(Listed {
                next_ms: schedule.as_ref().and_then(|row| row.int("next_ms")),
                problem: schedule.and_then(|row| row.text("problem").map(str::to_owned)),
                last,
                pipeline,
            })
        })
        .collect()
}

/// The answer of the `pipelines` tool.
pub fn list() -> Result<Value, Error> {
    let pipelines: Vec<Value> = listed()?
        .iter()
        .map(|item| {
            json!({
                "project": item.pipeline.project,
                "pipeline": item.pipeline.name,
                "schedules": item.pipeline.schedules,
                "manual": item.pipeline.manual,
                "environment": item.pipeline.environment,
                "next_ms": item.next_ms,
                "problem": item.problem,
                "last_start": item.last.as_ref().map(|row| json!({
                    "by": row.text("started_by"),
                    "at_ms": row.int("at_ms"),
                    "run_id": row.text("run_id"),
                    "problem": row.text("problem"),
                })),
            })
        })
        .collect();
    Ok(json!({ "pipelines": pipelines }))
}

/// How a start went: a link to its run, or why there is none.
fn outcome(last: &Row) -> Value {
    let by = match last.text("started_by") {
        Some(account) => ui::person(account),
        None => ui::text_toned("Schedule", Tone::Muted),
    };
    let result = match (last.text("run_id"), last.text("problem")) {
        (Some(run_id), _) => ui::link("Run", run_id),
        (None, Some(problem)) => ui::text_toned(problem, Tone::Danger),
        (None, None) => ui::text_toned("starting", Tone::Muted),
    };
    ui::row(vec![by, result])
}

/// The Pipelines page: when each runs, how its last start went, and a button for those that
/// people may start.
pub fn page(ctx: &SlotContext) -> Result<Value, Error> {
    let mut back = ui::link("All builds", ".");
    back["icon"] = json!("arrow-left");
    let pipelines = listed()?;
    let mut nodes = vec![ui::row(vec![back]), ui::heading("Pipelines", 2)];
    if pipelines.is_empty() {
        nodes.push(ui::empty(
            "No pipelines",
            Some("Pipelines whose cuenv providers include tartan appear here once they are on the default branch."),
        ));
        return Ok(ui::stack(nodes));
    }
    let may_run = may(ctx, "builds.run");
    let rows = pipelines
        .iter()
        .map(|item| {
            let Pipeline {
                project,
                name,
                schedules,
                manual,
                environment,
            } = &item.pipeline;
            let next = match (&item.problem, item.next_ms) {
                (Some(problem), _) => ui::text_toned(problem, Tone::Danger),
                (None, Some(next)) => ui::timeline(vec![ui::Moment {
                    time: u64::try_from(next).unwrap_or_default(),
                    text: schedules.join(", "),
                    ..Default::default()
                }]),
                (None, None) if schedules.is_empty() => ui::text(""),
                (None, None) => ui::text_toned(schedules.join(", "), Tone::Muted),
            };
            let run = if *manual && may_run {
                ui::button(
                    "Run",
                    ui::action(
                        "start",
                        Some(json!({ "project": project, "pipeline": name })),
                        Some(&format!(
                            "Run {project} / {name} on the default branch now?"
                        )),
                    ),
                    None,
                )
            } else {
                ui::text("")
            };
            vec![
                ui::text(format!("{project} / {name}")),
                next,
                ui::text(environment.as_deref().unwrap_or_default()),
                item.last.as_ref().map_or_else(|| ui::text(""), outcome),
                run,
            ]
        })
        .collect();
    nodes.push(ui::table(
        &["Pipeline", "Next run", "Environment", "Last start", ""],
        rows,
    ));
    Ok(ui::stack(nodes))
}
