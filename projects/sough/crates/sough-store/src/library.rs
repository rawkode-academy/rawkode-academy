//! Pure-Rust Turso SQLite implementation of [`sough_core::ports::LocalStore`].

use std::collections::{HashMap, HashSet};
use std::path::Path;

use async_trait::async_trait;
use futures_util::lock::Mutex as AsyncMutex;
use sough_core::model::{
    AutoPodcast, Chapter, DownloadedEpisode, FeedItem, FeedKind, Folder, ItemCounts, ItemFilter,
    ItemScope, ItemState, ItemWithState, PendingMutation, PlaybackQueue, QueueEntry, Subscription,
    UserPreferences,
};
use sough_core::ports::LocalStore;
use sough_core::{Error, Result};
use turso::Value;
use turso::transaction::TransactionBehavior;

use crate::session::ensure_private_dir;

const SCHEMA_VERSION: i64 = 1;
const BUSY_TIMEOUT_MS: u64 = 5000;

const SCHEMA_V1_TABLES: &[&str] = &[
    "CREATE TABLE IF NOT EXISTS folders (
      id TEXT PRIMARY KEY,
      name TEXT NOT NULL,
      sort_order INTEGER NOT NULL,
      updated_at INTEGER NOT NULL,
      deleted INTEGER NOT NULL
    )",
    "CREATE TABLE IF NOT EXISTS subscriptions (
      id TEXT PRIMARY KEY,
      feed_url TEXT NOT NULL UNIQUE,
      kind TEXT NOT NULL,
      title TEXT NOT NULL,
      custom_title TEXT,
      site_url TEXT,
      description TEXT,
      artwork_url TEXT,
      folder_ids_json TEXT NOT NULL,
      auto_download INTEGER NOT NULL,
      playback_speed_millis INTEGER,
      etag TEXT,
      last_modified TEXT,
      last_fetched_at INTEGER,
      subscribed_at INTEGER NOT NULL,
      updated_at INTEGER NOT NULL,
      deleted INTEGER NOT NULL
    )",
    "CREATE TABLE IF NOT EXISTS items (
      id TEXT PRIMARY KEY,
      feed_id TEXT NOT NULL,
      guid TEXT NOT NULL,
      title TEXT NOT NULL,
      summary TEXT NOT NULL,
      content_html TEXT NOT NULL,
      content_text TEXT NOT NULL,
      link TEXT,
      author TEXT,
      published_at INTEGER NOT NULL,
      artwork_url TEXT,
      audio_url TEXT,
      audio_mime TEXT,
      audio_bytes INTEGER,
      duration_ms INTEGER,
      season INTEGER,
      episode_number INTEGER,
      chapters_json TEXT NOT NULL
    )",
    "CREATE INDEX IF NOT EXISTS idx_items_feed_published ON items (feed_id, published_at DESC)",
    "CREATE INDEX IF NOT EXISTS idx_items_published ON items (published_at DESC)",
    "CREATE TABLE IF NOT EXISTS item_states (
      item_id TEXT PRIMARY KEY,
      feed_id TEXT NOT NULL,
      item_guid TEXT NOT NULL,
      is_read INTEGER NOT NULL,
      is_played INTEGER NOT NULL,
      is_bookmarked INTEGER NOT NULL,
      position_ms INTEGER NOT NULL,
      duration_ms INTEGER,
      updated_at INTEGER NOT NULL
    )",
    "CREATE INDEX IF NOT EXISTS idx_item_states_feed ON item_states (feed_id)",
    "CREATE TABLE IF NOT EXISTS queue_entries (
      position INTEGER PRIMARY KEY,
      item_id TEXT NOT NULL UNIQUE,
      feed_id TEXT NOT NULL,
      item_guid TEXT NOT NULL,
      added_at INTEGER NOT NULL
    )",
    "CREATE TABLE IF NOT EXISTS downloads (
      item_id TEXT PRIMARY KEY,
      local_path TEXT NOT NULL,
      size_bytes INTEGER NOT NULL,
      mime_type TEXT NOT NULL,
      downloaded_at INTEGER NOT NULL
    )",
    "CREATE TABLE IF NOT EXISTS sync_outbox (
      collection TEXT NOT NULL,
      rkey TEXT NOT NULL,
      payload_json TEXT,
      updated_at INTEGER NOT NULL,
      PRIMARY KEY (collection, rkey)
    )",
    "CREATE TABLE IF NOT EXISTS kv_meta (
      key TEXT PRIMARY KEY,
      value_json TEXT NOT NULL
    )",
];

fn db_err(e: impl std::fmt::Display) -> Error {
    Error::port("turso", e)
}

/// Persistent SQLite library store backed by `turso` (`pure-rust-crypto`).
pub struct TursoLibraryStore {
    conn: turso::Connection,
    busy: AsyncMutex<()>,
    _db: turso::Database,
}

impl TursoLibraryStore {
    /// Opens or creates the Sough SQLite database at `path`.
    pub async fn open(path: &Path) -> Result<Self> {
        let path_str = path
            .to_str()
            .ok_or_else(|| Error::malformed("library store path", "must be valid UTF-8"))?;
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            ensure_private_dir(parent)?;
        }

        let db = turso::Builder::new_local(path_str)
            .build()
            .await
            .map_err(db_err)?;
        let mut conn = db.connect().map_err(db_err)?;
        conn.set_transaction_behavior(TransactionBehavior::Immediate);
        conn.pragma_update("busy_timeout", BUSY_TIMEOUT_MS)
            .await
            .map_err(db_err)?;

        let version_rows = rows_with(&conn, "PRAGMA user_version", vec![]).await?;
        let user_version = match version_rows.first().and_then(|r| r.first()) {
            Some(Value::Integer(v)) => *v,
            None => 0,
            Some(other) => {
                return Err(Error::malformed(
                    "library store",
                    format!("expected integer user_version, got {other:?}"),
                ));
            }
        };

        match user_version {
            0 => create_v1_schema(&conn).await?,
            SCHEMA_VERSION => ensure_v1_schema(&conn).await?,
            other => {
                return Err(Error::Protocol(format!(
                    "unsupported library store schema version {other}"
                )));
            }
        }

        Ok(Self {
            conn,
            busy: AsyncMutex::new(()),
            _db: db,
        })
    }

    async fn get_meta_json(&self, key: &str) -> Result<Option<String>> {
        let _busy = self.busy.lock().await;
        let rows = rows_with(
            &self.conn,
            "SELECT value_json FROM kv_meta WHERE key = ?1",
            vec![text(key)],
        )
        .await?;
        Ok(rows.first().and_then(|r| as_opt_text(&r[0]).ok().flatten()))
    }

    async fn set_meta_json(&self, key: &str, value_json: Option<&str>) -> Result<()> {
        let _busy = self.busy.lock().await;
        match value_json {
            Some(v) => {
                exec_with(
                    &self.conn,
                    "INSERT INTO kv_meta (key, value_json) VALUES (?1, ?2)
                     ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json",
                    vec![text(key), text(v)],
                )
                .await
            }
            None => {
                exec_with(
                    &self.conn,
                    "DELETE FROM kv_meta WHERE key = ?1",
                    vec![text(key)],
                )
                .await
            }
        }
    }
}

async fn create_v1_schema(conn: &turso::Connection) -> Result<()> {
    let tx = conn.unchecked_transaction().await.map_err(db_err)?;
    let res = async {
        for stmt in SCHEMA_V1_TABLES {
            exec_with(conn, stmt, vec![]).await?;
        }
        exec_with(
            conn,
            &format!("PRAGMA user_version = {SCHEMA_VERSION}"),
            vec![],
        )
        .await?;
        Ok(())
    }
    .await;
    match res {
        Ok(()) => tx.commit().await.map_err(db_err),
        Err(e) => {
            let _ = tx.rollback().await;
            Err(e)
        }
    }
}

async fn ensure_v1_schema(conn: &turso::Connection) -> Result<()> {
    for stmt in SCHEMA_V1_TABLES {
        exec_with(conn, stmt, vec![]).await?;
    }
    Ok(())
}

async fn rows_with(
    conn: &turso::Connection,
    sql: &str,
    params: Vec<Value>,
) -> Result<Vec<Vec<Value>>> {
    let mut rows = conn.query(sql, params).await.map_err(db_err)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(db_err)? {
        let mut vals = Vec::with_capacity(row.column_count());
        for i in 0..row.column_count() {
            vals.push(row.get_value(i).map_err(db_err)?);
        }
        out.push(vals);
    }
    Ok(out)
}

async fn exec_with(conn: &turso::Connection, sql: &str, params: Vec<Value>) -> Result<()> {
    conn.execute(sql, params).await.map(|_| ()).map_err(db_err)
}

fn text(s: &str) -> Value {
    Value::Text(s.to_owned())
}

fn opt_text(s: Option<&str>) -> Value {
    match s {
        Some(v) => Value::Text(v.to_owned()),
        None => Value::Null,
    }
}

fn opt_i64_from_u64(v: Option<u64>) -> Value {
    match v {
        Some(n) => Value::Integer(i64::try_from(n).unwrap_or(i64::MAX)),
        None => Value::Null,
    }
}

fn opt_i64_from_u32(v: Option<u32>) -> Value {
    match v {
        Some(n) => Value::Integer(i64::from(n)),
        None => Value::Null,
    }
}

fn opt_i64(v: Option<i64>) -> Value {
    match v {
        Some(n) => Value::Integer(n),
        None => Value::Null,
    }
}

fn as_text(v: &Value) -> Result<String> {
    match v {
        Value::Text(s) => Ok(s.clone()),
        other => Err(Error::malformed(
            "library store",
            format!("expected text, got {other:?}"),
        )),
    }
}

fn as_opt_text(v: &Value) -> Result<Option<String>> {
    match v {
        Value::Null => Ok(None),
        Value::Text(s) => Ok(Some(s.clone())),
        other => Err(Error::malformed(
            "library store",
            format!("expected nullable text, got {other:?}"),
        )),
    }
}

fn as_i64(v: &Value) -> Result<i64> {
    match v {
        Value::Integer(n) => Ok(*n),
        other => Err(Error::malformed(
            "library store",
            format!("expected integer, got {other:?}"),
        )),
    }
}

fn as_u64(v: &Value) -> Result<u64> {
    Ok(u64::try_from(as_i64(v)?).unwrap_or(0))
}

fn as_u32(v: &Value) -> Result<u32> {
    Ok(u32::try_from(as_i64(v)?).unwrap_or(0))
}

fn as_opt_u64(v: &Value) -> Result<Option<u64>> {
    match v {
        Value::Null => Ok(None),
        Value::Integer(n) => Ok(Some(u64::try_from(*n).unwrap_or(0))),
        other => Err(Error::malformed(
            "library store",
            format!("expected nullable integer, got {other:?}"),
        )),
    }
}

fn as_opt_u32(v: &Value) -> Result<Option<u32>> {
    match v {
        Value::Null => Ok(None),
        Value::Integer(n) => Ok(u32::try_from(*n).ok()),
        other => Err(Error::malformed(
            "library store",
            format!("expected nullable integer, got {other:?}"),
        )),
    }
}

fn as_opt_i64(v: &Value) -> Result<Option<i64>> {
    match v {
        Value::Null => Ok(None),
        Value::Integer(n) => Ok(Some(*n)),
        other => Err(Error::malformed(
            "library store",
            format!("expected nullable integer, got {other:?}"),
        )),
    }
}

fn as_bool(v: &Value) -> Result<bool> {
    Ok(as_i64(v)? != 0)
}

fn row_to_subscription(r: &[Value]) -> Result<Subscription> {
    let folder_ids_json = as_text(&r[8])?;
    let folder_ids: Vec<String> = serde_json::from_str(&folder_ids_json).unwrap_or_default();
    Ok(Subscription {
        id: as_text(&r[0])?,
        feed_url: as_text(&r[1])?,
        kind: match as_text(&r[2])?.as_str() {
            "podcast" => FeedKind::Podcast,
            "mixed" => FeedKind::Mixed,
            "video" => FeedKind::Video,
            _ => FeedKind::Article,
        },
        title: as_text(&r[3])?,
        custom_title: as_opt_text(&r[4])?,
        site_url: as_opt_text(&r[5])?,
        description: as_opt_text(&r[6])?,
        artwork_url: as_opt_text(&r[7])?,
        folder_ids,
        auto_download: as_bool(&r[9])?,
        playback_speed_millis: as_opt_u32(&r[10])?,
        etag: as_opt_text(&r[11])?,
        last_modified: as_opt_text(&r[12])?,
        last_fetched_at: as_opt_i64(&r[13])?,
        subscribed_at: as_i64(&r[14])?,
        updated_at: as_i64(&r[15])?,
        deleted: as_bool(&r[16])?,
    })
}

fn kind_wire(kind: FeedKind) -> &'static str {
    match kind {
        FeedKind::Article => "article",
        FeedKind::Podcast => "podcast",
        FeedKind::Mixed => "mixed",
        FeedKind::Video => "video",
    }
}

fn row_to_joined_item(r: &[Value]) -> Result<ItemWithState> {
    let chapters_json = as_text(&r[17])?;
    let chapters: Vec<Chapter> = serde_json::from_str(&chapters_json).unwrap_or_default();
    let item_id = as_text(&r[0])?;
    let feed_id = as_text(&r[1])?;
    let guid = as_text(&r[2])?;
    let duration_ms = as_opt_u64(&r[14])?;
    let item_art = as_opt_text(&r[10])?;
    let sub_title = as_text(&r[18])?;
    let sub_custom = as_opt_text(&r[19])?;
    let sub_art = as_opt_text(&r[20])?;
    let feed_title = sub_custom
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(sub_title);
    let effective_artwork_url = item_art.clone().or(sub_art);

    let state = if matches!(r[21], Value::Null) {
        ItemState {
            item_id: item_id.clone(),
            feed_id: feed_id.clone(),
            item_guid: guid.clone(),
            is_read: false,
            is_played: false,
            is_bookmarked: false,
            position_ms: 0,
            duration_ms,
            updated_at: 0,
        }
    } else {
        ItemState {
            item_id: item_id.clone(),
            feed_id: feed_id.clone(),
            item_guid: guid.clone(),
            is_read: as_bool(&r[21])?,
            is_played: as_bool(&r[22])?,
            is_bookmarked: as_bool(&r[23])?,
            position_ms: as_u64(&r[24])?,
            duration_ms: as_opt_u64(&r[25])?.or(duration_ms),
            updated_at: as_i64(&r[26])?,
        }
    };
    let downloaded_path = as_opt_text(&r[27])?;

    let item = FeedItem {
        id: item_id,
        feed_id,
        guid,
        title: as_text(&r[3])?,
        summary: as_text(&r[4])?,
        content_html: as_text(&r[5])?,
        content_text: as_text(&r[6])?,
        link: as_opt_text(&r[7])?,
        author: as_opt_text(&r[8])?,
        published_at: as_i64(&r[9])?,
        artwork_url: item_art,
        audio_url: as_opt_text(&r[11])?,
        audio_mime: as_opt_text(&r[12])?,
        audio_bytes: as_opt_u64(&r[13])?,
        duration_ms,
        season: as_opt_u32(&r[15])?,
        episode_number: as_opt_u32(&r[16])?,
        chapters,
    };

    Ok(ItemWithState {
        item,
        feed_title,
        effective_artwork_url,
        state,
        downloaded_path,
    })
}

/// SQL predicate: item belongs to a feed treated as podcast and carries audio.
const VISIBLE: &str = "i.published_at > COALESCE((SELECT CAST(value_json AS INTEGER) FROM kv_meta WHERE key='cutoff'), -1)";
const PODCAST_SQL: &str =
    "(s.kind IN ('podcast', 'mixed') AND i.audio_url IS NOT NULL AND i.audio_url != '')";

const JOINED_ITEM_SELECT: &str = "
SELECT i.id, i.feed_id, i.guid, i.title, i.summary, i.content_html, i.content_text,
       i.link, i.author, i.published_at, i.artwork_url, i.audio_url, i.audio_mime,
       i.audio_bytes, i.duration_ms, i.season, i.episode_number, i.chapters_json,
       s.title, s.custom_title, s.artwork_url,
       st.is_read, st.is_played, st.is_bookmarked, st.position_ms, st.duration_ms, st.updated_at,
       d.local_path
FROM items i
JOIN subscriptions s ON s.id = i.feed_id
LEFT JOIN item_states st ON st.item_id = i.id
LEFT JOIN downloads d ON d.item_id = i.id
WHERE s.deleted = 0
";

#[async_trait]
impl LocalStore for TursoLibraryStore {
    async fn list_folders(&self, include_deleted: bool) -> Result<Vec<Folder>> {
        let _busy = self.busy.lock().await;
        let sql = if include_deleted {
            "SELECT id, name, sort_order, updated_at, deleted FROM folders ORDER BY sort_order ASC, name ASC"
        } else {
            "SELECT id, name, sort_order, updated_at, deleted FROM folders WHERE deleted = 0 ORDER BY sort_order ASC, name ASC"
        };
        let rows = rows_with(&self.conn, sql, vec![]).await?;
        rows.iter()
            .map(|r| {
                Ok(Folder {
                    id: as_text(&r[0])?,
                    name: as_text(&r[1])?,
                    sort_order: as_u32(&r[2])?,
                    updated_at: as_i64(&r[3])?,
                    deleted: as_bool(&r[4])?,
                })
            })
            .collect()
    }

    async fn upsert_folder(&self, folder: &Folder) -> Result<()> {
        let _busy = self.busy.lock().await;
        exec_with(
            &self.conn,
            "INSERT INTO folders (id, name, sort_order, updated_at, deleted)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (id) DO UPDATE SET
               name = excluded.name,
               sort_order = excluded.sort_order,
               updated_at = excluded.updated_at,
               deleted = excluded.deleted",
            vec![
                text(&folder.id),
                text(&folder.name),
                Value::Integer(i64::from(folder.sort_order)),
                Value::Integer(folder.updated_at),
                Value::Integer(i64::from(folder.deleted)),
            ],
        )
        .await
    }

    async fn list_subscriptions(&self, include_deleted: bool) -> Result<Vec<Subscription>> {
        let _busy = self.busy.lock().await;
        let sql = if include_deleted {
            "SELECT id, feed_url, kind, title, custom_title, site_url, description, artwork_url,
                    folder_ids_json, auto_download, playback_speed_millis, etag, last_modified,
                    last_fetched_at, subscribed_at, updated_at, deleted
             FROM subscriptions ORDER BY LOWER(COALESCE(custom_title, title)) ASC"
        } else {
            "SELECT id, feed_url, kind, title, custom_title, site_url, description, artwork_url,
                    folder_ids_json, auto_download, playback_speed_millis, etag, last_modified,
                    last_fetched_at, subscribed_at, updated_at, deleted
             FROM subscriptions WHERE deleted = 0 ORDER BY LOWER(COALESCE(custom_title, title)) ASC"
        };
        let rows = rows_with(&self.conn, sql, vec![]).await?;
        rows.iter().map(|r| row_to_subscription(r)).collect()
    }

    async fn get_subscription(&self, feed_id: &str) -> Result<Option<Subscription>> {
        let _busy = self.busy.lock().await;
        let rows = rows_with(
            &self.conn,
            "SELECT id, feed_url, kind, title, custom_title, site_url, description, artwork_url,
                    folder_ids_json, auto_download, playback_speed_millis, etag, last_modified,
                    last_fetched_at, subscribed_at, updated_at, deleted
             FROM subscriptions WHERE id = ?1",
            vec![text(feed_id)],
        )
        .await?;
        rows.first().map(|r| row_to_subscription(r)).transpose()
    }

    async fn upsert_subscription(&self, sub: &Subscription) -> Result<()> {
        let _busy = self.busy.lock().await;
        let folder_json = serde_json::to_string(&sub.folder_ids)
            .map_err(|e| Error::malformed("folder_ids", e))?;
        exec_with(
            &self.conn,
            "INSERT INTO subscriptions (
               id, feed_url, kind, title, custom_title, site_url, description, artwork_url,
               folder_ids_json, auto_download, playback_speed_millis, etag, last_modified,
               last_fetched_at, subscribed_at, updated_at, deleted
             ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17)
             ON CONFLICT (id) DO UPDATE SET
               feed_url = excluded.feed_url,
               kind = excluded.kind,
               title = excluded.title,
               custom_title = excluded.custom_title,
               site_url = excluded.site_url,
               description = excluded.description,
               artwork_url = excluded.artwork_url,
               folder_ids_json = excluded.folder_ids_json,
               auto_download = excluded.auto_download,
               playback_speed_millis = excluded.playback_speed_millis,
               etag = excluded.etag,
               last_modified = excluded.last_modified,
               last_fetched_at = excluded.last_fetched_at,
               subscribed_at = excluded.subscribed_at,
               updated_at = excluded.updated_at,
               deleted = excluded.deleted",
            vec![
                text(&sub.id),
                text(&sub.feed_url),
                text(kind_wire(sub.kind)),
                text(&sub.title),
                opt_text(sub.custom_title.as_deref()),
                opt_text(sub.site_url.as_deref()),
                opt_text(sub.description.as_deref()),
                opt_text(sub.artwork_url.as_deref()),
                text(&folder_json),
                Value::Integer(i64::from(sub.auto_download)),
                opt_i64_from_u32(sub.playback_speed_millis),
                opt_text(sub.etag.as_deref()),
                opt_text(sub.last_modified.as_deref()),
                opt_i64(sub.last_fetched_at),
                Value::Integer(sub.subscribed_at),
                Value::Integer(sub.updated_at),
                Value::Integer(i64::from(sub.deleted)),
            ],
        )
        .await
    }

    async fn upsert_items(&self, feed_id: &str, items: &[FeedItem]) -> Result<u32> {
        let _busy = self.busy.lock().await;
        let existing_rows = rows_with(
            &self.conn,
            "SELECT id FROM items WHERE feed_id = ?1",
            vec![text(feed_id)],
        )
        .await?;
        let mut existing_ids: HashSet<String> = HashSet::with_capacity(existing_rows.len());
        for row in existing_rows {
            if let Ok(id) = as_text(&row[0]) {
                existing_ids.insert(id);
            }
        }

        let tx = self.conn.unchecked_transaction().await.map_err(db_err)?;
        let mut inserted = 0u32;
        let res = async {
            for item in items {
                if !existing_ids.contains(&item.id) {
                    inserted = inserted.saturating_add(1);
                }
                let chapters_json = serde_json::to_string(&item.chapters)
                    .map_err(|e| Error::malformed("chapters", e))?;
                exec_with(
                    &self.conn,
                    "INSERT INTO items (
                       id, feed_id, guid, title, summary, content_html, content_text,
                       link, author, published_at, artwork_url, audio_url, audio_mime,
                       audio_bytes, duration_ms, season, episode_number, chapters_json
                     ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)
                     ON CONFLICT (id) DO UPDATE SET
                       title = excluded.title,
                       summary = excluded.summary,
                       content_html = excluded.content_html,
                       content_text = excluded.content_text,
                       link = excluded.link,
                       author = excluded.author,
                       published_at = excluded.published_at,
                       artwork_url = excluded.artwork_url,
                       audio_url = excluded.audio_url,
                       audio_mime = excluded.audio_mime,
                       audio_bytes = excluded.audio_bytes,
                       duration_ms = excluded.duration_ms,
                       season = excluded.season,
                       episode_number = excluded.episode_number,
                       chapters_json = excluded.chapters_json",
                    vec![
                        text(&item.id),
                        text(&item.feed_id),
                        text(&item.guid),
                        text(&item.title),
                        text(&item.summary),
                        text(&item.content_html),
                        text(&item.content_text),
                        opt_text(item.link.as_deref()),
                        opt_text(item.author.as_deref()),
                        Value::Integer(item.published_at),
                        opt_text(item.artwork_url.as_deref()),
                        opt_text(item.audio_url.as_deref()),
                        opt_text(item.audio_mime.as_deref()),
                        opt_i64_from_u64(item.audio_bytes),
                        opt_i64_from_u64(item.duration_ms),
                        opt_i64_from_u32(item.season),
                        opt_i64_from_u32(item.episode_number),
                        text(&chapters_json),
                    ],
                )
                .await?;
            }
            Ok(())
        }
        .await;
        match res {
            Ok(()) => {
                tx.commit().await.map_err(db_err)?;
                Ok(inserted)
            }
            Err(e) => {
                let _ = tx.rollback().await;
                Err(e)
            }
        }
    }

    async fn prune(&self, feed: &str, through: i64, keep: &HashSet<String>) -> Result<()> {
        let _busy = self.busy.lock().await;
        let rows = rows_with(
            &self.conn,
            &format!(
                "SELECT i.id,i.published_at,CASE WHEN {PODCAST_SQL} THEN 1 ELSE 0 END
                FROM items i JOIN subscriptions s ON s.id=i.feed_id
                WHERE i.feed_id=?1 ORDER BY i.published_at DESC,i.id DESC"
            ),
            vec![text(feed)],
        )
        .await?;
        let tx = self.conn.unchecked_transaction().await.map_err(db_err)?;
        let mut count = 0;
        for r in rows {
            let id = as_text(&r[0])?;
            if keep.contains(&id) {
                continue;
            }
            count += 1;
            if count > 1000 || (as_i64(&r[2])? == 0 && as_i64(&r[1])? <= through) {
                exec_with(&self.conn, "DELETE FROM items WHERE id=?1", vec![text(&id)]).await?;
                exec_with(&self.conn,"DELETE FROM item_states WHERE item_id=?1 AND is_bookmarked=0 AND position_ms=0",vec![text(&id)]).await?;
            }
        }
        tx.commit().await.map_err(db_err)
    }
    async fn list_items(&self, filter: &ItemFilter) -> Result<Vec<ItemWithState>> {
        use std::fmt::Write as _;

        let _busy = self.busy.lock().await;
        // List rows never need article bodies, so skip reading them and clip summaries.
        let mut sql = JOINED_ITEM_SELECT.replacen(
            "i.summary, i.content_html, i.content_text,",
            "SUBSTR(i.summary, 1, 400), '', '',",
            1,
        );
        let mut params: Vec<Value> = Vec::new();
        let mut next_param = 1usize;

        if let Some(fid) = &filter.feed_id {
            let _ = write!(sql, " AND i.feed_id = ?{next_param}");
            params.push(text(fid));
            next_param += 1;
        }
        if let Some(folder_id) = &filter.folder_id {
            let needle = format!("\"{folder_id}\"");
            let _ = write!(sql, " AND INSTR(s.folder_ids_json, ?{next_param}) > 0");
            params.push(text(&needle));
            next_param += 1;
        }
        if filter.includes_episode_history() {
            let _ = write!(sql, " AND ({VISIBLE} OR {PODCAST_SQL})");
        } else if !matches!(filter.scope, ItemScope::Downloaded | ItemScope::Bookmarks) {
            let _ = write!(sql, " AND {VISIBLE}");
        }
        match filter.scope {
            ItemScope::All => {}
            ItemScope::Unread => {
                let _ = write!(
                    sql,
                    " AND (({PODCAST_SQL} AND COALESCE(st.is_played, 0) = 0)
                           OR (NOT {PODCAST_SQL} AND COALESCE(st.is_read, 0) = 0))"
                );
            }
            ItemScope::Podcasts => {
                let _ = write!(sql, " AND {PODCAST_SQL}");
            }
            ItemScope::Articles => {
                let _ = write!(sql, " AND NOT {PODCAST_SQL} AND s.kind != 'video'");
            }
            ItemScope::Videos => {
                sql.push_str(" AND s.kind = 'video'");
            }
            ItemScope::Bookmarks => {
                sql.push_str(" AND COALESCE(st.is_bookmarked, 0) = 1");
            }
            ItemScope::Downloaded => {
                sql.push_str(" AND d.item_id IS NOT NULL");
            }
        }
        if filter.unread_only {
            let _ = write!(
                sql,
                " AND (({PODCAST_SQL} AND COALESCE(st.is_played, 0) = 0)
                       OR (NOT {PODCAST_SQL} AND COALESCE(st.is_read, 0) = 0))"
            );
        }
        if let Some(q) = filter
            .query
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let pat = format!("%{}%", q.to_lowercase());
            let _ = write!(
                sql,
                " AND (LOWER(i.title) LIKE ?{next_param}
                       OR LOWER(i.summary) LIKE ?{next_param}
                       OR LOWER(COALESCE(i.author, '')) LIKE ?{next_param}
                       OR LOWER(COALESCE(s.custom_title, s.title)) LIKE ?{next_param})"
            );
            params.push(text(&pat));
            next_param += 1;
        }

        sql.push_str(" ORDER BY i.published_at DESC, i.title ASC");
        if filter.limit > 0 {
            let _ = write!(sql, " LIMIT ?{next_param}");
            params.push(Value::Integer(i64::from(filter.limit)));
            next_param += 1;
        } else {
            sql.push_str(" LIMIT 500");
        }
        if filter.offset > 0 {
            let _ = write!(sql, " OFFSET ?{next_param}");
            params.push(Value::Integer(i64::from(filter.offset)));
        }

        let rows = rows_with(&self.conn, &sql, params).await?;
        rows.iter().map(|r| row_to_joined_item(r)).collect()
    }

    async fn count_new_items(&self) -> Result<ItemCounts> {
        let _busy = self.busy.lock().await;
        let new_clause = format!(
            "FROM items i
             JOIN subscriptions s ON s.id = i.feed_id
             LEFT JOIN item_states st ON st.item_id = i.id
             WHERE s.deleted = 0 AND {VISIBLE}
               AND (({PODCAST_SQL} AND COALESCE(st.is_played, 0) = 0)
                    OR (NOT {PODCAST_SQL} AND COALESCE(st.is_read, 0) = 0))"
        );
        let by_class = rows_with(
            &self.conn,
            &format!(
                "SELECT CASE WHEN {PODCAST_SQL} THEN 'p' WHEN s.kind = 'video' THEN 'v' ELSE 'a' END,
                        COUNT(*) {new_clause} GROUP BY 1"
            ),
            vec![],
        )
        .await?;
        let mut counts = ItemCounts::default();
        for r in &by_class {
            let n = u32::try_from(as_i64(&r[1])?).unwrap_or(u32::MAX);
            match as_text(&r[0])?.as_str() {
                "p" => counts.episodes = n,
                "v" => counts.videos = n,
                _ => counts.articles = n,
            }
        }
        let feeds = rows_with(
            &self.conn,
            &format!("SELECT COUNT(DISTINCT i.feed_id) {new_clause}"),
            vec![],
        )
        .await?;
        if let Some(r) = feeds.first() {
            counts.feeds_with_new = u32::try_from(as_i64(&r[0])?).unwrap_or(u32::MAX);
        }
        Ok(counts)
    }

    async fn count_new_by_feed(&self) -> Result<Vec<(String, u32)>> {
        let _busy = self.busy.lock().await;
        let rows = rows_with(
            &self.conn,
            &format!(
                "SELECT i.feed_id, COUNT(*)
                 FROM items i
                 JOIN subscriptions s ON s.id = i.feed_id
                 LEFT JOIN item_states st ON st.item_id = i.id
                 WHERE s.deleted = 0 AND {VISIBLE}
                   AND (({PODCAST_SQL} AND COALESCE(st.is_played, 0) = 0)
                        OR (NOT {PODCAST_SQL} AND COALESCE(st.is_read, 0) = 0))
                 GROUP BY i.feed_id"
            ),
            vec![],
        )
        .await?;
        rows.iter()
            .map(|r| {
                Ok((
                    as_text(&r[0])?,
                    u32::try_from(as_i64(&r[1])?).unwrap_or(u32::MAX),
                ))
            })
            .collect()
    }

    async fn get_item(&self, item_id: &str) -> Result<Option<ItemWithState>> {
        let _busy = self.busy.lock().await;
        let sql = format!("{JOINED_ITEM_SELECT} AND i.id = ?1");
        let rows = rows_with(&self.conn, &sql, vec![text(item_id)]).await?;
        rows.first().map(|r| row_to_joined_item(r)).transpose()
    }

    async fn list_auto_podcasts(&self) -> Result<Vec<AutoPodcast>> {
        let _busy = self.busy.lock().await;
        let sub_rows = rows_with(
            &self.conn,
            "SELECT id, title, custom_title, artwork_url, kind
             FROM subscriptions WHERE deleted = 0",
            vec![],
        )
        .await?;
        let count_rows = rows_with(
            &self.conn,
            &format!("SELECT i.feed_id,
                    SUM(CASE WHEN {VISIBLE} AND COALESCE(st.is_played, 0) = 0 THEN 1 ELSE 0 END) AS unplayed,
                    COUNT(*) AS audio_total
             FROM items i
             LEFT JOIN item_states st ON st.item_id = i.id
             WHERE i.audio_url IS NOT NULL AND i.audio_url != ''
             GROUP BY i.feed_id"),
            vec![],
        )
        .await?;
        let mut counts: HashMap<String, (u32, u32)> = HashMap::new();
        for r in count_rows {
            let fid = as_text(&r[0])?;
            let unplayed = as_u32(&r[1])?;
            let total = as_u32(&r[2])?;
            counts.insert(fid, (unplayed, total));
        }

        let mut out = Vec::new();
        for r in sub_rows {
            let id = as_text(&r[0])?;
            let title = as_opt_text(&r[2])?
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(as_text(&r[1])?);
            let artwork_url = as_opt_text(&r[3])?;
            let kind = as_text(&r[4])?;
            let (unplayed, audio_total) = counts.get(&id).copied().unwrap_or((0, 0));
            if kind == "podcast" || (kind == "mixed" && audio_total > 0) {
                out.push(AutoPodcast {
                    feed_id: id,
                    title,
                    artwork_url,
                    unplayed_count: unplayed,
                });
            }
        }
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
        self.list_items(&ItemFilter {
            scope: ItemScope::Podcasts,
            feed_id: None,
            folder_id: None,
            query: Some(query.to_owned()),
            unread_only: false,
            limit,
            offset: 0,
        })
        .await
    }

    async fn list_item_states(&self) -> Result<Vec<ItemState>> {
        let _busy = self.busy.lock().await;
        let rows = rows_with(
            &self.conn,
            "SELECT item_id, feed_id, item_guid, is_read, is_played, is_bookmarked, position_ms, duration_ms, updated_at
             FROM item_states",
            vec![],
        )
        .await?;
        rows.iter()
            .map(|r| {
                Ok(ItemState {
                    item_id: as_text(&r[0])?,
                    feed_id: as_text(&r[1])?,
                    item_guid: as_text(&r[2])?,
                    is_read: as_bool(&r[3])?,
                    is_played: as_bool(&r[4])?,
                    is_bookmarked: as_bool(&r[5])?,
                    position_ms: as_u64(&r[6])?,
                    duration_ms: as_opt_u64(&r[7])?,
                    updated_at: as_i64(&r[8])?,
                })
            })
            .collect()
    }

    async fn get_item_state(&self, item_id: &str) -> Result<Option<ItemState>> {
        let _busy = self.busy.lock().await;
        let rows = rows_with(
            &self.conn,
            "SELECT item_id, feed_id, item_guid, is_read, is_played, is_bookmarked, position_ms, duration_ms, updated_at
             FROM item_states WHERE item_id = ?1",
            vec![text(item_id)],
        )
        .await?;
        rows.first()
            .map(|r| {
                Ok(ItemState {
                    item_id: as_text(&r[0])?,
                    feed_id: as_text(&r[1])?,
                    item_guid: as_text(&r[2])?,
                    is_read: as_bool(&r[3])?,
                    is_played: as_bool(&r[4])?,
                    is_bookmarked: as_bool(&r[5])?,
                    position_ms: as_u64(&r[6])?,
                    duration_ms: as_opt_u64(&r[7])?,
                    updated_at: as_i64(&r[8])?,
                })
            })
            .transpose()
    }

    async fn upsert_item_state(&self, state: &ItemState) -> Result<()> {
        let _busy = self.busy.lock().await;
        exec_with(
            &self.conn,
            "INSERT INTO item_states (
               item_id, feed_id, item_guid, is_read, is_played, is_bookmarked, position_ms, duration_ms, updated_at
             ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)
             ON CONFLICT (item_id) DO UPDATE SET
               is_read = excluded.is_read,
               is_played = excluded.is_played,
               is_bookmarked = excluded.is_bookmarked,
               position_ms = excluded.position_ms,
               duration_ms = excluded.duration_ms,
               updated_at = excluded.updated_at",
            vec![
                text(&state.item_id),
                text(&state.feed_id),
                text(&state.item_guid),
                Value::Integer(i64::from(state.is_read)),
                Value::Integer(i64::from(state.is_played)),
                Value::Integer(i64::from(state.is_bookmarked)),
                Value::Integer(i64::try_from(state.position_ms).unwrap_or(i64::MAX)),
                opt_i64_from_u64(state.duration_ms),
                Value::Integer(state.updated_at),
            ],
        )
        .await
    }

    async fn mark_feed_read(&self, feed_id: &str, now: i64) -> Result<Vec<ItemState>> {
        let _busy = self.busy.lock().await;
        let rows = rows_with(
            &self.conn,
            "SELECT i.id, i.guid, st.is_read, st.is_played, st.is_bookmarked, st.position_ms, st.duration_ms, i.duration_ms
             FROM items i
             LEFT JOIN item_states st ON st.item_id = i.id
             WHERE i.feed_id = ?1 AND COALESCE(st.is_read, 0) = 0",
            vec![text(feed_id)],
        )
        .await?;

        let mut updated = Vec::with_capacity(rows.len());
        let tx = self.conn.unchecked_transaction().await.map_err(db_err)?;
        let res = async {
            for r in rows {
                let st = ItemState {
                    item_id: as_text(&r[0])?,
                    feed_id: feed_id.to_owned(),
                    item_guid: as_text(&r[1])?,
                    is_read: true,
                    is_played: !matches!(r[3], Value::Null) && as_bool(&r[3])?,
                    is_bookmarked: !matches!(r[4], Value::Null) && as_bool(&r[4])?,
                    position_ms: if matches!(r[5], Value::Null) {
                        0
                    } else {
                        as_u64(&r[5])?
                    },
                    duration_ms: as_opt_u64(&r[6])?.or(as_opt_u64(&r[7])?),
                    updated_at: now,
                };
                exec_with(
                    &self.conn,
                    "INSERT INTO item_states (
                       item_id, feed_id, item_guid, is_read, is_played, is_bookmarked, position_ms, duration_ms, updated_at
                     ) VALUES (?1,?2,?3,1,?4,?5,?6,?7,?8)
                     ON CONFLICT (item_id) DO UPDATE SET
                       is_read = 1,
                       updated_at = excluded.updated_at",
                    vec![
                        text(&st.item_id),
                        text(&st.feed_id),
                        text(&st.item_guid),
                        Value::Integer(i64::from(st.is_played)),
                        Value::Integer(i64::from(st.is_bookmarked)),
                        Value::Integer(i64::try_from(st.position_ms).unwrap_or(i64::MAX)),
                        opt_i64_from_u64(st.duration_ms),
                        Value::Integer(st.updated_at),
                    ],
                )
                .await?;
                updated.push(st);
            }
            Ok(())
        }
        .await;
        match res {
            Ok(()) => {
                tx.commit().await.map_err(db_err)?;
                Ok(updated)
            }
            Err(e) => {
                let _ = tx.rollback().await;
                Err(e)
            }
        }
    }

    async fn get_queue(&self) -> Result<PlaybackQueue> {
        let updated_at = self
            .get_meta_json("queue_updated_at")
            .await?
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(0);
        let _busy = self.busy.lock().await;
        let rows = rows_with(
            &self.conn,
            "SELECT item_id, feed_id, item_guid, added_at FROM queue_entries ORDER BY position ASC",
            vec![],
        )
        .await?;
        let entries = rows
            .iter()
            .map(|r| {
                Ok(QueueEntry {
                    item_id: as_text(&r[0])?,
                    feed_id: as_text(&r[1])?,
                    item_guid: as_text(&r[2])?,
                    added_at: as_i64(&r[3])?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(PlaybackQueue {
            entries,
            updated_at,
        })
    }

    async fn save_queue(&self, queue: &PlaybackQueue) -> Result<()> {
        {
            let _busy = self.busy.lock().await;
            let tx = self.conn.unchecked_transaction().await.map_err(db_err)?;
            let res = async {
                exec_with(&self.conn, "DELETE FROM queue_entries", vec![]).await?;
                for (pos, entry) in queue.entries.iter().enumerate() {
                    exec_with(
                        &self.conn,
                        "INSERT INTO queue_entries (position, item_id, feed_id, item_guid, added_at)
                         VALUES (?1, ?2, ?3, ?4, ?5)",
                        vec![
                            Value::Integer(i64::try_from(pos).unwrap_or(i64::MAX)),
                            text(&entry.item_id),
                            text(&entry.feed_id),
                            text(&entry.item_guid),
                            Value::Integer(entry.added_at),
                        ],
                    )
                    .await?;
                }
                Ok(())
            }
            .await;
            match res {
                Ok(()) => tx.commit().await.map_err(db_err)?,
                Err(e) => {
                    let _ = tx.rollback().await;
                    return Err(e);
                }
            }
        }
        self.set_meta_json("queue_updated_at", Some(&queue.updated_at.to_string()))
            .await
    }

    async fn get_preferences(&self) -> Result<UserPreferences> {
        let Some(raw) = self.get_meta_json("preferences").await? else {
            return Ok(UserPreferences::default());
        };
        serde_json::from_str(&raw).map_err(|e| Error::malformed("preferences", e))
    }

    async fn save_preferences(&self, prefs: &UserPreferences) -> Result<()> {
        let json = serde_json::to_string(prefs).map_err(|e| Error::malformed("preferences", e))?;
        self.set_meta_json("preferences", Some(&json)).await
    }

    async fn list_downloads(&self) -> Result<Vec<DownloadedEpisode>> {
        let _busy = self.busy.lock().await;
        let rows = rows_with(
            &self.conn,
            "SELECT item_id, local_path, size_bytes, mime_type, downloaded_at FROM downloads ORDER BY downloaded_at DESC",
            vec![],
        )
        .await?;
        rows.iter()
            .map(|r| {
                Ok(DownloadedEpisode {
                    item_id: as_text(&r[0])?,
                    local_path: as_text(&r[1])?,
                    size_bytes: as_u64(&r[2])?,
                    mime_type: as_text(&r[3])?,
                    downloaded_at: as_i64(&r[4])?,
                })
            })
            .collect()
    }

    async fn upsert_download(&self, download: &DownloadedEpisode) -> Result<()> {
        let _busy = self.busy.lock().await;
        exec_with(
            &self.conn,
            "INSERT INTO downloads (item_id, local_path, size_bytes, mime_type, downloaded_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (item_id) DO UPDATE SET
               local_path = excluded.local_path,
               size_bytes = excluded.size_bytes,
               mime_type = excluded.mime_type,
               downloaded_at = excluded.downloaded_at",
            vec![
                text(&download.item_id),
                text(&download.local_path),
                Value::Integer(i64::try_from(download.size_bytes).unwrap_or(i64::MAX)),
                text(&download.mime_type),
                Value::Integer(download.downloaded_at),
            ],
        )
        .await
    }

    async fn delete_download(&self, item_id: &str) -> Result<Option<DownloadedEpisode>> {
        let _busy = self.busy.lock().await;
        let rows = rows_with(
            &self.conn,
            "SELECT item_id, local_path, size_bytes, mime_type, downloaded_at FROM downloads WHERE item_id = ?1",
            vec![text(item_id)],
        )
        .await?;
        let found = rows
            .first()
            .map(|r| {
                Ok(DownloadedEpisode {
                    item_id: as_text(&r[0])?,
                    local_path: as_text(&r[1])?,
                    size_bytes: as_u64(&r[2])?,
                    mime_type: as_text(&r[3])?,
                    downloaded_at: as_i64(&r[4])?,
                })
            })
            .transpose()?;
        if found.is_some() {
            exec_with(
                &self.conn,
                "DELETE FROM downloads WHERE item_id = ?1",
                vec![text(item_id)],
            )
            .await?;
        }
        Ok(found)
    }

    async fn queue_mutation(&self, mutation: &PendingMutation) -> Result<()> {
        let _busy = self.busy.lock().await;
        let payload_str = mutation
            .payload
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|e| Error::malformed("outbox payload", e))?;
        exec_with(
            &self.conn,
            "INSERT INTO sync_outbox (collection, rkey, payload_json, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (collection, rkey) DO UPDATE SET
               payload_json = excluded.payload_json,
               updated_at = excluded.updated_at",
            vec![
                text(&mutation.collection),
                text(&mutation.rkey),
                opt_text(payload_str.as_deref()),
                Value::Integer(mutation.updated_at),
            ],
        )
        .await
    }

    async fn list_pending_mutations(&self) -> Result<Vec<PendingMutation>> {
        let _busy = self.busy.lock().await;
        let rows = rows_with(
            &self.conn,
            "SELECT collection, rkey, payload_json, updated_at FROM sync_outbox ORDER BY updated_at ASC",
            vec![],
        )
        .await?;
        rows.iter()
            .map(|r| {
                let payload = as_opt_text(&r[2])?
                    .map(|raw| {
                        serde_json::from_str(&raw).map_err(|e| Error::malformed("outbox", e))
                    })
                    .transpose()?;
                Ok(PendingMutation {
                    collection: as_text(&r[0])?,
                    rkey: as_text(&r[1])?,
                    payload,
                    updated_at: as_i64(&r[3])?,
                })
            })
            .collect()
    }

    async fn clear_mutations(&self, flushed: &[(String, String, i64)]) -> Result<()> {
        let _busy = self.busy.lock().await;
        let tx = self.conn.unchecked_transaction().await.map_err(db_err)?;
        let res = async {
            for (collection, rkey, ts) in flushed {
                exec_with(
                    &self.conn,
                    "DELETE FROM sync_outbox WHERE collection = ?1 AND rkey = ?2 AND updated_at <= ?3",
                    vec![text(collection), text(rkey), Value::Integer(*ts)],
                )
                .await?;
            }
            Ok(())
        }
        .await;
        match res {
            Ok(()) => tx.commit().await.map_err(db_err),
            Err(e) => {
                let _ = tx.rollback().await;
                Err(e)
            }
        }
    }

    async fn get_last_sync_at(&self) -> Result<Option<i64>> {
        Ok(self
            .get_meta_json("last_sync_at")
            .await?
            .and_then(|s| s.parse::<i64>().ok()))
    }

    async fn set_last_sync_at(&self, ts: Option<i64>) -> Result<()> {
        let owned = ts.map(|v| v.to_string());
        self.set_meta_json("last_sync_at", owned.as_deref()).await
    }

    async fn meta(&self, key: &str) -> Result<Option<String>> {
        self.get_meta_json(key).await
    }
    async fn set_meta(&self, key: &str, value: Option<&str>) -> Result<()> {
        self.set_meta_json(key, value).await
    }
    async fn get_space_uri(&self) -> Result<Option<String>> {
        self.get_meta_json("space_uri").await
    }

    async fn set_space_uri(&self, uri: Option<&str>) -> Result<()> {
        self.set_meta_json("space_uri", uri).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn persists_library_across_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("sough.db");

        {
            let store = TursoLibraryStore::open(&db_path).await.unwrap();
            let folder = Folder {
                id: "d_01".into(),
                name: "Tech".into(),
                sort_order: 0,
                updated_at: 100,
                deleted: false,
            };
            store.upsert_folder(&folder).await.unwrap();

            let sub = Subscription {
                id: "f_01".into(),
                feed_url: "https://pod.example/feed.xml".into(),
                kind: FeedKind::Podcast,
                title: "Pod".into(),
                custom_title: None,
                site_url: None,
                description: Some("Notes".into()),
                artwork_url: None,
                folder_ids: vec!["d_01".into()],
                auto_download: true,
                playback_speed_millis: Some(1250),
                etag: None,
                last_modified: None,
                last_fetched_at: Some(100),
                subscribed_at: 100,
                updated_at: 100,
                deleted: false,
            };
            store.upsert_subscription(&sub).await.unwrap();

            let item = FeedItem {
                id: "i_01".into(),
                feed_id: "f_01".into(),
                guid: "ep-1".into(),
                title: "Episode 1".into(),
                summary: "Summary".into(),
                content_html: "<p>Hello</p>".into(),
                content_text: "Hello".into(),
                link: None,
                author: Some("Host".into()),
                published_at: 100,
                artwork_url: None,
                audio_url: Some("https://pod.example/1.mp3".into()),
                audio_mime: Some("audio/mpeg".into()),
                audio_bytes: Some(1024),
                duration_ms: Some(60_000),
                season: Some(1),
                episode_number: Some(1),
                chapters: vec![],
            };
            assert_eq!(store.upsert_items("f_01", &[item]).await.unwrap(), 1);
            store
                .upsert_item_state(&ItemState {
                    item_id: "i_01".into(),
                    feed_id: "f_01".into(),
                    item_guid: "ep-1".into(),
                    is_read: true,
                    is_played: false,
                    is_bookmarked: true,
                    position_ms: 22_000,
                    duration_ms: Some(60_000),
                    updated_at: 110,
                })
                .await
                .unwrap();
        }

        let reopened = TursoLibraryStore::open(&db_path).await.unwrap();
        let folders = reopened.list_folders(false).await.unwrap();
        assert_eq!(folders.len(), 1);
        let auto_pods = reopened.list_auto_podcasts().await.unwrap();
        assert_eq!(auto_pods.len(), 1);
        assert_eq!(auto_pods[0].unplayed_count, 1);
        let detail = reopened.get_item("i_01").await.unwrap().unwrap();
        assert_eq!(detail.state.position_ms, 22_000);
        assert!(detail.state.is_bookmarked);
    }
    #[tokio::test]
    async fn remote_clear_preserves_library_and_outbox_across_reopen() {
        use sough_core::{
            SoughEngine,
            ports::{
                SpaceTransport,
                memory::{FixedClock, MemoryFeedFetcher, MemorySpaceTransport},
            },
        };
        use std::sync::Arc;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("reset.db");
        let did = "did:plc:alice";
        let pds = Arc::new(MemorySpaceTransport::new(did));
        let fetch = Arc::new(MemoryFeedFetcher::new());
        let url = "https://pod.example/feed";
        fetch.register(url,br#"<rss><channel><title>Show</title><item><title>Episode</title><guid>ep</guid><enclosure url="https://pod.example/ep.mp3" type="audio/mpeg"/></item></channel></rss>"#.to_vec()).await;
        let db = Arc::new(TursoLibraryStore::open(&path).await.unwrap());
        let engine = SoughEngine::new(db.clone(), fetch.clone(), FixedClock::new(1000));
        engine.set_transport(Some(pds.clone())).await;
        let folder = engine.upsert_folder("Shows", None).await.unwrap();
        engine.subscribe_feed(url, vec![folder.id]).await.unwrap();
        let id = engine.list_auto_episodes(None, false, 5).await.unwrap()[0]
            .item
            .id
            .clone();
        engine.enqueue_item(&id, false).await.unwrap();
        engine.toggle_bookmark(&id, true).await.unwrap();
        engine.update_preferences(1250, 45, 10).await.unwrap();
        engine.catch_up_through(999).await.unwrap();
        engine.sync_space().await.unwrap();
        engine.download_episode(&id, dir.path()).await.unwrap();
        engine
            .update_playback_progress(&id, 12345, Some(90000), None)
            .await
            .unwrap();
        engine.mark_item_read(&id, true).await.unwrap();
        engine.read_later(&id, true).await.unwrap();
        let pending = db.list_pending_mutations().await.unwrap();
        let subs = engine.list_subscriptions().await.unwrap();
        let folders = engine.list_folders().await.unwrap();
        let detail = engine.get_item_detail(&id).await.unwrap();
        let saved = engine.saved_items().await.unwrap();
        let queue = db.get_queue().await.unwrap();
        let prefs = db.get_preferences().await.unwrap();
        let downloads = db.list_downloads().await.unwrap();
        assert_eq!(pending.len(), 1);
        engine.clear_remote_records(did).await.unwrap();
        drop(engine);
        drop(db);

        let db = Arc::new(TursoLibraryStore::open(&path).await.unwrap());
        let reopened = SoughEngine::new(db.clone(), fetch, FixedClock::new(1100));
        reopened.set_transport(Some(pds.clone())).await;
        assert!(reopened.sync_space().await.is_err());
        let space = pds.ensure_library_space().await.unwrap();
        assert_eq!(pds.list_records(&space).await.unwrap().len(), 0);
        assert_eq!(db.list_pending_mutations().await.unwrap(), pending);
        assert_eq!(reopened.list_subscriptions().await.unwrap(), subs);
        assert_eq!(reopened.list_folders().await.unwrap(), folders);
        assert_eq!(reopened.get_item_detail(&id).await.unwrap(), detail);
        assert_eq!(reopened.saved_items().await.unwrap(), saved);
        assert_eq!(reopened.caught_up_through().await.unwrap(), Some(999));
        assert_eq!(db.get_queue().await.unwrap(), queue);
        assert_eq!(db.get_preferences().await.unwrap(), prefs);
        assert_eq!(db.list_downloads().await.unwrap(), downloads);
        reopened.upsert_folder("After clear", None).await.unwrap();
        reopened.rebuild_remote_records(did).await.unwrap();
        assert_eq!(reopened.sync_space().await.unwrap().pushed, 0);
        assert_eq!(reopened.get_item_detail(&id).await.unwrap(), detail);
        assert_eq!(reopened.saved_items().await.unwrap(), saved);
        assert_eq!(reopened.list_folders().await.unwrap().len(), 2);
        assert_eq!(db.list_pending_mutations().await.unwrap().len(), 0);
    }
    fn sub(id: &str, kind: FeedKind) -> Subscription {
        Subscription {
            id: id.into(),
            feed_url: format!("https://{id}.example/feed.xml"),
            kind,
            title: id.into(),
            custom_title: None,
            site_url: None,
            description: None,
            artwork_url: None,
            folder_ids: vec![],
            auto_download: false,
            playback_speed_millis: None,
            etag: None,
            last_modified: None,
            last_fetched_at: None,
            subscribed_at: 1,
            updated_at: 1,
            deleted: false,
        }
    }

    fn item(id: &str, feed: &str, audio: bool) -> FeedItem {
        FeedItem {
            id: id.into(),
            feed_id: feed.into(),
            guid: id.into(),
            title: id.into(),
            summary: "s".into(),
            content_html: "<p>body</p>".into(),
            content_text: "body".into(),
            link: None,
            author: None,
            published_at: 10,
            artwork_url: None,
            audio_url: audio.then(|| format!("https://{id}.example/a.mp3")),
            audio_mime: None,
            audio_bytes: None,
            duration_ms: None,
            season: None,
            episode_number: None,
            chapters: vec![],
        }
    }

    #[tokio::test]
    async fn boundary_applies_to_lists_counts_and_auto_but_not_detail() {
        let dir = tempfile::tempdir().unwrap();
        let store = TursoLibraryStore::open(&dir.path().join("cutoff.db"))
            .await
            .unwrap();
        store
            .upsert_subscription(&sub("pod", FeedKind::Podcast))
            .await
            .unwrap();
        store
            .upsert_items("pod", &[item("one", "pod", true)])
            .await
            .unwrap();
        store.set_meta("cutoff", Some("10")).await.unwrap();
        assert_eq!(
            store
                .list_items(&filter(ItemScope::All))
                .await
                .unwrap()
                .len(),
            0
        );
        assert_eq!(store.count_new_items().await.unwrap().episodes, 0);
        assert_eq!(store.count_new_by_feed().await.unwrap().len(), 0);
        assert_eq!(
            store.list_auto_podcasts().await.unwrap()[0].unplayed_count,
            0
        );
        assert!(store.get_item("one").await.unwrap().is_some());
        store.prune("pod", 10, &HashSet::new()).await.unwrap();
        let mut archive = filter(ItemScope::All);
        archive.feed_id = Some("pod".into());
        assert_eq!(store.list_items(&archive).await.unwrap().len(), 1);
        archive.unread_only = true;
        assert_eq!(store.list_items(&archive).await.unwrap().len(), 0);
        assert!(store.get_item("one").await.unwrap().is_some());
    }
    fn filter(scope: ItemScope) -> ItemFilter {
        ItemFilter {
            scope,
            feed_id: None,
            folder_id: None,
            query: None,
            unread_only: false,
            limit: 50,
            offset: 0,
        }
    }

    #[tokio::test]
    async fn feed_kind_decides_scope_and_counts() {
        let dir = tempfile::tempdir().unwrap();
        let store = TursoLibraryStore::open(&dir.path().join("sough.db"))
            .await
            .unwrap();
        for (id, kind) in [
            ("f_pod", FeedKind::Podcast),
            ("f_art", FeedKind::Article),
            ("f_vid", FeedKind::Video),
            ("f_mix", FeedKind::Mixed),
        ] {
            store.upsert_subscription(&sub(id, kind)).await.unwrap();
        }
        store
            .upsert_items("f_pod", &[item("i_pod", "f_pod", true)])
            .await
            .unwrap();
        // Audio inside an article-typed feed stays an article.
        store
            .upsert_items("f_art", &[item("i_art", "f_art", true)])
            .await
            .unwrap();
        store
            .upsert_items("f_vid", &[item("i_vid", "f_vid", false)])
            .await
            .unwrap();
        store
            .upsert_items(
                "f_mix",
                &[
                    item("i_mix_a", "f_mix", true),
                    item("i_mix_t", "f_mix", false),
                ],
            )
            .await
            .unwrap();

        let ids = |rows: Vec<ItemWithState>| {
            let mut v: Vec<String> = rows.into_iter().map(|r| r.item.id).collect();
            v.sort();
            v
        };
        assert_eq!(
            ids(store
                .list_items(&filter(ItemScope::Podcasts))
                .await
                .unwrap()),
            ["i_mix_a", "i_pod"]
        );
        assert_eq!(
            ids(store
                .list_items(&filter(ItemScope::Articles))
                .await
                .unwrap()),
            ["i_art", "i_mix_t"]
        );
        assert_eq!(
            ids(store.list_items(&filter(ItemScope::Videos)).await.unwrap()),
            ["i_vid"]
        );

        let counts = store.count_new_items().await.unwrap();
        assert_eq!((counts.episodes, counts.articles, counts.videos), (2, 2, 1));
        assert_eq!(counts.feeds_with_new, 4);

        // List queries skip heavy bodies.
        let rows = store.list_items(&filter(ItemScope::All)).await.unwrap();
        assert!(rows.iter().all(|r| r.item.content_html.is_empty()));

        // Reading and playing remove items from the counts.
        for (iid, fid) in [("i_art", "f_art"), ("i_pod", "f_pod")] {
            store
                .upsert_item_state(&ItemState {
                    item_id: iid.into(),
                    feed_id: fid.into(),
                    item_guid: iid.into(),
                    is_read: true,
                    is_played: true,
                    is_bookmarked: false,
                    position_ms: 0,
                    duration_ms: None,
                    updated_at: 20,
                })
                .await
                .unwrap();
        }
        let counts = store.count_new_items().await.unwrap();
        assert_eq!((counts.episodes, counts.articles, counts.videos), (1, 1, 1));
        let mut per_feed = store.count_new_by_feed().await.unwrap();
        per_feed.sort();
        assert_eq!(
            per_feed,
            vec![("f_mix".to_string(), 2), ("f_vid".to_string(), 1)]
        );

        let mut unread = filter(ItemScope::Articles);
        unread.unread_only = true;
        assert_eq!(ids(store.list_items(&unread).await.unwrap()), ["i_mix_t"]);
    }
}
