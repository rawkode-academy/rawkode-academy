//! Gates on ref updates: before a push or a branch update moves a ref, the forge asks each
//! extension installed on the repository whose manifest lists `ref.update` in `gates`. Any of
//! them may refuse it, and one that cannot answer refuses it too.

use anyhow::Result;
use rivetkit::client::Client;
use rivetkit::prelude::*;
use serde::{Deserialize, Serialize};
use tartan_extensions::GatePoint;

use crate::clients::{existing_extension_handle, existing_repo_handle};
use crate::services::services;
use crate::{Caller, InstallationInfo, ListInstallations};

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
}

impl Action for GateRefs {
    type Output = GateReply;

    const NAME: &'static str = "gateRefs";
}

/// The repository's installations that gate ref updates.
pub async fn ref_gates(client: &Client, repo_id: &str) -> Result<Vec<InstallationInfo>> {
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
        if loaded
            .package
            .manifest
            .gates
            .contains(&GatePoint::RefUpdate)
        {
            gates.push(installation);
        }
    }
    Ok(gates)
}

/// Asks every gate, and returns why the refs may not move, if they may not. `Err` when a gate
/// could not answer and none refused.
pub async fn ask_ref_gates(
    client: &Client,
    gates: &[InstallationInfo],
    ask: &GateRefs,
) -> Result<Option<String>> {
    let mut failed = None;
    for gate in gates {
        let answer = existing_extension_handle(client, &gate.installation_id)?
            .send(ask.clone())
            .await;
        match answer {
            Ok(GateReply::Allow) => {}
            Ok(GateReply::Veto(message)) => return Ok(Some(message)),
            Err(error) => {
                failed = Some(
                    error.context(format!("{} could not check this change", gate.extension_id)),
                );
            }
        }
    }
    failed.map_or(Ok(None), Err)
}
