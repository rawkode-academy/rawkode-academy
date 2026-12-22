//! What CI said about a pull request's commit, and which of it a protected branch asks for.

use serde::{Deserialize, Serialize};
use tartan_ext::serde_json;
use tartan_ext::sql::{self, params};
use tartan_ext::{Error, Event};

use crate::model::{Pull, Settings};

/// The source prefix of the forge's own CI ledger: nobody else reports runs.
const LEDGER: &str = "ci_ledger:";

/// A pipeline that must pass before a pull request lands on a protected branch.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Required {
    pub project: String,
    pub pipeline: String,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// CI has not started it for this commit yet.
    Missing,
    Running,
    Passed,
    Failed,
}

impl Verdict {
    fn of(state: &str) -> Self {
        match state {
            "passed" | "passed_no_work" => Self::Passed,
            "queued" | "dispatching" | "running" => Self::Running,
            _ => Self::Failed,
        }
    }
}

/// A required pipeline and what it says about the pull request's commit.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Check {
    pub project: String,
    pub pipeline: String,
    pub verdict: Verdict,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
}

#[derive(Deserialize)]
struct Snapshot {
    run: Run,
}

#[derive(Deserialize)]
struct Run {
    run_id: String,
    trigger_kind: String,
    ref_name: String,
    host_seq: i64,
    head_sha: String,
    project_name: String,
    pipeline_name: String,
    state: String,
}

/// Keeps the newest run of each branch and pipeline. Only runs a push started count: whoever
/// starts one by hand chooses what it is compared with, and so whether it has anything to do.
pub fn on_run(event: &Event) -> Result<(), Error> {
    if !event.source.starts_with(LEDGER) {
        return Ok(());
    }
    let Snapshot { run } =
        serde_json::from_str(&event.data).map_err(|e| Error::invalid(e.to_string()))?;
    let approved = run.ref_name.starts_with("refs/pulls/") && run.ref_name.ends_with("/checks");
    if run.trigger_kind != "push" || !(approved || run.ref_name.starts_with("refs/heads/")) {
        return Ok(());
    }
    sql::execute(
        "INSERT INTO checks (ref_name,project,pipeline,sha,run_id,state,push,seq)
         VALUES (?,?,?,?,?,?,?,?)
         ON CONFLICT (ref_name,project,pipeline) DO UPDATE SET sha=excluded.sha,
           run_id=excluded.run_id,state=excluded.state,push=excluded.push,seq=excluded.seq
         WHERE excluded.push >= checks.push AND excluded.seq > checks.seq",
        &params![
            run.ref_name,
            run.project_name,
            run.pipeline_name,
            run.head_sha,
            run.run_id,
            run.state,
            run.host_seq,
            event.seq
        ],
    )?;
    Ok(())
}

/// The checks `pull` needs, in the order the settings list them. None are needed where the
/// base is not protected.
pub fn of(pull: &Pull, settings: &Settings) -> Result<Vec<Check>, Error> {
    if !settings.protects(&pull.base) {
        return Ok(vec![]);
    }
    settings
        .checks
        .iter()
        .map(|required| {
            let row = sql::first(
                "SELECT run_id,state FROM checks
                 WHERE ref_name=? AND project=? AND pipeline=? AND sha=?",
                &params![
                    pull.checks_ref(),
                    &required.project,
                    &required.pipeline,
                    &pull.head_sha
                ],
            )?;
            Ok(Check {
                project: required.project.clone(),
                pipeline: required.pipeline.clone(),
                verdict: row
                    .as_ref()
                    .and_then(|row| row.text("state"))
                    .map_or(Verdict::Missing, Verdict::of),
                run_id: row.and_then(|row| row.text("run_id").map(str::to_owned)),
            })
        })
        .collect()
}

/// Why `checks` do not let a pull request land, if they do not.
pub fn refusal(checks: &[Check]) -> Option<String> {
    let unmet: Vec<_> = checks
        .iter()
        .filter_map(|check| {
            let says = match check.verdict {
                Verdict::Passed => return None,
                Verdict::Missing => "has not started",
                Verdict::Running => "is still running",
                Verdict::Failed => "did not pass",
            };
            Some(format!("{}/{} {says}", check.project, check.pipeline))
        })
        .collect();
    (!unmet.is_empty()).then(|| format!("required checks: {}", unmet.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(pipeline: &str, verdict: Verdict) -> Check {
        Check {
            project: "web".into(),
            pipeline: pipeline.into(),
            verdict,
            run_id: None,
        }
    }

    #[test]
    fn only_a_pass_is_a_pass() {
        for (state, verdict) in [
            ("passed", Verdict::Passed),
            ("passed_no_work", Verdict::Passed),
            ("queued", Verdict::Running),
            ("running", Verdict::Running),
            ("failed", Verdict::Failed),
            ("report_invalid", Verdict::Failed),
            ("cancelled", Verdict::Failed),
            ("superseded", Verdict::Failed),
            ("something new", Verdict::Failed),
        ] {
            assert_eq!(Verdict::of(state), verdict, "{state}");
        }
    }

    #[test]
    fn a_refusal_names_every_check_that_is_not_met() {
        assert_eq!(refusal(&[]), None);
        assert_eq!(refusal(&[check("test", Verdict::Passed)]), None);
        assert_eq!(
            refusal(&[
                check("test", Verdict::Passed),
                check("image", Verdict::Failed),
                check("lint", Verdict::Missing),
            ])
            .as_deref(),
            Some("required checks: web/image did not pass, web/lint has not started")
        );
    }
}
