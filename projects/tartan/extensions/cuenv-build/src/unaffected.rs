//! Which of a push's runs have nothing to do. The forge asks before they join the queue
//! (`ci.select`). The answer comes from what cuenv said the pipeline reads, when a machine tested
//! the commit the run is compared with: if none of that differs, no task of the pipeline does.
//! Whatever leaves a doubt needs a machine.
//!
//! The setting `unaffected` names the pipelines. To `watch` one, the answer is only recorded, and the
//! page compares it with what cuenv then selected on the machine. To `skip`, it counts, except
//! that one in ten still gets a machine, and none is skipped any more after one wrong answer.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tartan_ext::gate::{Decision, Need, RunNeed};
use tartan_ext::git::{self, PathList};
use tartan_ext::serde_json::{self, Value, json};
use tartan_ext::sql::{self, params};
use tartan_ext::{Error, GateDecision, host, parse_json};

use crate::run::Run;
use crate::stream::Batch;
use crate::{ID, decode};

pub const GATE: &str = "ci.select";

/// The branch whose commits others are compared with, as in the forge's ledger.
const DEFAULT_BRANCH: &str = "refs/heads/main";
/// The only description of what a pipeline reads that this understands.
const FORMAT: u32 = 1;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// How long a tested commit may be compared with.
const MAX_AGE_MS: i64 = 7 * DAY_MS;
/// How long answers are kept for the page.
const KEEP_MS: i64 = 90 * DAY_MS;
/// One in this many skips still gets a machine.
const SAMPLE: u32 = 10;

/// What to do with a pipeline's runs that have nothing to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Watch,
    Skip,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Watch => "watch",
            Mode::Skip => "skip",
        }
    }
}

/// A pipeline that the setting names.
pub struct Named {
    pub project: String,
    pub pipeline: String,
    pub mode: Mode,
}

/// The pipelines that the setting names. None on a project's installation: the forge asks the
/// repository's only.
pub fn named() -> Vec<Named> {
    if !host::installation()["project"].is_null() {
        return Vec::new();
    }
    named_in(&host::config()["unaffected"])
}

fn named_in(setting: &Value) -> Vec<Named> {
    let mut named = Vec::new();
    for (project, pipelines) in setting.as_object().into_iter().flatten() {
        for (pipeline, mode) in pipelines.as_object().into_iter().flatten() {
            if let Ok(mode) = decode(mode.clone()) {
                named.push(Named {
                    project: project.clone(),
                    pipeline: pipeline.clone(),
                    mode,
                });
            }
        }
    }
    named
}

/// What a pipeline reads at one commit, as cuenv describes it (`PipelineManifest`).
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Manifest {
    format: u32,
    /// Why no comparison can show that the pipeline has nothing to do, if none can.
    #[serde(default)]
    always_runs: Option<String>,
    /// Files, and directories with everything beneath them, which end in `/**`.
    paths: Vec<String>,
    /// The directories cuenv looked for CUE in, not what is beneath them.
    cue_directories: Vec<String>,
}

impl Manifest {
    /// Whether a change of `file` may matter to the pipeline.
    fn reads(&self, file: &str) -> bool {
        let named = self.paths.iter().any(|path| {
            path == "**"
                || path == file
                || path
                    .strip_suffix("**")
                    .is_some_and(|directory| file.starts_with(directory))
        });
        let directory = file.rsplit_once('/').map_or("", |(directory, _)| directory);
        named || (file.ends_with(".cue") && self.cue_directories.iter().any(|d| d == directory))
    }
}

/// What a run gets on a machine.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
struct Tools {
    cuenv_pin: String,
    runner_image: String,
    policy_revision: String,
}

/// The tested commit a run is compared with.
#[derive(Clone, Debug, Deserialize)]
struct Baseline {
    sha: String,
    run_id: String,
    tested_at_ms: i64,
}

/// A run the forge asks about.
#[derive(Clone, Debug, Deserialize)]
struct Asked {
    run_id: String,
    project: String,
    pipeline: String,
    sha: String,
    baseline: Option<Baseline>,
    #[serde(flatten)]
    tools: Tools,
}

#[derive(Deserialize)]
struct Question {
    runs: Vec<Asked>,
}

/// What a tested commit's machine reported.
struct Tested {
    manifest: Manifest,
    digest: String,
    tools: Tools,
}

/// Why a run has nothing to do, or needs a machine: a word to count it by, and what it is about.
#[derive(Debug, PartialEq, Eq)]
struct Judgement {
    nothing_to_do: bool,
    reason: &'static str,
    detail: String,
}

fn machine(reason: &'static str, detail: impl Into<String>) -> Judgement {
    Judgement {
        nothing_to_do: false,
        reason,
        detail: detail.into(),
    }
}

/// Judges a run by the tested commit it is compared with. `differing` lists the files that differ
/// between the two, and is asked only once everything else is clear.
fn judge(
    asked: &Asked,
    tested: Option<&Tested>,
    now_ms: i64,
    differing: impl FnOnce(&Baseline) -> Result<PathList, Error>,
) -> Judgement {
    let Some(baseline) = &asked.baseline else {
        return machine("never_tested", "");
    };
    if baseline.tested_at_ms < now_ms - MAX_AGE_MS {
        return machine("too_old", "");
    }
    let Some(tested) = tested else {
        return machine("no_manifest", "");
    };
    if tested.manifest.format != FORMAT {
        return machine("unknown_format", tested.manifest.format.to_string());
    }
    if tested.tools.cuenv_pin != asked.tools.cuenv_pin {
        return machine("other_cuenv", &asked.tools.cuenv_pin);
    }
    // A tag may name another image tomorrow.
    if !asked.tools.runner_image.contains("@sha256:") {
        return machine("image_without_digest", &asked.tools.runner_image);
    }
    if tested.tools.runner_image != asked.tools.runner_image {
        return machine("other_image", &asked.tools.runner_image);
    }
    if tested.tools.policy_revision != asked.tools.policy_revision {
        return machine("other_policy", &asked.tools.policy_revision);
    }
    if let Some(why) = &tested.manifest.always_runs {
        return machine("always_runs", why);
    }
    let files = match differing(baseline) {
        Ok(files) if files.truncated => return machine("too_many_files", ""),
        Ok(files) => files.paths,
        Err(error) => return machine("not_compared", error.to_string()),
    };
    match files.iter().find(|file| tested.manifest.reads(file)) {
        Some(file) => machine("changed", file),
        None => Judgement {
            nothing_to_do: true,
            reason: "unchanged",
            detail: String::new(),
        },
    }
}

/// `reason` and `detail` in words, for a run compared with `base`.
pub fn explain(reason: &str, detail: &str, base: Option<&str>) -> String {
    let base = base.map_or_else(
        || "the tested commit".to_owned(),
        |sha| sha.chars().take(7).collect(),
    );
    match reason {
        "unchanged" => format!("nothing it reads changed since {base}"),
        "changed" => format!("{detail} changed since {base}"),
        "never_tested" => "no commit of the default branch has been tested yet".to_owned(),
        "too_old" => format!("{base} was tested more than seven days ago"),
        "no_manifest" => format!("it isn't known what it read at {base}"),
        "unknown_format" => format!("cuenv described what it reads in format {detail}"),
        "other_cuenv" => format!("cuenv is now {detail}"),
        "image_without_digest" => format!("the build image has no digest: {detail}"),
        "other_image" => "the build image has changed".to_owned(),
        "other_policy" => "the build policy has changed".to_owned(),
        "always_runs" => format!("it always runs: {detail}"),
        "too_many_files" => format!("too many files changed since {base}"),
        "not_compared" => format!("it could not be compared with {base}: {detail}"),
        "sampled" => {
            "one in ten runs with nothing to do still runs, to check the answer".to_owned()
        }
        "stopped" => "an earlier answer was wrong".to_owned(),
        "no_answer" => "there was no answer in time".to_owned(),
        other => other.to_owned(),
    }
}

/// `text` up to `limit` characters: a run keeps 4 KiB of evidence.
fn cut(text: &str, limit: usize) -> String {
    text.chars().take(limit).collect()
}

/// Answers `ci.select`.
pub fn answer(input: &str) -> Result<GateDecision, Error> {
    let question: Question = decode(parse_json(input)?)?;
    let named = named();
    let mut needs = Vec::new();
    for asked in question.runs {
        let mode = named
            .iter()
            .find(|n| n.project == asked.project && n.pipeline == asked.pipeline)
            .map(|n| n.mode);
        if let Some(mode) = mode {
            needs.push((asked.run_id.clone(), need(&asked, mode)?));
        }
    }
    Ok(Decision::allow("").runs(needs).build())
}

fn need(asked: &Asked, mode: Mode) -> Result<RunNeed, Error> {
    let tested = match &asked.baseline {
        Some(baseline) => tested(&baseline.run_id)?,
        None => None,
    };
    let judgement = judge(asked, tested.as_ref(), now_ms(), |baseline| {
        git::differing_paths(&baseline.sha, &asked.sha)
    });
    // While it skips, a machine keeps checking some answers, and all of them after a wrong one.
    let doubt = match mode {
        Mode::Skip if !judgement.nothing_to_do => None,
        Mode::Skip if was_wrong(&asked.project, &asked.pipeline)? => Some("stopped"),
        Mode::Skip if sampled() => Some("sampled"),
        _ => None,
    };
    let base = asked.baseline.as_ref();
    let why = doubt.unwrap_or(judgement.reason);
    let words = explain(why, &judgement.detail, base.map(|b| b.sha.as_str()));
    let (answer, message) = match mode {
        Mode::Watch => (None, String::new()),
        Mode::Skip if judgement.nothing_to_do && doubt.is_none() => {
            (Some(Need::NothingToDo), format!("Nothing to run: {words}"))
        }
        Mode::Skip => (Some(Need::Machine), words),
    };
    Ok(RunNeed {
        answer,
        message: cut(&message, 500),
        evidence: json!({
            "mode": mode.as_str(),
            "proposal": if judgement.nothing_to_do { "nothing_to_do" } else { "machine" },
            "reason": judgement.reason,
            "detail": cut(&judgement.detail, 300),
            "machine_because": doubt,
            "base_sha": base.map(|b| &b.sha),
            "base_run_id": base.map(|b| &b.run_id),
            "manifest": tested.map(|tested| tested.digest),
            "cuenv_pin": asked.tools.cuenv_pin,
            "runner_image": asked.tools.runner_image,
            "policy_revision": asked.tools.policy_revision,
        }),
    })
}

fn sampled() -> bool {
    let bytes = host::random(4);
    let number = bytes.iter().fold(0, |n, byte| (n << 8) | u32::from(*byte));
    number.is_multiple_of(SAMPLE)
}

fn now_ms() -> i64 {
    i64::try_from(host::now_ms()).unwrap_or(i64::MAX)
}

fn tested(run_id: &str) -> Result<Option<Tested>, Error> {
    let Some(row) = sql::first("SELECT * FROM manifests WHERE run_id = ?", &params![run_id])?
    else {
        return Ok(None);
    };
    let text = |column: &str| row.text(column).unwrap_or_default().to_owned();
    // One that can't be read is as good as none.
    let Ok(manifest) = serde_json::from_str(&text("manifest")) else {
        return Ok(None);
    };
    Ok(Some(Tested {
        manifest,
        digest: text("digest"),
        tools: Tools {
            cuenv_pin: text("cuenv_pin"),
            runner_image: text("runner_image"),
            policy_revision: text("policy_revision"),
        },
    }))
}

/// Follows a change of the setting: a pipeline it no longer names loses its manifests.
fn follow_setting(named: &[Named]) -> Result<(), Error> {
    if named.is_empty() && sql::first("SELECT 1 AS found FROM modes", &[])?.is_none() {
        return Ok(());
    }
    let now = now_ms();
    for Named {
        project,
        pipeline,
        mode,
    } in named
    {
        sql::execute(
            "INSERT INTO modes (project, pipeline, mode, since_ms) VALUES (?, ?, ?, ?)
             ON CONFLICT (project, pipeline) DO UPDATE SET mode = excluded.mode,
               since_ms = excluded.since_ms WHERE excluded.mode <> modes.mode",
            &params![project, pipeline, mode.as_str(), now],
        )?;
    }
    let keys: Vec<Value> = named
        .iter()
        .map(|n| json!(json!([n.project, n.pipeline]).to_string()))
        .collect();
    let keys = Value::Array(keys).to_string();
    for table in ["modes", "manifests"] {
        sql::execute(
            &format!(
                "DELETE FROM {table}
                 WHERE json_array(project, pipeline) NOT IN (SELECT value FROM json_each(?))"
            ),
            &params![&keys],
        )?;
    }
    sql::execute(
        "DELETE FROM manifests WHERE at_ms < ?",
        &params![now - MAX_AGE_MS - DAY_MS],
    )?;
    sql::execute(
        "DELETE FROM proposals WHERE at_ms < ?",
        &params![now - KEEP_MS],
    )?;
    Ok(())
}

/// What cuenv says a pipeline reads, if `event` says that.
fn manifest_of<'a>(event: &'a Value, pipeline: &str) -> Option<&'a Value> {
    let category = &event["category"];
    let data = &category["data"]["data"];
    (category["type"] == "Ci"
        && category["data"]["event"] == "PipelineReads"
        && data["pipeline"] == pipeline)
        .then(|| &data["manifest"])
}

/// Keeps what a run on the default branch read, for the pipelines that the setting names.
/// Manifests of other branches are ignored, so that nobody changes the list they are judged by.
pub fn keep_manifest(batch: &Batch) -> Result<(), Error> {
    let named = named();
    if named.is_empty() {
        return Ok(());
    }
    let Some(row) = sql::first(
        "SELECT snapshot FROM builds WHERE run_id = ? AND ref_name = ?",
        &params![&batch.run_id, DEFAULT_BRANCH],
    )?
    else {
        return Ok(());
    };
    let Run { run, .. } = decode(parse_json(row.text("snapshot").unwrap_or_default())?)?;
    let wanted = named
        .iter()
        .any(|n| n.project == run.project_name && n.pipeline == run.pipeline_name);
    if !wanted {
        return Ok(());
    }
    for manifest in batch
        .events
        .iter()
        .filter_map(|event| manifest_of(event, &run.pipeline_name))
    {
        // As it came, so that a format this doesn't know is recognised as one.
        let text = manifest.to_string();
        let digest: String = Sha256::digest(&text)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        sql::execute(
            "INSERT INTO manifests (run_id, project, pipeline, head_sha, manifest, digest, at_ms,
               cuenv_pin, runner_image, policy_revision)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT (run_id) DO UPDATE SET manifest = excluded.manifest,
               digest = excluded.digest, at_ms = excluded.at_ms",
            &params![
                &run.run_id,
                &run.project_name,
                &run.pipeline_name,
                &run.head_sha,
                text,
                digest,
                now_ms(),
                &run.cuenv_pin,
                &run.runner_image,
                run.rest
                    .get("policy_revision")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
            ],
        )?;
    }
    Ok(())
}

/// What this extension said about `run`, as the run keeps it: `None` when it wasn't asked or had
/// nothing to say.
pub fn said(run: &Run) -> Option<&Value> {
    let selection = run.run.rest.get("selection")?;
    selection["answers"]
        .as_array()?
        .iter()
        .find(|said| said["extension"] == ID)
}

/// Keeps what this said about a run, and how its first attempt went.
pub fn on_run(snapshot: &Run) -> Result<(), Error> {
    let named = named();
    follow_setting(&named)?;
    let run = &snapshot.run;
    let is_named = named
        .iter()
        .any(|n| n.project == run.project_name && n.pipeline == run.pipeline_name);
    let Some(said) = said(snapshot).filter(|_| is_named) else {
        return Ok(());
    };
    let failed = said["failed"] == true;
    let evidence = &said["evidence"];
    if !failed && !evidence["proposal"].is_string() {
        return Ok(());
    }
    let first = snapshot.attempts.iter().find(|a| a.attempt_number == 1);
    let text = |name: &str| run.rest.get(name).and_then(Value::as_str);
    sql::execute(
        "INSERT INTO proposals (run_id, project, pipeline, ref_name, head_sha, base_sha,
           base_run_id, proposal, reason, detail, sampled, took_ms, at_ms, state, started_ms,
           ended_ms)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (run_id) DO UPDATE SET state = excluded.state,
           started_ms = excluded.started_ms, ended_ms = excluded.ended_ms",
        &params![
            &run.run_id,
            &run.project_name,
            &run.pipeline_name,
            &run.ref_name,
            &run.head_sha,
            text("base_sha"),
            text("base_run_id"),
            evidence["proposal"].as_str(),
            evidence["reason"].as_str().unwrap_or("no_answer"),
            evidence["detail"].as_str().unwrap_or_default(),
            evidence["machine_because"].is_string(),
            run.rest["selection"]["took_ms"]
                .as_i64()
                .unwrap_or_default(),
            run.created_at_ms,
            first.map_or(run.state.as_str(), |a| a.state.as_str()),
            first.and_then(|a| a.dispatched_at_ms),
            first.and_then(|a| a.completed_at_ms),
        ],
    )?;
    Ok(())
}

/// Every proposal `p` of a pipeline since its setting last changed, with what the machine then
/// found: `worked` when cuenv selected a task, `idle` when it had nothing to run.
const JUDGED: &str = "
    WITH judged AS (
        SELECT p.*,
            p.state = 'passed_no_work' AND p.started_ms IS NOT NULL AS idle,
            EXISTS (SELECT 1 FROM attempt_streams s JOIN attempt_tasks t USING (attempt_id)
                WHERE s.run_id = p.run_id AND s.attempt_number = 1 AND t.selected = 1) AS worked
        FROM proposals p JOIN modes m USING (project, pipeline)
        WHERE p.project = ?1 AND p.pipeline = ?2 AND p.at_ms >= m.since_ms
    )";

const WRONG: &str = "proposal = 'nothing_to_do' AND worked";

/// Whether an answer was wrong since the setting last changed.
fn was_wrong(project: &str, pipeline: &str) -> Result<bool, Error> {
    let found = sql::first(
        &format!("{JUDGED} SELECT 1 AS found FROM judged WHERE {WRONG} LIMIT 1"),
        &params![project, pipeline],
    )?;
    Ok(found.is_some())
}

/// How the answers about one pipeline turned out since its setting last changed.
#[derive(Debug, Default, Serialize)]
pub struct Numbers {
    pub project: String,
    pub pipeline: String,
    pub mode: &'static str,
    pub since_ms: Option<i64>,
    /// Runs asked about.
    pub asked: i64,
    /// Runs with nothing to do, as this extension said.
    pub proposed: i64,
    /// Those that a machine confirmed: cuenv had nothing to run either.
    pub confirmed: i64,
    /// Those for which cuenv selected a task.
    pub wrong: i64,
    /// Runs said to need a machine, which had nothing to run.
    pub missed: i64,
    /// Runs without an answer in time.
    pub unanswered: i64,
    /// Runs whose tested commit had no manifest.
    pub no_manifest: i64,
    pub answer_ms: i64,
    pub slowest_answer_ms: i64,
    /// How long machines worked on all of them, and on those with nothing to do.
    pub machine_ms: i64,
    pub spare_machine_ms: i64,
    /// How long, on average, they waited for a machine.
    pub wait_ms: i64,
    pub spare_wait_ms: i64,
}

fn numbers(named: Named) -> Result<Numbers, Error> {
    let key = params![&named.project, &named.pipeline];
    let since = sql::first(
        "SELECT since_ms FROM modes WHERE project = ? AND pipeline = ?",
        &key,
    )?;
    let row = sql::first(
        &format!(
            "{JUDGED} SELECT count(*) AS asked,
               coalesce(sum(proposal = 'nothing_to_do'), 0) AS proposed,
               coalesce(sum(proposal = 'nothing_to_do' AND idle), 0) AS confirmed,
               coalesce(sum({WRONG}), 0) AS wrong,
               coalesce(sum(proposal = 'machine' AND idle), 0) AS missed,
               coalesce(sum(proposal IS NULL), 0) AS unanswered,
               coalesce(sum(reason = 'no_manifest'), 0) AS no_manifest,
               coalesce(CAST(avg(took_ms) AS INTEGER), 0) AS answer_ms,
               coalesce(max(took_ms), 0) AS slowest_answer_ms,
               coalesce(sum(ended_ms - started_ms), 0) AS machine_ms,
               coalesce(sum(CASE WHEN proposal = 'nothing_to_do'
                 THEN ended_ms - started_ms END), 0) AS spare_machine_ms,
               coalesce(CAST(avg(started_ms - at_ms) AS INTEGER), 0) AS wait_ms,
               coalesce(CAST(avg(CASE WHEN proposal = 'nothing_to_do'
                 THEN started_ms - at_ms END) AS INTEGER), 0) AS spare_wait_ms
             FROM judged"
        ),
        &key,
    )?
    .ok_or_else(|| Error::internal("a count gives one row"))?;
    let int = |column: &str| row.int(column).unwrap_or_default();
    Ok(Numbers {
        mode: named.mode.as_str(),
        project: named.project,
        pipeline: named.pipeline,
        since_ms: since.and_then(|row| row.int("since_ms")),
        asked: int("asked"),
        proposed: int("proposed"),
        confirmed: int("confirmed"),
        wrong: int("wrong"),
        missed: int("missed"),
        unanswered: int("unanswered"),
        no_manifest: int("no_manifest"),
        answer_ms: int("answer_ms"),
        slowest_answer_ms: int("slowest_answer_ms"),
        machine_ms: int("machine_ms"),
        spare_machine_ms: int("spare_machine_ms"),
        wait_ms: int("wait_ms"),
        spare_wait_ms: int("spare_wait_ms"),
    })
}

/// One answer, with what the machine then found.
#[derive(Debug, Serialize)]
pub struct Proposal {
    pub run_id: String,
    pub head_sha: String,
    pub base_sha: Option<String>,
    pub at_ms: i64,
    pub proposal: Option<String>,
    pub why: String,
    /// `right`, `wrong` or `missed`, once the machine has said.
    pub verdict: Option<&'static str>,
    /// The tasks cuenv selected.
    pub tasks: Vec<String>,
}

/// The newest answers about a pipeline, those with a wrong skip first.
fn recent(named: &Named) -> Result<Vec<Proposal>, Error> {
    let rows = sql::query(
        &format!(
            "{JUDGED} SELECT *, {WRONG} AS wrong,
               (SELECT json_group_array(t.name) FROM attempt_streams s
                  JOIN attempt_tasks t USING (attempt_id)
                WHERE s.run_id = judged.run_id AND s.attempt_number = 1 AND t.selected = 1) AS tasks
             FROM judged ORDER BY wrong IS TRUE DESC, at_ms DESC LIMIT 30"
        ),
        &params![&named.project, &named.pipeline],
    )?;
    Ok(rows
        .iter()
        .map(|row| {
            let text = |column: &str| row.text(column).unwrap_or_default();
            let is = |column: &str| row.int(column) == Some(1);
            let proposal = row.text("proposal");
            let verdict = match proposal {
                Some("nothing_to_do") if is("worked") => Some("wrong"),
                Some("machine") if is("idle") => Some("missed"),
                Some("nothing_to_do") if is("idle") => Some("right"),
                Some("machine") if is("worked") => Some("right"),
                _ => None,
            };
            Proposal {
                run_id: text("run_id").to_owned(),
                head_sha: text("head_sha").to_owned(),
                base_sha: row.text("base_sha").map(str::to_owned),
                at_ms: row.int("at_ms").unwrap_or_default(),
                proposal: proposal.map(str::to_owned),
                why: explain(text("reason"), text("detail"), row.text("base_sha")),
                verdict,
                tasks: serde_json::from_str(text("tasks")).unwrap_or_default(),
            }
        })
        .collect())
}

/// What the page and the tool show of each pipeline that the setting names.
#[derive(Debug, Serialize)]
pub struct Watched {
    pub numbers: Numbers,
    pub recent: Vec<Proposal>,
}

pub fn watched() -> Result<Vec<Watched>, Error> {
    named()
        .into_iter()
        .map(|named| {
            let recent = recent(&named)?;
            Ok(Watched {
                numbers: numbers(named)?,
                recent,
            })
        })
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000_000;
    const IMAGE: &str = "ghcr.io/acme/ci@sha256:aa";

    fn asked() -> Asked {
        decode(json!({
            "run_id": "run_2", "attempt_id": "att_2", "project": "tartan", "pipeline": "test",
            "ref": "refs/heads/docs", "sha": "b".repeat(40),
            "baseline": {"sha": "a".repeat(40), "run_id": "run_1", "tested_at_ms": NOW - DAY_MS},
            "cuenv_pin": "0.95.0", "runner_image": IMAGE, "policy_revision": "v1",
        }))
        .unwrap()
    }

    /// What Tartan's `test` reads, shortened: tasks of two projects, the CUE files and packages
    /// they come from, and a Nix lockfile.
    fn tested() -> Tested {
        Tested {
            manifest: decode(json!({
                "format": 1, "cuenv_version": "0.95.0",
                "paths": ["cue.mod/**", "cuenv.lock", "flake.lock", "projects/tartan/crates/**",
                    "projects/tartan/env.cue", "projects/shared/src/**", "schema/tasks.cue"],
                "cue_directories": ["", "projects", "projects/tartan"],
            }))
            .unwrap(),
            digest: "d".into(),
            tools: asked().tools,
        }
    }

    fn after(changes: &[&str]) -> Judgement {
        judge(&asked(), Some(&tested()), NOW, |_| {
            Ok(PathList {
                paths: changes.iter().map(|path| (*path).to_owned()).collect(),
                truncated: false,
            })
        })
    }

    fn doubt(asked: &Asked, tested: Option<&Tested>) -> &'static str {
        let judgement = judge(asked, tested, NOW, |_| {
            panic!("compared, though the answer is clear")
        });
        assert!(!judgement.nothing_to_do);
        judgement.reason
    }

    #[test]
    fn a_run_that_reads_none_of_the_changes_has_nothing_to_do() {
        for changes in [
            &[][..],
            &["README.md"],
            &["projects/dern/android/App.kt", "projects/tartan/README.md"],
            // Not a directory that CUE was looked for in, nor one of the inputs.
            &[
                "projects/tartan/docs/extra.cue",
                "projects/tartan/cratesque/a.rs",
            ],
        ] {
            assert!(after(changes).nothing_to_do, "{changes:?}");
        }
    }

    #[test]
    fn a_change_of_what_it_reads_needs_a_machine() {
        for file in [
            "projects/tartan/crates/forge/src/lib.rs",
            // A task of another project that it needs.
            "projects/shared/src/index.ts",
            // An imported module, and a new CUE file beside the ones that were read.
            "schema/tasks.cue",
            "cue.mod/pkg/example.com/a.cue",
            "projects/tartan/extra.cue",
            "extra.cue",
            "flake.lock",
            "cuenv.lock",
        ] {
            let judgement = after(&["README.md", file]);
            assert!(!judgement.nothing_to_do, "{file}");
            assert_eq!((judgement.reason, &*judgement.detail), ("changed", file));
        }
    }

    #[test]
    fn a_docs_branch_from_a_broken_main_runs_the_rust_tests() {
        // B broke the Rust code, so the docs-only branch from it is compared with A, before B.
        let branch = ["projects/tartan/crates/forge/src/lib.rs", "docs/a.md"];
        assert!(!after(&branch).nothing_to_do);
        // So is the README push after that.
        assert!(!after(&[branch[0], branch[1], "README.md"]).nothing_to_do);
    }

    #[test]
    fn any_doubt_needs_a_machine() {
        let with = |change: &dyn Fn(&mut Asked)| {
            let mut asked = asked();
            change(&mut asked);
            doubt(&asked, Some(&tested()))
        };
        assert_eq!(with(&|a| a.baseline = None), "never_tested");
        assert_eq!(
            with(&|a| a.baseline.as_mut().unwrap().tested_at_ms = NOW - 8 * DAY_MS),
            "too_old"
        );
        assert_eq!(
            with(&|a| a.tools.cuenv_pin = "0.96.0".into()),
            "other_cuenv"
        );
        assert_eq!(
            with(&|a| a.tools.runner_image = "ghcr.io/acme/ci@sha256:bb".into()),
            "other_image"
        );
        assert_eq!(
            with(&|a| a.tools.runner_image = "ghcr.io/acme/ci:latest".into()),
            "image_without_digest"
        );
        assert_eq!(
            with(&|a| a.tools.policy_revision = "v2".into()),
            "other_policy"
        );
        assert_eq!(doubt(&asked(), None), "no_manifest");
        let mut other = tested();
        other.manifest.format = 2;
        assert_eq!(doubt(&asked(), Some(&other)), "unknown_format");
        let mut always = tested();
        always.manifest.always_runs = Some("task docs has no inputs".into());
        assert_eq!(doubt(&asked(), Some(&always)), "always_runs");
    }

    #[test]
    fn a_comparison_that_fails_or_is_cut_off_needs_a_machine() {
        let cut_off = judge(&asked(), Some(&tested()), NOW, |_| {
            Ok(PathList {
                paths: vec!["README.md".into()],
                truncated: true,
            })
        });
        assert_eq!(cut_off.reason, "too_many_files");
        let failed = judge(&asked(), Some(&tested()), NOW, |_| {
            Err(Error::not_found("commit"))
        });
        assert_eq!(failed.reason, "not_compared");
        assert!(!cut_off.nothing_to_do && !failed.nothing_to_do);
    }

    #[test]
    fn the_whole_checkout_is_everything() {
        let mut everything = tested();
        everything.manifest.paths = vec!["**".into()];
        assert!(everything.manifest.reads("README.md"));
    }

    #[test]
    fn a_setting_names_pipelines_and_how() {
        let named = named_in(&json!({"tartan": {"test": "watch"}, "web": {"ci": "skip"}}));
        let read: Vec<_> = named
            .iter()
            .map(|n| (&*n.project, &*n.pipeline, n.mode))
            .collect();
        assert_eq!(
            read,
            [("tartan", "test", Mode::Watch), ("web", "ci", Mode::Skip)]
        );
        assert!(named_in(&Value::Null).is_empty());
    }

    #[test]
    fn answers_read_as_sentences() {
        let sha = "a".repeat(40);
        assert_eq!(
            explain("unchanged", "", Some(&sha)),
            "nothing it reads changed since aaaaaaa"
        );
        assert_eq!(
            explain("changed", "cuenv.lock", Some(&sha)),
            "cuenv.lock changed since aaaaaaa"
        );
    }
}
