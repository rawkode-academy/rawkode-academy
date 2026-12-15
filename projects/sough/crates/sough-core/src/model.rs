//! Core domain entities, canonical identifiers and timestamp helpers.

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use url::Url;

use crate::nsid;
use crate::{Error, Result};

/// Maximum supported timestamp formatting bound (year 9999).
const MAX_UNIX_SECS: i64 = 253_402_300_799;

/// Computes lowercase hex of the first `n` bytes of SHA-256 of `input`.
fn sha256_prefix_hex(input: &[u8], bytes: usize) -> String {
    let digest = Sha256::digest(input);
    let mut out = String::with_capacity(bytes * 2);
    for b in &digest[..bytes.min(digest.len())] {
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// Canonicalises an RSS, Atom, or podcast feed URL.
///
/// Validates `http` or `https`, strips fragments, lowercases scheme and host,
/// and removes default ports (`80` for `http`, `443` for `https`).
pub fn canonicalize_feed_url(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 2048 {
        return Err(Error::malformed("feed url", "must be 1..=2048 characters"));
    }
    let mut parsed = Url::parse(trimmed).map_err(|e| Error::malformed("feed url", e))?;
    match parsed.scheme() {
        "http" | "https" => {}
        other => {
            return Err(Error::malformed(
                "feed url",
                format!("unsupported scheme {other}; expected http or https"),
            ));
        }
    }
    if parsed.host_str().is_none_or(str::is_empty) {
        return Err(Error::malformed("feed url", "missing host"));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(Error::malformed("feed url", "must not contain userinfo"));
    }
    parsed.set_fragment(None);
    if (parsed.scheme() == "http" && parsed.port() == Some(80))
        || (parsed.scheme() == "https" && parsed.port() == Some(443))
    {
        let _ = parsed.set_port(None);
    }
    Ok(parsed.to_string())
}

/// Returns the deterministic feed identifier (`f_<16-hex>`) for a feed URL.
pub fn feed_id_for_url(raw_url: &str) -> Result<String> {
    let canonical = canonicalize_feed_url(raw_url)?;
    Ok(format!("f_{}", sha256_prefix_hex(canonical.as_bytes(), 8)))
}

/// Returns the deterministic folder identifier (`d_<16-hex>`) for a folder name.
#[must_use]
pub fn folder_id_for_name(name: &str) -> String {
    let normalized = name.trim().to_lowercase();
    format!("d_{}", sha256_prefix_hex(normalized.as_bytes(), 8))
}

/// Returns the deterministic item identifier (`i_<16-hex>`) for `(feed_id, guid)`.
#[must_use]
pub fn item_id_for(feed_id: &str, guid: &str) -> String {
    let mut input = Vec::with_capacity(feed_id.len() + guid.len() + 1);
    input.extend_from_slice(feed_id.as_bytes());
    input.push(0);
    input.extend_from_slice(guid.trim().as_bytes());
    format!("i_{}", sha256_prefix_hex(&input, 8))
}

/// Formats Unix seconds as an RFC 3339 UTC string (`YYYY-MM-DDTHH:MM:SSZ`).
#[must_use]
pub fn format_rfc3339(secs: i64) -> String {
    let clamped = secs.clamp(0, MAX_UNIX_SECS);
    let days = clamped.div_euclid(86_400);
    let secs_of_day = clamped.rem_euclid(86_400);
    let hour = secs_of_day / 3_600;
    let minute = (secs_of_day % 3_600) / 60;
    let second = secs_of_day % 60;

    // Howard Hinnant civil_from_days algorithm.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);

    format!("{year:04}-{m:02}-{d:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Parses an RFC 3339 / ISO 8601 UTC or offset timestamp into Unix epoch seconds.
pub fn parse_rfc3339(raw: &str) -> Result<i64> {
    let s = raw.trim();
    if !s.is_ascii() || s.len() < 19 {
        return Err(Error::malformed("rfc3339 timestamp", "too short"));
    }
    let bytes = s.as_bytes();
    if bytes[4] != b'-'
        || bytes[7] != b'-'
        || !matches!(bytes[10], b'T' | b't' | b' ')
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return Err(Error::malformed("rfc3339 timestamp", s));
    }
    let year: i64 = s[0..4]
        .parse()
        .map_err(|_| Error::malformed("rfc3339 year", s))?;
    let month: i64 = s[5..7]
        .parse()
        .map_err(|_| Error::malformed("rfc3339 month", s))?;
    let day: i64 = s[8..10]
        .parse()
        .map_err(|_| Error::malformed("rfc3339 day", s))?;
    let hour: i64 = s[11..13]
        .parse()
        .map_err(|_| Error::malformed("rfc3339 hour", s))?;
    let minute: i64 = s[14..16]
        .parse()
        .map_err(|_| Error::malformed("rfc3339 minute", s))?;
    let second: i64 = s[17..19]
        .parse()
        .map_err(|_| Error::malformed("rfc3339 second", s))?;

    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&minute)
        || !(0..=60).contains(&second)
    {
        return Err(Error::malformed("rfc3339 component out of range", s));
    }

    let mut rest = &s[19..];
    if let Some(after_dot) = rest.strip_prefix('.') {
        let frac_len = after_dot.bytes().take_while(u8::is_ascii_digit).count();
        if frac_len == 0 {
            return Err(Error::malformed("rfc3339 fractional seconds", s));
        }
        rest = &after_dot[frac_len..];
    }

    let offset_secs: i64 = if rest.is_empty() || rest == "Z" || rest == "z" {
        0
    } else if let Some(off) = rest.strip_prefix('+').or_else(|| rest.strip_prefix('-')) {
        let sign = if rest.starts_with('-') { -1 } else { 1 };
        let off_clean = off.replace(':', "");
        if off_clean.len() < 4 {
            return Err(Error::malformed("rfc3339 offset", s));
        }
        let oh: i64 = off_clean[0..2]
            .parse()
            .map_err(|_| Error::malformed("rfc3339 offset hour", s))?;
        let om: i64 = off_clean[2..4]
            .parse()
            .map_err(|_| Error::malformed("rfc3339 offset min", s))?;
        sign * (oh * 3_600 + om * 60)
    } else {
        return Err(Error::malformed("rfc3339 timezone", s));
    };

    let days = days_from_civil(year, month, day);
    let utc = days * 86_400 + hour * 3_600 + minute * 60 + second.min(59) - offset_secs;
    Ok(utc)
}

/// Converts civil `(year, month, day)` to days since `1970-01-01`.
#[must_use]
pub(crate) fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = year - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m_adj = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * m_adj + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Reference to an ATProto space (`at:space/<authority>/<space_type>/<skey>`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SpaceRef {
    raw: String,
    authority: String,
    space_type: String,
    skey: String,
}

impl SpaceRef {
    /// Parses an `at:space/<authority>/<space_type>/<skey>` URI.
    pub fn parse(raw: &str) -> Result<Self> {
        let rest = raw
            .strip_prefix("at:space/")
            .ok_or_else(|| Error::malformed("space ref", format!("expected at:space/: {raw}")))?;
        let parts: Vec<&str> = rest.split('/').collect();
        let [authority, space_type, skey] = parts.as_slice() else {
            return Err(Error::malformed(
                "space ref",
                format!("expected at:space/<authority>/<spaceType>/<skey>: {raw}"),
            ));
        };
        if authority.is_empty() || space_type.is_empty() || skey.is_empty() {
            return Err(Error::malformed("space ref", "empty segment"));
        }
        Ok(Self {
            raw: raw.to_owned(),
            authority: (*authority).to_owned(),
            space_type: (*space_type).to_owned(),
            skey: (*skey).to_owned(),
        })
    }

    /// Constructs the user's personal Sough library space reference.
    #[must_use]
    pub fn personal_library(did: &str) -> Self {
        Self {
            raw: format!(
                "at:space/{did}/{}/{}",
                nsid::LIBRARY_SPACE,
                nsid::LIBRARY_SKEY
            ),
            authority: did.to_owned(),
            space_type: nsid::LIBRARY_SPACE.to_owned(),
            skey: nsid::LIBRARY_SKEY.to_owned(),
        }
    }

    /// Full `at:space/...` string.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.raw
    }

    /// Space authority DID.
    #[must_use]
    pub fn authority(&self) -> &str {
        &self.authority
    }

    /// Space type NSID.
    #[must_use]
    pub fn space_type(&self) -> &str {
        &self.space_type
    }

    /// Space key (`skey`).
    #[must_use]
    pub fn skey(&self) -> &str {
        &self.skey
    }
}

/// Kind of feed inferred from items or overridden by the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FeedKind {
    /// Text-focused RSS or Atom articles.
    Article,
    /// Podcast feed with audio enclosures.
    Podcast,
    /// Feed containing both articles and podcast episodes; each item is
    /// classified by whether it carries audio ("auto").
    Mixed,
    /// Video feed such as a `YouTube` channel.
    Video,
}

/// How an item is presented once its feed kind override is applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemClass {
    /// Playable podcast episode.
    Podcast,
    /// Text article.
    Article,
    /// Video entry.
    Video,
}

impl FeedKind {
    /// Classifies an item of a feed of this kind, honouring the user's override.
    #[must_use]
    pub fn classify(self, is_audio: bool) -> ItemClass {
        match self {
            Self::Video => ItemClass::Video,
            Self::Podcast | Self::Mixed if is_audio => ItemClass::Podcast,
            Self::Article | Self::Podcast | Self::Mixed => ItemClass::Article,
        }
    }

    /// Encodes as lexicon wire value (`rss`, `podcast`, `auto`).
    #[must_use]
    pub fn to_lexicon(self) -> &'static str {
        match self {
            Self::Article => "rss",
            Self::Podcast => "podcast",
            Self::Mixed => "auto",
            Self::Video => "video",
        }
    }

    /// Parses from lexicon wire value (`rss`, `podcast`, `auto`).
    #[must_use]
    pub fn from_lexicon(raw: &str) -> Self {
        match raw {
            "podcast" => Self::Podcast,
            "auto" | "mixed" => Self::Mixed,
            "video" | "youtube" => Self::Video,
            _ => Self::Article,
        }
    }
}

/// A subscription folder grouping RSS feeds and podcasts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Folder {
    /// Deterministic folder identifier (`d_<hex>`).
    pub id: String,
    /// Display name.
    pub name: String,
    /// Display ordering index.
    pub sort_order: u32,
    /// Last modification timestamp in Unix seconds.
    pub updated_at: i64,
    /// Local deletion flag. Remote deletion removes the live record.
    pub deleted: bool,
}

/// A subscribed RSS, Atom or podcast feed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subscription {
    /// Deterministic feed identifier (`f_<hex>`).
    pub id: String,
    /// Canonicalised XML feed URL.
    pub feed_url: String,
    /// Classified feed kind.
    pub kind: FeedKind,
    /// Feed title reported by the feed or OPML outline.
    pub title: String,
    /// Optional user-assigned title override.
    pub custom_title: Option<String>,
    /// Optional website link.
    pub site_url: Option<String>,
    /// Optional feed description or tagline.
    pub description: Option<String>,
    /// Optional show/site artwork URL.
    pub artwork_url: Option<String>,
    /// Folder identifiers this subscription belongs to.
    pub folder_ids: Vec<String>,
    /// Whether new episodes should auto-download when refreshing.
    pub auto_download: bool,
    /// Optional per-podcast playback speed in thousandths (e.g. `1500` = 1.5x).
    pub playback_speed_millis: Option<u32>,
    /// Last HTTP `ETag` header seen for conditional refresh.
    pub etag: Option<String>,
    /// Last HTTP `Last-Modified` header seen for conditional refresh.
    pub last_modified: Option<String>,
    /// Last refresh attempt timestamp in Unix seconds.
    pub last_fetched_at: Option<i64>,
    /// Initial subscription timestamp in Unix seconds.
    pub subscribed_at: i64,
    /// Last metadata change timestamp in Unix seconds.
    pub updated_at: i64,
    /// Local deletion flag. Remote deletion removes the live record.
    pub deleted: bool,
}

impl Subscription {
    /// Preferred display title (`custom_title` when non-empty, otherwise `title`).
    #[must_use]
    pub fn display_title(&self) -> &str {
        self.custom_title
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&self.title)
    }
}

/// A single podcast episode chapter marker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chapter {
    /// Start offset in milliseconds.
    pub start_ms: u64,
    /// Chapter title.
    pub title: String,
    /// Optional chapter hyperlink.
    pub url: Option<String>,
    /// Optional chapter artwork URL.
    pub image_url: Option<String>,
}

/// An article or podcast episode parsed from a feed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedItem {
    /// Deterministic item identifier (`i_<hex>`).
    pub id: String,
    /// Owning subscription ID (`f_<hex>`).
    pub feed_id: String,
    /// Feed-provided GUID or link fallback.
    pub guid: String,
    /// Headline or episode title.
    pub title: String,
    /// Plain-text excerpt or summary.
    pub summary: String,
    /// Sanitised HTML body or show notes.
    pub content_html: String,
    /// Plain-text rendering of content body.
    pub content_text: String,
    /// Optional canonical article or episode web URL.
    pub link: Option<String>,
    /// Optional author or host name.
    pub author: Option<String>,
    /// Publication timestamp in Unix seconds.
    pub published_at: i64,
    /// Optional item or episode artwork URL.
    pub artwork_url: Option<String>,
    /// Optional audio enclosure URL.
    pub audio_url: Option<String>,
    /// Optional enclosure MIME type.
    pub audio_mime: Option<String>,
    /// Optional enclosure length in bytes.
    pub audio_bytes: Option<u64>,
    /// Optional duration in milliseconds.
    pub duration_ms: Option<u64>,
    /// Optional iTunes season number.
    pub season: Option<u32>,
    /// Optional iTunes episode number.
    pub episode_number: Option<u32>,
    /// Optional chapter markers.
    pub chapters: Vec<Chapter>,
}

impl FeedItem {
    /// Returns `true` when this item carries a playable audio enclosure.
    #[must_use]
    pub fn is_audio(&self) -> bool {
        self.audio_url
            .as_deref()
            .is_some_and(|u| !u.trim().is_empty())
    }
}

/// Local item state, including the cached bookmark flag.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemState {
    /// Deterministic item identifier (`i_<hex>`).
    pub item_id: String,
    /// Owning subscription ID (`f_<hex>`).
    pub feed_id: String,
    /// Item GUID within the feed.
    pub item_guid: String,
    /// Whether the article/item has been read.
    pub is_read: bool,
    /// Whether the podcast episode has been finished.
    pub is_played: bool,
    /// Whether the item is bookmarked/starred.
    pub is_bookmarked: bool,
    /// Last saved audio playback position in milliseconds.
    pub position_ms: u64,
    /// Known episode duration in milliseconds.
    pub duration_ms: Option<u64>,
    /// Last modification timestamp in Unix seconds.
    pub updated_at: i64,
}

impl ItemState {
    /// Constructs a clean default state for `(item_id, feed_id, item_guid)`.
    #[must_use]
    pub fn fresh(item_id: String, feed_id: String, item_guid: String, now: i64) -> Self {
        Self {
            item_id,
            feed_id,
            item_guid,
            is_read: false,
            is_played: false,
            is_bookmarked: false,
            position_ms: 0,
            duration_ms: None,
            updated_at: now,
        }
    }
}

/// An entry in the podcast Up Next queue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueEntry {
    /// Deterministic item identifier (`i_<hex>`).
    pub item_id: String,
    /// Owning subscription ID (`f_<hex>`).
    pub feed_id: String,
    /// Item GUID.
    pub item_guid: String,
    /// Timestamp when added to queue (Unix seconds).
    pub added_at: i64,
}

/// Ordered playback queue synchronised as `academy.rawkode.sough.queue` (`main`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackQueue {
    /// Ordered entries from next-to-play to last.
    pub entries: Vec<QueueEntry>,
    /// Last modification timestamp in Unix seconds.
    pub updated_at: i64,
}

/// Global playback and reader preferences synchronised as `academy.rawkode.sough.preferences`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserPreferences {
    /// Default playback speed in thousandths (e.g. `1000` = 1.0x).
    pub default_playback_speed_millis: u32,
    /// Skip forward interval in seconds.
    pub skip_forward_seconds: u32,
    /// Skip backward interval in seconds.
    pub skip_back_seconds: u32,
    /// Last modification timestamp in Unix seconds.
    pub updated_at: i64,
}

impl Default for UserPreferences {
    fn default() -> Self {
        Self {
            default_playback_speed_millis: 1000,
            skip_forward_seconds: 30,
            skip_back_seconds: 15,
            updated_at: 0,
        }
    }
}

/// Metadata for a locally downloaded podcast episode audio file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadedEpisode {
    /// Item identifier (`i_<hex>`).
    pub item_id: String,
    /// Absolute local file path.
    pub local_path: String,
    /// File size in bytes.
    pub size_bytes: u64,
    /// MIME type of the downloaded audio file.
    pub mime_type: String,
    /// Download completion timestamp in Unix seconds.
    pub downloaded_at: i64,
}

/// An offline local change queued for upload to the ATProto personal space.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingMutation {
    /// Target ATProto lexicon collection NSID.
    pub collection: String,
    /// Record key within the collection.
    pub rkey: String,
    /// Serialised lexicon record JSON (`None` indicates deletion).
    pub payload: Option<serde_json::Value>,
    /// Mutation timestamp in Unix seconds.
    pub updated_at: i64,
}

/// Query scope for listing feed items.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ItemScope {
    /// Every item regardless of kind or state. A single feed also includes its older episodes.
    #[default]
    All,
    /// Unread articles or unplayed episodes.
    Unread,
    /// Items carrying an audio enclosure.
    Podcasts,
    /// Text-only articles without an audio enclosure.
    Articles,
    /// Bookmarked/starred items.
    Bookmarks,
    /// Episodes downloaded locally for offline listening.
    Downloaded,
    /// Items from feeds classified as video (for example `YouTube` channels).
    Videos,
}

/// Aggregate counts of new (unread/unplayed) items for the Today view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ItemCounts {
    /// Unplayed podcast episodes.
    pub episodes: u32,
    /// Unread articles.
    pub articles: u32,
    /// Unwatched videos.
    pub videos: u32,
    /// Distinct feeds contributing at least one new item.
    pub feeds_with_new: u32,
}

/// Filter parameters for item queries.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ItemFilter {
    /// Scope filter.
    pub scope: ItemScope,
    /// Restrict to one feed.
    pub feed_id: Option<String>,
    /// Restrict to feeds inside one folder.
    pub folder_id: Option<String>,
    /// Case-insensitive substring search on title, author and summary.
    pub query: Option<String>,
    /// Only include unread articles or unplayed episodes (combines with `scope`).
    pub unread_only: bool,
    /// Maximum number of rows to return.
    pub limit: u32,
    /// Pagination offset.
    pub offset: u32,
}

impl ItemFilter {
    /// A show archive is independent of the account catch-up boundary.
    #[must_use]
    pub fn includes_episode_history(&self) -> bool {
        self.scope == ItemScope::All && self.feed_id.is_some() && !self.unread_only
    }
}

/// Joined item view combining item metadata, feed title, state and download path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemWithState {
    /// Item metadata.
    pub item: FeedItem,
    /// Display title of the owning feed.
    pub feed_title: String,
    /// Effective artwork URL (item artwork falling back to feed artwork).
    pub effective_artwork_url: Option<String>,
    /// Local read, playback and bookmark state.
    pub state: ItemState,
    /// Local downloaded file path if downloaded.
    pub downloaded_path: Option<String>,
}

/// Raw record read from or written to an ATProto space.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceRecord {
    /// Collection NSID.
    pub collection: String,
    /// Record key.
    pub rkey: String,
    /// Lexicon record JSON payload.
    pub value: serde_json::Value,
}

/// Outcome of refreshing one or more feeds over HTTP.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefreshSummary {
    /// Number of feeds checked.
    pub feeds_checked: u32,
    /// Number of feeds that returned new content (not HTTP 304).
    pub feeds_updated: u32,
    /// Total number of newly inserted or updated items.
    pub new_items: u32,
    /// Per-feed error messages for feeds that failed to refresh.
    pub errors: Vec<String>,
}

/// Outcome of syncing with the ATProto personal library space.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncSummary {
    /// Number of remote records pulled from the PDS space.
    pub pulled: u32,
    /// Number of local mutations pushed to the PDS space.
    pub pushed: u32,
    /// Number of deletions propagated.
    pub deleted: u32,
    /// Number of concurrent changes resolved via LWW merge.
    pub conflicts_resolved: u32,
    /// Sync timestamp in Unix seconds.
    pub synced_at: i64,
}

/// Update arguments when editing a subscription's metadata.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubscriptionPatch {
    /// Optional custom title override (`Some("")` clears override).
    pub custom_title: Option<String>,
    /// Optional replacement list of folder IDs.
    pub folder_ids: Option<Vec<String>>,
    /// Optional auto-download toggle.
    pub auto_download: Option<bool>,
    /// Optional per-podcast speed override in thousandths (`Some(0)` clears override).
    pub playback_speed_millis: Option<u32>,
    /// Optional feed kind override chosen by the user.
    pub kind: Option<FeedKind>,
}

/// Podcast summary shaped for Android Auto browse trees.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoPodcast {
    /// Feed identifier.
    pub feed_id: String,
    /// Display title.
    pub title: String,
    /// Optional artwork URL.
    pub artwork_url: Option<String>,
    /// Number of unplayed episodes.
    pub unplayed_count: u32,
}
