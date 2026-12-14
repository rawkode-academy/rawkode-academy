//! Create a disposable, offline Android preview fixture. Never open an existing directory.

use sough_atproto::OAuthGrant;
use sough_core::model::{DownloadedEpisode, FeedItem, item_id_for};
use sough_core::ports::LocalStore;
use sough_mobile::SoughClient;
use sough_store::TursoLibraryStore;
use sough_store::{PersistedSession, SessionStore};
use std::path::Path;

const OPML: &[u8] = br#"<opml version="2.0"><body><outline text="Field notes">
<outline type="podcast" text="Sound check" xmlUrl="https://pod.example/feed"/>
<outline type="rss" text="Journal" xmlUrl="https://news.example/feed"/>
</outline></body></opml>"#;

async fn seed(path: &Path) {
    std::fs::create_dir(path).unwrap();
    let open = || SoughClient::new(path.to_str().unwrap().to_owned());
    let client = open();
    client.import_opml(OPML.to_vec(), false).await.unwrap();
    let subscriptions = client.list_subscriptions().await.unwrap();
    drop(client);
    let store = TursoLibraryStore::open(&path.join("sough.db"))
        .await
        .unwrap();
    for sub in subscriptions {
        let audio = sub.feed_url.contains("pod.example");
        let title = if audio {
            "Test tone"
        } else {
            "Offline article"
        };
        let item = FeedItem {
            id: item_id_for(&sub.id, title),
            feed_id: sub.id.clone(),
            guid: title.into(),
            title: title.into(),
            summary: "Preview".into(),
            content_html: "<p>Read without a connection</p>".into(),
            content_text: "Read without a connection".into(),
            link: None,
            author: None,
            published_at: 1_750_000_000,
            artwork_url: None,
            audio_url: audio.then(|| "https://pod.example/tone.wav".into()),
            audio_mime: audio.then(|| "audio/wav".into()),
            audio_bytes: None,
            duration_ms: audio.then_some(30_000),
            season: None,
            episode_number: None,
            chapters: vec![],
        };
        if audio {
            let mut next = item.clone();
            next.title = "Second tone".into();
            next.guid = next.title.clone();
            next.id = item_id_for(&sub.id, &next.title);
            let mut old = item.clone();
            old.title = "Archive tone".into();
            old.guid = old.title.clone();
            old.id = item_id_for(&sub.id, &old.title);
            old.published_at = 1_730_000_000;
            store
                .upsert_items(&sub.id, &[next.clone(), old])
                .await
                .unwrap();
            for item in [&item, &next] {
                store
                    .upsert_download(&DownloadedEpisode {
                        item_id: item.id.clone(),
                        local_path:
                            "/data/user/0/academy.rawkode.sough.migration/files/sough/tone.wav"
                                .into(),
                        size_bytes: 480_044,
                        mime_type: "audio/wav".into(),
                        downloaded_at: 1_750_000_001,
                    })
                    .await
                    .unwrap();
            }
        }
        store.upsert_items(&sub.id, &[item]).await.unwrap();
    }
    drop(store);
    let client = open();
    let feed = sough_core::model::feed_id_for_url("https://pod.example/feed").unwrap();
    let episode = item_id_for(&feed, "Test tone");
    client
        .update_playback_progress(
            item_id_for(&feed, "Archive tone"),
            0,
            Some(30_000),
            Some(true),
        )
        .await
        .unwrap();
    client.enqueue_item(episode.clone(), false).await.unwrap();
    client
        .enqueue_item(item_id_for(&feed, "Second tone"), false)
        .await
        .unwrap();
    client.catch_up_through(1_740_000_000).await.unwrap();
    client.toggle_bookmark(episode.clone(), true).await.unwrap();
    client.read_later(episode.clone(), true).await.unwrap();
    client
        .update_playback_progress(episode, 1500, Some(30_000), None)
        .await
        .unwrap();
}

#[tokio::main]
async fn main() {
    let path = std::env::args_os().nth(1).expect("new fixture directory");
    seed(Path::new(&path)).await;
    credentials(Path::new(&path));
}

#[tokio::test]
async fn reopens_cached_library_and_synthetic_session_without_network() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("sough");
    seed(&path).await;
    credentials(&path);
    let session = path.join("oauth_session.json");
    let before = std::fs::read(&session).unwrap();
    let client = SoughClient::new(path.to_str().unwrap().into());
    assert!(client.account_status().await.unwrap().signed_in);
    assert_eq!(client.list_folders().await.unwrap()[0].name, "Field notes");
    assert_eq!(client.list_subscriptions().await.unwrap().len(), 2);
    let queue = client.list_queue().await.unwrap();
    assert_eq!(queue.len(), 2);
    assert_eq!(queue[1].title, "Second tone");
    assert_eq!(
        client.caught_up_through().await.unwrap(),
        Some(1_740_000_000)
    );
    assert_eq!(queue[0].position_ms, 1500);
    let saved = client.saved_items().await.unwrap();
    assert_eq!(saved[0].id, queue[0].id);
    assert!(saved[0].bookmark && saved[0].read_later);
    let detail = client.get_item_detail(queue[0].id.clone()).await.unwrap();
    assert_eq!(detail.content_text, "Read without a connection");
    assert_eq!(before, std::fs::read(session).unwrap());
}

fn credentials(path: &Path) {
    SessionStore::in_dir(path)
        .save(&PersistedSession {
            handle: "fixture.example".into(),
            grant: OAuthGrant {
                did: "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa".into(),
                pds: "https://pds.example".into(),
                issuer: "https://pds.example".into(),
                token_endpoint: "https://pds.example/oauth/token".into(),
                revocation_endpoint: None,
                client_id: "http://localhost?redirect_uri=x&scope=atproto".into(),
                dpop_key: "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE".into(),
                refresh_token: "synthetic".into(),
                access_token: None,
                expires_at: None,
            },
        })
        .unwrap();
}
