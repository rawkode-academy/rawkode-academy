//! Lexicon serialisation and deterministic LWW sync against an ATProto personal space.

use std::collections::{BTreeMap, HashSet};

use serde_json::{Value, json};

use crate::model::{
    FeedKind, Folder, ItemState, PlaybackQueue, QueueEntry, SpaceRecord, Subscription, SyncSummary,
    UserPreferences, canonicalize_feed_url, feed_id_for_url, format_rfc3339, item_id_for,
    parse_rfc3339,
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
            "deleted": folder.deleted,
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
    map.insert("deleted".into(), json!(sub.deleted));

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

/// Encodes an [`ItemState`] as an `academy.rawkode.sough.itemState` lexicon record.
#[must_use]
pub fn item_state_to_record(state: &ItemState) -> SpaceRecord {
    let mut map = serde_json::Map::new();
    map.insert("$type".into(), json!(nsid::ITEM_STATE));
    map.insert("feedId".into(), json!(state.feed_id));
    map.insert("itemGuid".into(), json!(state.item_guid));
    map.insert("isRead".into(), json!(state.is_read));
    map.insert("isPlayed".into(), json!(state.is_played));
    map.insert("isBookmarked".into(), json!(state.is_bookmarked));
    map.insert("positionMs".into(), json!(state.position_ms));
    if let Some(dur) = state.duration_ms {
        map.insert("durationMs".into(), json!(dur));
    }
    map.insert("updatedAt".into(), json!(format_rfc3339(state.updated_at)));
    SpaceRecord {
        collection: nsid::ITEM_STATE.to_owned(),
        rkey: state.item_id.clone(),
        value: Value::Object(map),
    }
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

struct PullOutcome {
    remote_keys: HashSet<(String, String)>,
    local_folders: BTreeMap<String, Folder>,
    local_subs: BTreeMap<String, Subscription>,
    local_states: BTreeMap<String, ItemState>,
    pulled: u32,
    conflicts_resolved: u32,
}

/// Bidirectional LWW + outbox sync between `store` and `transport`.
pub async fn run_sync<S: LocalStore, C: Clock>(
    store: &S,
    transport: &dyn SpaceTransport,
    clock: &C,
) -> Result<SyncSummary> {
    let space = transport.ensure_library_space().await?;
    store.set_space_uri(Some(space.as_str())).await?;

    let remote_records = transport.list_records(&space).await?;
    let pull = apply_remote_records(store, &remote_records).await?;
    let to_push = collect_records_to_push(store, &pull).await?;
    let (pushed, deleted, flushed) = flush_records_to_push(transport, &space, to_push).await?;

    if !flushed.is_empty() {
        store.clear_mutations(&flushed).await?;
    }
    let synced_at = clock.now_secs();
    store.set_last_sync_at(Some(synced_at)).await?;

    Ok(SyncSummary {
        pulled: pull.pulled,
        pushed,
        deleted,
        conflicts_resolved: pull.conflicts_resolved,
        synced_at,
    })
}

struct PullState {
    remote_keys: HashSet<(String, String)>,
    local_folders: BTreeMap<String, Folder>,
    local_subs: BTreeMap<String, Subscription>,
    local_states: BTreeMap<String, ItemState>,
    local_queue: PlaybackQueue,
    local_prefs: UserPreferences,
    pulled: u32,
    conflicts_resolved: u32,
}

impl PullState {
    async fn apply_record<S: LocalStore>(&mut self, store: &S, rec: &SpaceRecord) -> Result<()> {
        self.remote_keys
            .insert((rec.collection.clone(), rec.rkey.clone()));
        match rec.collection.as_str() {
            nsid::FOLDER => {
                if let Ok(remote) = folder_from_record(&rec.rkey, &rec.value)
                    && should_take_folder(
                        self.local_folders.get(&remote.id),
                        &remote,
                        &mut self.conflicts_resolved,
                    )
                {
                    store.upsert_folder(&remote).await?;
                    self.local_folders.insert(remote.id.clone(), remote);
                    self.pulled = self.pulled.saturating_add(1);
                }
            }
            nsid::SUBSCRIPTION => {
                if let Ok(mut remote) = subscription_from_record(&rec.rkey, &rec.value) {
                    let existing = self.local_subs.get(&remote.id).cloned();
                    if should_take_subscription(
                        existing.as_ref(),
                        &remote,
                        &mut self.conflicts_resolved,
                    ) {
                        if let Some(local) = existing {
                            remote.description = local.description;
                            remote.etag = local.etag;
                            remote.last_modified = local.last_modified;
                            remote.last_fetched_at = local.last_fetched_at;
                        }
                        store.upsert_subscription(&remote).await?;
                        self.local_subs.insert(remote.id.clone(), remote);
                        self.pulled = self.pulled.saturating_add(1);
                    }
                }
            }
            nsid::ITEM_STATE => {
                if let Ok(remote) = item_state_from_record(&rec.rkey, &rec.value) {
                    let merged = match self.local_states.get(&remote.item_id) {
                        None => Some(remote),
                        Some(local) => {
                            merge_item_state(local, &remote, &mut self.conflicts_resolved)
                        }
                    };
                    if let Some(winner) = merged {
                        store.upsert_item_state(&winner).await?;
                        self.local_states.insert(winner.item_id.clone(), winner);
                        self.pulled = self.pulled.saturating_add(1);
                    }
                }
            }
            nsid::QUEUE => {
                if let Ok(remote) = queue_from_record(&rec.value)
                    && remote.updated_at > self.local_queue.updated_at
                {
                    if self.local_queue.updated_at > 0 && self.local_queue != remote {
                        self.conflicts_resolved = self.conflicts_resolved.saturating_add(1);
                    }
                    store.save_queue(&remote).await?;
                    self.local_queue = remote;
                    self.pulled = self.pulled.saturating_add(1);
                }
            }
            nsid::PREFERENCES => {
                if let Ok(remote) = preferences_from_record(&rec.value)
                    && remote.updated_at > self.local_prefs.updated_at
                {
                    if self.local_prefs.updated_at > 0 && self.local_prefs != remote {
                        self.conflicts_resolved = self.conflicts_resolved.saturating_add(1);
                    }
                    store.save_preferences(&remote).await?;
                    self.local_prefs = remote;
                    self.pulled = self.pulled.saturating_add(1);
                }
            }
            _ => {}
        }
        Ok(())
    }
}

async fn apply_remote_records<S: LocalStore>(
    store: &S,
    remote_records: &[SpaceRecord],
) -> Result<PullOutcome> {
    let mut state = PullState {
        remote_keys: HashSet::new(),
        local_folders: store
            .list_folders(true)
            .await?
            .into_iter()
            .map(|f| (f.id.clone(), f))
            .collect(),
        local_subs: store
            .list_subscriptions(true)
            .await?
            .into_iter()
            .map(|s| (s.id.clone(), s))
            .collect(),
        local_states: store
            .list_item_states()
            .await?
            .into_iter()
            .map(|st| (st.item_id.clone(), st))
            .collect(),
        local_queue: store.get_queue().await?,
        local_prefs: store.get_preferences().await?,
        pulled: 0,
        conflicts_resolved: 0,
    };

    for rec in remote_records {
        state.apply_record(store, rec).await?;
    }

    Ok(PullOutcome {
        remote_keys: state.remote_keys,
        local_folders: state.local_folders,
        local_subs: state.local_subs,
        local_states: state.local_states,
        pulled: state.pulled,
        conflicts_resolved: state.conflicts_resolved,
    })
}

fn should_take_folder(local: Option<&Folder>, remote: &Folder, conflicts: &mut u32) -> bool {
    let Some(local) = local else {
        return true;
    };
    if remote.updated_at > local.updated_at {
        if local.updated_at > 0 && local != remote {
            *conflicts = conflicts.saturating_add(1);
        }
        true
    } else if remote.updated_at == local.updated_at && remote.deleted && !local.deleted {
        *conflicts = conflicts.saturating_add(1);
        true
    } else {
        false
    }
}

fn should_take_subscription(
    local: Option<&Subscription>,
    remote: &Subscription,
    conflicts: &mut u32,
) -> bool {
    let Some(local) = local else {
        return true;
    };
    if remote.updated_at > local.updated_at {
        if local != remote {
            *conflicts = conflicts.saturating_add(1);
        }
        true
    } else if remote.updated_at == local.updated_at && remote.deleted && !local.deleted {
        *conflicts = conflicts.saturating_add(1);
        true
    } else {
        false
    }
}

async fn collect_records_to_push<S: LocalStore>(
    store: &S,
    pull: &PullOutcome,
) -> Result<BTreeMap<(String, String), (Option<SpaceRecord>, i64)>> {
    // Build unified push map: pending outbox mutations PLUS any local-first records
    // not yet present on the remote space (so signing in after local usage syncs everything).
    let mut to_push: BTreeMap<(String, String), (Option<SpaceRecord>, i64)> = BTreeMap::new();
    for folder in pull.local_folders.values() {
        let key = (nsid::FOLDER.to_owned(), folder.id.clone());
        if !pull.remote_keys.contains(&key) {
            to_push.insert(key, (Some(folder_to_record(folder)), folder.updated_at));
        }
    }
    for sub in pull.local_subs.values() {
        let key = (nsid::SUBSCRIPTION.to_owned(), sub.id.clone());
        if !pull.remote_keys.contains(&key) {
            to_push.insert(key, (Some(subscription_to_record(sub)), sub.updated_at));
        }
    }
    for st in pull.local_states.values() {
        let key = (nsid::ITEM_STATE.to_owned(), st.item_id.clone());
        if !pull.remote_keys.contains(&key) {
            to_push.insert(key, (Some(item_state_to_record(st)), st.updated_at));
        }
    }
    let current_queue = store.get_queue().await?;
    if !current_queue.entries.is_empty()
        && !pull
            .remote_keys
            .contains(&(nsid::QUEUE.to_owned(), nsid::MAIN_RKEY.to_owned()))
    {
        to_push.insert(
            (nsid::QUEUE.to_owned(), nsid::MAIN_RKEY.to_owned()),
            (
                Some(queue_to_record(&current_queue)),
                current_queue.updated_at,
            ),
        );
    }
    let current_prefs = store.get_preferences().await?;
    if current_prefs.updated_at > 0
        && !pull
            .remote_keys
            .contains(&(nsid::PREFERENCES.to_owned(), nsid::MAIN_RKEY.to_owned()))
    {
        to_push.insert(
            (nsid::PREFERENCES.to_owned(), nsid::MAIN_RKEY.to_owned()),
            (
                Some(preferences_to_record(&current_prefs)),
                current_prefs.updated_at,
            ),
        );
    }

    let pending = store.list_pending_mutations().await?;
    for mut_item in &pending {
        let key = (mut_item.collection.clone(), mut_item.rkey.clone());
        let rec = mut_item.payload.as_ref().map(|v| SpaceRecord {
            collection: mut_item.collection.clone(),
            rkey: mut_item.rkey.clone(),
            value: v.clone(),
        });
        to_push.insert(key, (rec, mut_item.updated_at));
    }
    Ok(to_push)
}

async fn flush_records_to_push(
    transport: &dyn SpaceTransport,
    space: &crate::model::SpaceRef,
    to_push: BTreeMap<(String, String), (Option<SpaceRecord>, i64)>,
) -> Result<(u32, u32, Vec<(String, String, i64)>)> {
    let mut pushed = 0u32;
    let mut deleted = 0u32;
    let mut flushed = Vec::new();
    for ((collection, rkey), (maybe_rec, ts)) in to_push {
        if let Some(rec) = maybe_rec {
            transport.put_record(space, &rec).await?;
            if rec.value.get("deleted").and_then(Value::as_bool) == Some(true) {
                deleted = deleted.saturating_add(1);
            } else {
                pushed = pushed.saturating_add(1);
            }
        } else {
            transport.delete_record(space, &collection, &rkey).await?;
            deleted = deleted.saturating_add(1);
        }
        flushed.push((collection, rkey, ts));
    }
    Ok((pushed, deleted, flushed))
}

fn merge_item_state(
    local: &ItemState,
    remote: &ItemState,
    conflicts_resolved: &mut u32,
) -> Option<ItemState> {
    if remote.updated_at > local.updated_at {
        if local != remote && local.updated_at > 0 {
            *conflicts_resolved = conflicts_resolved.saturating_add(1);
        }
        return Some(remote.clone());
    }
    if remote.updated_at == local.updated_at && remote != local {
        *conflicts_resolved = conflicts_resolved.saturating_add(1);
        return Some(ItemState {
            item_id: local.item_id.clone(),
            feed_id: local.feed_id.clone(),
            item_guid: local.item_guid.clone(),
            is_read: local.is_read || remote.is_read,
            is_played: local.is_played || remote.is_played,
            is_bookmarked: local.is_bookmarked || remote.is_bookmarked,
            position_ms: local.position_ms.max(remote.position_ms),
            duration_ms: local.duration_ms.or(remote.duration_ms),
            updated_at: local.updated_at,
        });
    }
    None
}
