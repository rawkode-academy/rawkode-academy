//! Forge-wide declarations from the one repository trusted by the deployment.
//!
//! The gateway can export and preview. Only the repository actor applies a plan,
//! after the ordinary main-branch signing and package checks.
mod apply;
mod plan;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, VecDeque};

use anyhow::{Result, ensure};
use rivetkit::client::Client;
use serde::Serialize;
use tartan_config::Inventory;

use crate::actors::forge::ListPlacements;
use crate::{
    ListChildren, ListSubscribers, MoveQuery, NodeKind, NodePath, RootGroup, forge_handle,
    group_handle,
};

pub(crate) use apply::reconcile;
pub use plan::Plan;

/// Cap traversal across actors and refuse partial exports.
const MAX_NODES: usize = 4096;

#[derive(Clone, Debug, Serialize)]
struct Node {
    kind: NodeKind,
    id: String,
    pool: Option<String>,
}

/// A complete owner-only view. The `inventory` field can be written directly
/// into the root CUE package. The `nodes` field is observational metadata.
#[derive(Default, Debug, Serialize)]
pub struct Snapshot {
    inventory: Inventory,
    nodes: BTreeMap<NodePath, Node>,
}

async fn check_moves(client: &Client) -> Result<()> {
    ensure!(
        forge_handle(client)?
            .send(MoveQuery::default())
            .await?
            .is_none(),
        "the forge tree is moving, retry the inventory when the move finishes"
    );
    Ok(())
}

/// Reads the actual tree and explicit overrides, without warming every repository.
/// Never interpret an unavailable group as an empty one.
pub async fn snapshot(client: &Client) -> Result<Snapshot> {
    check_moves(client).await?;
    let forge = forge_handle(client)?;
    let root = forge.send(RootGroup {}).await?;
    let mut queue = VecDeque::from([(NodePath::root(), root.id, None)]);
    let mut state = Snapshot::default();
    while let Some((parent, id, pool)) = queue.pop_front() {
        for child in group_handle(client, &id, pool)?
            .send(ListChildren {})
            .await?
        {
            ensure!(
                state.nodes.len() < MAX_NODES,
                "forge inventory exceeds {MAX_NODES} nodes"
            );
            ensure!(
                child.path.parent().as_ref() == Some(&parent) && child.parent_id == id,
                "the tree changed during inventory collection"
            );
            match child.kind {
                NodeKind::Group => {
                    state.inventory.groups.push(child.path.to_string());
                    queue.push_back((child.path.clone(), child.id.clone(), child.pool.clone()));
                }
                NodeKind::Repo => state.inventory.repositories.push(child.path.to_string()),
            }
            let previous = state.nodes.insert(
                child.path,
                Node {
                    kind: child.kind,
                    id: child.id,
                    pool: child.pool,
                },
            );
            ensure!(
                previous.is_none(),
                "a node changed during inventory collection"
            );
        }
    }
    state.inventory.placements = forge.send(ListPlacements {}).await?;
    state.inventory.subscribers = forge
        .send(ListSubscribers {})
        .await?
        .into_iter()
        .map(|s| (s.name.to_string(), s.pattern.to_string()))
        .collect();
    check_moves(client).await?;
    Ok(state)
}
