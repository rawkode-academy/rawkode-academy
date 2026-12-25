//! A run as the ledger's `ci.run.updated` reports it, and how each state reads.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use tartan_ext::serde_json::{Value, json};
use tartan_ext::ui::{self, Moment, Tone};

/// The run record (`CiRunSummary` in the forge). Fields this extension does not show are kept
/// as they came, so a stored snapshot answers `get` in full.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RunRecord {
    pub run_id: String,
    pub trigger_kind: String,
    pub ref_name: String,
    pub head_sha: String,
    pub project_name: String,
    #[serde(default)]
    pub project_root: String,
    pub pipeline_name: String,
    #[serde(default)]
    pub runner_image: String,
    #[serde(default)]
    pub cuenv_pin: String,
    #[serde(default)]
    pub deadline_secs: u64,
    pub state: String,
    #[serde(default)]
    pub latest_attempt: u32,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_by: Option<String>,
    /// `schedule` or `person`, when the forge started it on the default branch without a push.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    /// The values the run has for its pipeline's inputs.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub inputs: BTreeMap<String, String>,
    #[serde(flatten)]
    pub rest: tartan_ext::serde_json::Map<String, Value>,
}

impl RunRecord {
    /// What started it: `push`, `schedule` or `manual`.
    pub fn trigger(&self) -> &str {
        match self.origin.as_deref() {
            Some("schedule") => "schedule",
            _ => &self.trigger_kind,
        }
    }
}

/// One attempt at a run (`CiAttemptView`, without its lease token).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Attempt {
    pub attempt_id: String,
    pub attempt_number: u32,
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dispatched_at_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at_ms: Option<i64>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

impl Attempt {
    /// Why a queued attempt has not started, when an environment holds it.
    fn waits_for(&self) -> Option<&str> {
        self.summary.as_deref().filter(|_| self.state == "queued")
    }
}

/// A run and its attempts, newest first.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Run {
    pub run: RunRecord,
    #[serde(default)]
    pub attempts: Vec<Attempt>,
}

/// How a state reads.
pub struct Status {
    pub label: &'static str,
    pub tone: Tone,
    pub active: bool,
}

pub fn status(state: &str) -> Status {
    let (label, tone, active) = match state {
        "queued" => ("Queued", Tone::Neutral, true),
        "dispatching" => ("Starting", Tone::Info, true),
        "running" => ("Running", Tone::Info, true),
        "cancelling" => ("Cancelling", Tone::Warning, true),
        "passed" => ("Passed", Tone::Success, false),
        "passed_no_work" => ("Passed, nothing to run", Tone::Success, false),
        "failed" => ("Failed", Tone::Danger, false),
        "report_invalid" => ("Invalid report", Tone::Danger, false),
        "timed_out" => ("Timed out", Tone::Danger, false),
        "infra_error" => ("Infrastructure error", Tone::Warning, false),
        "cancelled" => ("Cancelled", Tone::Muted, false),
        "superseded" => ("Superseded", Tone::Muted, false),
        _ => ("Unknown", Tone::Neutral, false),
    };
    Status {
        label,
        tone,
        active,
    }
}

/// The list's status icon, by state.
pub const ICONS: &[(&str, &str)] = &[
    ("queued", "circle-dashed"),
    ("dispatching", "circle-dashed"),
    ("running", "play"),
    ("cancelling", "circle-dashed"),
    ("passed", "check"),
    ("passed_no_work", "check"),
    ("failed", "x"),
    ("report_invalid", "alert"),
    ("timed_out", "alert"),
    ("infra_error", "alert"),
    ("cancelled", "skip"),
    ("superseded", "skip"),
];

/// The list's status icon tone, by state.
pub const TONES: &[(&str, Tone)] = &[
    ("queued", Tone::Neutral),
    ("dispatching", Tone::Info),
    ("running", Tone::Info),
    ("cancelling", Tone::Warning),
    ("passed", Tone::Success),
    ("passed_no_work", Tone::Success),
    ("failed", Tone::Danger),
    ("report_invalid", Tone::Danger),
    ("timed_out", Tone::Danger),
    ("infra_error", Tone::Warning),
    ("cancelled", Tone::Muted),
    ("superseded", Tone::Muted),
];

/// The outcome badge's tone, by its label.
pub const LABEL_TONES: &[(&str, Tone)] = &[
    ("Queued", Tone::Neutral),
    ("Starting", Tone::Info),
    ("Running", Tone::Info),
    ("Cancelling", Tone::Warning),
    ("Passed", Tone::Success),
    ("Passed, nothing to run", Tone::Success),
    ("Failed", Tone::Danger),
    ("Invalid report", Tone::Danger),
    ("Timed out", Tone::Danger),
    ("Infrastructure error", Tone::Warning),
    ("Cancelled", Tone::Muted),
    ("Superseded", Tone::Muted),
];

/// The outcomes a list narrows to.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    All,
    Active,
    Failed,
    Passed,
}

impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Outcome::All => "all",
            Outcome::Active => "active",
            Outcome::Failed => "failed",
            Outcome::Passed => "passed",
        }
    }

    /// The states under this outcome, or `None` for every state.
    pub fn states(self) -> Option<&'static [&'static str]> {
        match self {
            Outcome::All => None,
            Outcome::Active => Some(&["queued", "dispatching", "running", "cancelling"]),
            Outcome::Failed => Some(&["failed", "report_invalid", "timed_out", "infra_error"]),
            Outcome::Passed => Some(&["passed", "passed_no_work"]),
        }
    }
}

/// `main` for `refs/heads/main`.
pub fn short_ref(name: &str) -> &str {
    name.strip_prefix("refs/heads/")
        .or_else(|| name.strip_prefix("refs/tags/"))
        .unwrap_or(name)
}

/// `1h 2m`, `3m 4s`, `12s`.
pub fn duration_ms(ms: i64) -> String {
    let s = (ms.max(0) + 500) / 1000;
    if s < 60 {
        format!("{s}s")
    } else if s < 3600 {
        format!("{}m {}s", s / 60, s % 60)
    } else {
        format!("{}h {}m", s / 3600, (s % 3600) / 60)
    }
}

fn first_line(text: &str, max: usize) -> String {
    let line = text.lines().next().unwrap_or_default().trim();
    if line.chars().count() > max {
        format!("{}…", line.chars().take(max - 1).collect::<String>())
    } else {
        line.to_owned()
    }
}

impl Run {
    /// A row of the `list` tool: the snapshot's fields the list shows, and the run itself.
    pub fn row(&self, n: i64) -> Value {
        let r = &self.run;
        let latest = self.attempts.first();
        let mut detail = vec![
            short_ref(&r.ref_name).to_owned(),
            r.head_sha.chars().take(7).collect(),
        ];
        match r.trigger() {
            "schedule" => detail.push("scheduled".into()),
            "manual" => detail.push("dispatched".into()),
            _ => {}
        }
        if r.latest_attempt > 1 {
            detail.push(format!("attempt {}", r.latest_attempt));
        }
        if !status(&r.state).active {
            detail.push(duration_ms(r.updated_at_ms - r.created_at_ms));
        }
        if let Some(waits) = latest.and_then(Attempt::waits_for) {
            detail.push(first_line(waits, 140));
        }
        if let Some(reason) = latest
            .and_then(|a| a.failure_reason.as_deref())
            .filter(|s| !s.is_empty())
            && !matches!(r.state.as_str(), "passed" | "passed_no_work")
        {
            detail.push(first_line(reason, 140));
        }
        json!({
            "n": n,
            "run_id": r.run_id,
            "state": r.state,
            "status": status(&r.state).label,
            "title": format!("{} / {}", r.project_name, r.pipeline_name),
            "project": r.project_name,
            "pipeline": r.pipeline_name,
            "ref": r.ref_name,
            "sha": r.head_sha,
            "trigger": r.trigger(),
            "attempts": r.latest_attempt,
            "created_at_ms": r.created_at_ms,
            "updated_at_ms": r.updated_at_ms,
            "detail": detail.join(" · "),
            // It passed without a machine.
            "skipped": r.state == "passed_no_work" && latest.is_some_and(|a| a.dispatched_at_ms.is_none()),
        })
    }

    /// The attempts as a timeline, oldest first: queued, started and how each ended.
    pub fn moments(&self) -> Vec<Moment> {
        let mut out = vec![];
        for a in self.attempts.iter().rev() {
            let n = a.attempt_number;
            out.push(Moment {
                time: u64::try_from(a.created_at_ms).unwrap_or_default(),
                text: match a.waits_for() {
                    Some(waits) => format!("Attempt {n} queued: {waits}"),
                    None => format!("Attempt {n} queued"),
                },
                tone: Some(Tone::Muted),
                ..Default::default()
            });
            if let Some(at) = a.dispatched_at_ms {
                let on = a
                    .instance_id
                    .as_deref()
                    .map(|id| format!(" on instance {id}"))
                    .unwrap_or_default();
                out.push(Moment {
                    time: u64::try_from(at).unwrap_or_default(),
                    text: format!("Attempt {n} started{on}"),
                    tone: Some(Tone::Info),
                    ..Default::default()
                });
            }
            let state = status(&a.state);
            if state.active {
                continue;
            }
            let end = a.completed_at_ms.unwrap_or(a.updated_at_ms);
            let mut text = format!("Attempt {n}: {}", state.label);
            if let Some(code) = a.exit_code {
                text.push_str(&format!(" · exit code {code}"));
            }
            if let Some(start) = a.dispatched_at_ms {
                text.push_str(&format!(" · ran {}", duration_ms(end - start)));
            }
            let mut body = vec![];
            if let Some(summary) = a.summary.as_deref().filter(|s| !s.is_empty())
                && a.failure_reason.as_deref() != Some(summary)
            {
                body.push(ui::text(summary));
            }
            if let Some(reason) = a.failure_reason.as_deref().filter(|s| !s.is_empty()) {
                body.push(ui::code(reason, None));
            }
            out.push(Moment {
                time: u64::try_from(end).unwrap_or_default(),
                text,
                tone: Some(state.tone),
                body: (!body.is_empty()).then(|| ui::stack(body)),
                ..Default::default()
            });
        }
        out
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn sample(state: &str, reason: Option<&str>) -> Run {
        tartan_ext::serde_json::from_value(json!({
            "run": {
                "run_id": "run_1", "repo_id": "r", "dedupe_key": "k", "trigger_kind": "push",
                "ref_name": "refs/heads/main", "host_seq": 3, "head_sha": "a".repeat(40),
                "project_name": "tartan", "project_root": "projects/tartan",
                "pipeline_name": "image", "policy_revision": "p", "runner_image": "img",
                "cuenv_pin": "0.92.0", "trust_tier": "t", "deadline_secs": 900,
                "state": state, "latest_attempt": 1, "created_at_ms": 1_000,
                "updated_at_ms": 12_000,
            },
            "attempts": [{
                "attempt_id": "att_1", "run_id": "run_1", "repo_id": "r", "attempt_number": 1,
                "state": state, "lease_expires_at_ms": 5, "instance_id": "vpjc259jc5k8c",
                "failure_reason": reason, "dispatched_at_ms": 2_000, "completed_at_ms": 12_000,
                "created_at_ms": 1_000, "updated_at_ms": 12_000,
            }],
        }))
        .unwrap()
    }

    #[test]
    fn a_failed_run_lists_why_and_keeps_every_field() {
        let run = sample("infra_error", Some("network is unreachable\nmore"));
        let row = run.row(7);
        assert_eq!(row["status"], "Infrastructure error");
        assert_eq!(row["title"], "tartan / image");
        assert_eq!(
            row["detail"],
            "main · aaaaaaa · 11s · network is unreachable"
        );
        let stored = tartan_ext::serde_json::to_value(&run).unwrap();
        assert_eq!(stored["run"]["dedupe_key"], "k");
        assert!(stored["attempts"][0].get("lease_token").is_none());
    }

    #[test]
    fn a_pass_shows_no_reason_and_the_timeline_ends_in_its_outcome() {
        let run = sample("passed", None);
        assert_eq!(run.row(1)["detail"], "main · aaaaaaa · 11s");
        let moments = run.moments();
        assert_eq!(moments.len(), 3);
        assert_eq!(
            moments[1].text,
            "Attempt 1 started on instance vpjc259jc5k8c"
        );
        assert_eq!(moments[2].text, "Attempt 1: Passed · ran 10s");
    }

    #[test]
    fn a_held_run_says_what_it_waits_for() {
        let mut run = sample("queued", None);
        run.attempts[0].dispatched_at_ms = None;
        run.attempts[0].summary = Some("waits for approval to use production".into());
        assert_eq!(
            run.row(1)["detail"],
            "main · aaaaaaa · waits for approval to use production"
        );
        assert_eq!(
            run.moments()[0].text,
            "Attempt 1 queued: waits for approval to use production"
        );
    }

    #[test]
    fn outcomes_cover_every_finished_state() {
        for (state, _) in ICONS {
            let s = status(state);
            let listed = [Outcome::Active, Outcome::Failed, Outcome::Passed]
                .iter()
                .any(|o| o.states().unwrap().contains(state));
            assert!(
                listed || matches!(*state, "cancelled" | "superseded"),
                "{state}"
            );
            assert_ne!(s.label, "Unknown");
        }
    }
}
