//! High-level local-first Sough application engine over hexagonal ports.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use tokio::sync::RwLock;

use crate::feed_parser::{ParsedFeed, parse_feed};
use crate::model::{
    AutoPodcast, DownloadedEpisode, FeedItem, FeedKind, Folder, ItemClass, ItemCounts, ItemFilter,
    ItemState, ItemWithState, PendingMutation, PlaybackQueue, QueueEntry, RefreshSummary,
    Subscription, SubscriptionPatch, SyncSummary, UserPreferences, canonicalize_feed_url,
    feed_id_for_url, folder_id_for_name,
};
use crate::opml::{OpmlPreview, export_opml, parse_opml, preview_opml};
use crate::ports::{Clock, FeedFetchResult, FeedFetcher, LocalStore, SpaceTransport};
use crate::sync::{
    folder_to_record, preferences_to_record, queue_change, queue_to_record, run_sync,
    subscription_to_record,
};
use crate::{Error, Result};

/// Result of applying an OPML import into the local library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpmlImportResult {
    /// Number of newly created subscriptions.
    pub added_feeds: u32,
    /// Number of existing subscriptions whose folders were updated.
    pub merged_feeds: u32,
    /// Number of folders created.
    pub created_folders: u32,
    /// Non-fatal OPML parse warnings.
    pub warnings: Vec<String>,
    /// Refresh summary if `refresh_after` was true.
    pub refresh: Option<RefreshSummary>,
}

/// Local-first RSS & podcast engine with optional ATProto personal space sync.
pub struct SoughEngine<S, F, C> {
    store: Arc<S>,
    fetcher: Arc<F>,
    clock: C,
    changes: tokio::sync::Mutex<()>,
    recovery: tokio::sync::Mutex<()>,
    transport: RwLock<Option<Arc<dyn SpaceTransport>>>,
}

impl<S: LocalStore, F: FeedFetcher, C: Clock> SoughEngine<S, F, C> {
    /// Creates a new engine without an active ATProto session (local-first mode).
    pub fn new(store: Arc<S>, fetcher: Arc<F>, clock: C) -> Self {
        Self {
            store,
            fetcher,
            clock,
            changes: tokio::sync::Mutex::new(()),
            recovery: tokio::sync::Mutex::new(()),
            transport: RwLock::new(None),
        }
    }

    /// Attaches or clears the ATProto space transport when signing in or out.
    pub async fn set_transport(&self, transport: Option<Arc<dyn SpaceTransport>>) {
        *self.transport.write().await = transport;
    }

    /// Returns whether an ATProto transport is currently attached.
    pub async fn has_transport(&self) -> bool {
        self.transport.read().await.is_some()
    }

    /// Accesses the underlying local store.
    #[must_use]
    pub fn store(&self) -> &Arc<S> {
        &self.store
    }

    /// Lists active folders ordered by `sort_order`.
    pub async fn list_folders(&self) -> Result<Vec<Folder>> {
        self.store.list_folders(false).await
    }

    /// Creates or renames a folder and queues a sync mutation.
    pub async fn upsert_folder(&self, name: &str, sort_order: Option<u32>) -> Result<Folder> {
        let _guard = self.changes.lock().await;
        let trimmed = name.trim();
        if trimmed.is_empty() || trimmed.len() > 128 {
            return Err(Error::malformed(
                "folder name",
                "must be 1..=128 characters",
            ));
        }
        let id = folder_id_for_name(trimmed);
        let existing = self
            .store
            .list_folders(true)
            .await?
            .into_iter()
            .find(|f| f.id == id);
        let order = sort_order.unwrap_or_else(|| existing.as_ref().map_or(0, |f| f.sort_order));
        let now = self.clock.now_secs();
        let folder = Folder {
            id,
            name: trimmed.to_owned(),
            sort_order: order,
            updated_at: now,
            deleted: false,
        };
        self.store.upsert_folder(&folder).await?;
        let rec = folder_to_record(&folder);
        queue_change(
            self.store.as_ref(),
            PendingMutation {
                collection: rec.collection,
                rkey: rec.rkey,
                payload: Some({
                    let mut v = rec.value;
                    v["_create"] =
                        serde_json::json!(existing.as_ref().is_none_or(|old| old.deleted));
                    v
                }),
                updated_at: now,
            },
        )
        .await?;
        Ok(folder)
    }

    /// Queues removal of a folder and detaches it from local subscriptions.
    pub async fn delete_folder(&self, folder_id: &str) -> Result<()> {
        let _guard = self.changes.lock().await;
        let folders = self.store.list_folders(true).await?;
        let Some(mut folder) = folders.into_iter().find(|f| f.id == folder_id) else {
            return Err(Error::NotFound(format!("folder {folder_id}")));
        };
        let now = self.clock.now_secs();
        folder.deleted = true;
        folder.updated_at = now;
        self.store.upsert_folder(&folder).await?;
        let rec = folder_to_record(&folder);
        queue_change(
            self.store.as_ref(),
            PendingMutation {
                collection: rec.collection,
                rkey: rec.rkey,
                payload: None,
                updated_at: now,
            },
        )
        .await?;

        for mut sub in self.store.list_subscriptions(false).await? {
            let before = sub.folder_ids.len();
            sub.folder_ids.retain(|id| id != folder_id);
            if sub.folder_ids.len() != before {
                sub.updated_at = now;
                self.store.upsert_subscription(&sub).await?;
                let sub_rec = subscription_to_record(&sub);
                queue_change(
                    self.store.as_ref(),
                    PendingMutation {
                        collection: sub_rec.collection,
                        rkey: sub_rec.rkey,
                        payload: Some(sub_rec.value),
                        updated_at: now,
                    },
                )
                .await?;
            }
        }
        Ok(())
    }

    /// Lists active feed and podcast subscriptions.
    pub async fn list_subscriptions(&self) -> Result<Vec<Subscription>> {
        self.store.list_subscriptions(false).await
    }

    /// Fetches and parses a feed without changing the library or the sync outbox.
    pub async fn preview_feed(&self, raw_url: &str) -> Result<ParsedFeed> {
        let url = canonicalize_feed_url(raw_url)?;
        let FeedFetchResult::Updated { bytes, .. } = self.fetcher.fetch(&url, None, None).await?
        else {
            return Err(Error::Protocol("unexpected 304 on feed preview".into()));
        };
        parse_feed(&bytes, &url)
    }

    /// Subscribes to a feed URL, immediately fetching and parsing its initial items.
    pub async fn subscribe_feed(
        &self,
        raw_url: &str,
        folder_ids: Vec<String>,
    ) -> Result<Subscription> {
        let _guard = self.changes.lock().await;
        let feed_url = canonicalize_feed_url(raw_url)?;
        let feed_id = feed_id_for_url(&feed_url)?;
        let now = self.clock.now_secs();

        let fetched = self.fetcher.fetch(&feed_url, None, None).await?;
        let FeedFetchResult::Updated {
            bytes,
            etag,
            last_modified,
        } = fetched
        else {
            return Err(Error::Protocol(
                "unexpected 304 on initial feed fetch".into(),
            ));
        };
        let parsed = parse_feed(&bytes, &feed_url)?;

        let existing = self.store.get_subscription(&feed_id).await?;
        let sub = Subscription {
            id: feed_id.clone(),
            feed_url: feed_url.clone(),
            kind: detect_kind(&feed_url, parsed.kind),
            title: parsed.title.clone(),
            custom_title: existing.as_ref().and_then(|s| s.custom_title.clone()),
            site_url: parsed.site_url.clone(),
            description: parsed.description.clone(),
            artwork_url: parsed.artwork_url.clone(),
            folder_ids: dedup_strings(folder_ids),
            auto_download: existing.as_ref().is_some_and(|s| s.auto_download),
            playback_speed_millis: existing.as_ref().and_then(|s| s.playback_speed_millis),
            etag,
            last_modified,
            last_fetched_at: Some(now),
            subscribed_at: existing.as_ref().map_or(now, |s| s.subscribed_at),
            updated_at: now,
            deleted: false,
        };
        self.store.upsert_subscription(&sub).await?;
        let items = to_feed_items(&feed_id, parsed.items);
        let _ = self.cache(&sub, &items).await?;
        let rec = subscription_to_record(&sub);
        queue_change(
            self.store.as_ref(),
            PendingMutation {
                collection: rec.collection,
                rkey: rec.rkey,
                payload: Some({
                    let mut v = rec.value;
                    v["_create"] =
                        serde_json::json!(existing.as_ref().is_none_or(|old| old.deleted));
                    v
                }),
                updated_at: now,
            },
        )
        .await?;
        Ok(sub)
    }

    /// Updates subscription title override, folders, auto-download or playback speed.
    pub async fn update_subscription(
        &self,
        feed_id: &str,
        patch: SubscriptionPatch,
    ) -> Result<Subscription> {
        let _guard = self.changes.lock().await;
        let Some(mut sub) = self.store.get_subscription(feed_id).await? else {
            return Err(Error::NotFound(format!("subscription {feed_id}")));
        };
        if sub.deleted {
            return Err(Error::NotFound(format!("subscription {feed_id}")));
        }
        let now = self.clock.now_secs();
        if let Some(custom) = patch.custom_title {
            let trimmed = custom.trim();
            sub.custom_title = if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_owned())
            };
        }
        if let Some(folder_ids) = patch.folder_ids {
            sub.folder_ids = dedup_strings(folder_ids);
        }
        if let Some(kind) = patch.kind {
            sub.kind = kind;
        }
        if let Some(auto_dl) = patch.auto_download {
            sub.auto_download = auto_dl;
        }
        if let Some(speed) = patch.playback_speed_millis {
            sub.playback_speed_millis = if speed == 0 {
                None
            } else {
                Some(speed.clamp(250, 4000))
            };
        }
        sub.updated_at = now;
        self.store.upsert_subscription(&sub).await?;
        let rec = subscription_to_record(&sub);
        queue_change(
            self.store.as_ref(),
            PendingMutation {
                collection: rec.collection,
                rkey: rec.rkey,
                payload: Some(rec.value),
                updated_at: now,
            },
        )
        .await?;
        Ok(sub)
    }

    /// Queues removal of the live subscription.
    pub async fn unsubscribe_feed(&self, feed_id: &str) -> Result<()> {
        let _guard = self.changes.lock().await;
        let Some(mut sub) = self.store.get_subscription(feed_id).await? else {
            return Err(Error::NotFound(format!("subscription {feed_id}")));
        };
        let now = self.clock.now_secs();
        sub.deleted = true;
        sub.updated_at = now;
        self.store.upsert_subscription(&sub).await?;
        let rec = subscription_to_record(&sub);
        queue_change(
            self.store.as_ref(),
            PendingMutation {
                collection: rec.collection,
                rkey: rec.rkey,
                payload: None,
                updated_at: now,
            },
        )
        .await?;
        Ok(())
    }

    /// Previews an OPML document against existing active subscriptions.
    pub async fn preview_opml(&self, bytes: &[u8]) -> Result<OpmlPreview> {
        let subs = self.store.list_subscriptions(false).await?;
        let existing: HashSet<String> = subs.into_iter().map(|s| s.id).collect();
        preview_opml(bytes, &existing)
    }

    /// Imports folders and subscriptions from OPML XML bytes, optionally refreshing feeds.
    pub async fn import_opml(&self, bytes: &[u8], refresh_after: bool) -> Result<OpmlImportResult> {
        let guard = self.changes.lock().await;
        let parsed = parse_opml(bytes)?;
        let now = self.clock.now_secs();
        let created_folders = self.import_opml_folders(&parsed.folders, now).await?;
        let (added_feeds, merged_feeds) = self.import_opml_feeds(&parsed.feeds, now).await?;
        drop(guard);
        let refresh = if refresh_after {
            Some(self.refresh_all_feeds().await?)
        } else {
            None
        };

        Ok(OpmlImportResult {
            added_feeds,
            merged_feeds,
            created_folders,
            warnings: parsed.warnings,
            refresh,
        })
    }

    async fn import_opml_folders(&self, folder_names: &[String], now: i64) -> Result<u32> {
        let existing_folders = self.store.list_folders(true).await?;
        let mut folder_map: HashMap<String, Folder> = existing_folders
            .into_iter()
            .map(|f| (f.id.clone(), f))
            .collect();
        let mut next_order = u32::try_from(folder_map.len()).unwrap_or(0);
        let mut created_folders = 0u32;

        for name in folder_names {
            let id = folder_id_for_name(name);
            let need_create = match folder_map.get(&id) {
                None => true,
                Some(f) => f.deleted,
            };
            if need_create {
                let folder = Folder {
                    id: id.clone(),
                    name: name.clone(),
                    sort_order: next_order,
                    updated_at: now,
                    deleted: false,
                };
                next_order = next_order.saturating_add(1);
                created_folders = created_folders.saturating_add(1);
                self.store.upsert_folder(&folder).await?;
                let rec = folder_to_record(&folder);
                queue_change(
                    self.store.as_ref(),
                    PendingMutation {
                        collection: rec.collection,
                        rkey: rec.rkey,
                        payload: Some({
                            let mut v = rec.value;
                            v["_create"] = serde_json::json!(true);
                            v
                        }),
                        updated_at: now,
                    },
                )
                .await?;
                folder_map.insert(id, folder);
            }
        }
        Ok(created_folders)
    }

    async fn import_opml_feeds(
        &self,
        feeds: &[crate::opml::OpmlFeed],
        now: i64,
    ) -> Result<(u32, u32)> {
        let mut added_feeds = 0u32;
        let mut merged_feeds = 0u32;
        for entry in feeds {
            let folder_ids: Vec<String> = entry
                .folder_names
                .iter()
                .map(|n| folder_id_for_name(n))
                .collect();
            match self.store.get_subscription(&entry.feed_id).await? {
                Some(mut existing) if !existing.deleted => {
                    let mut changed = false;
                    for fid in folder_ids {
                        if !existing.folder_ids.contains(&fid) {
                            existing.folder_ids.push(fid);
                            changed = true;
                        }
                    }
                    if changed {
                        existing.updated_at = now;
                        self.store.upsert_subscription(&existing).await?;
                        let rec = subscription_to_record(&existing);
                        queue_change(
                            self.store.as_ref(),
                            PendingMutation {
                                collection: rec.collection,
                                rkey: rec.rkey,
                                payload: Some(rec.value),
                                updated_at: now,
                            },
                        )
                        .await?;
                    }
                    merged_feeds = merged_feeds.saturating_add(1);
                }
                existing_or_tombstone => {
                    let subscribed_at = existing_or_tombstone.map_or(now, |s| s.subscribed_at);
                    let sub = Subscription {
                        id: entry.feed_id.clone(),
                        feed_url: entry.feed_url.clone(),
                        kind: entry.kind_hint.to_feed_kind(),
                        title: entry.title.clone(),
                        custom_title: None,
                        site_url: entry.site_url.clone(),
                        description: None,
                        artwork_url: None,
                        folder_ids: dedup_strings(folder_ids),
                        auto_download: false,
                        playback_speed_millis: None,
                        etag: None,
                        last_modified: None,
                        last_fetched_at: None,
                        subscribed_at,
                        updated_at: now,
                        deleted: false,
                    };
                    self.store.upsert_subscription(&sub).await?;
                    let rec = subscription_to_record(&sub);
                    queue_change(
                        self.store.as_ref(),
                        PendingMutation {
                            collection: rec.collection,
                            rkey: rec.rkey,
                            payload: Some({
                                let mut v = rec.value;
                                v["_create"] = serde_json::json!(true);
                                v
                            }),
                            updated_at: now,
                        },
                    )
                    .await?;
                    added_feeds = added_feeds.saturating_add(1);
                }
            }
        }
        Ok((added_feeds, merged_feeds))
    }

    /// Exports active folders and subscriptions as an OPML 2.0 XML document.
    pub async fn export_opml(&self) -> Result<String> {
        let folders = self.store.list_folders(false).await?;
        let subs = self.store.list_subscriptions(false).await?;
        Ok(export_opml("Sough Subscriptions", &folders, &subs))
    }

    /// Refreshes a single feed by ID, respecting `ETag` and `Last-Modified`.
    pub async fn refresh_feed(&self, feed_id: &str) -> Result<RefreshSummary> {
        let Some(sub) = self.store.get_subscription(feed_id).await? else {
            return Err(Error::NotFound(format!("subscription {feed_id}")));
        };
        if sub.deleted {
            return Err(Error::NotFound(format!("subscription {feed_id}")));
        }
        let mut summary = RefreshSummary {
            feeds_checked: 1,
            ..RefreshSummary::default()
        };
        if let Err(err) = self.refresh_one(sub, &mut summary).await {
            summary.errors.push(err.to_string());
        }
        Ok(summary)
    }

    /// Refreshes every active subscription, collecting errors per feed without aborting.
    pub async fn refresh_all_feeds(&self) -> Result<RefreshSummary> {
        let subs = self.store.list_subscriptions(false).await?;
        let mut summary = RefreshSummary {
            feeds_checked: u32::try_from(subs.len()).unwrap_or(u32::MAX),
            ..RefreshSummary::default()
        };
        for sub in subs {
            let label = sub.display_title().to_owned();
            if let Err(err) = self.refresh_one(sub, &mut summary).await {
                summary.errors.push(format!("{label}: {err}"));
            }
        }
        Ok(summary)
    }

    async fn cache(&self, sub: &Subscription, items: &[FeedItem]) -> Result<u32> {
        let feed = &sub.id;
        let now = self.clock.now_secs();
        let boundary = self.caught_up_through().await?.unwrap_or(-1);
        let mut keep: HashSet<_> = crate::sync::saves(self.store.as_ref())
            .await?
            .into_keys()
            .collect();
        keep.extend(
            self.store
                .get_queue()
                .await?
                .entries
                .into_iter()
                .map(|e| e.item_id),
        );
        keep.extend(
            self.store
                .list_downloads()
                .await?
                .into_iter()
                .map(|d| d.item_id),
        );
        keep.extend(self.store.meta("active").await?);
        let key = format!("first-seen:{feed}");
        let mut seen: HashMap<String, i64> =
            serde_json::from_str(&self.store.meta(&key).await?.unwrap_or_else(|| "{}".into()))
                .map_err(|e| Error::malformed("first seen", e))?;
        let mut rows = Vec::new();
        let mut history = Vec::new();
        for mut item in items.iter().cloned() {
            if item.published_at <= 0 {
                item.published_at = *seen.entry(item.id.clone()).or_insert(now);
            }
            if item.published_at > boundary {
                rows.push(item);
            } else if sub.kind.classify(item.is_audio()) == ItemClass::Podcast
                || keep.contains(&item.id)
            {
                history.push(item);
            }
        }
        if !seen.is_empty() {
            let raw =
                serde_json::to_string(&seen).map_err(|e| Error::malformed("first seen", e))?;
            self.store.set_meta(&key, Some(&raw)).await?;
        }
        let count = if rows.is_empty() {
            0
        } else {
            self.store.upsert_items(feed, &rows).await?
        };
        // Backfill without reporting historical episodes as new arrivals.
        if !history.is_empty() {
            self.store.upsert_items(feed, &history).await?;
        }
        self.store
            .prune(feed, boundary.min(now - 86400), &keep)
            .await?;
        if !items.is_empty() && matches!(sub.kind, FeedKind::Podcast | FeedKind::Mixed) {
            self.store
                .set_meta(&format!("episode-history-v1:{feed}"), Some("1"))
                .await?;
        }
        Ok(count)
    }

    async fn refresh_one(&self, mut sub: Subscription, summary: &mut RefreshSummary) -> Result<()> {
        let now = self.clock.now_secs();
        // Older clients discarded episodes at the catch-up boundary. A 304
        // cannot repair that cache. Request the full feed once per show.
        let backfill = matches!(sub.kind, FeedKind::Podcast | FeedKind::Mixed)
            && self.caught_up_through().await?.is_some()
            && self
                .store
                .meta(&format!("episode-history-v1:{}", sub.id))
                .await?
                .is_none();
        let res = self
            .fetcher
            .fetch(
                &sub.feed_url,
                sub.etag.as_deref().filter(|_| !backfill),
                sub.last_modified.as_deref().filter(|_| !backfill),
            )
            .await?;

        let _guard = self.changes.lock().await;
        let Some(current) = self
            .store
            .get_subscription(&sub.id)
            .await?
            .filter(|s| !s.deleted)
        else {
            return Ok(());
        };
        sub = current;
        match res {
            FeedFetchResult::NotModified => {
                self.cache(&sub, &[]).await?;
                sub.last_fetched_at = Some(now);
                self.store.upsert_subscription(&sub).await?;
            }
            FeedFetchResult::Updated {
                bytes,
                etag,
                last_modified,
            } => {
                let parsed = parse_feed(&bytes, &sub.feed_url)?;

                if !parsed.title.is_empty() && sub.title != parsed.title {
                    sub.title = parsed.title;
                }
                if parsed.site_url.is_some() && sub.site_url != parsed.site_url {
                    sub.site_url = parsed.site_url;
                }
                if parsed.artwork_url.is_some() && sub.artwork_url != parsed.artwork_url {
                    sub.artwork_url = parsed.artwork_url;
                }
                if parsed.description.is_some() {
                    sub.description = parsed.description;
                }
                sub.etag = etag;
                sub.last_modified = last_modified;
                sub.last_fetched_at = Some(now);
                self.store.upsert_subscription(&sub).await?;
                let items = to_feed_items(&sub.id, parsed.items);
                let new_count = self.cache(&sub, &items).await?;
                summary.feeds_updated = summary.feeds_updated.saturating_add(1);
                summary.new_items = summary.new_items.saturating_add(new_count);
            }
        }
        Ok(())
    }

    /// Queries items matching `filter`.
    pub async fn list_items(&self, filter: &ItemFilter) -> Result<Vec<ItemWithState>> {
        self.store.list_items(filter).await
    }

    /// Counts new (unread/unplayed) items per kind for the Today view.
    pub async fn count_new_items(&self) -> Result<ItemCounts> {
        self.store.count_new_items().await
    }

    /// Counts new items grouped by feed ID.
    pub async fn count_new_by_feed(&self) -> Result<Vec<(String, u32)>> {
        self.store.count_new_by_feed().await
    }

    /// Fetches a single item with state and download info.
    pub async fn get_item_detail(&self, item_id: &str) -> Result<ItemWithState> {
        self.store
            .get_item(item_id)
            .await?
            .ok_or_else(|| Error::NotFound(format!("item {item_id}")))
    }

    /// Updates local read state for a single item.
    pub async fn mark_item_read(&self, item_id: &str, read: bool) -> Result<ItemState> {
        let _guard = self.changes.lock().await;
        let mut st = self.ensure_item_state(item_id).await?;
        let now = self.clock.now_secs();
        st.is_read = read;
        st.updated_at = now;
        self.persist_item_state(st).await
    }

    /// Marks every item in `feed_id` as read locally.
    pub async fn mark_feed_read(&self, feed_id: &str) -> Result<u32> {
        let _guard = self.changes.lock().await;
        let now = self.clock.now_secs();
        let changed = self.store.mark_feed_read(feed_id, now).await?;
        let count = u32::try_from(changed.len()).unwrap_or(u32::MAX);
        Ok(count)
    }

    /// Updates bookmark state for an item and queues a sync mutation.
    pub async fn toggle_bookmark(&self, item_id: &str, bookmarked: bool) -> Result<ItemState> {
        let _guard = self.changes.lock().await;
        crate::sync::save_reason(
            self.store.as_ref(),
            item_id,
            Some(bookmarked),
            None,
            self.clock.now_secs(),
        )
        .await
    }
    /// Changes only the Read Later reason.
    pub async fn read_later(&self, id: &str, enabled: bool) -> Result<ItemState> {
        let _guard = self.changes.lock().await;
        crate::sync::save_reason(
            self.store.as_ref(),
            id,
            None,
            Some(enabled),
            self.clock.now_secs(),
        )
        .await
    }
    /// Lists durable references including items no longer served by a feed.
    pub async fn saved_items(&self) -> Result<Vec<crate::sync::SavedItem>> {
        Ok(crate::sync::saves(self.store.as_ref())
            .await?
            .into_values()
            .collect())
    }
    /// Current inclusive account boundary, in Unix seconds.
    pub async fn caught_up_through(&self) -> Result<Option<i64>> {
        crate::sync::cutoff(self.store.as_ref()).await
    }
    /// Explicitly advances the shared boundary.
    pub async fn catch_up_through(&self, t: i64) -> Result<()> {
        let _guard = self.changes.lock().await;
        crate::sync::advance(self.store.as_ref(), t, self.clock.now_secs()).await
    }
    /// Updates local resume and completion state.
    pub async fn update_playback_progress(
        &self,
        item_id: &str,
        position_ms: u64,
        duration_ms: Option<u64>,
        played: Option<bool>,
    ) -> Result<ItemState> {
        let _guard = self.changes.lock().await;
        let mut st = self.ensure_item_state(item_id).await?;
        let now = self.clock.now_secs();
        if played != Some(true) {
            self.store.set_meta("active", Some(item_id)).await?;
        }
        st.position_ms = position_ms;
        if let Some(dur) = duration_ms.filter(|d| *d > 0) {
            st.duration_ms = Some(dur);
        }
        if let Some(p) = played {
            st.is_played = p;
        } else if let Some(dur) = st.duration_ms
            && dur > 30_000
            && position_ms.saturating_add(15_000) >= dur
        {
            st.is_played = true;
        }
        if st.is_played {
            st.is_read = true;
        }
        st.updated_at = now;
        self.persist_item_state(st).await
    }

    async fn ensure_item_state(&self, item_id: &str) -> Result<ItemState> {
        if let Some(existing) = self.store.get_item_state(item_id).await? {
            return Ok(existing);
        }
        let item = self.get_item_detail(item_id).await?;
        Ok(item.state)
    }

    async fn persist_item_state(&self, st: ItemState) -> Result<ItemState> {
        self.store.upsert_item_state(&st).await?;
        Ok(st)
    }

    /// Lists queued episodes joined with their current metadata and state.
    pub async fn list_queue_items(&self) -> Result<Vec<ItemWithState>> {
        let queue = self.store.get_queue().await?;
        let mut out = Vec::with_capacity(queue.entries.len());
        for entry in &queue.entries {
            if let Some(item) = self.store.get_item(&entry.item_id).await? {
                out.push(item);
            }
        }
        Ok(out)
    }

    /// Adds an item to the Up Next queue (at the front when `play_next` is true).
    pub async fn enqueue_item(&self, item_id: &str, play_next: bool) -> Result<Vec<ItemWithState>> {
        let _guard = self.changes.lock().await;
        let detail = self.get_item_detail(item_id).await?;
        let now = self.clock.now_secs();
        let mut queue = self.store.get_queue().await?;
        queue.entries.retain(|e| e.item_id != item_id);
        let entry = QueueEntry {
            item_id: detail.item.id,
            feed_id: detail.item.feed_id,
            item_guid: detail.item.guid,
            added_at: now,
        };
        if play_next {
            queue.entries.insert(0, entry);
        } else {
            queue.entries.push(entry);
        }
        queue.updated_at = now;
        self.save_and_queue_playback_queue(queue).await?;
        self.list_queue_items().await
    }

    /// Removes an episode from the Up Next queue.
    pub async fn remove_from_queue(&self, item_id: &str) -> Result<Vec<ItemWithState>> {
        let _guard = self.changes.lock().await;
        let now = self.clock.now_secs();
        let mut queue = self.store.get_queue().await?;
        let before = queue.entries.len();
        queue.entries.retain(|e| e.item_id != item_id);
        if queue.entries.len() != before {
            queue.updated_at = now;
            self.save_and_queue_playback_queue(queue).await?;
        }
        self.list_queue_items().await
    }

    /// Reorders queue entries to match `ordered_item_ids`.
    pub async fn reorder_queue(&self, ordered_item_ids: &[String]) -> Result<Vec<ItemWithState>> {
        let _guard = self.changes.lock().await;
        let now = self.clock.now_secs();
        let mut queue = self.store.get_queue().await?;
        let mut by_id: HashMap<String, QueueEntry> = queue
            .entries
            .drain(..)
            .map(|e| (e.item_id.clone(), e))
            .collect();
        let mut next = Vec::with_capacity(by_id.len());
        for id in ordered_item_ids {
            if let Some(entry) = by_id.remove(id) {
                next.push(entry);
            }
        }
        for (_, remaining) in by_id {
            next.push(remaining);
        }
        queue.entries = next;
        queue.updated_at = now;
        self.save_and_queue_playback_queue(queue).await?;
        self.list_queue_items().await
    }

    /// Clears the Up Next queue.
    pub async fn clear_queue(&self) -> Result<()> {
        let _guard = self.changes.lock().await;
        let now = self.clock.now_secs();
        let queue = PlaybackQueue {
            entries: Vec::new(),
            updated_at: now,
        };
        self.save_and_queue_playback_queue(queue).await
    }

    async fn save_and_queue_playback_queue(&self, queue: PlaybackQueue) -> Result<()> {
        let now = queue.updated_at;
        self.store.save_queue(&queue).await?;
        let rec = queue_to_record(&queue);
        queue_change(
            self.store.as_ref(),
            PendingMutation {
                collection: rec.collection,
                rkey: rec.rkey,
                payload: Some(rec.value),
                updated_at: now,
            },
        )
        .await
    }

    /// Downloads a podcast episode audio file into `dest_dir/<item_id>.<ext>`.
    pub async fn download_episode(
        &self,
        item_id: &str,
        dest_dir: &Path,
    ) -> Result<DownloadedEpisode> {
        let _guard = self.changes.lock().await;
        let detail = self.get_item_detail(item_id).await?;
        let audio_url = detail
            .item
            .audio_url
            .as_deref()
            .filter(|u| !u.is_empty())
            .ok_or_else(|| Error::Malformed {
                what: "download",
                detail: "item has no audio enclosure".into(),
            })?;
        let ext = audio_extension(audio_url, detail.item.audio_mime.as_deref());
        let target = dest_dir.join(format!("{}.{ext}", detail.item.id));
        let (size_bytes, mime_type) = self.fetcher.download_to_file(audio_url, &target).await?;
        let record = DownloadedEpisode {
            item_id: detail.item.id,
            local_path: target.to_string_lossy().into_owned(),
            size_bytes,
            mime_type,
            downloaded_at: self.clock.now_secs(),
        };
        self.store.upsert_download(&record).await?;
        Ok(record)
    }

    /// Deletes download metadata for `item_id`, returning the prior record if any.
    pub async fn delete_download(&self, item_id: &str) -> Result<Option<DownloadedEpisode>> {
        self.store.delete_download(item_id).await
    }

    /// Reads current listener preferences.
    pub async fn get_preferences(&self) -> Result<UserPreferences> {
        self.store.get_preferences().await
    }

    /// Updates listener preferences and queues an ATProto sync mutation.
    pub async fn update_preferences(
        &self,
        speed_millis: u32,
        skip_forward_seconds: u32,
        skip_back_seconds: u32,
    ) -> Result<UserPreferences> {
        let _guard = self.changes.lock().await;
        let now = self.clock.now_secs();
        let prefs = UserPreferences {
            default_playback_speed_millis: speed_millis.clamp(250, 4000),
            skip_forward_seconds: skip_forward_seconds.clamp(5, 120),
            skip_back_seconds: skip_back_seconds.clamp(5, 120),
            updated_at: now,
        };
        self.store.save_preferences(&prefs).await?;
        let rec = preferences_to_record(&prefs);
        queue_change(
            self.store.as_ref(),
            PendingMutation {
                collection: rec.collection,
                rkey: rec.rkey,
                payload: Some(rec.value),
                updated_at: now,
            },
        )
        .await?;
        Ok(prefs)
    }

    /// Lists subscribed podcasts formatted for Android Auto browse trees.
    pub async fn list_auto_podcasts(&self) -> Result<Vec<AutoPodcast>> {
        self.store.list_auto_podcasts().await
    }

    /// Lists audio episodes formatted for Android Auto browse trees.
    pub async fn list_auto_episodes(
        &self,
        feed_id: Option<&str>,
        downloaded_only: bool,
        limit: u32,
    ) -> Result<Vec<ItemWithState>> {
        self.store
            .list_auto_episodes(feed_id, downloaded_only, limit)
            .await
    }

    /// Searches audio items for Android Auto voice queries.
    pub async fn search_audio_items(&self, query: &str, limit: u32) -> Result<Vec<ItemWithState>> {
        self.store.search_audio_items(query, limit).await
    }

    /// Returns count of local changes pending upload to the ATProto personal space.
    pub async fn pending_mutation_count(&self) -> Result<u32> {
        let count = self.store.list_pending_mutations().await?.len();
        Ok(u32::try_from(count).unwrap_or(u32::MAX))
    }

    /// Recovery phase, persisted across app restarts and sign-out.
    pub async fn remote_reset_state(&self) -> Result<Option<String>> {
        crate::sync::reset::state(self.store.as_ref()).await
    }

    /// Pauses sync and clears only this account's remote Sough records.
    pub async fn clear_remote_records(&self, confirmed_did: &str) -> Result<()> {
        let _recovery = self.recovery.lock().await;
        // Signal an in-flight sync before waiting for the mutation lock. It
        // can stop between requests without cancelling an open DB transaction.
        {
            let session = self.transport.read().await;
            let pds = session
                .as_deref()
                .ok_or_else(|| Error::NotAuthorized("Sign in before clearing records".into()))?;
            crate::sync::reset::begin_clear(self.store.as_ref(), pds, confirmed_did).await?;
        }
        let _guard = self.changes.lock().await;
        let transport = self.transport.read().await;
        let pds = transport
            .as_deref()
            .ok_or_else(|| Error::NotAuthorized("Sign in before clearing records".into()))?;
        crate::sync::reset::clear(self.store.as_ref(), pds, confirmed_did).await
    }

    /// Uploads the local durable library, resuming sync only after verification.
    pub async fn rebuild_remote_records(&self, confirmed_did: &str) -> Result<()> {
        let _recovery = self.recovery.lock().await;
        let _guard = self.changes.lock().await;
        let transport = self.transport.read().await;
        let pds = transport
            .as_deref()
            .ok_or_else(|| Error::NotAuthorized("Sign in before rebuilding records".into()))?;
        crate::sync::reset::rebuild(
            self.store.as_ref(),
            pds,
            confirmed_did,
            self.clock.now_secs(),
        )
        .await
    }

    /// Synchronises the local library bidirectionally with the signed-in ATProto space.
    pub async fn sync_space(&self) -> Result<SyncSummary> {
        let _guard = self.changes.lock().await;
        let guard = self.transport.read().await;
        let Some(transport) = guard.as_ref() else {
            return Err(Error::NotAuthorized(
                "Sign in with your ATProto account to sync.".into(),
            ));
        };
        run_sync(self.store.as_ref(), transport.as_ref(), &self.clock).await
    }
}

fn to_feed_items(feed_id: &str, items: Vec<crate::feed_parser::ParsedFeedItem>) -> Vec<FeedItem> {
    items
        .into_iter()
        .map(|it| FeedItem {
            id: it.id,
            feed_id: feed_id.to_owned(),
            guid: it.guid,
            title: it.title,
            summary: it.summary,
            content_html: it.content_html,
            content_text: it.content_text,
            link: it.link,
            author: it.author,
            published_at: it.published_at,
            artwork_url: it.artwork_url,
            audio_url: it.audio_url,
            audio_mime: it.audio_mime,
            audio_bytes: it.audio_bytes,
            duration_ms: it.duration_ms,
            season: it.season,
            episode_number: it.episode_number,
            chapters: it.chapters,
        })
        .collect()
}

fn dedup_strings(items: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for item in items {
        if !item.is_empty() && !out.contains(&item) {
            out.push(item);
        }
    }
    out
}

fn audio_extension(url: &str, mime: Option<&str>) -> &'static str {
    if let Some(m) = mime {
        if m.contains("mp4") || m.contains("m4a") || m.contains("aac") {
            return "m4a";
        }
        if m.contains("ogg") {
            return "ogg";
        }
        if m.contains("opus") {
            return "opus";
        }
    }
    let path = std::path::Path::new(url.split('?').next().unwrap_or(url));
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("m4a"))
    {
        "m4a"
    } else if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("ogg"))
    {
        "ogg"
    } else if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("opus"))
    {
        "opus"
    } else {
        "mp3"
    }
}

/// Picks the initial feed kind: `YouTube` channel feeds are videos, everything else
/// keeps the kind detected from the feed contents.
fn detect_kind(feed_url: &str, parsed: FeedKind) -> FeedKind {
    if feed_url.contains("youtube.com/feeds/videos.xml") {
        FeedKind::Video
    } else {
        parsed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::memory::{FixedClock, MemoryFeedFetcher, MemorySpaceTransport, MemoryStore};

    struct ConditionalShow;

    #[async_trait::async_trait]
    impl FeedFetcher for ConditionalShow {
        async fn fetch(
            &self,
            _: &str,
            etag: Option<&str>,
            modified: Option<&str>,
        ) -> Result<FeedFetchResult> {
            if etag.is_some() || modified.is_some() {
                return Ok(FeedFetchResult::NotModified);
            }
            Ok(FeedFetchResult::Updated {
                bytes: br#"<rss version="2.0"><channel><title>Backfill</title>
                    <item><guid>old</guid><title>Old</title><pubDate>Thu, 01 Jan 2026 00:00:00 GMT</pubDate>
                    <enclosure type="audio/mpeg" url="https://example.org/one.mp3" length="500"/></item>
                    </channel></rss>"#.to_vec(),
                etag: Some("unchanged".into()),
                last_modified: Some("Thu, 01 Jan 2026 00:00:00 GMT".into()),
            })
        }

        async fn download_to_file(&self, _: &str, _: &Path) -> Result<(u64, String)> {
            unreachable!()
        }
    }

    #[tokio::test]
    async fn legacy_show_recovers_once_even_when_the_publisher_has_not_changed() {
        let now = crate::model::parse_rfc3339("2026-01-09T00:00:00Z").unwrap();
        let store = Arc::new(MemoryStore::new());
        let e = SoughEngine::new(
            store.clone(),
            Arc::new(ConditionalShow),
            FixedClock::new(now),
        );
        let sub = e
            .subscribe_feed("https://example.org/show", vec![])
            .await
            .unwrap();
        e.catch_up_through(now).await.unwrap();
        // Reproduce the previous installation with validators but no cached episodes.
        store
            .set_meta(&format!("episode-history-v1:{}", sub.id), None)
            .await
            .unwrap();
        let mut legacy = sub.clone();
        legacy.kind = FeedKind::Article;
        store.upsert_subscription(&legacy).await.unwrap();
        store.prune(&sub.id, now, &HashSet::new()).await.unwrap();
        store.upsert_subscription(&sub).await.unwrap();
        let show = ItemFilter {
            feed_id: Some(sub.id.clone()),
            ..ItemFilter::default()
        };
        assert_eq!(e.list_items(&show).await.unwrap().len(), 0);
        assert_eq!(e.refresh_feed(&sub.id).await.unwrap().feeds_updated, 1);
        assert_eq!(e.refresh_feed(&sub.id).await.unwrap().feeds_updated, 0);
        assert_eq!(e.list_items(&show).await.unwrap().len(), 1);
        assert_eq!(e.count_new_items().await.unwrap().episodes, 0);
    }

    #[tokio::test]
    async fn subscribing_after_catchup_keeps_episodes_out_of_the_inbox_but_in_the_show() {
        let url = "https://example.org/podcast";
        let fetch = Arc::new(MemoryFeedFetcher::new());
        let rss = |title: &str| {
            format!(r#"<rss version="2.0"><channel><title>History</title>
            <item><guid>{title}</guid><title>{title}</title><pubDate>Fri, 02 Jan 2026 00:00:00 GMT</pubDate>
            <enclosure url="https://example.org/audio.mp3" type="audio/mpeg" length="20"/></item>
            </channel></rss>"#).into_bytes()
        };
        fetch.register(url, rss("Archive")).await;
        let now = crate::model::parse_rfc3339("2026-01-09T00:00:00Z").unwrap();
        let e = SoughEngine::new(
            Arc::new(MemoryStore::new()),
            fetch.clone(),
            FixedClock::new(now),
        );
        e.catch_up_through(now - 7 * 86400).await.unwrap();
        let sub = e.subscribe_feed(url, vec![]).await.unwrap();
        let mut show = ItemFilter {
            feed_id: Some(sub.id.clone()),
            ..ItemFilter::default()
        };
        let first = e.list_items(&show).await.unwrap();
        assert_eq!(first.len(), 1);
        assert!(!first[0].state.is_played);
        e.update_playback_progress(&first[0].item.id, 0, None, Some(true))
            .await
            .unwrap();
        fetch.register(url, rss("Another")).await;
        let refresh = e.refresh_feed(&sub.id).await.unwrap();
        assert_eq!(refresh.errors.len(), 0);
        assert_eq!(refresh.new_items, 0);
        let rows = e.list_items(&show).await.unwrap();
        assert_eq!(rows.len(), 2);
        assert!(
            rows.iter()
                .any(|r| r.item.title == "Archive" && r.state.is_played)
        );
        assert_eq!(e.count_new_items().await.unwrap().episodes, 0);
        assert_eq!(e.list_items(&ItemFilter::default()).await.unwrap().len(), 0);
        show.unread_only = true;
        assert_eq!(e.list_items(&show).await.unwrap().len(), 0);
        assert_eq!(e.caught_up_through().await.unwrap(), Some(now - 7 * 86400));
        assert_eq!(e.list_queue_items().await.unwrap().len(), 0);
        let older = rows.iter().find(|r| r.item.title == "Another").unwrap();
        assert!(!older.state.is_played);
        let queued = e.enqueue_item(&older.item.id, false).await.unwrap();
        assert_eq!(queued[0].item.id, older.item.id);
        e.update_playback_progress(&older.item.id, 1500, Some(60_000), None)
            .await
            .unwrap();
        let resumed = e.list_queue_items().await.unwrap();
        assert_eq!(resumed[0].state.position_ms, 1500);
        assert!(!resumed[0].state.is_played);
        assert_eq!(e.count_new_items().await.unwrap().episodes, 0);
    }

    #[tokio::test]
    async fn inclusive_boundary_and_first_seen_survive_refresh() {
        let url = "https://example.org/feed";
        let fetch = Arc::new(MemoryFeedFetcher::new());
        fetch.register(url,br"<feed><title>Example</title>
        <entry><id>old</id><title>Old</title><published>2026-01-01T00:00:00Z</published></entry>
        <entry><id>exact</id><title>Exact</title><updated>2026-01-08T00:00:00Z</updated><published>2026-01-02T00:00:00Z</published></entry>
        <entry><id>new</id><title>New</title><published>2026-01-03T00:00:00Z</published></entry>
        <entry><id>unknown</id><title>Unknown</title><updated>2020-01-01T00:00:00Z</updated></entry>
        </feed>".to_vec()).await;
        let now = crate::model::parse_rfc3339("2026-01-09T00:00:00Z").unwrap();
        let e = SoughEngine::new(Arc::new(MemoryStore::new()), fetch, FixedClock::new(now));
        e.catch_up_through(now - 7 * 86400).await.unwrap();
        let sub = e.subscribe_feed(url, vec![]).await.unwrap();
        let rows = e.list_items(&ItemFilter::default()).await.unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].item.published_at, now);
        assert_eq!(e.count_new_items().await.unwrap().articles, 2);
        e.read_later(&rows[1].item.id, true).await.unwrap();
        e.catch_up_through(now).await.unwrap();
        e.clock.advance(2 * 86400);
        e.refresh_feed(&sub.id).await.unwrap();
        assert_eq!(e.list_items(&ItemFilter::default()).await.unwrap().len(), 0);
        assert_eq!(e.saved_items().await.unwrap()[0].title, "New");
        assert!(e.get_item_detail(&rows[0].item.id).await.is_err());
        assert!(e.get_item_detail(&rows[1].item.id).await.is_ok());
    }

    #[tokio::test]
    async fn one_checkpoint_for_a_thousand_items() {
        use std::fmt::Write as _;
        let fetch = Arc::new(MemoryFeedFetcher::new());
        let url = "https://example.org/news";
        let mut entries = String::new();
        for n in 0..1000 {
            write!(entries, "<item><title>{n}</title><guid>{n}</guid></item>").unwrap();
        }
        fetch
            .register(
                url,
                format!("<rss><channel><title>News</title>{entries}</channel></rss>").into_bytes(),
            )
            .await;
        let e = SoughEngine::new(Arc::new(MemoryStore::new()), fetch, FixedClock::new(1000));
        e.set_transport(Some(Arc::new(MemorySpaceTransport::new("did:plc:alice"))))
            .await;
        e.subscribe_feed(url, vec![]).await.unwrap();
        e.sync_space().await.unwrap();
        assert_eq!(e.count_new_items().await.unwrap().articles, 1000);
        let id = &e.list_items(&ItemFilter::default()).await.unwrap()[0]
            .item
            .id;
        e.mark_item_read(id, true).await.unwrap();
        e.update_playback_progress(id, 2000, None, Some(true))
            .await
            .unwrap();
        e.update_playback_progress(id, 0, None, Some(false))
            .await
            .unwrap();
        assert_eq!(e.sync_space().await.unwrap().pushed, 0);
        assert!(e.catch_up_through(1001).await.is_err());
        e.catch_up_through(1000).await.unwrap();
        assert_eq!(e.sync_space().await.unwrap().pushed, 1);
        assert_eq!(e.count_new_items().await.unwrap().articles, 0);
    }
    const RSS_BLOG: &[u8] = br#"<?xml version="1.0"?>
    <rss version="2.0"><channel>
      <title>Engineering Dispatch</title>
      <link>https://dispatch.example/</link>
      <item>
        <guid>post-1</guid>
        <title>Local-first Sync</title>
        <pubDate>Thu, 10 Dec 2026 09:00:00 +0000</pubDate>
        <description>Syncing RSS cleanly.</description>
      </item>
    </channel></rss>"#;

    #[tokio::test]
    async fn preview_fetches_items_without_changing_the_library() {
        let fetcher = Arc::new(MemoryFeedFetcher::new());
        let url = "https://dispatch.example/rss.xml";
        fetcher.register(url, RSS_BLOG.to_vec()).await;
        let engine = SoughEngine::new(
            Arc::new(MemoryStore::new()),
            fetcher,
            FixedClock::new(1_800_000_000),
        );
        engine
            .set_transport(Some(Arc::new(MemorySpaceTransport::new("did:plc:alice"))))
            .await;
        let preview = engine.preview_feed(url).await.unwrap();
        assert_eq!(preview.title, "Engineering Dispatch");
        assert_eq!(preview.items[0].title, "Local-first Sync");
        assert_eq!(
            engine.list_subscriptions().await.unwrap(),
            [] as [Subscription; 0]
        );
        assert_eq!(
            engine.list_items(&ItemFilter::default()).await.unwrap(),
            [] as [ItemWithState; 0]
        );
        assert_eq!(engine.sync_space().await.unwrap().pushed, 0);
        assert!(
            engine
                .preview_feed("mailto:dispatch@example.com")
                .await
                .is_err()
        );
    }

    const PODCAST_FEED: &[u8] = br#"<?xml version="1.0"?>
    <rss version="2.0" xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd">
      <channel>
        <title>Rust Radio</title>
        <itunes:image href="https://pod.example/art.jpg" />
        <item>
          <guid>ep-1</guid>
          <title>Episode 1: Audio in Rust</title>
          <pubDate>Thu, 10 Dec 2026 10:00:00 +0000</pubDate>
          <enclosure url="https://pod.example/ep1.mp3" type="audio/mpeg" length="500000" />
          <itunes:duration>1800</itunes:duration>
        </item>
      </channel>
    </rss>"#;

    #[tokio::test]
    async fn local_first_opml_import_playback_and_two_device_atproto_sync() {
        let opml = br#"<?xml version="1.0"?>
        <opml version="2.0"><head><title>Test</title></head><body>
          <outline text="Reading">
            <outline type="rss" text="Dispatch" xmlUrl="https://dispatch.example/rss.xml" />
          </outline>
          <outline text="Podcasts">
            <outline type="podcast" text="Rust Radio" xmlUrl="https://pod.example/feed.xml" />
          </outline>
        </body></opml>"#;

        let fetcher = Arc::new(MemoryFeedFetcher::new());
        fetcher
            .register("https://dispatch.example/rss.xml", RSS_BLOG.to_vec())
            .await;
        fetcher
            .register("https://pod.example/feed.xml", PODCAST_FEED.to_vec())
            .await;

        let device_a = SoughEngine::new(
            Arc::new(MemoryStore::new()),
            Arc::clone(&fetcher),
            FixedClock::new(1_000),
        );

        let preview = device_a.preview_opml(opml).await.unwrap();
        assert_eq!(preview.total_feeds, 2);
        assert_eq!(preview.new_feeds, 2);

        let imported = device_a.import_opml(opml, true).await.unwrap();
        assert_eq!(imported.added_feeds, 2);
        assert_eq!(imported.created_folders, 2);
        assert_eq!(imported.refresh.unwrap().new_items, 2);

        let podcasts = device_a.list_auto_podcasts().await.unwrap();
        assert_eq!(podcasts.len(), 1);
        assert_eq!(podcasts[0].unplayed_count, 1);

        let episodes = device_a
            .list_auto_episodes(Some(&podcasts[0].feed_id), false, 10)
            .await
            .unwrap();
        assert_eq!(episodes.len(), 1);
        let ep_id = episodes[0].item.id.clone();

        device_a.enqueue_item(&ep_id, false).await.unwrap();
        device_a
            .update_playback_progress(&ep_id, 420_000, Some(1_800_000), None)
            .await
            .unwrap();
        device_a.toggle_bookmark(&ep_id, true).await.unwrap();
        device_a.update_preferences(1500, 30, 15).await.unwrap();

        // Sign in on device A and sync to shared personal space.
        let space = Arc::new(MemorySpaceTransport::new("did:plc:alice"));
        device_a.set_transport(Some(space.clone())).await;
        let sum_a = device_a.sync_space().await.unwrap();
        assert!(sum_a.pushed >= 6);
        assert_eq!(device_a.pending_mutation_count().await.unwrap(), 0);

        // Fresh device B signs in and pulls everything down.
        let device_b = SoughEngine::new(
            Arc::new(MemoryStore::new()),
            Arc::clone(&fetcher),
            FixedClock::new(1_100),
        );
        device_b.set_transport(Some(space.clone())).await;
        let sum_b = device_b.sync_space().await.unwrap();
        assert!(sum_b.pulled >= 6);

        device_b.refresh_all_feeds().await.unwrap();
        let ep_b = device_b.get_item_detail(&ep_id).await.unwrap();
        assert_eq!(ep_b.state.position_ms, 0);
        assert!(ep_b.state.is_bookmarked);
        let q_b = device_b.list_queue_items().await.unwrap();
        assert_eq!(q_b.len(), 1);
        assert_eq!(q_b[0].item.id, ep_id);
        assert_eq!(
            device_b
                .get_preferences()
                .await
                .unwrap()
                .default_playback_speed_millis,
            1500
        );
    }
}
