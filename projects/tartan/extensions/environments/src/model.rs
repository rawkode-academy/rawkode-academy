//! The settings, and what the forge says about runs.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use tartan_ext::serde_json::{self, Value};

/// One environment's rules. The settings schema checks the text of each.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Environment {
    #[serde(default = "main_only")]
    pub branches: Vec<String>,
    #[serde(default)]
    pub approval: bool,
    #[serde(default)]
    pub hosts: Vec<String>,
    /// Release tags, by the tag's name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tags: BTreeMap<String, ReleaseTag>,
}

/// What a release tag follows: an image of one pipeline.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ReleaseTag {
    pub project: String,
    pub pipeline: String,
    /// Relative to the repository's path.
    pub image: String,
}

fn main_only() -> Vec<String> {
    vec!["main".to_owned()]
}

impl Environment {
    /// Whether a run for `ref_name` may use it. A tag never may.
    pub fn takes(&self, ref_name: &str) -> bool {
        let Some(branch) = ref_name.strip_prefix("refs/heads/") else {
            return false;
        };
        self.branches
            .iter()
            .any(|pattern| match pattern.strip_suffix('*') {
                Some(start) => branch.starts_with(start),
                None => branch == pattern,
            })
    }
}

/// The environments in `config`, or why they can't be read. One that can't be read stops every
/// run, so a mistake never opens an environment.
pub fn configured(config: &Value) -> Result<BTreeMap<String, Environment>, String> {
    let environments: BTreeMap<String, Environment> = match config.get("environments") {
        None | Some(Value::Null) => return Ok(BTreeMap::new()),
        Some(environments) => {
            serde_json::from_value(environments.clone()).map_err(|error| error.to_string())?
        }
    };
    let mut seen = BTreeSet::new();
    for environment in environments.values() {
        for (tag, rule) in &environment.tags {
            if !seen.insert((&rule.image, tag)) {
                return Err(format!("two rules move the tag {tag} of {}", rule.image));
            }
        }
    }
    Ok(environments)
}

/// `main` for `refs/heads/main`.
pub fn short_ref(name: &str) -> &str {
    name.strip_prefix("refs/heads/")
        .or_else(|| name.strip_prefix("refs/tags/"))
        .unwrap_or(name)
}

/// One attempt at a run as gates receive it. `ci.start` flattens it beside the rest.
#[derive(Clone, Debug, Deserialize)]
pub struct GatedRun {
    pub attempt_id: String,
    pub project: String,
    pub pipeline: String,
    #[serde(rename = "ref")]
    pub ref_name: String,
    pub sha: String,
}

/// The input of `ci.start`.
#[derive(Clone, Debug, Deserialize)]
pub struct Start {
    pub environment: String,
    #[serde(flatten)]
    pub run: GatedRun,
    pub in_flight: Vec<GatedRun>,
}

/// What somebody decided about an attempt.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Verdict {
    pub approved: bool,
    pub account: String,
    pub at_ms: i64,
}

/// What a run gets from its environment.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Clearance {
    pub hosts: Vec<String>,
    /// The images whose tags it moves, each with the tag.
    pub tags: Vec<(String, String)>,
}

/// What `ci.start` answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    Start(Clearance),
    Wait(String),
    Never(String),
}

/// Whether `start` may go ahead now. Two runs of one pipeline never deploy to an environment at
/// the same time, so the later one can't finish first.
pub fn decide(
    environments: &BTreeMap<String, Environment>,
    start: &Start,
    verdict: Option<&Verdict>,
) -> Answer {
    let name = &start.environment;
    let Some(environment) = environments.get(name) else {
        return Answer::Never(format!(
            "{name} is not one of this repository's environments"
        ));
    };
    if !environment.takes(&start.run.ref_name) {
        return Answer::Never(format!(
            "{} may not use {name}",
            short_ref(&start.run.ref_name)
        ));
    }
    match verdict {
        Some(verdict) if !verdict.approved => {
            return Answer::Never(format!("rejected for {name}"));
        }
        None if environment.approval => {
            return Answer::Wait(format!("waits for approval to use {name}"));
        }
        _ => {}
    }
    let ahead = start.in_flight.iter().find(|other| {
        other.attempt_id != start.run.attempt_id
            && other.project == start.run.project
            && other.pipeline == start.run.pipeline
    });
    if let Some(ahead) = ahead {
        return Answer::Wait(format!(
            "waits for {} to finish in {name}",
            ahead.sha.chars().take(7).collect::<String>()
        ));
    }
    let moves = |rule: &ReleaseTag| {
        rule.project == start.run.project && rule.pipeline == start.run.pipeline
    };
    Answer::Start(Clearance {
        hosts: environment.hosts.clone(),
        tags: environment
            .tags
            .iter()
            .filter(|(_, rule)| moves(rule))
            .map(|(tag, rule)| (rule.image.clone(), tag.clone()))
            .collect(),
    })
}

/// The parts of `ci.run.updated` this keeps.
#[derive(Clone, Debug, Deserialize)]
pub struct Report {
    pub run: Run,
    #[serde(default)]
    pub attempts: Vec<ReportedAttempt>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Run {
    pub run_id: String,
    pub ref_name: String,
    pub head_sha: String,
    pub project_name: String,
    pub pipeline_name: String,
    #[serde(default)]
    pub inputs: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ReportedAttempt {
    pub attempt_id: String,
    pub attempt_number: u32,
    pub state: String,
    pub environment: Option<String>,
    pub requested_by: Option<String>,
    pub summary: Option<String>,
    pub failure_reason: Option<String>,
    pub completed_at_ms: Option<i64>,
    pub created_at_ms: i64,
}

/// An attempt at a run in an environment.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Attempt {
    pub attempt_id: String,
    pub run_id: String,
    pub environment: String,
    pub project: String,
    pub pipeline: String,
    #[serde(rename = "ref")]
    pub ref_name: String,
    pub sha: String,
    /// The values the run has for its pipeline's inputs.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub inputs: BTreeMap<String, String>,
    pub number: u32,
    pub state: String,
    pub requested_by: Option<String>,
    pub detail: Option<String>,
    pub created_ms: i64,
    pub completed_ms: Option<i64>,
}

impl Report {
    /// The attempts that named an environment.
    pub fn in_environments(self) -> impl Iterator<Item = Attempt> {
        let run = self.run;
        self.attempts.into_iter().filter_map(move |attempt| {
            Some(Attempt {
                environment: attempt.environment?,
                attempt_id: attempt.attempt_id,
                run_id: run.run_id.clone(),
                project: run.project_name.clone(),
                pipeline: run.pipeline_name.clone(),
                ref_name: run.ref_name.clone(),
                sha: run.head_sha.clone(),
                inputs: run.inputs.clone(),
                number: attempt.attempt_number,
                state: attempt.state,
                requested_by: attempt.requested_by,
                detail: attempt.failure_reason.or(attempt.summary),
                created_ms: attempt.created_at_ms,
                completed_ms: attempt.completed_at_ms,
            })
        })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use tartan_ext::serde_json::json;

    use super::*;

    fn environments() -> BTreeMap<String, Environment> {
        configured(&json!({"environments": {
            "production": {"hosts": ["api.example.com"]},
            "guarded": {"approval": true},
            "plan": {"branches": ["*"]},
            "release": {"branches": ["release/*"]},
        }}))
        .unwrap()
    }

    fn start(environment: &str, ref_name: &str, ahead: &[(&str, &str)]) -> Start {
        serde_json::from_value(json!({
            "environment": environment, "run_id": "run_2", "attempt_id": "att_2", "attempt": 1,
            "project": "web", "pipeline": "deploy", "ref": ref_name, "sha": "b".repeat(40),
            "requested_by": null,
            "in_flight": ahead.iter().map(|(attempt, project)| json!({
                "run_id": "run_1", "attempt_id": attempt, "project": project,
                "pipeline": "deploy", "ref": "refs/heads/main", "sha": "a".repeat(40),
            })).collect::<Vec<_>>(),
        }))
        .unwrap()
    }

    #[test]
    fn only_named_branches_use_an_environment() {
        for (environment, ref_name, starts) in [
            ("production", "refs/heads/main", true),
            ("production", "refs/heads/main2", false),
            ("production", "refs/heads/topic", false),
            ("production", "refs/tags/main", false),
            ("production", "refs/pulls/7/checks", false),
            ("plan", "refs/heads/topic", true),
            ("release", "refs/heads/release/1", true),
            ("release", "refs/heads/main", false),
            ("staging", "refs/heads/main", false),
        ] {
            let answer = decide(&environments(), &start(environment, ref_name, &[]), None);
            assert_eq!(
                matches!(answer, Answer::Start(_)),
                starts,
                "{environment} {ref_name}: {answer:?}"
            );
            assert!(!matches!(answer, Answer::Wait(_)));
        }
        assert_eq!(
            decide(
                &environments(),
                &start("production", "refs/heads/main", &[]),
                None
            ),
            Answer::Start(Clearance {
                hosts: vec!["api.example.com".into()],
                tags: vec![],
            })
        );
    }

    #[test]
    fn a_guarded_environment_waits_for_somebody() {
        let start = start("guarded", "refs/heads/main", &[]);
        let verdict = |approved| Verdict {
            approved,
            account: "acct_1".into(),
            at_ms: 1,
        };
        assert!(matches!(
            decide(&environments(), &start, None),
            Answer::Wait(_)
        ));
        assert_eq!(
            decide(&environments(), &start, Some(&verdict(true))),
            Answer::Start(Clearance::default())
        );
        assert!(matches!(
            decide(&environments(), &start, Some(&verdict(false))),
            Answer::Never(_)
        ));
    }

    #[test]
    fn one_deploy_of_a_pipeline_at_a_time() {
        let of = |ahead: &[(&str, &str)]| {
            decide(
                &environments(),
                &start("production", "refs/heads/main", ahead),
                None,
            )
        };
        assert_eq!(
            of(&[("att_1", "web")]),
            Answer::Wait("waits for aaaaaaa to finish in production".into())
        );
        assert!(matches!(of(&[("att_1", "api")]), Answer::Start(_)));
    }

    #[test]
    fn only_the_named_pipeline_moves_a_release_tag() {
        let rule =
            |project: &str| json!({"project": project, "pipeline": "deploy", "image": "gitops"});
        let tags = |project: &str| {
            let environments = configured(&json!({"environments": {
                "production": {"tags": {"release": rule(project)}},
            }}))
            .unwrap();
            match decide(
                &environments,
                &start("production", "refs/heads/main", &[]),
                None,
            ) {
                Answer::Start(clearance) => clearance.tags,
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(tags("web"), [("gitops".to_owned(), "release".to_owned())]);
        assert!(tags("api").is_empty());
        let twice = configured(&json!({"environments": {
            "production": {"tags": {"release": rule("web")}},
            "staging": {"tags": {"release": rule("api"), "next": rule("api")}},
        }}));
        assert_eq!(
            twice.unwrap_err(),
            "two rules move the tag release of gitops"
        );
    }

    #[test]
    fn settings_that_cannot_be_read_are_an_error() {
        assert!(configured(&json!({"environments": {"production": {"branch": "main"}}})).is_err());
        assert!(configured(&json!({})).unwrap().is_empty());
    }

    #[test]
    fn a_report_keeps_the_attempts_with_an_environment() {
        let report: Report = serde_json::from_value(json!({
            "run": {"run_id": "run_1", "ref_name": "refs/heads/main", "head_sha": "a",
                "project_name": "web", "pipeline_name": "deploy", "state": "queued",
                "inputs": {"track": "beta"}},
            "attempts": [
                {"attempt_id": "att_2", "attempt_number": 2, "state": "queued",
                    "environment": "production", "summary": "waits", "created_at_ms": 2,
                    "requested_by": "acct_1"},
                {"attempt_id": "att_1", "attempt_number": 1, "state": "passed",
                    "created_at_ms": 1},
            ],
        }))
        .unwrap();
        let kept: Vec<_> = report.in_environments().collect();
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].attempt_id, "att_2");
        assert_eq!(kept[0].detail.as_deref(), Some("waits"));
        assert_eq!(kept[0].inputs["track"], "beta");
    }
}
