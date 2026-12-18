//! Resolving paths in the forge's tree (design D2): a path is walked from the root group one
//! segment at a time. Nodes are cached with a bounded TTL and capacity so multi-replica deletes
//! and recreations do not serve stale routes forever and memory stays bounded.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use rivetkit::client::Client;
use tartan_forge::{
    NodeInfo, NodeKind, NodePath, ResolveChild, RootGroup, forge_handle, group_handle,
};
use tokio::sync::OnceCell;

use crate::ApiError;

/// Default time a resolved tree node stays cached in one gateway process.
const DEFAULT_TTL: Duration = Duration::from_secs(30);
/// Default hard cap on cached tree paths in one gateway process.
const DEFAULT_MAX_ENTRIES: usize = 10_000;

#[derive(Clone, Debug)]
struct CachedNode {
    info: NodeInfo,
    cached_at: Instant,
    last_used: u64,
}

#[derive(Debug, Default)]
struct NodeCache {
    entries: HashMap<NodePath, CachedNode>,
    seq: u64,
}

/// The gateway's cache of the tree.
#[derive(Debug)]
pub struct Tree {
    root: OnceCell<String>,
    nodes: Mutex<NodeCache>,
    ttl: Duration,
    max_entries: usize,
}

impl Default for Tree {
    fn default() -> Self {
        Self::with_limits(DEFAULT_TTL, DEFAULT_MAX_ENTRIES)
    }
}

impl Tree {
    /// Builds a tree cache with an explicit entry TTL and hard capacity cap.
    pub fn with_limits(ttl: Duration, max_entries: usize) -> Self {
        Self {
            root: OnceCell::new(),
            nodes: Mutex::new(NodeCache::default()),
            ttl,
            max_entries: max_entries.max(1),
        }
    }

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
        let mut cache = self
            .nodes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let expired = cache
            .entries
            .get(path)
            .is_some_and(|entry| entry.cached_at.elapsed() >= self.ttl);
        if expired {
            cache.entries.remove(path);
            return None;
        }
        cache.seq = cache.seq.wrapping_add(1);
        let seq = cache.seq;
        let entry = cache.entries.get_mut(path)?;
        entry.last_used = seq;
        Some(entry.info.clone())
    }

    pub(crate) fn remember(&self, node: &NodeInfo) {
        let now = Instant::now();
        let mut cache = self
            .nodes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        cache.seq = cache.seq.wrapping_add(1);
        let seq = cache.seq;
        if !cache.entries.contains_key(&node.path) && cache.entries.len() >= self.max_entries {
            let ttl = self.ttl;
            cache
                .entries
                .retain(|_, entry| now.saturating_duration_since(entry.cached_at) < ttl);
            if cache.entries.len() >= self.max_entries {
                let target_len = self.max_entries - (self.max_entries / 10).max(1);
                let to_evict = cache.entries.len().saturating_sub(target_len);
                let mut order: Vec<(u64, NodePath)> = cache
                    .entries
                    .iter()
                    .map(|(path, entry)| (entry.last_used, path.clone()))
                    .collect();
                if to_evict < order.len() {
                    order.select_nth_unstable_by_key(to_evict, |(used, _)| *used);
                }
                for (_, victim) in order.into_iter().take(to_evict) {
                    cache.entries.remove(&victim);
                }
            }
        }
        cache.entries.insert(
            node.path.clone(),
            CachedNode {
                info: node.clone(),
                cached_at: now,
                last_used: seq,
            },
        );
    }

    /// Drops `path` and every path below it, once the node there is deleted.
    pub(crate) fn forget(&self, path: &NodePath) {
        let prefix = path.segments();
        self.nodes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .entries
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

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_node(path: &str) -> NodeInfo {
        let path: NodePath = path.parse().expect("valid path");
        NodeInfo {
            kind: NodeKind::Repo,
            id: format!("id-{path}"),
            path,
            parent_id: "root".to_owned(),
            pool: None,
            clone_url: None,
            git_location: None,
            open_issues: 0,
        }
    }

    #[test]
    fn tree_cache_expires_after_ttl() {
        let tree = Tree::with_limits(Duration::from_millis(20), 100);
        let node = fake_node("acme/api");
        tree.remember(&node);
        assert!(tree.cached(&node.path).is_some());
        std::thread::sleep(Duration::from_millis(30));
        assert!(tree.cached(&node.path).is_none());
    }

    #[test]
    fn tree_cache_enforces_max_capacity() {
        let tree = Tree::with_limits(Duration::from_secs(60), 10);
        for i in 0..50 {
            let node = fake_node(&format!("acme/repo-{i}"));
            tree.remember(&node);
            let len = tree
                .nodes
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .entries
                .len();
            assert!(len <= 10, "tree cache exceeded capacity: {len}");
        }
    }
}
