//! What cuenv reports while an attempt runs: the ledger forwards the events the runner streams
//! from `cuenv ci --events-fd` as `ci.attempt.events`, in numbered batches. This keeps, per
//! attempt, the context cuenv saw, the task graph it planned, each task's progress, cache
//! result and output, and shows them on the build's page as they arrive.

use serde::{Deserialize, Serialize};
use tartan_ext::Error;
use tartan_ext::serde_json::{self, Value};
use tartan_ext::sql::{self, params};

/// The most output lines kept per task; later lines are counted, not kept.
pub const MAX_TASK_LINES: i64 = 5000;

/// The most output lines a task's page shows: its last ones.
pub const SHOWN_LINES: i64 = 2000;

/// One `ci.attempt.events` batch.
#[derive(Deserialize)]
pub struct Batch {
    pub run_id: String,
    pub attempt_id: String,
    pub attempt_number: i64,
    pub seq: i64,
    #[serde(default)]
    pub events: Vec<Value>,
}

/// Applies `batch`, unless it was applied before.
pub fn apply(batch: &Batch) -> Result<(), Error> {
    sql::execute(
        "INSERT INTO attempt_streams (attempt_id, run_id, attempt_number) VALUES (?, ?, ?)
         ON CONFLICT (attempt_id) DO NOTHING",
        &params![&batch.attempt_id, &batch.run_id, batch.attempt_number],
    )?;
    let last = sql::first(
        "SELECT last_seq FROM attempt_streams WHERE attempt_id = ?",
        &params![&batch.attempt_id],
    )?
    .and_then(|row| row.int("last_seq"))
    .unwrap_or_default();
    if batch.seq <= last {
        return Ok(());
    }
    for event in &batch.events {
        apply_event(&batch.attempt_id, event)?;
    }
    sql::execute(
        "UPDATE attempt_streams SET last_seq = ? WHERE attempt_id = ?",
        &params![batch.seq, &batch.attempt_id],
    )?;
    Ok(())
}

fn text(value: &Value) -> Option<&str> {
    value.as_str()
}

/// A value cuenv describes as text or as a tagged object, as text.
fn describe(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        Value::Object(map) => match (map.get("reason").or(map.get("type")), map.len()) {
            (Some(Value::String(s)), 1) => s.clone(),
            _ => value.to_string(),
        },
        other => other.to_string(),
    }
}

fn apply_event(attempt: &str, event: &Value) -> Result<(), Error> {
    let category = &event["category"];
    let kind = category["data"]["event"].as_str().unwrap_or_default();
    let data = &category["data"]["data"];
    match (category["type"].as_str().unwrap_or_default(), kind) {
        ("Ci", "ContextDetected") => {
            sql::execute(
                "UPDATE attempt_streams SET provider = ?, event_type = ? WHERE attempt_id = ?",
                &params![text(&data["provider"]), text(&data["event_type"]), attempt],
            )?;
        }
        ("Ci", "ChangedFilesFound") => {
            sql::execute(
                "UPDATE attempt_streams SET changed_files = ? WHERE attempt_id = ?",
                &params![data["count"].as_i64(), attempt],
            )?;
        }
        ("Ci", "ProjectsDiscovered") => {
            sql::execute(
                "UPDATE attempt_streams SET projects = ? WHERE attempt_id = ?",
                &params![data["count"].as_i64(), attempt],
            )?;
        }
        ("Ci", "ProjectSkipped") => {
            sql::execute(
                "INSERT INTO attempt_skips (attempt_id, path, reason) VALUES (?, ?, ?)
                 ON CONFLICT (attempt_id, path) DO UPDATE SET reason = excluded.reason",
                &params![
                    attempt,
                    text(&data["path"]).unwrap_or_default(),
                    text(&data["reason"]).unwrap_or_default()
                ],
            )?;
        }
        ("Ci", "PipelinePlanned") => {
            for task in data["tasks"].as_array().into_iter().flatten() {
                let Some(name) = text(&task["name"]) else {
                    continue;
                };
                let depends_on = task["depends_on"].as_array().cloned().unwrap_or_default();
                ensure_task(attempt, name)?;
                sql::execute(
                    "UPDATE attempt_tasks SET depends_on = ?, selected = ?
                     WHERE attempt_id = ? AND name = ?",
                    &params![
                        Value::Array(depends_on).to_string(),
                        task["selected"].as_bool().unwrap_or(false),
                        attempt,
                        name
                    ],
                )?;
            }
        }
        ("Ci", "TaskResult") => {
            if let (Some(name), Some(error)) = (text(&data["task"]), text(&data["error"])) {
                ensure_task(attempt, name)?;
                set(attempt, name, "error = ?", &[error.into()])?;
            }
        }
        ("Ci", "RunFinished") => {
            sql::execute(
                "UPDATE attempt_streams SET finished = 1, success = ? WHERE attempt_id = ?",
                &params![data["success"].as_bool().unwrap_or(false), attempt],
            )?;
        }
        ("System", "EventGap") => {
            sql::execute(
                "UPDATE attempt_streams SET gaps = gaps + ? WHERE attempt_id = ?",
                &params![data["skipped"].as_i64().unwrap_or(1), attempt],
            )?;
        }
        ("Task", _) => apply_task_event(attempt, kind, data, event)?,
        _ => {}
    }
    Ok(())
}

fn apply_task_event(attempt: &str, kind: &str, data: &Value, event: &Value) -> Result<(), Error> {
    let Some(name) = text(&data["name"]) else {
        return Ok(());
    };
    if matches!(kind, "GroupStarted" | "GroupCompleted") {
        return Ok(());
    }
    ensure_task(attempt, name)?;
    match kind {
        "Queued" => set(
            attempt,
            name,
            "state = CASE WHEN state = 'planned' THEN 'queued' ELSE state END",
            &[],
        )?,
        "Started" => set(
            attempt,
            name,
            "state = 'running', command = ?, started_at = ?",
            &[
                text(&data["command"]).into(),
                text(&event["timestamp"]).into(),
            ],
        )?,
        "CacheHit" => set(
            attempt,
            name,
            "state = 'cached', cache = 'hit', cache_detail = ?",
            &[text(&data["cache_key"]).into()],
        )?,
        "CacheMiss" => set(attempt, name, "cache = 'miss'", &[])?,
        "CacheSkipped" => set(
            attempt,
            name,
            "cache = 'skipped', cache_detail = ?",
            &[describe(&data["reason"]).into()],
        )?,
        "Retrying" => set(attempt, name, "state = 'retrying'", &[])?,
        "Skipped" => set(
            attempt,
            name,
            "state = 'skipped', error = ?",
            &[describe(&data["reason"]).into()],
        )?,
        "Completed" => {
            let success = data["success"].as_bool().unwrap_or(false);
            set(
                attempt,
                name,
                "state = ?, exit_code = ?, duration_ms = ?",
                &[
                    (if success { "passed" } else { "failed" }).into(),
                    data["exit_code"].as_i64().into(),
                    data["duration_ms"].as_i64().into(),
                ],
            )?;
        }
        "Output" => {
            let stream = text(&data["stream"]).unwrap_or("stdout");
            let content = text(&data["content"]).unwrap_or_default();
            let lines = sql::first(
                "SELECT lines FROM attempt_tasks WHERE attempt_id = ? AND name = ?",
                &params![attempt, name],
            )?
            .and_then(|row| row.int("lines"))
            .unwrap_or_default();
            if lines < MAX_TASK_LINES {
                sql::execute(
                    "INSERT INTO attempt_output (attempt_id, task, stream, line) VALUES (?, ?, ?, ?)",
                    &params![attempt, name, stream.to_ascii_lowercase(), content],
                )?;
            }
            set(attempt, name, "lines = lines + 1", &[])?;
        }
        _ => {}
    }
    Ok(())
}

/// Adds `name` to the attempt's tasks, after those already there, unless it is there.
fn ensure_task(attempt: &str, name: &str) -> Result<(), Error> {
    sql::execute(
        "INSERT INTO attempt_tasks (attempt_id, name, ord)
         VALUES (?, ?, (SELECT COALESCE(MAX(ord), 0) + 1 FROM attempt_tasks WHERE attempt_id = ?))
         ON CONFLICT (attempt_id, name) DO NOTHING",
        &params![attempt, name, attempt],
    )?;
    Ok(())
}

fn set(attempt: &str, name: &str, assignments: &str, values: &[sql::Value]) -> Result<(), Error> {
    let mut all = values.to_vec();
    all.push(attempt.into());
    all.push(name.into());
    sql::execute(
        &format!("UPDATE attempt_tasks SET {assignments} WHERE attempt_id = ? AND name = ?"),
        &all,
    )?;
    Ok(())
}

/// What the build page shows of an attempt's stream.
#[derive(Serialize, Default)]
pub struct Stream {
    pub attempt_id: String,
    pub attempt_number: i64,
    pub provider: Option<String>,
    pub event_type: Option<String>,
    pub changed_files: Option<i64>,
    pub projects: Option<i64>,
    pub gaps: i64,
    pub finished: bool,
    pub tasks: Vec<Task>,
    pub skipped: Vec<(String, String)>,
}

/// One task of an attempt.
#[derive(Serialize, Default, Clone)]
pub struct Task {
    pub name: String,
    pub depends_on: Vec<String>,
    pub selected: bool,
    pub state: String,
    pub command: Option<String>,
    pub cache: Option<String>,
    pub cache_detail: Option<String>,
    pub duration_ms: Option<i64>,
    pub exit_code: Option<i64>,
    pub error: Option<String>,
    pub lines: i64,
}

/// The newest attempt of `run_id` that streamed anything.
pub fn newest(run_id: &str) -> Result<Option<Stream>, Error> {
    let Some(row) = sql::first(
        "SELECT * FROM attempt_streams WHERE run_id = ? ORDER BY attempt_number DESC LIMIT 1",
        &params![run_id],
    )?
    else {
        return Ok(None);
    };
    let attempt_id = row.text("attempt_id").unwrap_or_default().to_owned();
    let tasks = tasks(&attempt_id)?;
    let skipped = sql::query(
        "SELECT path, reason FROM attempt_skips WHERE attempt_id = ? ORDER BY path",
        &params![&attempt_id],
    )?
    .iter()
    .map(|r| {
        (
            r.text("path").unwrap_or_default().to_owned(),
            r.text("reason").unwrap_or_default().to_owned(),
        )
    })
    .collect();
    Ok(Some(Stream {
        attempt_number: row.int("attempt_number").unwrap_or_default(),
        provider: row.text("provider").map(str::to_owned),
        event_type: row.text("event_type").map(str::to_owned),
        changed_files: row.int("changed_files"),
        projects: row.int("projects"),
        gaps: row.int("gaps").unwrap_or_default(),
        finished: row.int("finished").unwrap_or_default() != 0,
        attempt_id,
        tasks,
        skipped,
    }))
}

fn tasks(attempt_id: &str) -> Result<Vec<Task>, Error> {
    Ok(sql::query(
        "SELECT * FROM attempt_tasks WHERE attempt_id = ? ORDER BY ord",
        &params![attempt_id],
    )?
    .iter()
    .map(|r| Task {
        name: r.text("name").unwrap_or_default().to_owned(),
        depends_on: serde_json::from_str(r.text("depends_on").unwrap_or("[]")).unwrap_or_default(),
        selected: r.int("selected").unwrap_or_default() != 0,
        state: r.text("state").unwrap_or("planned").to_owned(),
        command: r.text("command").map(str::to_owned),
        cache: r.text("cache").map(str::to_owned),
        cache_detail: r.text("cache_detail").map(str::to_owned),
        duration_ms: r.int("duration_ms"),
        exit_code: r.int("exit_code"),
        error: r.text("error").map(str::to_owned),
        lines: r.int("lines").unwrap_or_default(),
    })
    .collect())
}

/// The last [`SHOWN_LINES`] output lines of `task`, oldest first, stderr marked.
pub fn output(attempt_id: &str, task: &str) -> Result<Vec<(String, String)>, Error> {
    tail(attempt_id, task, SHOWN_LINES)
}

/// The last `limit` output lines of `task` as `(stream, line)`, oldest first.
pub fn tail(attempt_id: &str, task: &str, limit: i64) -> Result<Vec<(String, String)>, Error> {
    let mut lines: Vec<(String, String)> = sql::query(
        "SELECT stream, line FROM attempt_output WHERE attempt_id = ? AND task = ?
         ORDER BY n DESC LIMIT ?",
        &params![attempt_id, task, limit],
    )?
    .iter()
    .map(|r| {
        (
            r.text("stream").unwrap_or("stdout").to_owned(),
            r.text("line").unwrap_or_default().to_owned(),
        )
    })
    .collect();
    lines.reverse();
    Ok(lines)
}

/// How a task's state shows: its label and tone.
#[must_use]
pub fn task_status(state: &str) -> (&'static str, tartan_ext::ui::Tone) {
    use tartan_ext::ui::Tone;
    match state {
        "queued" => ("Queued", Tone::Muted),
        "running" => ("Running", Tone::Info),
        "retrying" => ("Retrying", Tone::Warning),
        "cached" => ("Cached", Tone::Success),
        "passed" => ("Passed", Tone::Success),
        "failed" => ("Failed", Tone::Danger),
        "skipped" => ("Skipped", Tone::Muted),
        _ => ("Planned", Tone::Muted),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reasons_read_as_text() {
        assert_eq!(describe(&Value::String("disabled".into())), "disabled");
        assert_eq!(
            describe(&serde_json::json!({ "reason": "no inputs" })),
            "no inputs"
        );
        assert_eq!(describe(&Value::Null), "");
        assert!(describe(&serde_json::json!({ "a": 1, "b": 2 })).contains("\"a\""));
    }

    #[test]
    fn every_task_state_has_a_label() {
        for state in [
            "planned", "queued", "running", "retrying", "cached", "passed", "failed", "skipped",
        ] {
            assert!(!task_status(state).0.is_empty());
        }
        assert_eq!(task_status("failed").0, "Failed");
    }
}
