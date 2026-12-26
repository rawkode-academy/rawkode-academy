//! Gates on CI runs: before a run whose pipeline names an environment starts, the forge asks each
//! extension installed on the repository whose manifest lists `ci.start` in `gates`. All of them
//! must allow it. A run waits while one holds it, while one can't answer, and while there is none.
//!
//! Before a push's other runs join the queue, it asks the extensions that list `ci.select` whether
//! they have anything to do, once for all of them.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use anyhow::Result;
use futures_util::future::join_all;
use rivetkit::client::Client;
use rivetkit::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tartan_extensions::GatePoint;

use crate::PlanRef;
use crate::ci::registry::ReleaseTag;
use crate::clients::extension_handle;
use crate::ref_gates::{GatedRepo, gates_at};

/// A run that wants to start in an environment.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunStart {
    /// The environment the pipeline names on the default branch.
    pub environment: String,
    /// The run, and the attempt at it, that would start.
    #[serde(flatten)]
    pub run: GatedRun,
    /// Which attempt at the run it is, from 1.
    pub attempt: u32,
    /// Who asked for a later attempt, if somebody did.
    pub requested_by: Option<String>,
    /// The runs of any project that have started in the same environment and not ended.
    pub in_flight: Vec<GatedRun>,
}

/// One attempt at a run, as gates see it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatedRun {
    /// The run.
    pub run_id: String,
    /// The attempt.
    pub attempt_id: String,
    /// The cuenv project.
    pub project: String,
    /// Its pipeline.
    pub pipeline: String,
    /// The full name of the ref whose push made the run.
    #[serde(rename = "ref")]
    pub ref_name: String,
    /// The commit it runs.
    pub sha: String,
}

/// Asks an installation whether a run may start.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GateRun {
    /// The plan the installation was found in.
    pub plan: PlanRef,
    /// The run.
    pub start: RunStart,
}

/// An answer to [`GateRun`], and of every gate together.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RunGateReply {
    /// The run may start.
    Allow {
        /// What it may reach besides what every run may.
        hosts: BTreeSet<String>,
        /// The tags that follow its images, which it moves once it passed.
        #[serde(default)]
        tags: BTreeSet<ReleaseTag>,
    },
    /// It has to wait, for the reason given. The forge asks again.
    Hold(String),
    /// It may never start, for the reason given.
    Refuse(String),
}

impl Action for GateRun {
    type Output = RunGateReply;

    const NAME: &'static str = "gateRun";
}

/// Asks every gate. One refusal refuses the run, and else one hold holds it.
pub async fn ask_run_gates(
    client: &Client,
    repo: &GatedRepo<'_>,
    start: &RunStart,
) -> Result<RunGateReply> {
    let gates = gates_at(client, repo.id, GatePoint::CiStart).await?;
    if gates.is_empty() {
        return Ok(RunGateReply::Hold(format!(
            "no extension of this repository decides what may run in {}",
            start.environment
        )));
    }
    let mut allowed = BTreeSet::new();
    let mut moved = BTreeSet::new();
    let mut held = None;
    for gate in gates {
        let answer = extension_handle(client, &gate.installation_id, repo.pool.clone())?
            .send(GateRun {
                plan: gate.plan(repo.id),
                start: start.clone(),
            })
            .await;
        match answer {
            Ok(RunGateReply::Allow { hosts, tags }) => {
                allowed.extend(hosts);
                moved.extend(tags);
            }
            Ok(RunGateReply::Hold(message)) => held = Some(message),
            Ok(refused @ RunGateReply::Refuse(_)) => return Ok(refused),
            Err(error) => {
                tracing::warn!(extension = %gate.extension_id, %error, "a run gate failed");
                held = Some(format!("{} could not check this run", gate.extension_id));
            }
        }
    }
    Ok(held.map_or(
        RunGateReply::Allow {
            hosts: allowed,
            tags: moved,
        },
        RunGateReply::Hold,
    ))
}

/// A push's runs that have not joined the queue yet.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunSelect {
    /// The runs, all of one push.
    pub runs: Vec<SelectableRun>,
}

/// One of them, with what a machine would get.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectableRun {
    /// The run.
    #[serde(flatten)]
    pub run: GatedRun,
    /// The tested commit it is compared with, `None` when there is none.
    pub baseline: Option<Baseline>,
    /// The version of cuenv.
    pub cuenv_pin: String,
    /// The build image.
    pub runner_image: String,
    /// The build policy.
    pub policy_revision: String,
}

/// A commit of the default branch that a machine tested.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Baseline {
    /// The commit.
    pub sha: String,
    /// The run that tested it.
    pub run_id: String,
    /// When that run passed, in milliseconds since the Unix epoch.
    pub tested_at_ms: i64,
}

/// Asks an installation which runs have anything to do.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GateSelect {
    /// The plan the installation was found in.
    pub plan: PlanRef,
    /// The runs.
    pub select: RunSelect,
}

impl Action for GateSelect {
    type Output = BTreeMap<String, RunNeed>;

    const NAME: &'static str = "gateSelect";
}

/// What an extension says about one run.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunNeed {
    /// Its answer, if it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<Need>,
    /// Why, for whoever looks at the run.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub message: String,
    /// What it based that on. The forge keeps it with the run and doesn't read it.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub evidence: Value,
}

/// Whether a run needs a machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Need {
    /// Nothing it reads has changed since its baseline.
    NothingToDo,
    /// It has to run.
    Machine,
}

/// What every gate said about one run, as the run keeps it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selection {
    /// How long the question took, in milliseconds.
    pub took_ms: u64,
    /// The answers, of the extensions that had something to say or failed.
    pub answers: Vec<SelectAnswer>,
}

/// One extension's part of a [`Selection`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectAnswer {
    /// The extension.
    pub extension: String,
    /// It failed, or its answer came too late.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub failed: bool,
    /// What it said.
    #[serde(flatten)]
    pub need: RunNeed,
}

impl Selection {
    /// Why the run passes without a machine, or `None` when it needs one: one extension must say
    /// so, none may ask for a machine, and none may have failed.
    #[must_use]
    pub fn nothing_to_do(&self) -> Option<&str> {
        if self
            .answers
            .iter()
            .any(|said| said.failed || said.need.answer == Some(Need::Machine))
        {
            return None;
        }
        self.answers
            .iter()
            .find(|said| said.need.answer == Some(Need::NothingToDo))
            .map(|said| said.need.message.as_str())
    }
}

/// Asks every gate about all of a push's runs, and says for each run what they answered within
/// `limit`. Empty when no extension lists the gate, or the repository can't say which do.
pub async fn ask_select_gates(
    client: &Client,
    repo: &GatedRepo<'_>,
    select: &RunSelect,
    limit: Duration,
) -> BTreeMap<String, Selection> {
    let started = std::time::Instant::now();
    let gates =
        match tokio::time::timeout(limit, gates_at(client, repo.id, GatePoint::CiSelect)).await {
            Ok(Ok(gates)) => gates,
            Ok(Err(error)) => {
                tracing::warn!(repo_id = %repo.id, %error, "could not list the gates of its runs");
                return BTreeMap::new();
            }
            Err(_) => {
                tracing::warn!(repo_id = %repo.id, "listing the gates of its runs took too long");
                return BTreeMap::new();
            }
        };
    let left = limit.saturating_sub(started.elapsed());
    let answers = join_all(gates.iter().map(|gate| async move {
        let ask = async {
            extension_handle(client, &gate.installation_id, repo.pool.clone())?
                .send(GateSelect {
                    plan: gate.plan(repo.id),
                    select: select.clone(),
                })
                .await
        };
        let answer = match tokio::time::timeout(left, ask).await {
            Ok(answer) => answer,
            Err(_) => Err(anyhow::anyhow!("no answer in time")),
        };
        if let Err(error) = &answer {
            tracing::warn!(extension = %gate.extension_id, %error, "a run gate failed");
        }
        (gate.extension_id.clone(), answer.ok())
    }))
    .await;
    let took_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    if answers.is_empty() {
        return BTreeMap::new();
    }
    select
        .runs
        .iter()
        .map(|run| {
            let answers = answers
                .iter()
                .filter_map(|(extension, answer)| {
                    Some(SelectAnswer {
                        extension: extension.clone(),
                        failed: answer.is_none(),
                        need: match answer {
                            Some(needs) => needs.get(&run.run.run_id)?.clone(),
                            None => RunNeed::default(),
                        },
                    })
                })
                .collect();
            (run.run.run_id.clone(), Selection { took_ms, answers })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(answer: Option<Need>) -> SelectAnswer {
        SelectAnswer {
            extension: "one.example.com".to_owned(),
            failed: false,
            need: RunNeed {
                answer,
                message: "why".to_owned(),
                evidence: Value::Null,
            },
        }
    }

    fn passes(answers: Vec<SelectAnswer>) -> bool {
        let selection = Selection {
            took_ms: 1,
            answers,
        };
        selection.nothing_to_do().is_some()
    }

    #[test]
    fn only_a_clear_answer_skips_a_run() {
        let nothing = || said(Some(Need::NothingToDo));
        assert!(passes(vec![nothing()]));
        assert!(passes(vec![said(None), nothing()]));
        assert!(!passes(vec![]));
        assert!(!passes(vec![said(None)]));
        assert!(!passes(vec![nothing(), said(Some(Need::Machine))]));
        let failed = SelectAnswer {
            failed: true,
            ..said(None)
        };
        assert!(!passes(vec![nothing(), failed]));
    }
}
