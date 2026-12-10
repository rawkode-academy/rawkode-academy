//! Resolving paths in the forge's tree (design D2): a path is walked from the root group one
//! segment at a time. Nodes never move, so every node found is cached for the life of the
//! process, as is the root group's id, until this gateway deletes it ([`Tree::forget`]). The
//! cache assumes one gateway: another gateway's deletion is not seen here.

use std::collections::HashMap;
use std::sync::Mutex;

use rivetkit::client::Client;
use tartan_forge::{
    NodeInfo, NodeKind, NodePath, ResolveChild, RootGroup, forge_handle, group_handle,
};
use tokio::sync::OnceCell;

use crate::ApiError;

/// The gateway's cache of the tree.
#[derive(Debug, Default)]
pub struct Tree {
    root: OnceCell<String>,
    nodes: Mutex<HashMap<NodePath, NodeInfo>>,
}

impl Tree {
    /// The root group's id.
    pub(crate) async fn root_id(&self, client: &Client) -> Result<String, ApiError> {
        let id = self
            .root
            .get_or_try_init(|| async {
                let root = forge_handle(client)?.send(RootGroup {}).await?;
                Ok::<_, anyhow::Error>(root.id)
            })
            .await?;
        Ok(id.clone())
    }

    fn cached(&self, path: &NodePath) -> Option<NodeInfo> {
        self.nodes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(path)
            .cloned()
    }

    pub(crate) fn remember(&self, node: &NodeInfo) {
        self.nodes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(node.path.clone(), node.clone());
    }

    /// Drops `path` and every path below it, once the node there is deleted.
    pub(crate) fn forget(&self, path: &NodePath) {
        let prefix = path.segments();
        self.nodes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|cached, _| !cached.segments().starts_with(prefix));
    }

    /// The node at `path`, or `None` when there is none: a segment is unknown, or the path
    /// continues below a repository.
    pub(crate) async fn resolve(
        &self,
        client: &Client,
        path: &NodePath,
    ) -> Result<Option<NodeInfo>, ApiError> {
        if let Some(node) = self.cached(path) {
            return Ok(Some(node));
        }
        // Start from the deepest cached ancestor, else the root.
        let mut parent: Option<NodeInfo> =
            path.ancestors().find_map(|ancestor| self.cached(&ancestor));
        let start = parent.as_ref().map_or(0, |node| node.path.segments().len());
        for slug in &path.segments()[start..] {
            let (group_id, pool) = match &parent {
                Some(node) if node.kind == NodeKind::Repo => return Ok(None),
                Some(node) => (node.id.clone(), node.pool.clone()),
                None => (self.root_id(client).await?, None),
            };
            let child = group_handle(client, &group_id, pool)?
                .send(ResolveChild { slug: slug.clone() })
                .await?;
            let Some(child) = child else {
                return Ok(None);
            };
            self.remember(&child);
            parent = Some(child);
        }
        Ok(parent)
    }

    /// The repository at `path`, or 404.
    pub(crate) async fn repo(
        &self,
        client: &Client,
        path: &NodePath,
    ) -> Result<NodeInfo, ApiError> {
        match self.resolve(client, path).await? {
            Some(node) if node.kind == NodeKind::Repo => Ok(node),
            _ => Err(ApiError::NotFound(format!("repository {path}"))),
        }
    }
}
