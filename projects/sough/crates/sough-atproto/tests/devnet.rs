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
    assert!(
        alice["pds"]
            .as_str()
            .unwrap()
            .starts_with("http://localhost:")
    );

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
    assert_eq!(engine_b.list_queue_items().await.unwrap().len(), 1);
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
}
