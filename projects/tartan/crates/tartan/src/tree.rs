//! Resolving paths in the forge's tree (design D2): a path is walked from the root group one
//! segment at a time. Nodes are cached with a bounded TTL and capacity so multi-replica deletes
//! and recreations do not serve stale routes forever and memory stays bounded.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use rivetkit::client::Client;
use tartan_config::access::Access;
use tartan_forge::{
    NodeInfo, NodeKind, NodePath, ResolveChild, RootGroup, forge_handle, group_handle,
};
use tokio::sync::{OnceCell, Semaphore, SemaphorePermit};

use crate::ApiError;

/// Default time a resolved tree node stays cached in one gateway process.
const DEFAULT_TTL: Duration = Duration::from_secs(30);
/// Default hard cap on cached tree paths in one gateway process.
const DEFAULT_MAX_ENTRIES: usize = 10_000;
/// How many requests of visitors who are not signed in are answered at once.
const GUEST_REQUESTS: usize = 8;
/// How long such a request waits for its turn before it is refused.
const GUEST_WAIT: Duration = Duration::from_secs(5);
/// When a refused visitor may try again, in seconds.
const GUEST_RETRY_AFTER: u64 = 60;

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

/// Values worked out not long ago, by group. One is worked out at a time, so requests that
/// arrive together ask the actors once.
#[derive(Debug)]
pub(crate) struct Recent<V> {
    values: tokio::sync::Mutex<HashMap<String, (Instant, V)>>,
}

impl<V> Default for Recent<V> {
    fn default() -> Self {
        Self {
            values: tokio::sync::Mutex::new(HashMap::new()),
        }
    }
}

impl<V: Clone> Recent<V> {
    /// The value for `group_id`, from `compute` when there is none younger than `ttl`.
    pub(crate) async fn get<F>(
        &self,
        group_id: &str,
        ttl: Duration,
        compute: F,
    ) -> Result<V, ApiError>
    where
        F: Future<Output = Result<V, ApiError>>,
    {
        let mut values = self.values.lock().await;
        values.retain(|_, (at, _)| at.elapsed() < ttl);
        if let Some((_, value)) = values.get(group_id) {
            return Ok(value.clone());
        }
        let value = compute.await?;
        values.insert(group_id.to_owned(), (Instant::now(), value.clone()));
        Ok(value)
    }

    async fn clear(&self) {
        self.values.lock().await.clear();
    }
}

/// Who may know of a repository.
#[derive(Clone, Debug)]
pub(crate) struct Guard {
    pub(crate) private: bool,
    pub(crate) access: Access,
}

/// A child of a group, with the guards of the repositories it is or holds.
#[derive(Clone, Debug)]
pub(crate) struct Child {
    pub(crate) node: NodeInfo,
    pub(crate) guards: Vec<Guard>,
}

/// The gateway's cache of the tree.
#[derive(Debug)]
pub struct Tree {
    root: OnceCell<String>,
    nodes: Mutex<NodeCache>,
    /// Each group's children and who may see them, for everybody but the forge's owners. It takes
    /// a question to every repository below the group, and each page they open lists the tree.
    pub(crate) children: Recent<Vec<Child>>,
    /// What visitors who are not signed in see of them, as the API answers it.
    pub(crate) guest_views: Recent<Vec<serde_json::Value>>,
    guests: Semaphore,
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
            children: Recent::default(),
            guest_views: Recent::default(),
            guests: Semaphore::new(GUEST_REQUESTS),
            ttl,
            max_entries: max_entries.max(1),
        }
    }

    /// How long what was found stays in use.
    pub(crate) fn ttl(&self) -> Duration {
        self.ttl
    }

    /// Forgets who sees what, once the tree changes here.
    pub(crate) async fn changed(&self) {
        self.children.clear().await;
        self.guest_views.clear().await;
    }

    /// A turn for the request of a visitor who is not signed in. A crawler can ask for more
    /// pages than the actors can answer; then it waits, not the people who are signed in.
    pub(crate) async fn guest_turn(&self) -> Result<SemaphorePermit<'_>, ApiError> {
        match tokio::time::timeout(GUEST_WAIT, self.guests.acquire()).await {
            Ok(Ok(permit)) => Ok(permit),
            _ => Err(ApiError::TooManyRequests {
                message: "too many visitors who are not signed in; try again later".to_owned(),
                retry_after: GUEST_RETRY_AFTER,
            }),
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

    #[tokio::test]
    async fn recent_values_are_worked_out_once_until_they_expire() {
        let recent = Recent::default();
        let asked = std::sync::atomic::AtomicUsize::new(0);
        let get = |ttl| {
            recent.get("group", ttl, async {
                Ok(asked.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
            })
        };
        let long = Duration::from_secs(60);
        let (first, second) = tokio::join!(get(long), get(long));
        assert_eq!((first.expect("first"), second.expect("second")), (0, 0));
        assert_eq!(get(Duration::ZERO).await.expect("expired"), 1);
        recent.clear().await;
        assert_eq!(get(long).await.expect("cleared"), 2);
    }

    #[tokio::test]
    async fn guests_wait_for_a_turn_and_are_then_refused() {
        let tree = Tree::default();
        let mut turns = Vec::new();
        for _ in 0..GUEST_REQUESTS {
            turns.push(tree.guest_turn().await.expect("a turn"));
        }
        assert!(matches!(
            tree.guest_turn().await,
            Err(ApiError::TooManyRequests { .. })
        ));
        turns.pop();
        assert!(tree.guest_turn().await.is_ok());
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
