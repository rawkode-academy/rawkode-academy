//! Lexicon serialisation and explicit outbox sync against an ATProto personal space.

pub(crate) mod reset;

use std::collections::{BTreeMap, HashSet};

use serde_json::{Value, json};

use crate::model::{
    FeedKind, Folder, ItemState, PendingMutation, PlaybackQueue, QueueEntry, SpaceRecord, SpaceRef,
    Subscription, SyncSummary, UserPreferences, canonicalize_feed_url, feed_id_for_url,
    format_rfc3339, item_id_for, parse_rfc3339,
};
use crate::nsid;
use crate::ports::{Clock, LocalStore, SpaceTransport};
use crate::{Error, Result};

/// Encodes a [`Folder`] as an `academy.rawkode.sough.folder` lexicon record.
#[must_use]
pub fn folder_to_record(folder: &Folder) -> SpaceRecord {
    SpaceRecord {
        collection: nsid::FOLDER.to_owned(),
        rkey: folder.id.clone(),
        value: json!({
            "$type": nsid::FOLDER,
            "name": folder.name,
            "sortOrder": folder.sort_order,
            "updatedAt": format_rfc3339(folder.updated_at),
        }),
    }
}

/// Decodes an `academy.rawkode.sough.folder` lexicon record.
pub fn folder_from_record(rkey: &str, value: &Value) -> Result<Folder> {
    let name = value["name"]
        .as_str()
        .ok_or_else(|| Error::malformed("folder record", "missing name"))?
        .to_owned();
    let sort_order = u32::try_from(value["sortOrder"].as_u64().unwrap_or(0)).unwrap_or(u32::MAX);
    let updated_at = value["updatedAt"]
        .as_str()
        .and_then(|s| parse_rfc3339(s).ok())
        .unwrap_or(0);
    let deleted = value["deleted"].as_bool().unwrap_or(false);
    Ok(Folder {
        id: rkey.to_owned(),
        name,
        sort_order,
        updated_at,
        deleted,
    })
}

/// Encodes a [`Subscription`] as an `academy.rawkode.sough.subscription` lexicon record.
#[must_use]
pub fn subscription_to_record(sub: &Subscription) -> SpaceRecord {
    let mut map = serde_json::Map::new();
    map.insert("$type".into(), json!(nsid::SUBSCRIPTION));
    map.insert("feedUrl".into(), json!(sub.feed_url));
    map.insert("kind".into(), json!(sub.kind.to_lexicon()));
    map.insert("title".into(), json!(sub.title));
    if let Some(custom) = &sub.custom_title {
        map.insert("customTitle".into(), json!(custom));
    }
    if let Some(site) = &sub.site_url {
        map.insert("siteUrl".into(), json!(site));
    }
    if let Some(art) = &sub.artwork_url {
        map.insert("artworkUrl".into(), json!(art));
    }
    map.insert("folderIds".into(), json!(sub.folder_ids));
    map.insert("autoDownload".into(), json!(sub.auto_download));
    if let Some(speed) = sub.playback_speed_millis {
        map.insert("playbackSpeedMillis".into(), json!(speed));
    }
    map.insert(
        "subscribedAt".into(),
        json!(format_rfc3339(sub.subscribed_at)),
    );
    map.insert("updatedAt".into(), json!(format_rfc3339(sub.updated_at)));

    SpaceRecord {
        collection: nsid::SUBSCRIPTION.to_owned(),
        rkey: sub.id.clone(),
        value: Value::Object(map),
    }
}

/// Decodes an `academy.rawkode.sough.subscription` lexicon record.
pub fn subscription_from_record(rkey: &str, value: &Value) -> Result<Subscription> {
    let raw_url = value["feedUrl"]
        .as_str()
        .ok_or_else(|| Error::malformed("subscription record", "missing feedUrl"))?;
    let feed_url = canonicalize_feed_url(raw_url)?;
    let expected_id = feed_id_for_url(&feed_url)?;
    let id = if rkey.starts_with("f_") {
        rkey.to_owned()
    } else {
        expected_id
    };
    let kind = FeedKind::from_lexicon(value["kind"].as_str().unwrap_or("rss"));
    let title = value["title"].as_str().unwrap_or(&feed_url).to_owned();
    let custom_title = value["customTitle"]
        .as_str()
        .map(str::to_owned)
        .filter(|s| !s.trim().is_empty());
    let site_url = value["siteUrl"].as_str().map(str::to_owned);
    let artwork_url = value["artworkUrl"].as_str().map(str::to_owned);
    let folder_ids = value["folderIds"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let auto_download = value["autoDownload"].as_bool().unwrap_or(false);
    let playback_speed_millis = value["playbackSpeedMillis"]
        .as_u64()
        .and_then(|v| u32::try_from(v).ok());
    let subscribed_at = value["subscribedAt"]
        .as_str()
        .and_then(|s| parse_rfc3339(s).ok())
        .unwrap_or(0);
    let updated_at = value["updatedAt"]
        .as_str()
        .and_then(|s| parse_rfc3339(s).ok())
        .unwrap_or(subscribed_at);
    let deleted = value["deleted"].as_bool().unwrap_or(false);

    Ok(Subscription {
        id,
        feed_url,
        kind,
        title,
        custom_title,
        site_url,
        description: None,
        artwork_url,
        folder_ids,
        auto_download,
        playback_speed_millis,
        etag: None,
        last_modified: None,
        last_fetched_at: None,
        subscribed_at,
        updated_at,
        deleted,
    })
}

/// Decodes an `academy.rawkode.sough.itemState` lexicon record.
pub fn item_state_from_record(rkey: &str, value: &Value) -> Result<ItemState> {
    let feed_id = value["feedId"]
        .as_str()
        .ok_or_else(|| Error::malformed("itemState record", "missing feedId"))?
        .to_owned();
    let item_guid = value["itemGuid"]
        .as_str()
        .ok_or_else(|| Error::malformed("itemState record", "missing itemGuid"))?
        .to_owned();
    let item_id = if rkey.starts_with("i_") {
        rkey.to_owned()
    } else {
        item_id_for(&feed_id, &item_guid)
    };
    let is_read = value["isRead"].as_bool().unwrap_or(false);
    let is_played = value["isPlayed"].as_bool().unwrap_or(false);
    let is_bookmarked = value["isBookmarked"].as_bool().unwrap_or(false);
    let position_ms = value["positionMs"].as_u64().unwrap_or(0);
    let duration_ms = value["durationMs"].as_u64();
    let updated_at = value["updatedAt"]
        .as_str()
        .and_then(|s| parse_rfc3339(s).ok())
        .unwrap_or(0);

    Ok(ItemState {
        item_id,
        feed_id,
        item_guid,
        is_read,
        is_played,
        is_bookmarked,
        position_ms,
        duration_ms,
        updated_at,
    })
}

/// Encodes a [`PlaybackQueue`] as an `academy.rawkode.sough.queue` lexicon record.
#[must_use]
pub fn queue_to_record(queue: &PlaybackQueue) -> SpaceRecord {
    let entries: Vec<Value> = queue
        .entries
        .iter()
        .map(|e| {
            json!({
                "feedId": e.feed_id,
                "itemGuid": e.item_guid,
                "addedAt": format_rfc3339(e.added_at),
            })
        })
        .collect();
    SpaceRecord {
        collection: nsid::QUEUE.to_owned(),
        rkey: nsid::MAIN_RKEY.to_owned(),
        value: json!({
            "$type": nsid::QUEUE,
            "entries": entries,
            "updatedAt": format_rfc3339(queue.updated_at),
        }),
    }
}

/// Decodes an `academy.rawkode.sough.queue` lexicon record.
pub fn queue_from_record(value: &Value) -> Result<PlaybackQueue> {
    let updated_at = value["updatedAt"]
        .as_str()
        .and_then(|s| parse_rfc3339(s).ok())
        .unwrap_or(0);
    let mut entries = Vec::new();
    if let Some(arr) = value["entries"].as_array() {
        for raw in arr {
            let Some(feed_id) = raw["feedId"].as_str() else {
                continue;
            };
            let Some(item_guid) = raw["itemGuid"].as_str() else {
                continue;
            };
            let added_at = raw["addedAt"]
                .as_str()
                .and_then(|s| parse_rfc3339(s).ok())
                .unwrap_or(0);
            entries.push(QueueEntry {
                item_id: item_id_for(feed_id, item_guid),
                feed_id: feed_id.to_owned(),
                item_guid: item_guid.to_owned(),
                added_at,
            });
        }
    }
    Ok(PlaybackQueue {
        entries,
        updated_at,
    })
}

/// Encodes [`UserPreferences`] as an `academy.rawkode.sough.preferences` lexicon record.
#[must_use]
pub fn preferences_to_record(prefs: &UserPreferences) -> SpaceRecord {
    SpaceRecord {
        collection: nsid::PREFERENCES.to_owned(),
        rkey: nsid::MAIN_RKEY.to_owned(),
        value: json!({
            "$type": nsid::PREFERENCES,
            "defaultPlaybackSpeedMillis": prefs.default_playback_speed_millis.clamp(250, 4000),
            "skipForwardSeconds": prefs.skip_forward_seconds.clamp(5, 120),
            "skipBackSeconds": prefs.skip_back_seconds.clamp(5, 120),
            "updatedAt": format_rfc3339(prefs.updated_at),
        }),
    }
}

/// Decodes an `academy.rawkode.sough.preferences` lexicon record.
pub fn preferences_from_record(value: &Value) -> Result<UserPreferences> {
    let default_playback_speed_millis =
        u32::try_from(value["defaultPlaybackSpeedMillis"].as_u64().unwrap_or(1000))
            .unwrap_or(1000)
            .clamp(250, 4000);
    let skip_forward_seconds = u32::try_from(value["skipForwardSeconds"].as_u64().unwrap_or(30))
        .unwrap_or(30)
        .clamp(5, 120);
    let skip_back_seconds = u32::try_from(value["skipBackSeconds"].as_u64().unwrap_or(15))
        .unwrap_or(15)
        .clamp(5, 120);
    let updated_at = value["updatedAt"]
        .as_str()
        .and_then(|s| parse_rfc3339(s).ok())
        .unwrap_or(0);
    Ok(UserPreferences {
        default_playback_speed_millis,
        skip_forward_seconds,
        skip_back_seconds,
        updated_at,
    })
}

/// A saved reference remains usable without a cached feed body.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedItem {
    /// Stable subscription key.
    pub feed_id: String,
    /// Original item identity.
    pub item_guid: String,
    /// Last known title.
    pub title: String,
    /// Publisher link, when supplied.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// Explicit bookmark.
    pub bookmark: bool,
    /// Explicit reading list entry.
    pub read_later: bool,
}

pub(crate) type Saves = BTreeMap<String, SavedItem>;

pub(crate) async fn saves(store: &impl LocalStore) -> Result<Saves> {
    serde_json::from_str(&store.meta("saved").await?.unwrap_or_else(|| "{}".into()))
        .map_err(|e| Error::malformed("saved references", e))
}

async fn persist_saves(store: &impl LocalStore, items: &Saves) -> Result<()> {
    let raw = serde_json::to_string(items).map_err(|e| Error::malformed("saved references", e))?;
    store.set_meta("saved", Some(&raw)).await
}

async fn reference(store: &impl LocalStore, st: &ItemState) -> Result<SavedItem> {
    let item = store.get_item(&st.item_id).await?.map(|row| row.item);
    Ok(SavedItem {
        feed_id: st.feed_id.clone(),
        item_guid: st.item_guid.clone(),
        title: item
            .as_ref()
            .map_or_else(|| st.item_guid.clone(), |i| i.title.clone()),
        link: item.and_then(|i| i.link),
        bookmark: st.is_bookmarked,
        read_later: false,
    })
}

fn saved_value(item: &SavedItem) -> Value {
    let mut v = json!(item);
    v["$type"] = json!(nsid::SAVED);
    v
}

pub(crate) async fn save_reason(
    store: &impl LocalStore,
    id: &str,
    bookmark: Option<bool>,
    later: Option<bool>,
    now: i64,
) -> Result<ItemState> {
    let mut items = saves(store).await?;
    let mut state = if let Some(st) = store.get_item_state(id).await? {
        st
    } else if let Some(s) = items.get(id) {
        ItemState::fresh(id.into(), s.feed_id.clone(), s.item_guid.clone(), now)
    } else {
        store
            .get_item(id)
            .await?
            .ok_or_else(|| Error::NotFound(id.into()))?
            .state
    };
    let mut entry = match items.get(id) {
        Some(s) => s.clone(),
        None => reference(store, &state).await?,
    };
    if let Some(b) = bookmark {
        entry.bookmark = b;
    }
    if let Some(b) = later {
        entry.read_later = b;
    }
    state.is_bookmarked = entry.bookmark;
    state.updated_at = now;
    // Carry only the reasons this device touched over a subsequent pull.
    // The other reason may have changed while this device was offline.
    let previous = store
        .list_pending_mutations()
        .await?
        .into_iter()
        .find(|p| p.collection == nsid::SAVED && p.rkey == id)
        .and_then(|p| p.payload)
        .unwrap_or(Value::Null);
    let mut v = saved_value(&entry);
    let changed_bookmark = bookmark.is_some() || previous["_bookmark"] == true;
    let changed_later = later.is_some() || previous["_later"] == true;
    v["_bookmark"] = json!(changed_bookmark);
    v["_later"] = json!(changed_later);
    v["_create"] = json!(changed_bookmark && entry.bookmark || changed_later && entry.read_later);
    if entry.bookmark || entry.read_later {
        items.insert(id.into(), entry);
    } else {
        items.remove(id);
    }
    store
        .queue_mutation(&PendingMutation {
            collection: nsid::SAVED.into(),
            rkey: id.into(),
            payload: Some(v),
            updated_at: now,
        })
        .await?;
    persist_saves(store, &items).await?;
    store.upsert_item_state(&state).await?;
    Ok(state)
}

/// Keep explicit creation intent through subsequent offline edits.
pub(crate) async fn queue_change(
    store: &impl LocalStore,
    mut change: PendingMutation,
) -> Result<()> {
    if let Some(v) = &mut change.payload
        && v["_create"] != true
        && store.list_pending_mutations().await?.iter().any(|p| {
            p.collection == change.collection
                && p.rkey == change.rkey
                && p.payload
                    .as_ref()
                    .is_some_and(|prev| prev["_create"] == true)
        })
    {
        v["_create"] = json!(true);
    }
    store.queue_mutation(&change).await
}

pub(crate) async fn cutoff(store: &impl LocalStore) -> Result<Option<i64>> {
    store
        .meta("cutoff")
        .await?
        .map(|s| s.parse().map_err(|e| Error::malformed("checkpoint", e)))
        .transpose()
}

fn timestamp(value: &Value, now: i64) -> Result<i64> {
    let raw = value["caughtUpThrough"].as_str().unwrap_or_default();
    let t = parse_rfc3339(raw)?;
    if t < 0 || t > now || format_rfc3339(t) != raw {
        return Err(Error::Protocol(
            "Invalid or future catch-up time. Check device clocks.".into(),
        ));
    }
    Ok(t)
}

fn checkpoint(t: i64) -> SpaceRecord {
    SpaceRecord {
        collection: nsid::CATCHUP.into(),
        rkey: nsid::MAIN_RKEY.into(),
        value: json!({"$type":nsid::CATCHUP,"caughtUpThrough":format_rfc3339(t)}),
    }
}

pub(crate) async fn advance(store: &impl LocalStore, t: i64, now: i64) -> Result<()> {
    if !(0..=now).contains(&t) {
        return Err(Error::malformed("checkpoint", "outside clock range"));
    }
    let previous = cutoff(store).await?;
    if previous.is_some_and(|old| old >= t) {
        return Ok(());
    }
    let mut rec = checkpoint(t);
    rec.value["_create"] = json!(previous.is_none());
    queue_change(
        store,
        PendingMutation {
            collection: rec.collection,
            rkey: rec.rkey,
            payload: Some(rec.value),
            updated_at: now,
        },
    )
    .await?;
    store.set_meta("cutoff", Some(&t.to_string())).await
}

type Key = (String, String);
type Records = BTreeMap<Key, Value>;

fn decode_save(id: &str, value: &Value) -> Result<SavedItem> {
    let s: SavedItem =
        serde_json::from_value(value.clone()).map_err(|e| Error::malformed("saved item", e))?;
    if (!s.bookmark && !s.read_later) || item_id_for(&s.feed_id, &s.item_guid) != id {
        return Err(Error::malformed("saved item", "invalid key or reasons"));
    }
    Ok(s)
}

async fn snapshot(transport: &dyn SpaceTransport, space: &SpaceRef, now: i64) -> Result<Records> {
    let mut map = Records::new();
    for r in transport.list_records(space).await? {
        if r.collection.is_empty()
            || r.rkey.is_empty()
            || !r.value.is_object()
            || r.value["$type"] != r.collection
        {
            return Err(Error::Protocol("Incomplete library record".into()));
        }
        match r.collection.as_str() {
            nsid::CATCHUP => {
                if r.rkey != nsid::MAIN_RKEY {
                    return Err(Error::Protocol("Unexpected checkpoint key".into()));
                }
                timestamp(&r.value, now)?;
            }
            nsid::FOLDER => {
                folder_from_record(&r.rkey, &r.value)?;
            }
            nsid::SUBSCRIPTION => {
                subscription_from_record(&r.rkey, &r.value)?;
            }
            nsid::SAVED => {
                decode_save(&r.rkey, &r.value)?;
            }
            _ => {}
        }
        if map.insert((r.collection, r.rkey), r.value).is_some() {
            return Err(Error::Protocol("Duplicate library record".into()));
        }
    }
    if !transport.library_exists().await? {
        return Err(Error::NotFound("Sough library space".into()));
    }
    Ok(map)
}

async fn reconcile_time(
    store: &impl LocalStore,
    transport: &dyn SpaceTransport,
    space: &SpaceRef,
    records: &Records,
    pending: Option<&PendingMutation>,
    summary: &mut SyncSummary,
) -> Result<()> {
    let key = (nsid::CATCHUP.into(), nsid::MAIN_RKEY.into());
    let now = summary.synced_at;
    let mut remote = records.get(&key).map(|v| timestamp(v, now)).transpose()?;
    let mut local = cutoff(store).await?;
    if let Some(v) = pending.and_then(|p| p.payload.as_ref()) {
        let requested = timestamp(v, now)?;
        if v["_create"] == true {
            if remote.is_none() {
                match transport.create_record(space, &checkpoint(requested)).await {
                    Ok(()) => {
                        summary.pushed += 1;
                        remote = Some(requested);
                    }
                    Err(err) => {
                        let fresh = snapshot(transport, space, now).await?;
                        remote = Some(timestamp(fresh.get(&key).ok_or(err)?, now)?);
                    }
                }
            }
            local = remote;
        } else if remote.is_some_and(|t| t < requested) {
            transport.put_record(space, &checkpoint(requested)).await?;
            summary.pushed += 1;
            local = Some(requested);
        } else if remote.is_none() {
            return Err(Error::Conflict(
                "Missing previously initialised checkpoint".into(),
            ));
        }
    }
    reset::require_running(store).await?;
    if let Some(t) = local.max(remote) {
        if t > now {
            return Err(Error::Protocol("Local checkpoint is in the future".into()));
        }
        store.set_meta("cutoff", Some(&t.to_string())).await?;
    }
    if let Some(p) = pending {
        clear(store, p).await?;
    }
    Ok(())
}

async fn clear(store: &impl LocalStore, p: &PendingMutation) -> Result<()> {
    store
        .clear_mutations(&[(p.collection.clone(), p.rkey.clone(), p.updated_at)])
        .await
}

// Convert legacy outbox entries before acknowledging them. A crash leaves either
// the original intent or its replacement in the durable outbox.
async fn migrate(store: &impl LocalStore, remote: &Records, now: i64) -> Result<()> {
    let pending = store.list_pending_mutations().await?;
    let mut bookmarks = BTreeMap::new();
    if store.meta("migrated").await?.is_none() {
        for ((c, k), v) in remote {
            if c == nsid::ITEM_STATE && v["isBookmarked"] == true {
                bookmarks.insert(k.clone(), item_state_from_record(k, v)?);
            }
        }
        for st in store.list_item_states().await? {
            if st.is_bookmarked {
                bookmarks.insert(st.item_id.clone(), st);
            }
        }
    }
    for p in &pending {
        if p.collection == nsid::ITEM_STATE
            && let Some(v) = &p.payload
        {
            bookmarks.insert(p.rkey.clone(), item_state_from_record(&p.rkey, v)?);
        }
    }
    for (id, st) in bookmarks {
        let key = (nsid::SAVED.to_owned(), id.clone());
        if !st.is_bookmarked
            || pending
                .iter()
                .any(|p| p.collection == nsid::SAVED && p.rkey == id)
        {
            continue;
        }
        let mut entry = if let Some(v) = remote.get(&key) {
            let mut s = decode_save(&id, v)?;
            if s.bookmark {
                continue;
            }
            s.bookmark = true;
            s
        } else {
            reference(store, &st).await?
        };
        entry.bookmark = true;
        let mut v = saved_value(&entry);
        v["_create"] = json!(true);
        v["_bookmark"] = json!(true);
        store
            .queue_mutation(&PendingMutation {
                collection: key.0,
                rkey: id,
                payload: Some(v),
                updated_at: now,
            })
            .await?;
    }
    store.set_meta("migrated", Some("1")).await?;
    for p in pending.iter().filter(|p| p.collection == nsid::ITEM_STATE) {
        clear(store, p).await?;
    }
    Ok(())
}

async fn detach_memberships(
    store: &impl LocalStore,
    remote: &Records,
    pending: &mut Vec<PendingMutation>,
    now: i64,
) -> Result<HashSet<String>> {
    // A second client may have joined another feed to this folder while we
    // were offline. Enqueue that detachment before acknowledging deletion.
    let deleted_folders: HashSet<_> = pending
        .iter()
        .filter(|p| p.collection == nsid::FOLDER && p.payload.is_none())
        .map(|p| p.rkey.clone())
        .collect();
    if !deleted_folders.is_empty() {
        for ((collection, id), v) in remote {
            if collection != nsid::SUBSCRIPTION
                || v["deleted"] == true
                || pending
                    .iter()
                    .any(|p| &p.collection == collection && &p.rkey == id)
            {
                continue;
            }
            let mut sub = subscription_from_record(id, v)?;
            let before = sub.folder_ids.len();
            sub.folder_ids.retain(|f| !deleted_folders.contains(f));
            if before != sub.folder_ids.len() {
                sub.updated_at = now;
                let change = PendingMutation {
                    collection: collection.clone(),
                    rkey: id.clone(),
                    updated_at: now,
                    payload: Some(subscription_to_record(&sub).value),
                };
                store.queue_mutation(&change).await?;
                pending.push(change);
            }
        }
    }
    Ok(deleted_folders)
}

fn merge_reasons(p: &mut PendingMutation, remote: Option<&Value>) {
    let Some(v) = &mut p.payload else {
        return;
    };
    for (marker, reason) in [("_bookmark", "bookmark"), ("_later", "readLater")] {
        if v[marker] != true {
            v[reason] = json!(remote.is_some_and(|r| r[reason] == true));
        }
    }
    if v["bookmark"] != true && v["readLater"] != true {
        p.payload = None;
    }
}

async fn flush(
    store: &impl LocalStore,
    transport: &dyn SpaceTransport,
    space: &SpaceRef,
    remote: &mut Records,
    summary: &mut SyncSummary,
) -> Result<()> {
    let mut pending = store.list_pending_mutations().await?;
    let deleted_folders =
        detach_memberships(store, remote, &mut pending, summary.synced_at).await?;
    let first = store.get_last_sync_at().await?.is_none();
    reset::require_running(store).await?;
    reconcile_time(
        store,
        transport,
        space,
        remote,
        pending.iter().find(|p| p.collection == nsid::CATCHUP),
        summary,
    )
    .await?;
    // Detach memberships before removing a folder, create folders before feeds.
    pending.sort_by_key(|p| match (p.collection.as_str(), p.payload.is_none()) {
        (nsid::FOLDER, false) => 0,
        (nsid::FOLDER, true) => 2,
        _ => 1,
    });
    for mut p in pending {
        reset::require_running(store).await?;
        let key = (p.collection.clone(), p.rkey.clone());
        if p.collection == nsid::SAVED {
            merge_reasons(&mut p, remote.get(&key));
        }
        let c = p.collection.as_str();
        if !matches!(
            c,
            nsid::SUBSCRIPTION | nsid::FOLDER | nsid::SAVED | nsid::QUEUE | nsid::PREFERENCES
        ) {
            continue;
        }
        let exists = remote.get(&key).is_some_and(|v| v["deleted"] != true);
        if let Some(v) = p.payload.as_ref().filter(|v| v["deleted"] != true) {
            if !(exists
                || v["_create"] == true
                || matches!(c, nsid::QUEUE | nsid::PREFERENCES)
                || first && v["deleted"] == false)
            {
                clear(store, &p).await?;
                continue;
            }
            let value = match c {
                nsid::SUBSCRIPTION => {
                    let mut sub = subscription_from_record(&p.rkey, v)?;
                    sub.folder_ids.retain(|id| {
                        !deleted_folders.contains(id)
                            && remote
                                .get(&(nsid::FOLDER.into(), id.clone()))
                                .is_some_and(|f| f["deleted"] != true)
                    });
                    subscription_to_record(&sub).value
                }
                nsid::FOLDER => folder_to_record(&folder_from_record(&p.rkey, v)?).value,
                nsid::SAVED => saved_value(&decode_save(&p.rkey, v)?),
                nsid::QUEUE => queue_to_record(&queue_from_record(v)?).value,
                _ => preferences_to_record(&preferences_from_record(v)?).value,
            };
            let rec = SpaceRecord {
                collection: key.0.clone(),
                rkey: key.1.clone(),
                value: value.clone(),
            };
            transport.put_record(space, &rec).await?;
            remote.insert(key, value);
            summary.pushed += 1;
        } else if (exists || p.payload.is_none() && remote.contains_key(&key))
            && matches!(c, nsid::FOLDER | nsid::SUBSCRIPTION | nsid::SAVED)
        {
            transport.delete_record(space, c, &p.rkey).await?;
            remote.remove(&key);
            summary.deleted += 1;
        }
        reset::require_running(store).await?;
        clear(store, &p).await?;
    }
    Ok(())
}

async fn apply(store: &impl LocalStore, records: &Records) -> Result<()> {
    let mut saved = Saves::new();
    let live = |c: &str, id: &str| {
        records
            .get(&(c.into(), id.into()))
            .is_some_and(|v| v["deleted"] != true)
    };
    for mut f in store.list_folders(false).await? {
        if !live(nsid::FOLDER, &f.id) {
            f.deleted = true;
            store.upsert_folder(&f).await?;
        }
    }
    for mut sub in store.list_subscriptions(false).await? {
        if !live(nsid::SUBSCRIPTION, &sub.id) {
            sub.deleted = true;
            store.upsert_subscription(&sub).await?;
        }
    }
    for ((c, k), v) in records {
        match c.as_str() {
            nsid::FOLDER => store.upsert_folder(&folder_from_record(k, v)?).await?,
            nsid::SUBSCRIPTION => {
                let mut sub = subscription_from_record(k, v)?;
                sub.folder_ids.retain(|id| live(nsid::FOLDER, id));
                if let Some(old) = store.get_subscription(k).await? {
                    if old.last_fetched_at.is_some() && old.feed_url == sub.feed_url {
                        sub.title = old.title;
                        sub.artwork_url = old.artwork_url;
                        sub.site_url = old.site_url;
                    }
                    sub.etag = old.etag;
                    sub.last_modified = old.last_modified;
                    sub.last_fetched_at = old.last_fetched_at;
                    sub.description = old.description;
                }
                store.upsert_subscription(&sub).await?;
            }
            nsid::SAVED => {
                saved.insert(k.clone(), decode_save(k, v)?);
            }
            nsid::QUEUE if k == nsid::MAIN_RKEY => store.save_queue(&queue_from_record(v)?).await?,
            nsid::PREFERENCES if k == nsid::MAIN_RKEY => {
                store.save_preferences(&preferences_from_record(v)?).await?;
            }
            _ => {}
        }
    }
    for (id, s) in saves(store).await?.into_iter().chain(saved.clone()) {
        let mut st = store
            .get_item_state(&id)
            .await?
            .unwrap_or_else(|| ItemState::fresh(id.clone(), s.feed_id, s.item_guid, 0));
        let bookmark = saved.get(&id).is_some_and(|s| s.bookmark);
        if st.is_bookmarked != bookmark {
            st.is_bookmarked = bookmark;
            store.upsert_item_state(&st).await?;
        }
    }
    persist_saves(store, &saved).await
}

/// Only explicit local intent can write records. Absence in a complete, bound
/// snapshot wins over cached copies and offline edits.
pub async fn run_sync<S: LocalStore, C: Clock>(
    store: &S,
    transport: &dyn SpaceTransport,
    clock: &C,
) -> Result<SyncSummary> {
    reset::require_running(store).await?;
    let expected = SpaceRef::personal_library(transport.did());
    if let Some(bound) = store.get_space_uri().await? {
        if bound != expected.as_str() || !transport.library_exists().await? {
            return Err(Error::Conflict(
                "Missing or different personal library".into(),
            ));
        }
    } else {
        let space = transport.ensure_library_space().await?;
        if space.as_str() != expected.as_str() {
            return Err(Error::Protocol("Unexpected library".into()));
        }
        store.set_space_uri(Some(space.as_str())).await?;
    }
    let now = clock.now_secs();
    let mut records = snapshot(transport, &expected, now).await?;
    if records.is_empty()
        && (store.meta("repo-established").await?.is_some()
            || store.list_pending_mutations().await?.iter().any(|p| {
                p.payload.is_none()
                    || p.collection == nsid::SAVED
                        && p.payload.as_ref().is_some_and(|v| v["_create"] != true)
            })
            || store.get_last_sync_at().await?.is_some() && store.meta("migrated").await?.is_none())
        && !transport.library_repo_exists().await?
    {
        return Err(Error::Conflict(
            "Missing personal library repo. Retrying is safe.".into(),
        ));
    }
    let mut summary = SyncSummary {
        synced_at: now,
        pulled: u32::try_from(records.len()).unwrap_or(u32::MAX),
        ..Default::default()
    };
    reset::require_running(store).await?;
    migrate(store, &records, now).await?;
    flush(store, transport, &expected, &mut records, &mut summary).await?;
    if !records.is_empty() || summary.pushed > 0 || summary.deleted > 0 {
        store.set_meta("repo-established", Some("1")).await?;
    }
    reset::require_running(store).await?;
    apply(store, &records).await?;
    store.set_last_sync_at(Some(now)).await?;
    Ok(summary)
}

/// Dry-run plan grouped by collection. Only the disposable integration test
/// executes this plan. Production needs a server-side legacy write barrier.
#[derive(Default, Debug)]
pub struct CleanupInventory {
    /// Candidate record keys, never entire collections.
    pub candidates: BTreeMap<String, Vec<String>>,
    /// Legacy bookmarks without a verified replacement in this snapshot.
    pub blocked_bookmarks: Vec<String>,
}

/// Reads a complete snapshot without creating a space or mutating any record.
pub async fn cleanup_inventory(
    transport: &dyn SpaceTransport,
    now: i64,
) -> Result<CleanupInventory> {
    let space = SpaceRef::personal_library(transport.did());
    let map = snapshot(transport, &space, now).await?;
    let mut plan = CleanupInventory::default();
    for ((collection, id), value) in &map {
        match collection.as_str() {
            nsid::ITEM_STATE => {
                let state = item_state_from_record(id, value)?;
                if !value["isBookmarked"].is_boolean() {
                    return Err(Error::malformed("legacy bookmark", "missing flag"));
                }
                if state.is_bookmarked {
                    let key = (
                        nsid::SAVED.to_owned(),
                        item_id_for(&state.feed_id, &state.item_guid),
                    );
                    if !map.get(&key).is_some_and(|s| {
                        s["bookmark"] == true
                            && s["feedId"] == state.feed_id
                            && s["itemGuid"] == state.item_guid
                    }) {
                        plan.blocked_bookmarks.push(id.clone());
                        continue;
                    }
                }
            }
            nsid::SUBSCRIPTION | nsid::FOLDER if value["deleted"] == true => {}
            _ => continue,
        }
        plan.candidates
            .entry(collection.clone())
            .or_default()
            .push(id.clone());
    }
    Ok(plan)
}

#[cfg(test)]
mod tests;
