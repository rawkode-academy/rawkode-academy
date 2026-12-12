use super::*;
use crate::SoughEngine;
use crate::ports::memory::{FixedClock, MemoryFeedFetcher, MemorySpaceTransport, MemoryStore};
use std::sync::Arc;

struct Faults {
    inner: MemorySpaceTransport,
    fail_delete: bool,
    fail_create: bool,
    pause_listing: std::sync::atomic::AtomicBool,
    listing: tokio::sync::Notify,
    resume: tokio::sync::Notify,
    fail_put: bool,
    competing_time: Option<i64>,
}

impl Faults {
    fn new() -> Self {
        Self {
            inner: MemorySpaceTransport::new("did:plc:alice"),
            fail_delete: false,
            fail_create: false,
            pause_listing: std::sync::atomic::AtomicBool::new(false),
            listing: tokio::sync::Notify::new(),
            resume: tokio::sync::Notify::new(),
            fail_put: false,
            competing_time: None,
        }
    }
}

#[async_trait::async_trait]
impl SpaceTransport for Faults {
    fn did(&self) -> &str {
        self.inner.did()
    }
    async fn library_exists(&self) -> Result<bool> {
        self.inner.library_exists().await
    }
    async fn ensure_library_space(&self) -> Result<SpaceRef> {
        self.inner.ensure_library_space().await
    }
    async fn list_records(&self, space: &SpaceRef) -> Result<Vec<SpaceRecord>> {
        if self
            .pause_listing
            .swap(false, std::sync::atomic::Ordering::SeqCst)
        {
            self.listing.notify_one();
            self.resume.notified().await;
        }
        self.inner.list_records(space).await
    }
    async fn create_record(&self, space: &SpaceRef, r: &SpaceRecord) -> Result<()> {
        if self.fail_create && r.collection == nsid::QUEUE {
            return Err(Error::Protocol("interrupted".into()));
        }
        if let Some(winner) = self.competing_time {
            self.inner.create_record(space, &checkpoint(winner)).await?;
        }
        self.inner.create_record(space, r).await
    }
    async fn put_record(&self, space: &SpaceRef, r: &SpaceRecord) -> Result<()> {
        if self.fail_put {
            return Err(Error::NotAuthorized("expired".into()));
        }
        self.inner.put_record(space, r).await
    }
    async fn delete_record(&self, space: &SpaceRef, c: &str, id: &str) -> Result<()> {
        if self.fail_delete {
            return Err(Error::NotFound("ambiguous 404".into()));
        }
        self.inner.delete_record(space, c, id).await
    }
}

#[tokio::test]
async fn fixed_key_winner_is_authoritative_even_when_earlier() {
    let store = MemoryStore::new();
    let mut pds = Faults::new();
    let clock = FixedClock::new(1000);
    run_sync(&store, &pds, &clock).await.unwrap();
    assert_eq!(cutoff(&store).await.unwrap(), None);
    advance(&store, 950, 1000).await.unwrap();
    pds.competing_time = Some(400);
    assert_eq!(run_sync(&store, &pds, &clock).await.unwrap().pushed, 0);
    assert_eq!(cutoff(&store).await.unwrap(), Some(400));
    let space = pds.ensure_library_space().await.unwrap();
    for invalid in [
        "1970-01-01T00:20:00Z",
        "1970-02-30T01:00:00Z",
        "1970-01-01T00:04:00+02:00",
        "broken",
    ] {
        let mut r = checkpoint(200);
        r.value["caughtUpThrough"] = json!(invalid);
        pds.put_record(&space, &r).await.unwrap();
        assert!(run_sync(&store, &pds, &clock).await.is_err());
        assert_eq!(cutoff(&store).await.unwrap(), Some(400));
    }
}

#[tokio::test]
async fn deletes_require_bound_complete_snapshot_or_acknowledgement() {
    let store = MemoryStore::new();
    let mut pds = Faults::new();
    let clock = FixedClock::new(1000);
    let space = pds.ensure_library_space().await.unwrap();
    let record = SpaceRecord {
        collection: nsid::FOLDER.into(),
        rkey: "d_folder".into(),
        value: json!({"$type":nsid::FOLDER,"name":"Folder"}),
    };
    pds.put_record(&space, &record).await.unwrap();
    run_sync(&store, &pds, &clock).await.unwrap();
    store
        .queue_mutation(&PendingMutation {
            collection: record.collection.clone(),
            rkey: record.rkey.clone(),
            payload: None,
            updated_at: 1000,
        })
        .await
        .unwrap();
    pds.fail_delete = true;
    assert!(run_sync(&store, &pds, &clock).await.is_err());
    for did in ["did:plc:bob", "did:plc:alice"] {
        let other = MemorySpaceTransport::new(did);
        assert!(run_sync(&store, &other, &clock).await.is_err());
        assert_eq!(store.list_pending_mutations().await.unwrap().len(), 1);
    }
    pds.inner
        .delete_record(&space, &record.collection, &record.rkey)
        .await
        .unwrap();
    assert_eq!(run_sync(&store, &pds, &clock).await.unwrap().deleted, 0);
    assert_eq!(store.list_pending_mutations().await.unwrap().len(), 0);
}

#[tokio::test]
async fn interrupted_bookmark_migration_retries_without_overwriting_resume() {
    let store = MemoryStore::new();
    let mut pds = Faults::new();
    let clock = FixedClock::new(1000);
    let id = item_id_for("f_1", "g");
    let mut state = ItemState::fresh(id.clone(), "f_1".into(), "g".into(), 10);
    state.position_ms = 60000;
    store.upsert_item_state(&state).await.unwrap();
    let space = pds.ensure_library_space().await.unwrap();
    pds.put_record(&space,&SpaceRecord{collection:nsid::ITEM_STATE.into(),rkey:id.clone(),value:json!({"$type":nsid::ITEM_STATE,"feedId":"f_1","itemGuid":"g","isBookmarked":true,"positionMs":4321})}).await.unwrap();
    pds.fail_put = true;
    assert!(run_sync(&store, &pds, &clock).await.is_err());
    assert_eq!(
        store.list_pending_mutations().await.unwrap()[0].collection,
        nsid::SAVED
    );
    pds.fail_put = false;
    assert_eq!(run_sync(&store, &pds, &clock).await.unwrap().pushed, 1);
    assert_eq!(run_sync(&store, &pds, &clock).await.unwrap().pushed, 0);
    assert_eq!(
        store
            .get_item_state(&id)
            .await
            .unwrap()
            .unwrap()
            .position_ms,
        60000
    );
    assert!(saves(&store).await.unwrap()[&id].bookmark);
}

#[tokio::test]
async fn deleting_a_folder_detaches_feeds_added_while_offline() {
    let net = Arc::new(MemorySpaceTransport::new("did:plc:alice"));
    let fetch = Arc::new(MemoryFeedFetcher::new());
    let url = "https://example.org/news";
    fetch
        .register(
            url,
            b"<rss><channel><title>News</title></channel></rss>".to_vec(),
        )
        .await;
    let device = || {
        SoughEngine::new(
            Arc::new(MemoryStore::new()),
            fetch.clone(),
            FixedClock::new(1000),
        )
    };
    let a = device();
    let b = device();
    a.set_transport(Some(net.clone())).await;
    b.set_transport(Some(net.clone())).await;
    let f = a.upsert_folder("news", None).await.unwrap();
    a.sync_space().await.unwrap();
    b.sync_space().await.unwrap();
    a.delete_folder(&f.id).await.unwrap();
    b.subscribe_feed(url, vec![f.id]).await.unwrap();
    b.sync_space().await.unwrap();
    assert_eq!(a.sync_space().await.unwrap().deleted, 1);
    b.sync_space().await.unwrap();
    assert_eq!(b.list_folders().await.unwrap().len(), 0);
    assert_eq!(b.list_subscriptions().await.unwrap()[0].folder_ids.len(), 0);
    let space = net.ensure_library_space().await.unwrap();
    let records = net.list_records(&space).await.unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].value["folderIds"], json!([]));
}

#[tokio::test]
async fn stale_removal_preserves_the_other_devices_read_later() {
    let net = MemorySpaceTransport::new("did:plc:alice");
    let clock = FixedClock::new(1000);
    let a = MemoryStore::new();
    let b = MemoryStore::new();
    let id = item_id_for("f_1", "old");
    a.upsert_item_state(&ItemState::fresh(
        id.clone(),
        "f_1".into(),
        "old".into(),
        100,
    ))
    .await
    .unwrap();
    save_reason(&a, &id, Some(true), None, 100).await.unwrap();
    run_sync(&a, &net, &clock).await.unwrap();
    run_sync(&b, &net, &clock).await.unwrap();
    save_reason(&b, &id, None, Some(true), 101).await.unwrap();
    run_sync(&b, &net, &clock).await.unwrap();
    save_reason(&a, &id, Some(false), None, 102).await.unwrap();
    run_sync(&a, &net, &clock).await.unwrap();
    let saved = saves(&a).await.unwrap();
    assert!(!saved[&id].bookmark);
    assert!(saved[&id].read_later);
    save_reason(&a, &id, None, Some(false), 103).await.unwrap();
    assert_eq!(run_sync(&a, &net, &clock).await.unwrap().deleted, 1);
    run_sync(&b, &net, &clock).await.unwrap();
    assert_eq!(saves(&b).await.unwrap().len(), 0);
}

#[tokio::test]
async fn reset_retries_only_own_records_and_rejects_unexpected_changes() {
    let store = MemoryStore::new();
    let mut net = Faults::new();
    let space = net.ensure_library_space().await.unwrap();
    let other = SpaceRecord {
        collection: "example.other.data".into(),
        rkey: "main".into(),
        value: json!({"$type":"example.other.data"}),
    };
    net.put_record(&space, &other).await.unwrap();
    net.put_record(&space, &checkpoint(1)).await.unwrap();
    assert!(
        reset::begin_clear(&store, &net, "did:plc:bob")
            .await
            .is_err()
    );
    assert_eq!(reset::state(&store).await.unwrap(), None);
    assert!(reset::rebuild(&store, &net, net.did(), 500).await.is_err());
    reset::begin_clear(&store, &net, net.did()).await.unwrap();
    net.fail_delete = true;
    assert!(reset::clear(&store, &net, net.did()).await.is_err());
    let clock = FixedClock::new(500);
    assert!(run_sync(&store, &net, &clock).await.is_err());
    net.fail_delete = false;
    reset::clear(&store, &net, net.did()).await.unwrap();
    assert_eq!(net.list_records(&space).await.unwrap(), vec![other.clone()]);
    net.fail_create = true;
    assert!(reset::rebuild(&store, &net, net.did(), 500).await.is_err());
    assert_eq!(
        reset::state(&store).await.unwrap().as_deref(),
        Some("rebuilding")
    );
    assert!(run_sync(&store, &net, &clock).await.is_err());
    net.fail_create = false;
    net.put_record(&space, &checkpoint(333)).await.unwrap();
    assert!(reset::rebuild(&store, &net, net.did(), 500).await.is_err());
    assert_eq!(cutoff(&store).await.unwrap(), None);
    net.delete_record(&space, nsid::CATCHUP, "main")
        .await
        .unwrap();
    reset::rebuild(&store, &net, net.did(), 500).await.unwrap();
    assert!(net.list_records(&space).await.unwrap().contains(&other));
    assert_eq!(reset::state(&store).await.unwrap(), None);
}

#[tokio::test]
async fn clear_interrupts_a_pull_before_it_can_remove_local_data() {
    let net = Arc::new(Faults::new());
    let engine = SoughEngine::new(
        Arc::new(MemoryStore::new()),
        Arc::new(MemoryFeedFetcher::new()),
        FixedClock::new(500),
    );
    engine.set_transport(Some(net.clone())).await;
    let folder = engine.upsert_folder("Keep", None).await.unwrap();
    engine.sync_space().await.unwrap();
    let space = net.ensure_library_space().await.unwrap();
    net.delete_record(&space, nsid::FOLDER, &folder.id)
        .await
        .unwrap();
    net.pause_listing
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let (sync, clear, ()) = tokio::join!(
        engine.sync_space(),
        async {
            net.listing.notified().await;
            engine.clear_remote_records(net.did()).await
        },
        async {
            while engine.remote_reset_state().await.unwrap().is_none() {
                tokio::task::yield_now().await;
            }
            net.resume.notify_one();
        }
    );
    assert!(sync.is_err());
    clear.unwrap();
    assert_eq!(engine.list_folders().await.unwrap(), vec![folder]);
}
