//! End-to-end integration test against a local ATProto devnet.
//!
//! Run with `scripts/devnet.sh` or set `SOUGH_DEVNET=/path/to/devnet.json`.

use std::sync::Arc;

use sough_atproto::{AtprotoSpaceTransport, Session, Xrpc};
use sough_core::SoughEngine;
use sough_core::ports::memory::{FixedClock, MemoryFeedFetcher, MemoryStore};

#[tokio::test]
async fn syncs_library_to_real_pds_personal_space() {
    let Ok(path) = std::env::var("SOUGH_DEVNET") else {
        eprintln!("SOUGH_DEVNET not set; skipping");
        return;
    };
    let devnet: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let alice = &devnet["accounts"]["alice"];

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

    engine_a.set_transport(Some(transport.clone())).await;
    let pushed = engine_a.sync_space().await.unwrap();
    assert!(pushed.pushed >= 3);

    let engine_b = SoughEngine::new(
        Arc::new(MemoryStore::new()),
        Arc::clone(&fetcher),
        FixedClock::new(10_100),
    );
    engine_b.set_transport(Some(transport)).await;
    let pulled = engine_b.sync_space().await.unwrap();
    assert!(pulled.pulled >= 3);
    let subs_b = engine_b.list_subscriptions().await.unwrap();
    assert_eq!(subs_b.len(), 1);
    assert_eq!(subs_b[0].id, sub.id);
}
