//! Gates on CI runs: before a run whose pipeline names an environment starts, the forge asks each
//! extension installed on the repository whose manifest lists `ci.start` in `gates`. All of them
//! must allow it. A run waits while one holds it, while one can't answer, and while there is none.

use std::collections::BTreeSet;

use anyhow::Result;
use rivetkit::client::Client;
use rivetkit::prelude::*;
use serde::{Deserialize, Serialize};
use tartan_extensions::GatePoint;

use crate::PlanRef;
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
    let mut held = None;
    for gate in gates {
        let answer = extension_handle(client, &gate.installation_id, repo.pool.clone())?
            .send(GateRun {
                plan: gate.plan(repo.id),
                start: start.clone(),
            })
            .await;
        match answer {
            Ok(RunGateReply::Allow { hosts }) => allowed.extend(hosts),
            Ok(RunGateReply::Hold(message)) => held = Some(message),
            Ok(refused @ RunGateReply::Refuse(_)) => return Ok(refused),
            Err(error) => {
                tracing::warn!(extension = %gate.extension_id, %error, "a run gate failed");
                held = Some(format!("{} could not check this run", gate.extension_id));
            }
        }
    }
    Ok(held.map_or(RunGateReply::Allow { hosts: allowed }, RunGateReply::Hold))
}
