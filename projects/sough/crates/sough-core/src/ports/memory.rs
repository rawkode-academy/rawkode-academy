//! In-memory implementations of [`LocalStore`], [`SpaceTransport`], [`FeedFetcher`] and [`Clock`].

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::atomic::{AtomicI64, Ordering};

use async_trait::async_trait;
use tokio::sync::Mutex;

use crate::model::{
    AutoPodcast, DownloadedEpisode, FeedItem, FeedKind, Folder, ItemClass, ItemCounts, ItemFilter,
    ItemScope, ItemState, ItemWithState, PendingMutation, PlaybackQueue, SpaceRecord, SpaceRef,
    Subscription, UserPreferences,
};
use crate::ports::{Clock, FeedFetchResult, FeedFetcher, LocalStore, SpaceTransport};
use crate::{Error, Result};

/// Controllable deterministic clock for unit and scenario tests.
#[derive(Debug)]
pub struct FixedClock(AtomicI64);

impl FixedClock {
    /// Creates a clock starting at `ts` Unix seconds.
    #[must_use]
    pub fn new(ts: i64) -> Self {
        Self(AtomicI64::new(ts))
    }

    /// Advances clock by `secs`.
    pub fn advance(&self, secs: i64) {
        self.0.fetch_add(secs, Ordering::SeqCst);
    }

    /// Sets clock to `ts`.
    pub fn set(&self, ts: i64) {
        self.0.store(ts, Ordering::SeqCst);
    }
}

impl Clock for FixedClock {
    fn now_secs(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}

#[derive(Default)]
struct MemoryState {
    meta: BTreeMap<String, String>,
    folders: BTreeMap<String, Folder>,
    subscriptions: BTreeMap<String, Subscription>,
    items: BTreeMap<String, FeedItem>,
    item_states: BTreeMap<String, ItemState>,
    queue: PlaybackQueue,
    preferences: UserPreferences,
    downloads: BTreeMap<String, DownloadedEpisode>,
    outbox: BTreeMap<(String, String), PendingMutation>,
    last_sync_at: Option<i64>,
    space_uri: Option<String>,
}

/// Thread-safe in-memory [`LocalStore`] implementation.
#[derive(Default)]
pub struct MemoryStore {
    inner: Mutex<MemoryState>,
}

impl MemoryState {
    fn visible(&self, item: &FeedItem) -> bool {
        self.meta
            .get("cutoff")
            .and_then(|v| v.parse::<i64>().ok())
            .is_none_or(|t| item.published_at > t)
    }
}
impl MemoryStore {
    /// Creates an empty in-memory store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

fn state_for(states: &BTreeMap<String, ItemState>, item: &FeedItem) -> ItemState {
    states.get(&item.id).cloned().unwrap_or_else(|| ItemState {
        item_id: item.id.clone(),
        feed_id: item.feed_id.clone(),
        item_guid: item.guid.clone(),
        is_read: false,
        is_played: false,
        is_bookmarked: false,
        position_ms: 0,
        duration_ms: item.duration_ms,
        updated_at: 0,
    })
}

#[async_trait]
impl LocalStore for MemoryStore {
    async fn list_folders(&self, include_deleted: bool) -> Result<Vec<Folder>> {
        let g = self.inner.lock().await;
        let mut out: Vec<Folder> = g
            .folders
            .values()
            .filter(|f| include_deleted || !f.deleted)
            .cloned()
            .collect();
        out.sort_by(|a, b| {
            a.sort_order
                .cmp(&b.sort_order)
                .then_with(|| a.name.cmp(&b.name))
        });
        Ok(out)
    }

    async fn upsert_folder(&self, folder: &Folder) -> Result<()> {
        let mut g = self.inner.lock().await;
        g.folders.insert(folder.id.clone(), folder.clone());
        Ok(())
    }

    async fn list_subscriptions(&self, include_deleted: bool) -> Result<Vec<Subscription>> {
        let g = self.inner.lock().await;
        let mut out: Vec<Subscription> = g
            .subscriptions
            .values()
            .filter(|s| include_deleted || !s.deleted)
            .cloned()
            .collect();
        out.sort_by_key(|s| s.display_title().to_lowercase());
        Ok(out)
    }

    async fn get_subscription(&self, feed_id: &str) -> Result<Option<Subscription>> {
        let g = self.inner.lock().await;
        Ok(g.subscriptions.get(feed_id).cloned())
    }

    async fn upsert_subscription(&self, sub: &Subscription) -> Result<()> {
        let mut g = self.inner.lock().await;
        g.subscriptions.insert(sub.id.clone(), sub.clone());
        Ok(())
    }

    async fn upsert_items(&self, _feed_id: &str, items: &[FeedItem]) -> Result<u32> {
        let mut g = self.inner.lock().await;
        let mut inserted = 0u32;
        for item in items {
            if !g.items.contains_key(&item.id) {
                inserted = inserted.saturating_add(1);
            }
            g.items.insert(item.id.clone(), item.clone());
        }
        Ok(inserted)
    }

    async fn prune(
        &self,
        feed: &str,
        through: i64,
        keep: &std::collections::HashSet<String>,
    ) -> Result<()> {
        let mut g = self.inner.lock().await;
        let mut rows: Vec<_> = g
            .items
            .values()
            .filter(|i| i.feed_id == feed && !keep.contains(&i.id))
            .map(|i| (i.published_at, i.id.clone()))
            .collect();
        rows.sort_unstable_by(|a, b| b.cmp(a));
        for (index, (t, id)) in rows.into_iter().enumerate() {
            let episode = g.subscriptions.get(feed).is_some_and(|sub| {
                sub.kind.classify(g.items[&id].is_audio()) == ItemClass::Podcast
            });
            if index >= 1000 || (!episode && t <= through) {
                g.items.remove(&id);
                if g.item_states
                    .get(&id)
                    .is_some_and(|s| !s.is_bookmarked && s.position_ms == 0)
                {
                    g.item_states.remove(&id);
                }
            }
        }
        Ok(())
    }
    async fn list_items(&self, filter: &ItemFilter) -> Result<Vec<ItemWithState>> {
        let g = self.inner.lock().await;
        let query_lower = filter
            .query
            .as_deref()
            .map(str::trim)
            .filter(|q| !q.is_empty())
            .map(str::to_lowercase);

        let mut rows: Vec<ItemWithState> = Vec::new();
        for item in g.items.values() {
            let Some(sub) = g.subscriptions.get(&item.feed_id) else {
                continue;
            };
            let include_history =
                matches!(filter.scope, ItemScope::Downloaded | ItemScope::Bookmarks)
                    || (filter.includes_episode_history()
                        && sub.kind.classify(item.is_audio()) == ItemClass::Podcast);
            if sub.deleted || !(g.visible(item) || include_history) {
                continue;
            }
            if let Some(fid) = &filter.feed_id
                && &item.feed_id != fid
            {
                continue;
            }
            if let Some(folder_id) = &filter.folder_id
                && !sub.folder_ids.iter().any(|id| id == folder_id)
            {
                continue;
            }
            let st = state_for(&g.item_states, item);
            let dl = g.downloads.get(&item.id).map(|d| d.local_path.clone());
            let matches_scope = match filter.scope {
                ItemScope::All => true,
                ItemScope::Unread => {
                    if sub.kind.classify(item.is_audio()) == ItemClass::Podcast {
                        !st.is_played
                    } else {
                        !st.is_read
                    }
                }
                ItemScope::Podcasts => sub.kind.classify(item.is_audio()) == ItemClass::Podcast,
                ItemScope::Articles => sub.kind.classify(item.is_audio()) == ItemClass::Article,
                ItemScope::Videos => sub.kind.classify(item.is_audio()) == ItemClass::Video,
                ItemScope::Bookmarks => st.is_bookmarked,
                ItemScope::Downloaded => dl.is_some(),
            };
            if !matches_scope {
                continue;
            }
            if filter.unread_only {
                let is_new = if sub.kind.classify(item.is_audio()) == ItemClass::Podcast {
                    !st.is_played
                } else {
                    !st.is_read
                };
                if !is_new {
                    continue;
                }
            }
            if let Some(q) = &query_lower {
                let in_title = item.title.to_lowercase().contains(q);
                let in_summary = item.summary.to_lowercase().contains(q);
                let in_author = item
                    .author
                    .as_deref()
                    .is_some_and(|a| a.to_lowercase().contains(q));
                let in_feed = sub.display_title().to_lowercase().contains(q);
                if !in_title && !in_summary && !in_author && !in_feed {
                    continue;
                }
            }
            rows.push(ItemWithState {
                effective_artwork_url: item.artwork_url.clone().or_else(|| sub.artwork_url.clone()),
                feed_title: sub.display_title().to_owned(),
                item: item.clone(),
                state: st,
                downloaded_path: dl,
            });
        }
        rows.sort_by(|a, b| {
            b.item
                .published_at
                .cmp(&a.item.published_at)
                .then_with(|| a.item.title.cmp(&b.item.title))
        });

        let offset = usize::try_from(filter.offset).unwrap_or(0);
        let limit = if filter.limit == 0 {
            rows.len()
        } else {
            usize::try_from(filter.limit).unwrap_or(rows.len())
        };
        Ok(rows.into_iter().skip(offset).take(limit).collect())
    }

    async fn count_new_items(&self) -> Result<ItemCounts> {
        let g = self.inner.lock().await;
        let mut counts = ItemCounts::default();
        let mut feeds = std::collections::HashSet::new();
        for item in g.items.values() {
            let Some(sub) = g.subscriptions.get(&item.feed_id) else {
                continue;
            };
            if sub.deleted || !g.visible(item) {
                continue;
            }
            let st = state_for(&g.item_states, item);
            let class = sub.kind.classify(item.is_audio());
            let is_new = if class == ItemClass::Podcast {
                !st.is_played
            } else {
                !st.is_read
            };
            if !is_new {
                continue;
            }
            match class {
                ItemClass::Podcast => counts.episodes += 1,
                ItemClass::Article => counts.articles += 1,
                ItemClass::Video => counts.videos += 1,
            }
            feeds.insert(item.feed_id.clone());
        }
        counts.feeds_with_new = u32::try_from(feeds.len()).unwrap_or(u32::MAX);
        Ok(counts)
    }

    async fn count_new_by_feed(&self) -> Result<Vec<(String, u32)>> {
        let g = self.inner.lock().await;
        let mut map: HashMap<String, u32> = HashMap::new();
        for item in g.items.values() {
            let Some(sub) = g.subscriptions.get(&item.feed_id) else {
                continue;
            };
            if sub.deleted || !g.visible(item) {
                continue;
            }
            let st = state_for(&g.item_states, item);
            let is_new = if sub.kind.classify(item.is_audio()) == ItemClass::Podcast {
                !st.is_played
            } else {
                !st.is_read
            };
            if is_new {
                *map.entry(item.feed_id.clone()).or_default() += 1;
            }
        }
        Ok(map.into_iter().collect())
    }

    async fn get_item(&self, item_id: &str) -> Result<Option<ItemWithState>> {
        let g = self.inner.lock().await;
        let Some(item) = g.items.get(item_id) else {
            return Ok(None);
        };
        let Some(sub) = g.subscriptions.get(&item.feed_id) else {
            return Ok(None);
        };
        if sub.deleted {
            return Ok(None);
        }
        Ok(Some(ItemWithState {
            effective_artwork_url: item.artwork_url.clone().or_else(|| sub.artwork_url.clone()),
            feed_title: sub.display_title().to_owned(),
            state: state_for(&g.item_states, item),
            downloaded_path: g.downloads.get(item_id).map(|d| d.local_path.clone()),
            item: item.clone(),
        }))
    }

    async fn list_auto_podcasts(&self) -> Result<Vec<AutoPodcast>> {
        let g = self.inner.lock().await;
        let mut counts: HashMap<&str, u32> = HashMap::new();
        let mut has_audio: HashMap<&str, bool> = HashMap::new();
        for item in g.items.values() {
            if item.is_audio() {
                has_audio.insert(&item.feed_id, true);
                let played = g.item_states.get(&item.id).is_some_and(|s| s.is_played);
                if !played && g.visible(item) {
                    *counts.entry(&item.feed_id).or_default() += 1;
                }
            }
        }
        let mut out: Vec<AutoPodcast> = g
            .subscriptions
            .values()
            .filter(|s| {
                !s.deleted
                    && (s.kind == FeedKind::Podcast
                        || (s.kind == FeedKind::Mixed && has_audio.contains_key(s.id.as_str())))
            })
            .map(|s| AutoPodcast {
                feed_id: s.id.clone(),
                title: s.display_title().to_owned(),
                artwork_url: s.artwork_url.clone(),
                unplayed_count: counts.get(s.id.as_str()).copied().unwrap_or(0),
            })
            .collect();
        out.sort_by_key(|p| p.title.to_lowercase());
        Ok(out)
    }

    async fn list_auto_episodes(
        &self,
        feed_id: Option<&str>,
        downloaded_only: bool,
        limit: u32,
    ) -> Result<Vec<ItemWithState>> {
        self.list_items(&ItemFilter {
            scope: if downloaded_only {
                ItemScope::Downloaded
            } else {
                ItemScope::Podcasts
            },
            feed_id: feed_id.map(str::to_owned),
            folder_id: None,
            query: None,
            unread_only: false,
            limit,
            offset: 0,
        })
        .await
    }

    async fn search_audio_items(&self, query: &str, limit: u32) -> Result<Vec<ItemWithState>> {
        let all = self
            .list_items(&ItemFilter {
                scope: ItemScope::Podcasts,
                feed_id: None,
                folder_id: None,
                query: Some(query.to_owned()),
                unread_only: false,
                limit,
                offset: 0,
            })
            .await?;
        Ok(all)
    }

    async fn list_item_states(&self) -> Result<Vec<ItemState>> {
        let g = self.inner.lock().await;
        Ok(g.item_states.values().cloned().collect())
    }

    async fn get_item_state(&self, item_id: &str) -> Result<Option<ItemState>> {
        let g = self.inner.lock().await;
        Ok(g.item_states.get(item_id).cloned())
    }

    async fn upsert_item_state(&self, state: &ItemState) -> Result<()> {
        let mut g = self.inner.lock().await;
        g.item_states.insert(state.item_id.clone(), state.clone());
        Ok(())
    }

    async fn mark_feed_read(&self, feed_id: &str, now: i64) -> Result<Vec<ItemState>> {
        let mut g = self.inner.lock().await;
        let feed_items: Vec<FeedItem> = g
            .items
            .values()
            .filter(|i| i.feed_id == feed_id)
            .cloned()
            .collect();
        let mut updated = Vec::new();
        for item in feed_items {
            let mut st = state_for(&g.item_states, &item);
            if !st.is_read {
                st.is_read = true;
                st.updated_at = now;
                g.item_states.insert(st.item_id.clone(), st.clone());
                updated.push(st);
            }
        }
        Ok(updated)
    }

    async fn get_queue(&self) -> Result<PlaybackQueue> {
        let g = self.inner.lock().await;
        Ok(g.queue.clone())
    }

    async fn save_queue(&self, queue: &PlaybackQueue) -> Result<()> {
        let mut g = self.inner.lock().await;
        g.queue = queue.clone();
        Ok(())
    }

    async fn get_preferences(&self) -> Result<UserPreferences> {
        let g = self.inner.lock().await;
        Ok(g.preferences.clone())
    }

    async fn save_preferences(&self, prefs: &UserPreferences) -> Result<()> {
        let mut g = self.inner.lock().await;
        g.preferences = prefs.clone();
        Ok(())
    }

    async fn list_downloads(&self) -> Result<Vec<DownloadedEpisode>> {
        let g = self.inner.lock().await;
        Ok(g.downloads.values().cloned().collect())
    }

    async fn upsert_download(&self, download: &DownloadedEpisode) -> Result<()> {
        let mut g = self.inner.lock().await;
        g.downloads
            .insert(download.item_id.clone(), download.clone());
        Ok(())
    }

    async fn delete_download(&self, item_id: &str) -> Result<Option<DownloadedEpisode>> {
        let mut g = self.inner.lock().await;
        Ok(g.downloads.remove(item_id))
    }

    async fn queue_mutation(&self, mutation: &PendingMutation) -> Result<()> {
        let mut g = self.inner.lock().await;
        g.outbox.insert(
            (mutation.collection.clone(), mutation.rkey.clone()),
            mutation.clone(),
        );
        Ok(())
    }

    async fn list_pending_mutations(&self) -> Result<Vec<PendingMutation>> {
        let g = self.inner.lock().await;
        Ok(g.outbox.values().cloned().collect())
    }

    async fn clear_mutations(&self, flushed: &[(String, String, i64)]) -> Result<()> {
        let mut g = self.inner.lock().await;
        for (coll, rkey, ts) in flushed {
            if let Some(curr) = g.outbox.get(&(coll.clone(), rkey.clone()))
                && curr.updated_at <= *ts
            {
                g.outbox.remove(&(coll.clone(), rkey.clone()));
            }
        }
        Ok(())
    }

    async fn get_last_sync_at(&self) -> Result<Option<i64>> {
        Ok(self.inner.lock().await.last_sync_at)
    }

    async fn set_last_sync_at(&self, ts: Option<i64>) -> Result<()> {
        self.inner.lock().await.last_sync_at = ts;
        Ok(())
    }

    async fn meta(&self, key: &str) -> Result<Option<String>> {
        Ok(self.inner.lock().await.meta.get(key).cloned())
    }
    async fn set_meta(&self, key: &str, value: Option<&str>) -> Result<()> {
        let mut g = self.inner.lock().await;
        if let Some(v) = value {
            g.meta.insert(key.into(), v.into());
        } else {
            g.meta.remove(key);
        }
        Ok(())
    }
    async fn get_space_uri(&self) -> Result<Option<String>> {
        Ok(self.inner.lock().await.space_uri.clone())
    }

    async fn set_space_uri(&self, uri: Option<&str>) -> Result<()> {
        self.inner.lock().await.space_uri = uri.map(str::to_owned);
        Ok(())
    }
}

/// Shared in-memory ATProto personal space transport for deterministic sync tests.
pub struct MemorySpaceTransport {
    did: String,
    records: Mutex<BTreeMap<(String, String), serde_json::Value>>,
    space_created: Mutex<bool>,
}

impl MemorySpaceTransport {
    /// Creates an in-memory space transport for `did`.
    #[must_use]
    pub fn new(did: impl Into<String>) -> Self {
        Self {
            did: did.into(),
            records: Mutex::new(BTreeMap::new()),
            space_created: Mutex::new(false),
        }
    }
}

#[async_trait]
impl SpaceTransport for MemorySpaceTransport {
    fn did(&self) -> &str {
        &self.did
    }

    async fn library_exists(&self) -> Result<bool> {
        Ok(*self.space_created.lock().await)
    }
    async fn create_record(&self, _space: &SpaceRef, r: &SpaceRecord) -> Result<()> {
        let mut g = self.records.lock().await;
        let key = (r.collection.clone(), r.rkey.clone());
        if g.contains_key(&key) {
            return Err(Error::Protocol("record exists".into()));
        }
        g.insert(key, r.value.clone());
        Ok(())
    }
    async fn ensure_library_space(&self) -> Result<SpaceRef> {
        *self.space_created.lock().await = true;
        Ok(SpaceRef::personal_library(&self.did))
    }

    async fn list_records(&self, _space: &SpaceRef) -> Result<Vec<SpaceRecord>> {
        let g = self.records.lock().await;
        Ok(g.iter()
            .map(|((collection, rkey), value)| SpaceRecord {
                collection: collection.clone(),
                rkey: rkey.clone(),
                value: value.clone(),
            })
            .collect())
    }

    async fn put_record(&self, _space: &SpaceRef, record: &SpaceRecord) -> Result<()> {
        let mut g = self.records.lock().await;
        g.insert(
            (record.collection.clone(), record.rkey.clone()),
            record.value.clone(),
        );
        Ok(())
    }

    async fn delete_record(&self, _space: &SpaceRef, collection: &str, rkey: &str) -> Result<()> {
        let mut g = self.records.lock().await;
        g.remove(&(collection.to_owned(), rkey.to_owned()));
        Ok(())
    }
}

/// In-memory mock [`FeedFetcher`] serving canned XML payloads keyed by URL.
#[derive(Default)]
pub struct MemoryFeedFetcher {
    feeds: Mutex<HashMap<String, Vec<u8>>>,
}

impl MemoryFeedFetcher {
    /// Creates an empty mock feed fetcher.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers XML `bytes` for `url`.
    pub async fn register(&self, url: impl Into<String>, bytes: Vec<u8>) {
        self.feeds.lock().await.insert(url.into(), bytes);
    }
}

#[async_trait]
impl FeedFetcher for MemoryFeedFetcher {
    async fn fetch(
        &self,
        url: &str,
        _etag: Option<&str>,
        _last_modified: Option<&str>,
    ) -> Result<FeedFetchResult> {
        let g = self.feeds.lock().await;
        let bytes = g
            .get(url)
            .cloned()
            .ok_or_else(|| Error::NotFound(format!("mock feed {url}")))?;
        Ok(FeedFetchResult::Updated {
            bytes,
            etag: None,
            last_modified: None,
        })
    }

    async fn download_to_file(&self, url: &str, dest_path: &Path) -> Result<(u64, String)> {
        let _ = (url, dest_path);
        Ok((0, "audio/mpeg".into()))
    }
}
