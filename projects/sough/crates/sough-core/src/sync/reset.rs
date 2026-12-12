//! Explicit, one-way recovery. Never reconcile the empty or partial remote
//! snapshot into this device, even on a later launch.
use super::{
    Records, Saves, checkpoint, cutoff, folder_to_record, persist_saves, preferences_to_record,
    queue_to_record, reference, saved_value, saves, subscription_to_record, timestamp,
};
use crate::model::{SpaceRecord, SpaceRef};
use crate::ports::{LocalStore, SpaceTransport};
use crate::{Error, Result, nsid};

const STATE: &str = "remote-reset";
const CLEARING: &str = "clearing";
const CLEARED: &str = "cleared";
const REBUILDING: &str = "rebuilding";

pub(crate) async fn state(store: &impl LocalStore) -> Result<Option<String>> {
    store.meta(STATE).await
}

fn managed(collection: &str) -> bool {
    matches!(
        collection,
        nsid::SUBSCRIPTION
            | nsid::FOLDER
            | nsid::ITEM_STATE
            | nsid::SAVED
            | nsid::CATCHUP
            | nsid::QUEUE
            | nsid::PREFERENCES
    )
}

async fn target(
    store: &impl LocalStore,
    pds: &dyn SpaceTransport,
    confirmed_did: &str,
) -> Result<SpaceRef> {
    let expected = SpaceRef::personal_library(pds.did());
    if confirmed_did.is_empty()
        || confirmed_did != pds.did()
        || store
            .get_space_uri()
            .await?
            .is_some_and(|uri| uri != expected.as_str())
    {
        return Err(Error::Conflict(
            "The signed-in account does not match the selected library.".into(),
        ));
    }
    Ok(expected)
}

// A failed sync may have left invalid values. Only the collection and record
// key matter for removal. Ignore all foreign collections, including policy.
async fn inventory(pds: &dyn SpaceTransport, space: &SpaceRef) -> Result<Records> {
    if !pds.library_exists().await? {
        return Err(Error::NotFound("Sough library space".into()));
    }
    let mut records = Records::new();
    for r in pds.list_records(space).await? {
        if r.collection.is_empty() || r.rkey.is_empty() {
            return Err(Error::Protocol("Incomplete record listing".into()));
        }
        if managed(&r.collection) && records.insert((r.collection, r.rkey), r.value).is_some() {
            return Err(Error::Protocol("Duplicate record in Sough library".into()));
        }
    }
    Ok(records)
}

pub(super) async fn require_running(store: &impl LocalStore) -> Result<()> {
    if state(store).await?.is_some() {
        return Err(Error::Conflict(
            "Sync is paused. Finish remote recovery in Settings.".into(),
        ));
    }
    Ok(())
}

pub(crate) async fn begin_clear(
    store: &impl LocalStore,
    pds: &dyn SpaceTransport,
    did: &str,
) -> Result<()> {
    let space = target(store, pds, did).await?;
    store.set_space_uri(Some(space.as_str())).await?;
    // Commit the interlock before any network operations. Neither errors nor
    // sign-out release it. Retrying always starts from a fresh full listing.
    store.set_meta(STATE, Some(CLEARING)).await
}

pub(crate) async fn clear(
    store: &impl LocalStore,
    pds: &dyn SpaceTransport,
    did: &str,
) -> Result<()> {
    let space = target(store, pds, did).await?;
    if state(store).await?.as_deref() != Some(CLEARING) {
        return Err(Error::Conflict("Remote clear was not requested".into()));
    }
    let records = inventory(pds, &space).await?;
    for (collection, id) in records.keys() {
        pds.delete_record(&space, collection, id).await?;
    }
    if !inventory(pds, &space).await?.is_empty() {
        return Err(Error::Conflict(
            "New remote records appeared. Pause other devices and retry clearing.".into(),
        ));
    }
    store.set_meta(STATE, Some(CLEARED)).await
}

async fn local_snapshot(store: &impl LocalStore, now: i64) -> Result<(Records, Saves)> {
    let mut records = Records::new();
    let mut add = |r: SpaceRecord| {
        records.insert((r.collection, r.rkey), r.value);
    };
    for f in store.list_folders(false).await? {
        add(folder_to_record(&f));
    }
    for sub in store.list_subscriptions(false).await? {
        add(subscription_to_record(&sub));
    }
    add(queue_to_record(&store.get_queue().await?));
    add(preferences_to_record(&store.get_preferences().await?));
    if let Some(t) = cutoff(store).await? {
        let r = checkpoint(t);
        timestamp(&r.value, now)?;
        add(r);
    }
    let mut saved = saves(store).await?;
    // Recovery can precede the first successful migration on this device.
    if store.meta("migrated").await?.is_none() {
        for st in store.list_item_states().await? {
            if st.is_bookmarked && !saved.contains_key(&st.item_id) {
                saved.insert(st.item_id.clone(), reference(store, &st).await?);
            }
        }
    }
    for (id, entry) in &saved {
        add(SpaceRecord {
            collection: nsid::SAVED.into(),
            rkey: id.clone(),
            value: saved_value(entry),
        });
    }
    Ok((records, saved))
}

pub(crate) async fn rebuild(
    store: &impl LocalStore,
    pds: &dyn SpaceTransport,
    did: &str,
    now: i64,
) -> Result<()> {
    let space = target(store, pds, did).await?;
    let phase = state(store).await?;
    if !matches!(phase.as_deref(), Some(CLEARED | REBUILDING)) {
        return Err(Error::Conflict("Clear remote Sough records first.".into()));
    }
    let (local, saved) = local_snapshot(store, now).await?;
    let remote = inventory(pds, &space).await?;
    // Resume a partial upload only if every remote value still agrees. Never
    // overwrite changes from another device, or silently repeat a purge.
    if (phase.as_deref() == Some(CLEARED) && !remote.is_empty())
        || remote
            .iter()
            .any(|(key, value)| local.get(key) != Some(value))
    {
        return Err(Error::Conflict("Remote records differ. Sync remains paused. Check other devices before clearing again.".into()));
    }
    store.set_meta(STATE, Some(REBUILDING)).await?;
    for (key, value) in &local {
        if !remote.contains_key(key) {
            pds.create_record(
                &space,
                &SpaceRecord {
                    collection: key.0.clone(),
                    rkey: key.1.clone(),
                    value: value.clone(),
                },
            )
            .await?;
        }
    }
    if inventory(pds, &space).await? != local {
        return Err(Error::Conflict(
            "Remote verification failed. Sync remains paused.".into(),
        ));
    }

    // Only the verified replacement supersedes the old outbox. The engine
    // holds the same lock used by all durable mutations throughout this call.
    let flushed = store
        .list_pending_mutations()
        .await?
        .into_iter()
        .filter(|p| managed(&p.collection))
        .map(|p| (p.collection, p.rkey, p.updated_at))
        .collect::<Vec<_>>();
    persist_saves(store, &saved).await?;
    store.set_meta("migrated", Some("1")).await?;
    store.set_meta("repo-established", Some("1")).await?;
    store.clear_mutations(&flushed).await?;
    store.set_last_sync_at(Some(now)).await?;
    store.set_meta(STATE, None).await
}
