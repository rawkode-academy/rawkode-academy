//! Hexagonal ports for storage, ATProto spaces, HTTP feed fetching and time.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use async_trait::async_trait;

use crate::Result;
use crate::model::{
    AutoPodcast, DownloadedEpisode, FeedItem, Folder, ItemCounts, ItemFilter, ItemState,
    ItemWithState, PendingMutation, PlaybackQueue, SpaceRecord, SpaceRef, Subscription,
    UserPreferences,
};

pub mod memory;

/// Outcome of fetching a feed URL with optional HTTP caching headers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FeedFetchResult {
    /// Server returned HTTP 304 Not Modified.
    NotModified,
    /// Server returned fresh XML bytes and optional caching headers.
    Updated {
        /// Raw feed bytes.
        bytes: Vec<u8>,
        /// HTTP `ETag` header if present.
        etag: Option<String>,
        /// HTTP `Last-Modified` header if present.
        last_modified: Option<String>,
    },
}

/// Source of wall-clock Unix timestamps in seconds.
pub trait Clock: Send + Sync {
    /// Returns current Unix timestamp in seconds.
    fn now_secs(&self) -> i64;
}

/// System wall clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_secs(&self) -> i64 {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        i64::try_from(secs).unwrap_or(i64::MAX)
    }
}

/// Local database port storing subscriptions, items, states, queue, downloads and outbox.
#[async_trait]
pub trait LocalStore: Send + Sync {
    /// Reads local sync metadata.
    async fn meta(&self, key: &str) -> Result<Option<String>>;
    /// Replaces local sync metadata.
    async fn set_meta(&self, key: &str, value: Option<&str>) -> Result<()>;
    /// Lists all folders (including tombstones when `include_deleted` is true).
    async fn list_folders(&self, include_deleted: bool) -> Result<Vec<Folder>>;

    /// Inserts or updates a folder record.
    async fn upsert_folder(&self, folder: &Folder) -> Result<()>;

    /// Lists subscriptions (including tombstones when `include_deleted` is true).
    async fn list_subscriptions(&self, include_deleted: bool) -> Result<Vec<Subscription>>;

    /// Fetches a single subscription by ID, if present.
    async fn get_subscription(&self, feed_id: &str) -> Result<Option<Subscription>>;

    /// Inserts or updates a subscription record.
    async fn upsert_subscription(&self, sub: &Subscription) -> Result<()>;

    /// Upserts parsed feed items for `feed_id` (preserving existing item states).
    async fn upsert_items(&self, feed_id: &str, items: &[FeedItem]) -> Result<u32>;

    /// Removes stale cache entries, retaining exceptions and a bounded normal view.
    async fn prune(
        &self,
        feed: &str,
        through: i64,
        keep: &std::collections::HashSet<String>,
    ) -> Result<()>;

    /// Queries items joined with subscription metadata, state and download info.
    async fn list_items(&self, filter: &ItemFilter) -> Result<Vec<ItemWithState>>;

    /// Counts new (unread/unplayed) items per feed kind without loading rows.
    async fn count_new_items(&self) -> Result<ItemCounts>;

    /// Counts new items grouped by feed ID (`feed_id`, count), omitting feeds with none.
    async fn count_new_by_feed(&self) -> Result<Vec<(String, u32)>>;

    /// Fetches a single joined item view by ID.
    async fn get_item(&self, item_id: &str) -> Result<Option<ItemWithState>>;

    /// Lists podcast subscriptions ordered for Android Auto browse trees.
    async fn list_auto_podcasts(&self) -> Result<Vec<AutoPodcast>>;

    /// Lists audio episodes for Android Auto (`feed_id` optional, or `downloaded_only`).
    async fn list_auto_episodes(
        &self,
        feed_id: Option<&str>,
        downloaded_only: bool,
        limit: u32,
    ) -> Result<Vec<ItemWithState>>;

    /// Searches playable audio items matching `query` for Android Auto voice search.
    async fn search_audio_items(&self, query: &str, limit: u32) -> Result<Vec<ItemWithState>>;

    /// Lists all per-item state records (including states synced from remote before items arrive).
    async fn list_item_states(&self) -> Result<Vec<ItemState>>;

    /// Gets a single item state record by item ID.
    async fn get_item_state(&self, item_id: &str) -> Result<Option<ItemState>>;

    /// Inserts or updates a single item state record.
    async fn upsert_item_state(&self, state: &ItemState) -> Result<()>;

    /// Marks every known item in `feed_id` as read (`is_read = true`) and returns modified states.
    async fn mark_feed_read(&self, feed_id: &str, now: i64) -> Result<Vec<ItemState>>;

    /// Reads the ordered playback queue.
    async fn get_queue(&self) -> Result<PlaybackQueue>;

    /// Replaces the ordered playback queue.
    async fn save_queue(&self, queue: &PlaybackQueue) -> Result<()>;

    /// Reads user preferences.
    async fn get_preferences(&self) -> Result<UserPreferences>;

    /// Persists user preferences.
    async fn save_preferences(&self, prefs: &UserPreferences) -> Result<()>;

    /// Lists locally downloaded episodes.
    async fn list_downloads(&self) -> Result<Vec<DownloadedEpisode>>;

    /// Records a completed episode audio download.
    async fn upsert_download(&self, download: &DownloadedEpisode) -> Result<()>;

    /// Removes download metadata for `item_id`.
    async fn delete_download(&self, item_id: &str) -> Result<Option<DownloadedEpisode>>;

    /// Enqueues or replaces an outbox mutation keyed by `(collection, rkey)`.
    async fn queue_mutation(&self, mutation: &PendingMutation) -> Result<()>;

    /// Lists all pending mutations awaiting ATProto sync.
    async fn list_pending_mutations(&self) -> Result<Vec<PendingMutation>>;

    /// Removes flushed mutations matching `(collection, rkey, updated_at)`.
    async fn clear_mutations(&self, flushed: &[(String, String, i64)]) -> Result<()>;

    /// Returns the last successful ATProto sync timestamp, if any.
    async fn get_last_sync_at(&self) -> Result<Option<i64>>;

    /// Records the last successful ATProto sync timestamp.
    async fn set_last_sync_at(&self, ts: Option<i64>) -> Result<()>;

    /// Returns the cached ATProto space URI (`at:space/...`), if known.
    async fn get_space_uri(&self) -> Result<Option<String>>;

    /// Persists the cached ATProto space URI.
    async fn set_space_uri(&self, uri: Option<&str>) -> Result<()>;
}

/// ATProto personal space transport port.
#[async_trait]
pub trait SpaceTransport: Send + Sync {
    /// Authenticated account DID.
    fn did(&self) -> &str;
    /// Checks the expected space without creating it.
    async fn library_exists(&self) -> Result<bool>;
    /// Verifies that the account holds a repo in the expected space.
    async fn library_repo_exists(&self) -> Result<bool> {
        self.library_exists().await
    }
    /// Creates a fixed-key record without overwriting an existing value.
    async fn create_record(&self, space: &SpaceRef, record: &SpaceRecord) -> Result<()>;

    /// Ensures the `academy.rawkode.sough.library` personal space exists and returns its [`SpaceRef`].
    async fn ensure_library_space(&self) -> Result<SpaceRef>;

    /// Lists all own records in `space`.
    async fn list_records(&self, space: &SpaceRef) -> Result<Vec<SpaceRecord>>;

    /// Writes or updates a record in `space`.
    async fn put_record(&self, space: &SpaceRef, record: &SpaceRecord) -> Result<()>;

    /// Deletes a record in `space`.
    async fn delete_record(&self, space: &SpaceRef, collection: &str, rkey: &str) -> Result<()>;
}

/// HTTP feed & podcast enclosure fetcher port.
#[async_trait]
pub trait FeedFetcher: Send + Sync {
    /// Fetches feed XML with conditional `ETag` and `Last-Modified` headers.
    async fn fetch(
        &self,
        url: &str,
        etag: Option<&str>,
        last_modified: Option<&str>,
    ) -> Result<FeedFetchResult>;

    /// Streams a podcast audio file to `dest_path`, returning `(size_bytes, mime_type)`.
    async fn download_to_file(&self, url: &str, dest_path: &Path) -> Result<(u64, String)>;
}
