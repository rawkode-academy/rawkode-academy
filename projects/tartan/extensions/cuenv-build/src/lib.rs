//! Cuenv Build: every cuenv CI run of a repository, as the forge's CI ledger reports it.
//!
//! The ledger appends `ci.run.updated` with the whole run and its attempts after every change,
//! and delivers its history when the installation subscribes, so this keeps one row per run
//! (the newest snapshot) and shows queued, running, failed and passed runs alike.

mod cron;
mod failures;
mod form;
mod pipelines;
mod run;
mod stream;
mod unaffected;
mod unaffected_view;

use serde::Deserialize;
use tartan_ext::serde_json::{self, Value, json};
use tartan_ext::sql::{self, params};
use tartan_ext::ui::{self, QueryColumn, Tone};
use tartan_ext::{
    Error, Event, Extension, GateDecision, Json, SlotContext, context, export, may, parse_json,
    route_param,
};

use run::{Outcome, Run, status};

/// The ledger's source prefix: only the forge's own CI ledger reports runs.
const LEDGER: &str = "ci_ledger:";
const PAGE: i64 = 30;
const OUTCOME_FILTER: &str = "outcome";
const PROJECT_FILTER: &str = "project";

struct CuenvBuild;

fn decode<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, Error> {
    serde_json::from_value(value).map_err(|e| Error::invalid(e.to_string()))
}

/// Whether the caller may see builds. They are for the people who work on the repository, not for
/// every reader, so the manifest opens every slot with `builds.read` only, and the tools and
/// badge check it here too.
fn is_member(ctx: &SlotContext) -> bool {
    may(ctx, "builds.read")
}

/// The cuenv project an installation on a project is limited to.
fn installed_project(ctx: &SlotContext) -> Option<String> {
    let extra = parse_json(ctx.extra.as_deref()?).ok()?;
    extra["project"]["name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn on_run_updated(event: &Event) -> Result<(), Error> {
    if !event.source.starts_with(LEDGER) {
        return Ok(());
    }
    let snapshot: Run = decode(parse_json(&event.data)?)?;
    let r = &snapshot.run;
    failures::on_run(event, &snapshot)?;
    sql::execute(
        "INSERT INTO builds (run_id,seq,state,project_name,pipeline_name,ref_name,head_sha,snapshot)
         VALUES (?,?,?,?,?,?,?,?)
         ON CONFLICT (run_id) DO UPDATE SET seq=excluded.seq,state=excluded.state,
           snapshot=excluded.snapshot
         WHERE excluded.seq > builds.seq",
        &params![
            &r.run_id,
            event.seq,
            &r.state,
            &r.project_name,
            &r.pipeline_name,
            &r.ref_name,
            &r.head_sha,
            serde_json::to_string(&snapshot).map_err(|e| Error::internal(e.to_string()))?
        ],
    )?;
    unaffected::on_run(&snapshot)
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct ListArgs {
    outcome: Option<Outcome>,
    project: Option<String>,
    #[serde(rename = "ref")]
    ref_name: Option<String>,
    sha: Option<String>,
    before: Option<i64>,
    limit: Option<i64>,
}

/// The `WHERE` clause and its parameters for `args`, within `project` when the installation
/// is a project's.
fn filter(args: &ListArgs, project: Option<&str>) -> (String, Vec<sql::Value>) {
    let mut clauses = vec!["1=1".to_owned()];
    let mut values: Vec<sql::Value> = vec![];
    if let Some(states) = args.outcome.and_then(Outcome::states) {
        let marks = vec!["?"; states.len()].join(",");
        clauses.push(format!("state IN ({marks})"));
        values.extend(states.iter().map(|s| sql::Value::from(*s)));
    }
    if let Some(project) = project.or(args.project.as_deref()) {
        clauses.push("project_name = ?".into());
        values.push(project.into());
    }
    if let Some(name) = &args.ref_name {
        clauses.push("ref_name = ?".into());
        values.push(name.into());
    }
    if let Some(sha) = &args.sha {
        clauses.push("head_sha = ?".into());
        values.push(sha.to_ascii_lowercase().into());
    }
    (clauses.join(" AND "), values)
}

fn list(args: &ListArgs, project: Option<&str>) -> Result<(Vec<Value>, Option<i64>), Error> {
    let (clause, mut values) = filter(args, project);
    let limit = args.limit.unwrap_or(PAGE).clamp(1, 100);
    values.push(args.before.unwrap_or(i64::MAX).into());
    values.push((limit + 1).into());
    let rows = sql::query(
        &format!("SELECT n, snapshot FROM builds WHERE {clause} AND n < ? ORDER BY n DESC LIMIT ?"),
        &values,
    )?;
    let mut builds = vec![];
    for row in rows.iter().take(usize::try_from(limit).unwrap_or(0)) {
        let snapshot: Run = serde_json::from_str(row.text("snapshot").unwrap_or_default())
            .map_err(|e| Error::internal(e.to_string()))?;
        builds.push(snapshot.row(row.int("n").unwrap_or_default()));
    }
    let next = (rows.len() > usize::try_from(limit).unwrap_or(0))
        .then(|| builds.last().and_then(|b| b["n"].as_i64()))
        .flatten();
    Ok((builds, next))
}

fn count(outcome: Outcome, project: Option<&str>) -> Result<i64, Error> {
    let args = ListArgs {
        outcome: Some(outcome),
        ..ListArgs::default()
    };
    let (clause, values) = filter(&args, project);
    Ok(sql::first(
        &format!("SELECT COUNT(*) AS c FROM builds WHERE {clause}"),
        &values,
    )?
    .and_then(|row| row.int("c"))
    .unwrap_or_default())
}

/// The cuenv projects with builds, and how many each has: a monorepo's, for the repository's
/// own Builds tab to narrow to one.
fn projects() -> Result<Vec<(String, i64)>, Error> {
    let rows = sql::query(
        "SELECT project_name, COUNT(*) AS c FROM builds GROUP BY project_name ORDER BY project_name",
        &[],
    )?;
    Ok(rows
        .iter()
        .map(|row| {
            (
                row.text("project_name").unwrap_or_default().to_owned(),
                row.int("c").unwrap_or_default(),
            )
        })
        .collect())
}

fn read(run_id: &str, project: Option<&str>) -> Result<Run, Error> {
    let row = sql::first(
        "SELECT snapshot FROM builds WHERE run_id = ? AND (? IS NULL OR project_name = ?)",
        &params![run_id, project, project],
    )?
    .ok_or_else(|| Error::not_found("build"))?;
    serde_json::from_str(row.text("snapshot").unwrap_or_default())
        .map_err(|e| Error::internal(e.to_string()))
}

const OUTCOMES: [(&str, &str); 4] = [
    ("all", "All"),
    ("active", "In progress"),
    ("failed", "Failed"),
    ("passed", "Passed"),
];

fn columns() -> [QueryColumn<'static>; 5] {
    [
        QueryColumn {
            key: "state",
            title: "Status",
            kind: Some("icon"),
            tones: run::TONES,
            icons: run::ICONS,
            ..Default::default()
        },
        QueryColumn {
            key: "title",
            title: "Build",
            ..Default::default()
        },
        QueryColumn {
            key: "status",
            title: "Outcome",
            kind: Some("badge"),
            tones: run::LABEL_TONES,
            ..Default::default()
        },
        QueryColumn {
            key: "created_at_ms",
            title: "Queued",
            kind: Some("date"),
            ..Default::default()
        },
        QueryColumn {
            key: "detail",
            title: "Detail",
            ..Default::default()
        },
    ]
}

/// The Builds tab: outcomes with counts, then the runs newest first, a page at a time. An
/// installation on a cuenv project shows that project's builds; the repository's own shows
/// every project's, with a project filter once there is more than one (a monorepo).
fn builds_doc(ctx: &SlotContext, props: &Value) -> Result<Value, Error> {
    let installed = installed_project(ctx);
    let outcome = props[OUTCOME_FILTER]
        .as_str()
        .and_then(|s| decode::<Outcome>(json!(s)).ok())
        .unwrap_or(Outcome::All);
    let projects = match installed {
        Some(_) => Vec::new(),
        None => projects()?,
    };
    let chosen = installed.clone().or_else(|| {
        props[PROJECT_FILTER]
            .as_str()
            .filter(|name| projects.iter().any(|(p, _)| p == name))
            .map(str::to_owned)
    });
    let project = chosen.as_deref();
    let counts = [
        count(Outcome::All, project)?,
        count(Outcome::Active, project)?,
        count(Outcome::Failed, project)?,
        count(Outcome::Passed, project)?,
    ];
    if counts[0] == 0 && projects.is_empty() {
        return Ok(ui::empty(
            "No builds yet",
            Some(match installed {
                Some(_) => {
                    "Runs of this project's Tartan pipelines appear here once a push or a dispatch queues them."
                }
                None => {
                    "Runs of this repository's Tartan pipelines appear here once a push or a dispatch queues them."
                }
            }),
        ));
    }
    let mut filters = vec![ui::Filter {
        name: OUTCOME_FILTER,
        label: Some("Outcome"),
        kind: "select",
        options: &OUTCOMES,
        counts: &counts,
        value: Some(json!(outcome.as_str())),
        variant: Some("segmented"),
        ..Default::default()
    }];
    let project_options: Vec<(&str, &str)> = std::iter::once(("", "All projects"))
        .chain(projects.iter().map(|(p, _)| (p.as_str(), p.as_str())))
        .collect();
    let project_counts: Vec<i64> = std::iter::once(projects.iter().map(|(_, c)| c).sum())
        .chain(projects.iter().map(|(_, c)| *c))
        .collect();
    if projects.len() > 1 {
        filters.push(ui::Filter {
            name: PROJECT_FILTER,
            label: Some("Project"),
            kind: "select",
            options: &project_options,
            counts: &project_counts,
            value: Some(json!(project.unwrap_or_default())),
            ..Default::default()
        });
    }
    let bar = ui::filter_bar_with(&filters, true, Vec::new());
    let mut args = json!({ "outcome": outcome.as_str(), "limit": PAGE });
    if installed.is_none()
        && let Some(project) = project
    {
        args["project"] = json!(project);
    }
    let mut list = ui::query_list(
        "list",
        args,
        "builds",
        &columns(),
        Some("{run_id}"),
        Some(("before", "nextBefore")),
    );
    list["empty"] = json!("No builds with this outcome.");
    let mut links = vec![ui::link("Pipelines", "pipelines")];
    if !unaffected::named().is_empty() {
        links.push(ui::link("Runs with nothing to do", unaffected_view::ROUTE));
    }
    Ok(ui::stack(vec![ui::row(links), bar, list]))
}

/// One build: what ran, its attempts as a timeline with why each failed, and what cuenv
/// reported of the newest attempt: the task graph with each task's state, cache result and
/// time, the context it ran in and the projects it skipped.
fn build_doc(ctx: &SlotContext, run_id: &str) -> Result<Value, Error> {
    let snapshot = read(run_id, installed_project(ctx).as_deref())?;
    let r = &snapshot.run;
    let state = status(&r.state);
    let mut back = ui::link("All builds", ".");
    back["icon"] = json!("arrow-left");
    let commit = match context::base_path(ctx, false) {
        Some(base) => ui::link(
            &r.head_sha[..r.head_sha.len().min(12)],
            format!("{base}/change/{}", r.head_sha),
        ),
        None => ui::mono(&r.head_sha),
    };
    let trigger = match (r.trigger(), &r.requested_by) {
        ("schedule", _) => ui::text("Schedule"),
        ("manual", Some(who)) => ui::row(vec![ui::text("Dispatched by"), ui::person(who)]),
        ("manual", None) => ui::text("Dispatched by hand"),
        _ => ui::text("Push"),
    };
    let mut facts = vec![
        ("Ref".to_owned(), ui::mono(run::short_ref(&r.ref_name))),
        ("Commit".to_owned(), commit),
        ("Trigger".to_owned(), trigger),
        (
            "Took".to_owned(),
            ui::text(run::duration_ms(r.updated_at_ms - r.created_at_ms)),
        ),
        (
            "Project root".to_owned(),
            ui::mono(if r.project_root.is_empty() {
                "/"
            } else {
                &r.project_root
            }),
        ),
        ("Runner image".to_owned(), ui::mono(&r.runner_image)),
        ("cuenv".to_owned(), ui::mono(&r.cuenv_pin)),
        (
            "Deadline".to_owned(),
            ui::text(format!("{} minutes", r.deadline_secs / 60)),
        ),
        ("Run".to_owned(), ui::mono(&r.run_id)),
    ];
    if !r.inputs.is_empty() {
        let inputs = r
            .inputs
            .iter()
            .map(|(name, value)| (name.clone(), ui::mono(value)))
            .collect();
        facts.insert(3, ("Inputs".to_owned(), ui::kv(inputs)));
    }
    if state.active {
        facts.retain(|(name, _)| name != "Took");
    }
    let mut nodes = vec![
        ui::row(vec![back]),
        ui::row(vec![
            ui::heading(&format!("{} / {}", r.project_name, r.pipeline_name), 2),
            ui::badge(state.label, state.tone),
        ]),
        ui::kv(facts),
        ui::heading("Attempts", 3),
    ];
    if snapshot.attempts.is_empty() {
        nodes.push(ui::text_toned("No attempt yet.", Tone::Muted));
    } else {
        nodes.push(ui::timeline(snapshot.moments()));
    }
    nodes.extend(unaffected_view::of_run(ctx, &snapshot));
    if let Some(stream) = stream::newest(run_id)? {
        nodes.extend(tasks_nodes(run_id, &stream, state.active));
    }
    Ok(ui::stack(nodes))
}

fn tally(tasks: &[stream::Task], states: &[&str]) -> f64 {
    tasks
        .iter()
        .filter(|t| states.contains(&t.state.as_str()))
        .count() as f64
}

/// The tasks cuenv planned for an attempt and how each went, as it reported them.
fn tasks_nodes(run_id: &str, stream: &stream::Stream, active: bool) -> Vec<Value> {
    let tasks = &stream.tasks;
    let mut nodes = vec![ui::heading(
        &format!("Tasks of attempt {}", stream.attempt_number),
        3,
    )];
    nodes.push(ui::row(vec![
        ui::stat("Tasks", tasks.len() as f64),
        ui::stat("Passed", tally(tasks, &["passed"])),
        ui::stat("Cached", tally(tasks, &["cached"])),
        ui::stat("Failed", tally(tasks, &["failed"])),
        ui::stat("Running", tally(tasks, &["running", "retrying"])),
    ]));
    let mut context = vec![];
    if let Some(event) = &stream.event_type {
        let provider = stream.provider.as_deref().unwrap_or("cuenv");
        context.push((
            "Context".to_owned(),
            ui::text(format!("{provider}, {event}")),
        ));
    }
    if let Some(count) = stream.changed_files {
        context.push(("Changed files".to_owned(), ui::text(count.to_string())));
    }
    if let Some(count) = stream.projects {
        context.push(("Projects found".to_owned(), ui::text(count.to_string())));
    }
    if let Some(kib) = stream.minimum_available_kib {
        context.push((
            "Lowest available memory on runner".into(),
            ui::text(format!("{kib} KiB")),
        ));
    }
    if let Some(kills) = stream.oom_kills {
        context.push((
            "Out-of-memory kills on runner".into(),
            ui::text(kills.to_string()),
        ));
    }
    if !context.is_empty() {
        nodes.push(ui::kv(context));
    }
    if stream.oom_kills.is_some_and(|kills| kills > 0) {
        nodes.push(ui::alert(
            Tone::Warning, "The runner ran out of memory",
            Some(ui::text("Linux killed processes during this attempt. The count covers the whole runner and cannot identify the affected task.")),
        ));
    }
    if stream.gaps > 0 {
        nodes.push(ui::alert(
            Tone::Warning,
            &format!("{} events were lost while cuenv was busy.", stream.gaps),
            None,
        ));
    }
    if tasks.is_empty() {
        nodes.push(ui::text_toned(
            if active && !stream.finished {
                "cuenv has not planned any tasks yet."
            } else {
                "cuenv ran no tasks."
            },
            Tone::Muted,
        ));
    } else {
        let rows = tasks
            .iter()
            .map(|task| {
                let (label, tone) = stream::task_status(&task.state);
                let mut name = ui::link(&task.name, format!("{run_id}/{}", segment(&task.name)));
                if !task.selected {
                    name = ui::row(vec![name, ui::text_toned("dependency", Tone::Muted)]);
                }
                vec![
                    name,
                    ui::badge(label, tone),
                    ui::text(match task.cache.as_deref() {
                        Some("hit") => "hit".to_owned(),
                        Some("miss") => "miss".to_owned(),
                        Some("skipped") => format!(
                            "not cached{}",
                            task.cache_detail
                                .as_deref()
                                .map(|d| format!(": {d}"))
                                .unwrap_or_default()
                        ),
                        _ => String::new(),
                    }),
                    ui::text(task.duration_ms.map(run::duration_ms).unwrap_or_default()),
                    ui::text_toned(task.depends_on.join(", "), Tone::Muted),
                ]
            })
            .collect();
        nodes.push(ui::table(
            &["Task", "Status", "Cache", "Took", "Waits for"],
            rows,
        ));
    }
    if !stream.skipped.is_empty() {
        nodes.push(ui::heading("Skipped projects", 4));
        nodes.push(ui::table(
            &["Project", "Why"],
            stream
                .skipped
                .iter()
                .map(|(path, reason)| vec![ui::mono(path), ui::text(reason)])
                .collect(),
        ));
    }
    nodes
}

/// A name as one path segment: a task of another project may have `/` in its name.
fn segment(name: &str) -> String {
    name.replace('%', "%25").replace('/', "%2F")
}

/// The name in a path segment (see [`segment`]).
fn segment_name(segment: &str) -> String {
    segment
        .replace("%2F", "/")
        .replace("%2f", "/")
        .replace("%25", "%")
}

/// One task of a build: what it ran, how it went and its output.
fn task_doc(ctx: &SlotContext, run_id: &str, name: &str) -> Result<Value, Error> {
    let snapshot = read(run_id, installed_project(ctx).as_deref())?;
    let stream = stream::newest(run_id)?.ok_or_else(|| Error::not_found("task"))?;
    let task = stream
        .tasks
        .iter()
        .find(|t| t.name == name)
        .ok_or_else(|| Error::not_found("task"))?;
    let (label, tone) = stream::task_status(&task.state);
    let mut back = ui::link(
        format!(
            "{} / {}",
            snapshot.run.project_name, snapshot.run.pipeline_name
        ),
        run_id,
    );
    back["icon"] = json!("arrow-left");
    let mut facts = vec![(
        "Attempt".to_owned(),
        ui::text(stream.attempt_number.to_string()),
    )];
    if let Some(command) = &task.command {
        facts.push(("Command".to_owned(), ui::mono(command)));
    }
    if let Some(cache) = &task.cache {
        let detail = task
            .cache_detail
            .as_deref()
            .map(|d| format!(" ({d})"))
            .unwrap_or_default();
        facts.push(("Cache".to_owned(), ui::text(format!("{cache}{detail}"))));
    }
    if let Some(ms) = task.duration_ms {
        facts.push(("Took".to_owned(), ui::text(run::duration_ms(ms))));
    }
    if let Some(code) = task.exit_code {
        facts.push(("Exit code".to_owned(), ui::mono(code.to_string())));
    }
    if !task.depends_on.is_empty() {
        facts.push((
            "Waits for".to_owned(),
            ui::row(
                task.depends_on
                    .iter()
                    .map(|dep| ui::link(dep, format!("{run_id}/{}", segment(dep))))
                    .collect(),
            ),
        ));
    }
    let mut nodes = vec![
        ui::row(vec![back]),
        ui::row(vec![ui::heading(&task.name, 2), ui::badge(label, tone)]),
        ui::kv(facts),
    ];
    if let Some(error) = &task.error {
        nodes.push(ui::alert(Tone::Danger, error, None));
    }
    nodes.push(ui::heading("Output", 3));
    let window = stream::output(&stream.attempt_id, task, stream::SHOWN_LINES)?;
    if window.lines.is_empty() {
        nodes.push(ui::text_toned(
            if task.lines > 0 {
                "This output is no longer shown here. Tartan still has it among its stored build events."
            } else if task.state == "cached" {
                "Restored from the cache: the task did not run."
            } else {
                "No output yet."
            },
            Tone::Muted,
        ));
    } else {
        if window.omitted > 0 && window.gaps.is_empty() {
            nodes.push(ui::text_toned(
                format!(
                    "{} lines omitted. Older output may lack the final lines.",
                    window.omitted
                ),
                Tone::Muted,
            ));
        }
        nodes.push(ui::code(window.display(), Some("log")));
    }
    Ok(ui::stack(nodes))
}

/// The change page's panel: the builds of that commit.
fn change_doc(ctx: &SlotContext) -> Result<Value, Error> {
    let sha = ctx
        .git_ref
        .as_deref()
        .ok_or_else(|| Error::invalid("commit required"))?;
    let args = ListArgs {
        sha: Some(sha.into()),
        limit: Some(20),
        ..ListArgs::default()
    };
    let (builds, _) = list(&args, installed_project(ctx).as_deref())?;
    if builds.is_empty() {
        return Ok(ui::text_toned("No builds of this commit.", Tone::Muted));
    }
    let base = context::base_path(ctx, true).map(|b| format!("{b}/x/{}", ID));
    let link = |build: &Value| {
        let title = build["title"].as_str().unwrap_or_default();
        let run_id = build["run_id"].as_str().unwrap_or_default();
        match &base {
            Some(base) => ui::link(title, format!("{base}/{run_id}")),
            None => ui::text(title),
        }
    };
    let (skipped, ran): (Vec<&Value>, Vec<&Value>) =
        builds.iter().partition(|build| build["skipped"] == true);
    let mut rows: Vec<Value> = ran
        .into_iter()
        .map(|build| {
            let state = status(build["state"].as_str().unwrap_or_default());
            ui::row(vec![
                ui::badge(state.label, state.tone),
                link(build),
                ui::text_toned(build["detail"].as_str().unwrap_or_default(), Tone::Muted),
            ])
        })
        .collect();
    // They say the same, so they share a line.
    if !skipped.is_empty() {
        let mut line = vec![ui::badge("Nothing to run", Tone::Success)];
        line.extend(skipped.into_iter().map(link));
        rows.push(ui::row(line));
    }
    Ok(ui::stack(rows))
}

const ID: &str = "cuenv-build.tartan.rawkode.academy";

/// Output lines the `tasks` tool returns per task unless asked for more or fewer.
const TOOL_LINES: i64 = 200;

/// The `tasks` tool: the newest attempt's task graph with each task's state, and the start and end of
/// the output of the task asked for, or else of every failed task (the runner's own steps,
/// such as `tartan:runner-log`, included).
fn tasks_tool(input: &Value, project: Option<&str>) -> Result<Value, Error> {
    let run_id = input["run_id"]
        .as_str()
        .ok_or_else(|| Error::invalid("run_id required"))?;
    read(run_id, project)?;
    let limit = input["lines"]
        .as_i64()
        .unwrap_or(TOOL_LINES)
        .clamp(1, stream::SHOWN_LINES);
    let Some(attempt) = stream::newest(run_id)? else {
        return Ok(json!({ "attempt": Value::Null, "output": [] }));
    };
    let mut output = Vec::new();
    let named = input["task"].as_str();
    for task in &attempt.tasks {
        if named.map_or(task.state != "failed", |name| name != task.name) {
            continue;
        }
        let window = stream::output(&attempt.attempt_id, task, limit)?;
        output.push(json!({ "task": task.name, "lines": window.lines, "omitted": window.omitted, "gaps": window.gaps }));
    }
    if let Some(name) = named
        && output.is_empty()
    {
        return Err(Error::not_found(format!("task {name}")));
    }
    Ok(json!({ "attempt": attempt, "output": output }))
}

impl Extension for CuenvBuild {
    fn on_event(event: Event) -> Result<(), Error> {
        match event.kind.as_str() {
            "ci.run.updated" => {
                on_run_updated(&event)?;
                pipelines::keep_schedules()
            }
            "ci.attempt.events" if event.source.starts_with(LEDGER) => {
                // First, because nothing can be written once the database is full.
                stream::trim()?;
                let batch = decode(parse_json(&event.data)?)?;
                stream::apply(&batch)?;
                unaffected::keep_manifest(&batch)
            }
            "build.started" => pipelines::on_started(&event),
            "projects.indexed" => pipelines::read_schedules(),
            _ => Ok(()),
        }
    }

    fn on_timer(key: String) -> Result<(), Error> {
        match key.as_str() {
            pipelines::TIMER => pipelines::on_timer(),
            _ => Ok(()),
        }
    }

    fn gate(point: String, input: Json, _ctx: SlotContext) -> Result<GateDecision, Error> {
        match point.as_str() {
            unaffected::GATE => unaffected::answer(&input),
            _ => Err(Error::not_found(format!("gate {point}"))),
        }
    }

    fn on_action(action: String, payload: Json, ctx: SlotContext) -> Result<Json, Error> {
        if action != "start" {
            return Err(Error::not_found(format!("action {action}")));
        }
        let payload = parse_json(&payload)?;
        let (project, pipeline) = match pipelines::start_for(&ctx, &payload) {
            Ok(started) => started,
            // The form stays as it was filled in.
            Err(Error::Invalid(problem)) => {
                return Ok(ui::result::toast(Tone::Danger, &problem).to_string());
            }
            Err(error) => return Err(error),
        };
        let started = ui::result::and(
            ui::result::toast(Tone::Success, &format!("{project} / {pipeline} starts")),
            ui::result::invalidate(&["pipelines-page"]),
        );
        Ok(if form::is_form(&payload) {
            ui::result::and(started, ui::result::navigate(pipelines::ROUTE))
        } else {
            started
        }
        .to_string())
    }

    fn call_tool(name: String, args: Json, ctx: SlotContext) -> Result<Json, Error> {
        if !is_member(&ctx) {
            return Err(Error::denied(
                "builds are shown to members of the repository only",
            ));
        }
        let input = parse_json(&args)?;
        let project = installed_project(&ctx);
        let response = match name.as_str() {
            "list" => {
                let (builds, next) = list(&decode(input)?, project.as_deref())?;
                json!({ "builds": builds, "nextBefore": next })
            }
            "get" => {
                let run_id = input["run_id"]
                    .as_str()
                    .ok_or_else(|| Error::invalid("run_id required"))?;
                json!({ "build": read(run_id, project.as_deref())? })
            }
            "tasks" => tasks_tool(&input, project.as_deref())?,
            "pipelines" => pipelines::list()?,
            "unaffected" => json!({ "pipelines": unaffected::watched()? }),
            "start" => {
                let (project, pipeline) = pipelines::start_for(&ctx, &input)?;
                json!({ "project": project, "pipeline": pipeline, "started": true })
            }
            other => return Err(Error::not_found(format!("tool {other}"))),
        };
        Ok(response.to_string())
    }

    fn render(renderer: String, ctx: SlotContext, props: Json) -> Result<Json, Error> {
        if !is_member(&ctx) {
            return Err(Error::denied(
                "builds are shown to members of the repository only",
            ));
        }
        let props = props_of(&props);
        let content = match renderer.as_str() {
            "builds" => match (route_param(&ctx, "run"), route_param(&ctx, "task")) {
                (Some(run_id), Some(task)) => task_doc(&ctx, run_id, &segment_name(task))?,
                (Some(run_id), None) => build_doc(&ctx, run_id)?,
                (None, _) => builds_doc(&ctx, &props)?,
            },
            "change" => change_doc(&ctx)?,
            "pipelines" => match (route_param(&ctx, "project"), route_param(&ctx, "pipeline")) {
                (Some(project), Some(pipeline)) => {
                    if !may(&ctx, "builds.run") {
                        return Err(Error::denied("starting a pipeline needs builds.run"));
                    }
                    pipelines::run_page(
                        &segment_name(project),
                        &segment_name(pipeline),
                        props["dialog"] == true,
                    )?
                }
                _ => pipelines::page(&ctx)?,
            },
            "unaffected" => unaffected_view::page(&ctx)?,
            other => return Err(Error::not_found(format!("renderer {other}"))),
        };
        Ok(ui::doc_refreshing(
            content,
            &["ci.run.updated", "ci.attempt.events", "build.started"],
        )
        .to_string())
    }

    fn badges(ctx: SlotContext) -> Result<Json, Error> {
        if !is_member(&ctx) {
            return Ok(json!({ "active": Value::Null }).to_string());
        }
        let active = count(Outcome::Active, installed_project(&ctx).as_deref())?;
        Ok(json!({ "active": if active > 0 { json!(active) } else { Value::Null } }).to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::{segment, segment_name};

    #[test]
    fn a_segment_name_survives_its_path_segment() {
        for name in ["build", "image.push", "//projects/web:build", "100%"] {
            let segment = segment(name);
            assert!(!segment.contains('/'), "{segment}");
            assert_eq!(segment_name(&segment), name);
        }
    }
}

fn props_of(props: &str) -> Value {
    parse_json(props).unwrap_or(Value::Null)
}

export!(CuenvBuild);
