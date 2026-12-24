//! Gates on ref updates: before a push or a branch update moves a ref, the forge asks each
//! extension installed on the repository whose manifest lists `ref.update` in `gates`. Any of
//! them may refuse it, and one that cannot answer refuses it too.

use anyhow::Result;
use rivetkit::client::Client;
use rivetkit::prelude::*;
use serde::{Deserialize, Serialize};
use tartan_extensions::GatePoint;

use crate::clients::{existing_repo_handle, extension_handle};
use crate::services::services;
use crate::{Caller, InstallationInfo, ListInstallations, PlanRef};

/// Where the gateway puts a push's commits while a gate reads them, before the push's own refs
/// move. No branch, tag or event comes of a ref under it.
pub const INCOMING: &str = "refs/incoming/";

/// One ref a push or an update moves.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefChange {
    /// The full ref name.
    #[serde(rename = "ref")]
    pub ref_name: String,
    /// The commit it points at, `None` when the change creates it.
    pub old: Option<String>,
    /// The commit it moves to, `None` when the change deletes it. For an extension's branch
    /// update it is the commit to land, which a rebase or a squash rewrites.
    pub new: Option<String>,
}

/// How the refs are moved.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RefVia {
    /// A Git push.
    Push,
    /// A branch update that an extension asked for.
    Update {
        /// The extension.
        extension: String,
    },
}

/// Asks an installation whether refs may move.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GateRefs {
    /// The plan the installation was found in; [`ask_ref_gates`] sets it.
    #[serde(default)]
    pub plan: Option<PlanRef>,
    /// The refs, all of one push.
    pub changes: Vec<RefChange>,
    /// How they are moved.
    pub via: RefVia,
    /// Who moves them.
    pub viewer: Caller,
    /// Their rights.
    pub rights: Vec<String>,
}

/// An installation's answer to [`GateRefs`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum GateReply {
    /// The refs may move.
    Allow,
    /// They may not, for the reason given.
    Veto(String),
    /// It can't say until the repository has the push's commits ([`INCOMING`]).
    NeedsCommits,
}

impl Action for GateRefs {
    type Output = GateReply;

    const NAME: &'static str = "gateRefs";
}

/// The repository whose gates are asked.
#[derive(Clone, Debug)]
pub struct GatedRepo<'a> {
    /// Its id.
    pub id: &'a str,
    /// The pool its actors run in.
    pub pool: Option<String>,
}

/// The repository's installations that gate ref updates.
pub async fn ref_gates(client: &Client, repo_id: &str) -> Result<Vec<InstallationInfo>> {
    gates_at(client, repo_id, GatePoint::RefUpdate).await
}

/// The repository's installations whose manifest lists `point` in `gates`.
pub(crate) async fn gates_at(
    client: &Client,
    repo_id: &str,
    point: GatePoint,
) -> Result<Vec<InstallationInfo>> {
    let installed = existing_repo_handle(client, repo_id)?
        .send(ListInstallations::default())
        .await?;
    let mut gates = Vec::new();
    for installation in installed {
        let loaded = services()?
            .extensions
            .load(
                &installation.extension_id,
                &installation.version,
                &installation.digest,
            )
            .await?;
        if loaded.package.manifest.gates.contains(&point) {
            gates.push(installation);
        }
    }
    Ok(gates)
}

/// Asks every gate. One refusal is enough, then one that needs the commits. `Err` when a gate
/// could not answer and none of the others said either.
pub async fn ask_ref_gates(
    client: &Client,
    repo: &GatedRepo<'_>,
    gates: &[InstallationInfo],
    ask: &GateRefs,
) -> Result<GateReply> {
    let mut needed = false;
    let mut failed = None;
    for gate in gates {
        let ask = GateRefs {
            plan: Some(gate.plan(repo.id)),
            ..ask.clone()
        };
        let answer = extension_handle(client, &gate.installation_id, repo.pool.clone())?
            .send(ask)
            .await;
        match answer {
            Ok(GateReply::Allow) => {}
            Ok(GateReply::Veto(message)) => return Ok(GateReply::Veto(message)),
            Ok(GateReply::NeedsCommits) => needed = true,
            Err(error) => {
                failed = Some(
                    error.context(format!("{} could not check this change", gate.extension_id)),
                );
            }
        }
    }
    if needed {
        return Ok(GateReply::NeedsCommits);
    }
    failed.map_or(Ok(GateReply::Allow), Err)
}
