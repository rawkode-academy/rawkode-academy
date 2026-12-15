//! Sough for mobile apps.
//!
//! [`SoughClient`] is the `UniFFI` facade called by the Android Flutter app and
//! Android Auto [`SoughMediaLibraryService`](academy.rawkode.sough.SoughMediaLibraryService).

use std::cmp::Reverse;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use sough_atproto::{
    AtprotoSpaceTransport, HttpFeedFetcher, Loopback, ManualCallback, OAuthGrant, PlcResolver,
    Session, Xrpc, authorize, resolve_identity, validate_manual_callback_url,
};
use sough_core::SoughEngine;
use sough_core::model::{
    AutoPodcast, Chapter, DownloadedEpisode, FeedKind, Folder, ItemFilter, ItemScope,
    ItemWithState, RefreshSummary, Subscription, SubscriptionPatch, SyncSummary, UserPreferences,
};
use sough_core::ports::{LocalStore as _, SystemClock};
use sough_store::{PersistedSession, SessionStore, TursoLibraryStore};
use tokio::sync::{Mutex, OnceCell};
use zeroize::Zeroizing;

uniffi::setup_scaffolding!();

type MobileEngine = SoughEngine<TursoLibraryStore, HttpFeedFetcher, SystemClock>;

const SIGN_IN_TIMEOUT: Duration = Duration::from_mins(10);
const PLC: &str = "https://plc.directory";

/// Errors surfaced across the `UniFFI` boundary.
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum SoughError {
    /// Operation failed.
    #[error("{reason}")]
    Failed {
        /// Human-readable error message (not named `message` to avoid Kotlin clash).
        reason: String,
    },
    /// Stored OAuth session expired or was revoked.
    #[error("{reason}")]
    SessionExpired {
        /// Human-readable error message.
        reason: String,
    },
}

impl SoughError {
    fn new(reason: impl Into<String>) -> Self {
        Self::Failed {
            reason: reason.into(),
        }
    }
}

impl From<sough_core::Error> for SoughError {
    fn from(e: sough_core::Error) -> Self {
        match &e {
            sough_core::Error::Port {
                port: "session-expired",
                ..
            } => Self::SessionExpired {
                reason: "Your ATProto sign-in expired. Sign in again to sync.".into(),
            },
            sough_core::Error::NotAuthorized(detail)
                if detail.contains("OAuth session has ended") =>
            {
                Self::SessionExpired {
                    reason: "Your ATProto sign-in expired. Sign in again to sync.".into(),
                }
            }
            _ => Self::new(e.to_string()),
        }
    }
}

type Result<T> = std::result::Result<T, SoughError>;

/// Kind of subscribed feed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FeedKindDto {
    /// Text RSS or Atom article feed.
    Article,
    /// Podcast audio feed.
    Podcast,
    /// Mixed feed containing articles and episodes (auto-detect per item).
    Mixed,
    /// Video feed such as a `YouTube` channel.
    Video,
}

impl From<FeedKindDto> for FeedKind {
    fn from(k: FeedKindDto) -> Self {
        match k {
            FeedKindDto::Article => Self::Article,
            FeedKindDto::Podcast => Self::Podcast,
            FeedKindDto::Mixed => Self::Mixed,
            FeedKindDto::Video => Self::Video,
        }
    }
}

impl From<FeedKind> for FeedKindDto {
    fn from(k: FeedKind) -> Self {
        match k {
            FeedKind::Article => Self::Article,
            FeedKind::Podcast => Self::Podcast,
            FeedKind::Mixed => Self::Mixed,
            FeedKind::Video => Self::Video,
        }
    }
}

/// Filter scope for item queries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ItemScopeDto {
    /// All items.
    All,
    /// Unread articles and unplayed episodes.
    Unread,
    /// Audio episodes only.
    Podcasts,
    /// Articles only.
    Articles,
    /// Bookmarked items only.
    Bookmarks,
    /// Locally downloaded episodes only.
    Downloaded,
    /// Items from video feeds.
    Videos,
}

impl From<ItemScopeDto> for ItemScope {
    fn from(s: ItemScopeDto) -> Self {
        match s {
            ItemScopeDto::All => Self::All,
            ItemScopeDto::Unread => Self::Unread,
            ItemScopeDto::Podcasts => Self::Podcasts,
            ItemScopeDto::Articles => Self::Articles,
            ItemScopeDto::Bookmarks => Self::Bookmarks,
            ItemScopeDto::Downloaded => Self::Downloaded,
            ItemScopeDto::Videos => Self::Videos,
        }
    }
}

/// Small reference independent of local feed cache.
#[derive(Debug, Clone, uniffi::Record)]
pub struct SavedInfo {
    /// Stable item key.
    pub id: String,
    /// Saved title.
    pub title: String,
    /// Publisher link.
    pub link: Option<String>,
    /// Bookmark reason.
    pub bookmark: bool,
    /// Reading list reason.
    pub read_later: bool,
}

/// Current `ATProto` account and sync status.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AccountStatus {
    /// Whether an `ATProto` OAuth session is stored.
    pub signed_in: bool,
    /// Account handle if known.
    pub handle: Option<String>,
    /// Account DID if signed in.
    pub did: Option<String>,
    /// PDS URL if signed in.
    pub pds: Option<String>,
    /// Personal library space URI (`at:space/...`) once synced.
    pub space_uri: Option<String>,
    /// Unix timestamp of the last sync.
    pub last_sync_at: Option<i64>,
    /// Number of queued local changes waiting for sync.
    pub pending_mutations: u32,
    /// Persistent recovery phase while ordinary sync is suspended.
    pub remote_reset_state: Option<String>,
}

/// Subscription folder DTO.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FolderInfo {
    /// Deterministic folder ID.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Sort order index.
    pub sort_order: u32,
    /// Last updated timestamp in Unix seconds.
    pub updated_at: i64,
}

impl From<Folder> for FolderInfo {
    fn from(f: Folder) -> Self {
        Self {
            id: f.id,
            name: f.name,
            sort_order: f.sort_order,
            updated_at: f.updated_at,
        }
    }
}

/// Feed subscription DTO.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SubscriptionInfo {
    /// Deterministic feed ID.
    pub id: String,
    /// Canonical XML feed URL.
    pub feed_url: String,
    /// Inferred feed kind.
    pub kind: FeedKindDto,
    /// Feed title.
    pub title: String,
    /// Optional custom title override.
    pub custom_title: Option<String>,
    /// Effective display title.
    pub display_title: String,
    /// Website URL.
    pub site_url: Option<String>,
    /// Feed description.
    pub description: Option<String>,
    /// Show/feed artwork URL.
    pub artwork_url: Option<String>,
    /// Folder IDs.
    pub folder_ids: Vec<String>,
    /// Whether new episodes auto-download.
    pub auto_download: bool,
    /// Per-podcast speed override in thousandths.
    pub playback_speed_millis: Option<u32>,
    /// Last refresh timestamp.
    pub last_fetched_at: Option<i64>,
    /// Subscribed timestamp.
    pub subscribed_at: i64,
    /// Updated timestamp.
    pub updated_at: i64,
}

impl From<Subscription> for SubscriptionInfo {
    fn from(s: Subscription) -> Self {
        let display = s.display_title().to_owned();
        Self {
            id: s.id,
            feed_url: s.feed_url,
            kind: s.kind.into(),
            title: s.title,
            custom_title: s.custom_title,
            display_title: display,
            site_url: s.site_url,
            description: s.description,
            artwork_url: s.artwork_url,
            folder_ids: s.folder_ids,
            auto_download: s.auto_download,
            playback_speed_millis: s.playback_speed_millis,
            last_fetched_at: s.last_fetched_at,
            subscribed_at: s.subscribed_at,
            updated_at: s.updated_at,
        }
    }
}

/// Update fields for editing a subscription.
#[derive(Debug, Clone, Default, PartialEq, Eq, uniffi::Record)]
pub struct SubscriptionUpdate {
    /// Custom title (`Some("")` clears override).
    pub custom_title: Option<String>,
    /// Replacement folder ID list.
    pub folder_ids: Option<Vec<String>>,
    /// Auto-download toggle.
    pub auto_download: Option<bool>,
    /// Per-podcast speed override in thousandths (`Some(0)` clears override).
    pub playback_speed_millis: Option<u32>,
    /// Feed kind override.
    pub kind: Option<FeedKindDto>,
}

/// New-item counts for the Today view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct ItemCountsInfo {
    /// Unplayed podcast episodes.
    pub episodes: u32,
    /// Unread articles.
    pub articles: u32,
    /// Unwatched videos.
    pub videos: u32,
    /// Feeds with at least one new item.
    pub feeds_with_new: u32,
}

/// New-item count for a single feed.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FeedNewCount {
    /// Subscription ID.
    pub feed_id: String,
    /// Unread articles or unplayed episodes.
    pub count: u32,
}

/// Podcast episode chapter DTO.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ChapterInfo {
    /// Start offset in milliseconds.
    pub start_ms: u64,
    /// Chapter title.
    pub title: String,
    /// Optional chapter link.
    pub url: Option<String>,
    /// Optional chapter artwork URL.
    pub image_url: Option<String>,
}

impl From<Chapter> for ChapterInfo {
    fn from(c: Chapter) -> Self {
        Self {
            start_ms: c.start_ms,
            title: c.title,
            url: c.url,
            image_url: c.image_url,
        }
    }
}

/// Recent story in a feed preview. It has no library item or user state.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FeedPreviewStoryInfo {
    /// Story title.
    pub title: String,
    /// Optional publisher link.
    pub link: Option<String>,
    /// Publication time in Unix seconds, or zero if unknown.
    pub published_at: i64,
}

/// Summary of an article or podcast episode joined with user state.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FeedItemSummary {
    /// Deterministic item ID.
    pub id: String,
    /// Owning subscription ID.
    pub feed_id: String,
    /// Owning subscription display title.
    pub feed_title: String,
    /// Feed GUID.
    pub guid: String,
    /// Title.
    pub title: String,
    /// Plain-text summary excerpt.
    pub summary: String,
    /// Web article/episode URL.
    pub link: Option<String>,
    /// Author name.
    pub author: Option<String>,
    /// Publication timestamp in Unix seconds.
    pub published_at: i64,
    /// Effective artwork URL.
    pub artwork_url: Option<String>,
    /// Audio enclosure URL when podcast episode.
    pub audio_url: Option<String>,
    /// Audio MIME type.
    pub audio_mime: Option<String>,
    /// Duration in milliseconds.
    pub duration_ms: Option<u64>,
    /// Season number.
    pub season: Option<u32>,
    /// Episode number.
    pub episode_number: Option<u32>,
    /// Read flag.
    pub is_read: bool,
    /// Played flag.
    pub is_played: bool,
    /// Bookmarked flag.
    pub is_bookmarked: bool,
    /// Saved audio playback position in milliseconds.
    pub position_ms: u64,
    /// Local downloaded file path if downloaded.
    pub downloaded_path: Option<String>,
}

impl From<ItemWithState> for FeedItemSummary {
    fn from(row: ItemWithState) -> Self {
        Self {
            id: row.item.id,
            feed_id: row.item.feed_id,
            feed_title: row.feed_title,
            guid: row.item.guid,
            title: row.item.title,
            summary: row.item.summary,
            link: row.item.link,
            author: row.item.author,
            published_at: row.item.published_at,
            artwork_url: row.effective_artwork_url,
            audio_url: row.item.audio_url,
            audio_mime: row.item.audio_mime,
            duration_ms: row.state.duration_ms.or(row.item.duration_ms),
            season: row.item.season,
            episode_number: row.item.episode_number,
            is_read: row.state.is_read,
            is_played: row.state.is_played,
            is_bookmarked: row.state.is_bookmarked,
            position_ms: row.state.position_ms,
            downloaded_path: row.downloaded_path,
        }
    }
}

/// Full article / show notes detail DTO.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FeedItemDetail {
    /// Item summary metadata and state.
    pub summary: FeedItemSummary,
    /// Sanitised HTML body.
    pub content_html: String,
    /// Plain-text body.
    pub content_text: String,
    /// Episode chapters.
    pub chapters: Vec<ChapterInfo>,
}

impl From<ItemWithState> for FeedItemDetail {
    fn from(row: ItemWithState) -> Self {
        let content_html = row.item.content_html.clone();
        let content_text = row.item.content_text.clone();
        let chapters = row.item.chapters.iter().cloned().map(Into::into).collect();
        Self {
            summary: row.into(),
            content_html,
            content_text,
            chapters,
        }
    }
}

/// Query filter DTO for listing items.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ItemQueryFilter {
    /// Scope filter.
    pub scope: ItemScopeDto,
    /// Restrict to one feed ID.
    pub feed_id: Option<String>,
    /// Restrict to one folder ID.
    pub folder_id: Option<String>,
    /// Search query string.
    pub query: Option<String>,
    /// Only unread articles / unplayed episodes.
    pub unread_only: bool,
    /// Max results (`0` for default).
    pub limit: u32,
    /// Pagination offset.
    pub offset: u32,
}

/// Dry-run OPML preview DTO.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct OpmlPreviewInfo {
    /// Document title.
    pub title: Option<String>,
    /// Total valid feeds found.
    pub total_feeds: u32,
    /// New feeds not yet subscribed.
    pub new_feeds: u32,
    /// Existing feeds whose folders will be merged.
    pub duplicate_feeds: u32,
    /// Folder names discovered.
    pub folders: Vec<String>,
    /// Non-fatal parse warnings.
    pub warnings: Vec<String>,
}

/// Refresh outcome DTO.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RefreshSummaryInfo {
    /// Feeds checked.
    pub feeds_checked: u32,
    /// Feeds with updated content.
    pub feeds_updated: u32,
    /// New items discovered.
    pub new_items: u32,
    /// Per-feed errors.
    pub errors: Vec<String>,
}

impl From<RefreshSummary> for RefreshSummaryInfo {
    fn from(s: RefreshSummary) -> Self {
        Self {
            feeds_checked: s.feeds_checked,
            feeds_updated: s.feeds_updated,
            new_items: s.new_items,
            errors: s.errors,
        }
    }
}

/// OPML import result DTO.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct OpmlImportResultInfo {
    /// New feeds added.
    pub added_feeds: u32,
    /// Existing feeds merged.
    pub merged_feeds: u32,
    /// Folders created.
    pub created_folders: u32,
    /// Non-fatal warnings.
    pub warnings: Vec<String>,
    /// Optional refresh result.
    pub refresh: Option<RefreshSummaryInfo>,
}

/// `ATProto` sync outcome DTO.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SyncSummaryInfo {
    /// Records pulled from the personal space.
    pub pulled: u32,
    /// Local changes pushed to the personal space.
    pub pushed: u32,
    /// Deletions propagated.
    pub deleted: u32,
    /// Conflicts resolved.
    pub conflicts_resolved: u32,
    /// Sync timestamp.
    pub synced_at: i64,
}

impl From<SyncSummary> for SyncSummaryInfo {
    fn from(s: SyncSummary) -> Self {
        Self {
            pulled: s.pulled,
            pushed: s.pushed,
            deleted: s.deleted,
            conflicts_resolved: s.conflicts_resolved,
            synced_at: s.synced_at,
        }
    }
}

/// Listener preferences DTO.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PreferencesInfo {
    /// Default playback speed in thousandths (e.g. `1000` = 1.0x).
    pub default_playback_speed_millis: u32,
    /// Skip forward seconds.
    pub skip_forward_seconds: u32,
    /// Skip back seconds.
    pub skip_back_seconds: u32,
    /// Last updated timestamp.
    pub updated_at: i64,
}

impl From<UserPreferences> for PreferencesInfo {
    fn from(p: UserPreferences) -> Self {
        Self {
            default_playback_speed_millis: p.default_playback_speed_millis,
            skip_forward_seconds: p.skip_forward_seconds,
            skip_back_seconds: p.skip_back_seconds,
            updated_at: p.updated_at,
        }
    }
}

/// Downloaded episode audio metadata DTO.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DownloadInfo {
    /// Item ID.
    pub item_id: String,
    /// Local file path.
    pub local_path: String,
    /// Byte size.
    pub size_bytes: u64,
    /// Audio MIME type.
    pub mime_type: String,
    /// Download timestamp.
    pub downloaded_at: i64,
}

impl From<DownloadedEpisode> for DownloadInfo {
    fn from(d: DownloadedEpisode) -> Self {
        Self {
            item_id: d.item_id,
            local_path: d.local_path,
            size_bytes: d.size_bytes,
            mime_type: d.mime_type,
            downloaded_at: d.downloaded_at,
        }
    }
}

/// Podcast summary for Android Auto browse trees.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AutoPodcastInfo {
    /// Feed ID.
    pub feed_id: String,
    /// Display title.
    pub title: String,
    /// Artwork URL.
    pub artwork_url: Option<String>,
    /// Unplayed episode count.
    pub unplayed_count: u32,
}

impl From<AutoPodcast> for AutoPodcastInfo {
    fn from(p: AutoPodcast) -> Self {
        Self {
            feed_id: p.feed_id,
            title: p.title,
            artwork_url: p.artwork_url,
            unplayed_count: p.unplayed_count,
        }
    }
}

/// Foreign callback invoked to open the `ATProto` OAuth browser page.
#[uniffi::export(with_foreign)]
pub trait SignInListener: Send + Sync {
    /// Opens `url` in Chrome Custom Tabs / system browser.
    fn open_sign_in(&self, url: String);
}

struct PendingOAuth {
    id: u64,
    expected_port: u16,
    expected_state: Zeroizing<String>,
    tx: tokio::sync::oneshot::Sender<ManualCallback>,
}

#[derive(Default)]
struct PendingOAuthSlot {
    next_id: AtomicU64,
    entry: std::sync::Mutex<Option<PendingOAuth>>,
}

struct PendingOAuthGuard {
    slot: Arc<PendingOAuthSlot>,
    id: u64,
}

impl Drop for PendingOAuthGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.slot.entry.lock()
            && guard.as_ref().is_some_and(|p| p.id == self.id)
        {
            *guard = None;
        }
    }
}

/// Local-first RSS & podcast client with optional `ATProto` personal space sync.
#[derive(uniffi::Object)]
pub struct SoughClient {
    data_dir: PathBuf,
    engine_cell: OnceCell<Arc<MobileEngine>>,
    session_store: SessionStore,
    active_session: Mutex<Option<PersistedSession>>,
    pending_oauth: Arc<PendingOAuthSlot>,
}

#[uniffi::export(async_runtime = "tokio")]
impl SoughClient {
    /// Constructs a client storing its Turso database, downloads and OAuth grant in `data_dir`.
    #[uniffi::constructor]
    #[must_use]
    pub fn new(data_dir: String) -> Arc<Self> {
        let dir = PathBuf::from(data_dir);
        let session_store = SessionStore::in_dir(&dir);
        Arc::new(Self {
            data_dir: dir,
            engine_cell: OnceCell::new(),
            session_store,
            active_session: Mutex::new(None),
            pending_oauth: Arc::new(PendingOAuthSlot::default()),
        })
    }

    /// Returns current `ATProto` account status and pending local change count.
    pub async fn account_status(&self) -> Result<AccountStatus> {
        let engine = self.engine().await?;
        let session = self.active_session.lock().await.clone();
        let space_uri = engine.store().get_space_uri().await?;
        let last_sync_at = engine.store().get_last_sync_at().await?;
        let pending_mutations = engine.pending_mutation_count().await?;
        let remote_reset_state = engine.remote_reset_state().await?;
        Ok(match &session {
            Some(s) => AccountStatus {
                signed_in: true,
                handle: Some(s.handle.clone()),
                did: Some(s.grant.did.clone()),
                pds: Some(s.grant.pds.clone()),
                space_uri,
                last_sync_at,
                pending_mutations,
                remote_reset_state,
            },
            None => AccountStatus {
                signed_in: false,
                handle: None,
                did: None,
                pds: None,
                space_uri,
                last_sync_at,
                pending_mutations,
                remote_reset_state,
            },
        })
    }

    /// Starts `ATProto` OAuth sign-in for `handle`, invokes `listener.open_sign_in`,
    /// awaits loopback or manual callback, persists the grant, and runs initial sync.
    #[allow(clippy::needless_pass_by_value)]
    pub async fn sign_in(
        &self,
        handle: String,
        listener: Arc<dyn SignInListener>,
    ) -> Result<AccountStatus> {
        let engine = self.engine().await?;
        let trimmed = handle.trim().trim_start_matches('@').to_owned();
        if trimmed.is_empty() {
            return Err(SoughError::new("Enter your ATProto handle or DID."));
        }
        let xrpc = Xrpc::new();
        let resolver = PlcResolver::new(PLC);
        let did = resolve_identity(&xrpc, &resolver, None, &trimmed).await?;

        let loopback = Loopback::bind()?;
        let port = loopback.port();
        let auth = authorize(
            &xrpc,
            &resolver,
            &did,
            Some(&trimmed),
            loopback.redirect_uri(),
        )
        .await?;
        let state = auth.state().to_owned();
        let auth_url = auth.url().to_owned();

        let (tx, rx) = tokio::sync::oneshot::channel();
        let id = self.pending_oauth.next_id.fetch_add(1, Ordering::Relaxed);
        {
            let mut guard = self
                .pending_oauth
                .entry
                .lock()
                .map_err(|_| SoughError::new("pending OAuth lock poisoned"))?;
            *guard = Some(PendingOAuth {
                id,
                expected_port: port,
                expected_state: Zeroizing::new(state.clone()),
                tx,
            });
        }
        let _guard = PendingOAuthGuard {
            slot: Arc::clone(&self.pending_oauth),
            id,
        };

        listener.open_sign_in(auth_url);
        let query = loopback
            .wait_with_manual(&state, SIGN_IN_TIMEOUT, Some(rx))
            .await?;
        let grant = auth.complete(&xrpc, &query).await?;
        let persisted = PersistedSession {
            handle: trimmed,
            grant,
        };
        self.session_store.save(&persisted)?;
        self.attach_session(engine, persisted.clone()).await?;
        if engine.remote_reset_state().await?.is_none() {
            engine.sync_space().await?;
        }
        self.account_status().await
    }

    /// Validates and delivers a manually pasted OAuth callback URL to a waiting sign-in.
    #[allow(clippy::needless_pass_by_value)]
    pub fn submit_oauth_callback(&self, callback_url: String) -> Result<()> {
        let callback_url = Zeroizing::new(callback_url);
        let (tx, query) = {
            let mut guard = self
                .pending_oauth
                .entry
                .lock()
                .map_err(|_| SoughError::new("pending OAuth lock poisoned"))?;
            let (port, state) = match guard.as_ref() {
                Some(pending) => (pending.expected_port, pending.expected_state.as_str()),
                None => {
                    return Err(SoughError::new(
                        "no sign-in is currently waiting for a callback",
                    ));
                }
            };
            let query = validate_manual_callback_url(&callback_url, port, state)
                .map_err(|e| SoughError::new(e.to_string()))?;
            let pending = guard
                .take()
                .ok_or_else(|| SoughError::new("no sign-in is currently waiting for a callback"))?;
            (pending.tx, query)
        };
        tx.send(ManualCallback::CallbackQuery(query))
            .map_err(|_| SoughError::new("sign-in already completed"))
    }

    /// Cancels an active in-flight OAuth sign-in flow.
    pub fn cancel_sign_in(&self) {
        let pending = self
            .pending_oauth
            .entry
            .lock()
            .ok()
            .and_then(|mut guard| guard.take());
        if let Some(pending) = pending {
            let _ = pending.tx.send(ManualCallback::Cancelled);
        }
    }

    /// Revokes the OAuth session and detaches sync while keeping local feeds intact.
    pub async fn sign_out(&self) -> Result<()> {
        let engine = self.engine().await?;
        if let Some(sess) = self.active_session.lock().await.take()
            && let Ok(session) = Session::oauth(Xrpc::new(), sess.grant.clone(), None)
        {
            let _ = session.revoke().await;
        }
        engine.set_transport(None).await;
        self.session_store.clear()?;
        Ok(())
    }

    /// Synchronises subscriptions, folders, states, queue and preferences with the personal space.
    pub async fn sync_space(&self) -> Result<SyncSummaryInfo> {
        let engine = self.engine().await?;
        Ok(engine.sync_space().await?.into())
    }

    /// Deletes the signed-in account's remote Sough records only.
    pub async fn clear_remote_records(&self, confirmed_did: String) -> Result<()> {
        Ok(self
            .engine()
            .await?
            .clear_remote_records(&confirmed_did)
            .await?)
    }
    /// Seeds the cleared library from this device.
    pub async fn rebuild_remote_records(&self, confirmed_did: String) -> Result<()> {
        Ok(self
            .engine()
            .await?
            .rebuild_remote_records(&confirmed_did)
            .await?)
    }

    /// Current inclusive checkpoint.
    pub async fn caught_up_through(&self) -> Result<Option<i64>> {
        Ok(self.engine().await?.caught_up_through().await?)
    }
    /// Applies an explicit catch-up choice.
    pub async fn catch_up_through(&self, seconds: i64) -> Result<()> {
        let engine = self.engine().await?;
        engine.catch_up_through(seconds).await?;
        Ok(())
    }
    /// Changes Read Later independently of bookmarks.
    pub async fn read_later(&self, id: String, enabled: bool) -> Result<()> {
        self.engine().await?.read_later(&id, enabled).await?;
        Ok(())
    }
    /// Lists all deliberate saves, including unsubscribed feeds.
    pub async fn saved_items(&self) -> Result<Vec<SavedInfo>> {
        Ok(self
            .engine()
            .await?
            .saved_items()
            .await?
            .into_iter()
            .map(|s| SavedInfo {
                id: sough_core::model::item_id_for(&s.feed_id, &s.item_guid),
                title: s.title,
                link: s.link,
                bookmark: s.bookmark,
                read_later: s.read_later,
            })
            .collect())
    }

    /// Lists active folders.
    pub async fn list_folders(&self) -> Result<Vec<FolderInfo>> {
        let engine = self.engine().await?;
        Ok(engine
            .list_folders()
            .await?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    /// Creates or renames a folder.
    #[allow(clippy::needless_pass_by_value)]
    pub async fn upsert_folder(&self, name: String, sort_order: Option<u32>) -> Result<FolderInfo> {
        let engine = self.engine().await?;
        Ok(engine.upsert_folder(&name, sort_order).await?.into())
    }

    /// Soft-deletes a folder.
    #[allow(clippy::needless_pass_by_value)]
    pub async fn delete_folder(&self, folder_id: String) -> Result<()> {
        let engine = self.engine().await?;
        engine.delete_folder(&folder_id).await?;
        Ok(())
    }

    /// Lists active subscriptions.
    pub async fn list_subscriptions(&self) -> Result<Vec<SubscriptionInfo>> {
        let engine = self.engine().await?;
        Ok(engine
            .list_subscriptions()
            .await?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    /// Previews up to six recent stories without subscribing or caching them.
    #[allow(clippy::needless_pass_by_value)]
    pub async fn preview_feed(&self, feed_url: String) -> Result<Vec<FeedPreviewStoryInfo>> {
        let engine = self.engine().await?;
        let mut feed = engine.preview_feed(&feed_url).await?;
        feed.items.sort_by_key(|item| Reverse(item.published_at));
        Ok(feed
            .items
            .into_iter()
            .take(6)
            .map(|item| FeedPreviewStoryInfo {
                title: item.title,
                link: item.link,
                published_at: item.published_at,
            })
            .collect())
    }

    /// Subscribes to `feed_url` and immediately refreshes its items.
    #[allow(clippy::needless_pass_by_value)]
    pub async fn subscribe_feed(
        &self,
        feed_url: String,
        folder_ids: Vec<String>,
    ) -> Result<SubscriptionInfo> {
        let engine = self.engine().await?;
        Ok(engine.subscribe_feed(&feed_url, folder_ids).await?.into())
    }

    /// Updates subscription metadata.
    #[allow(clippy::needless_pass_by_value)]
    pub async fn update_subscription(
        &self,
        feed_id: String,
        update: SubscriptionUpdate,
    ) -> Result<SubscriptionInfo> {
        let engine = self.engine().await?;
        let patch = SubscriptionPatch {
            custom_title: update.custom_title,
            folder_ids: update.folder_ids,
            auto_download: update.auto_download,
            playback_speed_millis: update.playback_speed_millis,
            kind: update.kind.map(Into::into),
        };
        Ok(engine.update_subscription(&feed_id, patch).await?.into())
    }

    /// Unsubscribes from `feed_id`.
    #[allow(clippy::needless_pass_by_value)]
    pub async fn unsubscribe_feed(&self, feed_id: String) -> Result<()> {
        let engine = self.engine().await?;
        engine.unsubscribe_feed(&feed_id).await?;
        Ok(())
    }

    /// Previews an OPML XML file without modifying the library.
    #[allow(clippy::needless_pass_by_value)]
    pub async fn preview_opml(&self, xml_bytes: Vec<u8>) -> Result<OpmlPreviewInfo> {
        let engine = self.engine().await?;
        let p = engine.preview_opml(&xml_bytes).await?;
        Ok(OpmlPreviewInfo {
            title: p.title,
            total_feeds: p.total_feeds,
            new_feeds: p.new_feeds,
            duplicate_feeds: p.duplicate_feeds,
            folders: p.folders,
            warnings: p.warnings,
        })
    }

    /// Imports subscriptions and folders from OPML XML bytes.
    #[allow(clippy::needless_pass_by_value)]
    pub async fn import_opml(
        &self,
        xml_bytes: Vec<u8>,
        refresh_after: bool,
    ) -> Result<OpmlImportResultInfo> {
        let engine = self.engine().await?;
        let res = engine.import_opml(&xml_bytes, refresh_after).await?;
        Ok(OpmlImportResultInfo {
            added_feeds: res.added_feeds,
            merged_feeds: res.merged_feeds,
            created_folders: res.created_folders,
            warnings: res.warnings,
            refresh: res.refresh.map(Into::into),
        })
    }

    /// Exports active folders and subscriptions as OPML 2.0 XML.
    pub async fn export_opml(&self) -> Result<String> {
        let engine = self.engine().await?;
        Ok(engine.export_opml().await?)
    }

    /// Refreshes one feed by ID.
    #[allow(clippy::needless_pass_by_value)]
    pub async fn refresh_feed(&self, feed_id: String) -> Result<RefreshSummaryInfo> {
        let engine = self.engine().await?;
        Ok(engine.refresh_feed(&feed_id).await?.into())
    }

    /// Refreshes all active feeds.
    pub async fn refresh_all_feeds(&self) -> Result<RefreshSummaryInfo> {
        let engine = self.engine().await?;
        Ok(engine.refresh_all_feeds().await?.into())
    }

    /// Queries articles and episodes matching `filter`.
    #[allow(clippy::needless_pass_by_value)]
    pub async fn list_items(&self, filter: ItemQueryFilter) -> Result<Vec<FeedItemSummary>> {
        let engine = self.engine().await?;
        let rows = engine
            .list_items(&ItemFilter {
                scope: filter.scope.into(),
                feed_id: filter.feed_id,
                folder_id: filter.folder_id,
                query: filter.query,
                unread_only: filter.unread_only,
                limit: filter.limit,
                offset: filter.offset,
            })
            .await?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    /// Counts new (unread/unplayed) items by kind without loading rows.
    pub async fn count_new_items(&self) -> Result<ItemCountsInfo> {
        let engine = self.engine().await?;
        let c = engine.count_new_items().await?;
        Ok(ItemCountsInfo {
            episodes: c.episodes,
            articles: c.articles,
            videos: c.videos,
            feeds_with_new: c.feeds_with_new,
        })
    }

    /// Counts new items per feed.
    pub async fn count_new_by_feed(&self) -> Result<Vec<FeedNewCount>> {
        let engine = self.engine().await?;
        Ok(engine
            .count_new_by_feed()
            .await?
            .into_iter()
            .map(|(feed_id, count)| FeedNewCount { feed_id, count })
            .collect())
    }

    /// Fetches full item detail including sanitised HTML body and chapters.
    #[allow(clippy::needless_pass_by_value)]
    pub async fn get_item_detail(&self, item_id: String) -> Result<FeedItemDetail> {
        let engine = self.engine().await?;
        Ok(engine.get_item_detail(&item_id).await?.into())
    }

    /// Marks an item read or unread.
    #[allow(clippy::needless_pass_by_value)]
    pub async fn mark_item_read(&self, item_id: String, read: bool) -> Result<()> {
        let engine = self.engine().await?;
        let _ = engine.mark_item_read(&item_id, read).await?;
        Ok(())
    }

    /// Marks all items in `feed_id` as read.
    #[allow(clippy::needless_pass_by_value)]
    pub async fn mark_feed_read(&self, feed_id: String) -> Result<u32> {
        let engine = self.engine().await?;
        Ok(engine.mark_feed_read(&feed_id).await?)
    }

    /// Toggles bookmark state on `item_id`.
    #[allow(clippy::needless_pass_by_value)]
    pub async fn toggle_bookmark(&self, item_id: String, bookmarked: bool) -> Result<()> {
        let engine = self.engine().await?;
        let _ = engine.toggle_bookmark(&item_id, bookmarked).await?;
        Ok(())
    }

    /// Checkpoints audio playback progress and played completion state.
    #[allow(clippy::needless_pass_by_value)]
    pub async fn update_playback_progress(
        &self,
        item_id: String,
        position_ms: u64,
        duration_ms: Option<u64>,
        played: Option<bool>,
    ) -> Result<()> {
        let engine = self.engine().await?;
        let _ = engine
            .update_playback_progress(&item_id, position_ms, duration_ms, played)
            .await?;
        Ok(())
    }

    /// Lists queued episodes in playback order.
    pub async fn list_queue(&self) -> Result<Vec<FeedItemSummary>> {
        let engine = self.engine().await?;
        Ok(engine
            .list_queue_items()
            .await?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    /// Adds an episode to the queue.
    #[allow(clippy::needless_pass_by_value)]
    pub async fn enqueue_item(
        &self,
        item_id: String,
        play_next: bool,
    ) -> Result<Vec<FeedItemSummary>> {
        let engine = self.engine().await?;
        Ok(engine
            .enqueue_item(&item_id, play_next)
            .await?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    /// Removes an episode from the queue.
    #[allow(clippy::needless_pass_by_value)]
    pub async fn remove_from_queue(&self, item_id: String) -> Result<Vec<FeedItemSummary>> {
        let engine = self.engine().await?;
        Ok(engine
            .remove_from_queue(&item_id)
            .await?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    /// Reorders the Up Next queue.
    #[allow(clippy::needless_pass_by_value)]
    pub async fn reorder_queue(
        &self,
        ordered_item_ids: Vec<String>,
    ) -> Result<Vec<FeedItemSummary>> {
        let engine = self.engine().await?;
        Ok(engine
            .reorder_queue(&ordered_item_ids)
            .await?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    /// Clears the Up Next queue.
    pub async fn clear_queue(&self) -> Result<()> {
        let engine = self.engine().await?;
        engine.clear_queue().await?;
        Ok(())
    }

    /// Downloads an episode's audio file for offline & Android Auto playback.
    #[allow(clippy::needless_pass_by_value)]
    pub async fn download_episode(&self, item_id: String) -> Result<DownloadInfo> {
        let engine = self.engine().await?;
        let dl_dir = self.data_dir.join("downloads");
        Ok(engine.download_episode(&item_id, &dl_dir).await?.into())
    }

    /// Deletes a downloaded episode file from local storage.
    #[allow(clippy::needless_pass_by_value)]
    pub async fn delete_download(&self, item_id: String) -> Result<()> {
        let engine = self.engine().await?;
        if let Some(removed) = engine.delete_download(&item_id).await? {
            let _ = tokio::fs::remove_file(&removed.local_path).await;
        }
        Ok(())
    }

    /// Reads listener preferences.
    pub async fn get_preferences(&self) -> Result<PreferencesInfo> {
        let engine = self.engine().await?;
        Ok(engine.get_preferences().await?.into())
    }

    /// Updates listener preferences and queues an `ATProto` sync mutation.
    pub async fn update_preferences(
        &self,
        speed_millis: u32,
        skip_forward_seconds: u32,
        skip_back_seconds: u32,
    ) -> Result<PreferencesInfo> {
        let engine = self.engine().await?;
        Ok(engine
            .update_preferences(speed_millis, skip_forward_seconds, skip_back_seconds)
            .await?
            .into())
    }

    /// Lists podcast subscriptions for Android Auto browse trees.
    pub async fn list_auto_podcasts(&self) -> Result<Vec<AutoPodcastInfo>> {
        let engine = self.engine().await?;
        Ok(engine
            .list_auto_podcasts()
            .await?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    /// Lists podcast episodes for Android Auto browse trees.
    #[allow(clippy::needless_pass_by_value)]
    pub async fn list_auto_episodes(
        &self,
        feed_id: Option<String>,
        downloaded_only: bool,
        limit: u32,
    ) -> Result<Vec<FeedItemSummary>> {
        let engine = self.engine().await?;
        Ok(engine
            .list_auto_episodes(feed_id.as_deref(), downloaded_only, limit)
            .await?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    /// Searches audio items for Android Auto voice queries.
    #[allow(clippy::needless_pass_by_value)]
    pub async fn search_audio_items(
        &self,
        query: String,
        limit: u32,
    ) -> Result<Vec<FeedItemSummary>> {
        let engine = self.engine().await?;
        Ok(engine
            .search_audio_items(&query, limit)
            .await?
            .into_iter()
            .map(Into::into)
            .collect())
    }
}

impl SoughClient {
    async fn engine(&self) -> Result<&Arc<MobileEngine>> {
        self.engine_cell
            .get_or_try_init(|| async {
                let db_path = self.data_dir.join("sough.db");
                let store = Arc::new(TursoLibraryStore::open(&db_path).await?);
                let fetcher = Arc::new(HttpFeedFetcher::new());
                let engine = Arc::new(SoughEngine::new(store, fetcher, SystemClock));

                if let Some(persisted) = self.session_store.load()? {
                    let _ = self.attach_session(&engine, persisted).await;
                }
                Ok::<_, SoughError>(engine)
            })
            .await
    }

    async fn attach_session(
        &self,
        engine: &Arc<MobileEngine>,
        persisted: PersistedSession,
    ) -> Result<()> {
        let store_clone = self.session_store.clone();
        let handle_clone = persisted.handle.clone();
        let grant_sink = Arc::new(move |rotated: OAuthGrant| {
            let store_inner = store_clone.clone();
            let handle_inner = handle_clone.clone();
            Box::pin(async move {
                store_inner.save(&PersistedSession {
                    handle: handle_inner,
                    grant: rotated,
                })
            }) as sough_atproto::oauth::GrantSinkFuture
        });
        let session = Session::oauth(Xrpc::new(), persisted.grant.clone(), Some(grant_sink))?;
        engine
            .set_transport(Some(Arc::new(AtprotoSpaceTransport::new(session))))
            .await;
        *self.active_session.lock().await = Some(persisted);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn local_first_opml_import_and_auto_catalog_without_signin() {
        let dir = tempfile::tempdir().unwrap();
        let client = SoughClient::new(dir.path().to_string_lossy().into_owned());

        let status = client.account_status().await.unwrap();
        assert!(!status.signed_in);
        assert_eq!(status.pending_mutations, 0);

        let opml = br#"<?xml version="1.0"?>
        <opml version="2.0"><head><title>Pods</title></head><body>
          <outline text="Podcasts">
            <outline type="podcast" text="Tech Pod" xmlUrl="https://pod.example/rss.xml" />
          </outline>
        </body></opml>"#
            .to_vec();

        let preview = client.preview_opml(opml.clone()).await.unwrap();
        assert_eq!(preview.total_feeds, 1);
        assert_eq!(preview.new_feeds, 1);

        let imported = client.import_opml(opml, false).await.unwrap();
        assert_eq!(imported.added_feeds, 1);
        assert_eq!(imported.created_folders, 1);

        let subs = client.list_subscriptions().await.unwrap();
        assert_eq!(subs.len(), 1);
        assert_eq!(subs[0].kind, FeedKindDto::Podcast);

        let auto_pods = client.list_auto_podcasts().await.unwrap();
        assert_eq!(auto_pods.len(), 1);

        let exported = client.export_opml().await.unwrap();
        assert!(exported.contains("https://pod.example/rss.xml"));

        let post_status = client.account_status().await.unwrap();
        assert!(!post_status.signed_in);
        assert!(post_status.pending_mutations >= 2);
    }

    #[tokio::test]
    async fn submit_oauth_callback_without_active_signin_errors() {
        let dir = tempfile::tempdir().unwrap();
        let client = SoughClient::new(dir.path().to_string_lossy().into_owned());
        assert!(
            client
                .submit_oauth_callback("http://127.0.0.1:4444/callback?code=a&state=b".into())
                .is_err()
        );
    }
}
