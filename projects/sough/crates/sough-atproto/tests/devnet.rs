//! End-to-end integration test against a local ATProto devnet.
//!
//! Run with `scripts/devnet.sh` or set `SOUGH_DEVNET=/path/to/devnet.json`.

use std::sync::Arc;

use sough_atproto::{AtprotoSpaceTransport, Session, Xrpc};
use sough_core::SoughEngine;
use sough_core::ports::memory::{FixedClock, MemoryFeedFetcher, MemoryStore};
use sough_core::{
    model::{SubscriptionPatch, format_rfc3339},
    nsid,
    ports::SpaceTransport,
    sync::subscription_to_record,
};

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn syncs_library_to_real_pds_personal_space() {
    let Ok(path) = std::env::var("SOUGH_DEVNET") else {
        eprintln!("SOUGH_DEVNET not set; skipping");
        return;
    };
    let devnet: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let alice = &devnet["accounts"]["alice"];
    let _: u16 = alice["pds"]
        .as_str()
        .unwrap()
        .strip_prefix("http://localhost:")
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(alice["handle"], "alice.test");
    let session = Session::login(
        Xrpc::new().with_insecure_local(true),
        alice["pds"].as_str().unwrap(),
        alice["handle"].as_str().unwrap(),
        alice["password"].as_str().unwrap(),
    )
    .await
    .unwrap();
    let transport = Arc::new(AtprotoSpaceTransport::new(session));

    let fetcher = Arc::new(MemoryFeedFetcher::new());
    fetcher
        .register(
            "https://pod.example/feed.xml",
            br#"<?xml version="1.0"?>
            <rss version="2.0"><channel><title>Devnet Pod</title>
              <item><guid>ep1</guid><title>Hello Space</title>
                <enclosure url="https://pod.example/ep1.mp3" type="audio/mpeg" />
              </item>
              <item><guid>ep2</guid><title>Second</title>
                <enclosure url="https://pod.example/ep2.mp3" type="audio/mpeg" />
              </item>
            </channel></rss>"#
                .to_vec(),
        )
        .await;

    let engine_a = SoughEngine::new(
        Arc::new(MemoryStore::new()),
        Arc::clone(&fetcher),
        FixedClock::new(10_000),
    );
    let sub = engine_a
        .subscribe_feed("https://pod.example/feed.xml", vec![])
        .await
        .unwrap();
    let items = engine_a
        .list_auto_episodes(Some(&sub.id), false, 10)
        .await
        .unwrap();
    engine_a
        .update_playback_progress(&items[0].item.id, 95_000, Some(600_000), None)
        .await
        .unwrap();
    engine_a
        .enqueue_item(&items[0].item.id, false)
        .await
        .unwrap();

    let id = &items[0].item.id;
    let second = &items[1].item.id;
    engine_a.enqueue_item(second, false).await.unwrap();
    engine_a
        .reorder_queue(&[second.clone(), id.clone()])
        .await
        .unwrap();
    engine_a.toggle_bookmark(id, true).await.unwrap();
    engine_a.read_later(id, true).await.unwrap();
    engine_a.catch_up_through(9000).await.unwrap();
    engine_a.update_preferences(1500, 30, 15).await.unwrap();
    engine_a.set_transport(Some(transport.clone())).await;
    let pushed = engine_a.sync_space().await.unwrap();
    assert_eq!(pushed.pushed, 5);
    let engine_b = SoughEngine::new(
        Arc::new(MemoryStore::new()),
        Arc::clone(&fetcher),
        FixedClock::new(10_100),
    );
    engine_b.set_transport(Some(transport.clone())).await;
    engine_b.sync_space().await.unwrap();
    assert_eq!(engine_b.caught_up_through().await.unwrap(), Some(9000));
    assert_eq!(
        engine_b
            .get_preferences()
            .await
            .unwrap()
            .default_playback_speed_millis,
        1500
    );
    engine_b.refresh_all_feeds().await.unwrap();
    let restored = engine_b.list_queue_items().await.unwrap();
    assert_eq!(restored.len(), 2);
    assert_eq!(&restored[0].item.id, second);
    assert_eq!(&restored[1].item.id, id);
    assert_eq!(
        engine_b
            .get_item_detail(id)
            .await
            .unwrap()
            .state
            .position_ms,
        0
    );
    engine_b.toggle_bookmark(id, false).await.unwrap();
    engine_b.clear_queue().await.unwrap();
    engine_b.sync_space().await.unwrap();
    engine_a.sync_space().await.unwrap();
    assert!(engine_a.saved_items().await.unwrap()[0].read_later);
    assert_eq!(engine_a.list_queue_items().await.unwrap().len(), 0);
    engine_a.read_later(id, false).await.unwrap();
    engine_a.unsubscribe_feed(&sub.id).await.unwrap();
    assert_eq!(engine_a.sync_space().await.unwrap().deleted, 2);
    engine_b
        .update_subscription(
            &sub.id,
            SubscriptionPatch {
                custom_title: Some("offline".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(engine_b.sync_space().await.unwrap().pushed, 0);
    assert_eq!(engine_b.list_subscriptions().await.unwrap().len(), 0);
    assert_eq!(engine_b.saved_items().await.unwrap().len(), 0);
    let space = transport.ensure_library_space().await.unwrap();
    let before = transport.list_records(&space).await.unwrap();
    assert!(!before.iter().any(|r| matches!(
        r.collection.as_str(),
        nsid::ITEM_STATE | nsid::SAVED | nsid::SUBSCRIPTION
    )));
    let mut older = before
        .into_iter()
        .find(|r| r.collection == nsid::CATCHUP)
        .unwrap();
    older.value["caughtUpThrough"] = serde_json::json!(format_rfc3339(9500));
    assert!(transport.create_record(&space, &older).await.is_err());
    // The other writer has already read 9000 and computed max(9000,9500).
    engine_a.catch_up_through(9900).await.unwrap();
    engine_a.sync_space().await.unwrap();
    transport.put_record(&space, &older).await.unwrap();
    assert!(
        transport
            .list_records(&space)
            .await
            .unwrap()
            .contains(&older)
    );
    engine_a.sync_space().await.unwrap();
    assert_eq!(engine_a.caught_up_through().await.unwrap(), Some(9900));
    // Replay the exact legacy missing-record write using the still valid grant.
    let stale = subscription_to_record(&sub);
    transport.put_record(&space, &stale).await.unwrap();
    assert!(
        transport
            .list_records(&space)
            .await
            .unwrap()
            .contains(&stale)
    );
    // Start recovery with stale server data, an unsynced local edit and an
    // obsolete legacy record. No part of the remote listing may be imported.
    let did = transport.did();
    assert_eq!(did, alice["did"]);
    engine_a.upsert_folder("Only on phone", None).await.unwrap();
    let pending = engine_a.pending_mutation_count().await.unwrap();
    let folders = engine_a.list_folders().await.unwrap();
    let prefs = engine_a.get_preferences().await.unwrap();
    transport
        .put_record(
            &space,
            &sough_core::model::SpaceRecord {
                collection: nsid::ITEM_STATE.into(),
                rkey: "i_legacy".into(),
                value: serde_json::json!({"$type":nsid::ITEM_STATE,"positionMs":10}),
            },
        )
        .await
        .unwrap();
    engine_a.clear_remote_records(did).await.unwrap();
    assert_eq!(transport.list_records(&space).await.unwrap().len(), 0);
    assert!(engine_a.sync_space().await.is_err());
    assert_eq!(engine_a.pending_mutation_count().await.unwrap(), pending);
    assert_eq!(engine_a.list_folders().await.unwrap(), folders);
    assert_eq!(engine_a.get_preferences().await.unwrap(), prefs);
    assert_eq!(engine_a.list_subscriptions().await.unwrap().len(), 0);
    assert_eq!(engine_a.caught_up_through().await.unwrap(), Some(9900));
    engine_a.rebuild_remote_records(did).await.unwrap();
    assert_eq!(engine_a.pending_mutation_count().await.unwrap(), 0);
    assert_eq!(engine_a.sync_space().await.unwrap().pushed, 0);
    let restored = transport.list_records(&space).await.unwrap();
    assert_eq!(restored.len(), 4);
    for c in [nsid::CATCHUP, nsid::PREFERENCES, nsid::QUEUE, nsid::FOLDER] {
        assert!(restored.iter().any(|r| r.collection == c));
    }
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn disposable_cleanup_requires_verified_bookmarks() {
    use serde_json::json;
    use sough_core::{
        model::{SpaceRecord, item_id_for},
        sync::cleanup_inventory,
    };
    let Ok(path) = std::env::var("SOUGH_DEVNET") else {
        return;
    };
    let devnet: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let bob = &devnet["accounts"]["bob"];
    let url = bob["pds"].as_str().unwrap();
    let _: u16 = url
        .strip_prefix("http://localhost:")
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(bob["handle"], "bob.test2");
    let session = Session::login(
        Xrpc::new().with_insecure_local(true),
        url,
        "bob.test2",
        bob["password"].as_str().unwrap(),
    )
    .await
    .unwrap();
    let pds = Arc::new(AtprotoSpaceTransport::new(session));
    assert_eq!(pds.did(), bob["did"]);
    let space = pds.ensure_library_space().await.unwrap();
    assert_eq!(pds.list_records(&space).await.unwrap().len(), 0);
    let feed = "f_1234567890abcdef";
    for (c, id, mut value) in [
        (
            nsid::ITEM_STATE,
            item_id_for(feed, "mixed"),
            json!({"feedId":feed,"itemGuid":"mixed","isBookmarked":true,"positionMs":1234,"isPlayed":true}),
        ),
        (
            nsid::ITEM_STATE,
            item_id_for(feed, "read"),
            json!({"feedId":feed,"itemGuid":"read","isBookmarked":false,"isRead":true}),
        ),
        (
            nsid::SUBSCRIPTION,
            feed.into(),
            json!({"feedUrl":"https://example.org/old","deleted":true}),
        ),
        (
            nsid::FOLDER,
            "d_old".into(),
            json!({"name":"Old","deleted":true}),
        ),
        (nsid::QUEUE, "main".into(), json!({"entries":[]})),
        (
            nsid::PREFERENCES,
            "main".into(),
            json!({"skipBackSeconds":15}),
        ),
    ] {
        value["$type"] = json!(c);
        pds.create_record(
            &space,
            &SpaceRecord {
                collection: c.into(),
                rkey: id,
                value,
            },
        )
        .await
        .unwrap();
    }
    let dry = cleanup_inventory(pds.as_ref(), 10000).await.unwrap();
    assert_eq!(dry.blocked_bookmarks.len(), 1);
    assert_eq!(dry.candidates[nsid::ITEM_STATE].len(), 1);
    assert_eq!(pds.list_records(&space).await.unwrap().len(), 6);
    let engine = SoughEngine::new(
        Arc::new(MemoryStore::new()),
        Arc::new(MemoryFeedFetcher::new()),
        FixedClock::new(10000),
    );
    engine.set_transport(Some(pds.clone())).await;
    assert_eq!(engine.sync_space().await.unwrap().pushed, 1);
    assert_eq!(engine.caught_up_through().await.unwrap(), None);
    assert_eq!(engine.sync_space().await.unwrap().pushed, 0);
    assert_eq!(engine.saved_items().await.unwrap().len(), 1);
    let ready = cleanup_inventory(pds.as_ref(), 10000).await.unwrap();
    assert_eq!(ready.blocked_bookmarks.len(), 0);
    assert_eq!(ready.candidates[nsid::ITEM_STATE].len(), 2);
    assert_eq!(ready.candidates[nsid::SUBSCRIPTION].len(), 1);
    assert_eq!(ready.candidates[nsid::FOLDER].len(), 1);
    for (collection, keys) in ready.candidates {
        assert!(matches!(
            collection.as_str(),
            nsid::ITEM_STATE | nsid::SUBSCRIPTION | nsid::FOLDER
        ));
        for id in keys {
            pds.delete_record(&space, &collection, &id).await.unwrap();
        }
    }
    assert_eq!(
        cleanup_inventory(pds.as_ref(), 10000)
            .await
            .unwrap()
            .candidates
            .len(),
        0
    );
    let remaining = pds.list_records(&space).await.unwrap();
    assert_eq!(remaining.len(), 3);
    for c in [nsid::SAVED, nsid::QUEUE, nsid::PREFERENCES] {
        assert!(remaining.iter().any(|r| r.collection == c));
    }
}
