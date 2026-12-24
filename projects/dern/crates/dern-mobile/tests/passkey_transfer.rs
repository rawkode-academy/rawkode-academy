//! Received passkeys across locks: held for a bounded time, countable but
//! never readable while Dern is locked.

use std::sync::Arc;

use dern_mobile::{DernClient, LockReason, PasskeyChoice, ReceivedPasskeyStatus};
use dern_session::ManualClock;

mod common;

use common::{app, enrolled, home_of, key};

fn document(count: usize) -> Vec<u8> {
    let items: Vec<_> = (0..count)
        .map(|n| {
            serde_json::json!({
                "id": n.to_string(),
                "title": "Example",
                "credentials": [{"type": "passkey", "rpId": "example.com"}],
            })
        })
        .collect();
    serde_json::json!({
        "version": {"major": 1, "minor": 0},
        "accounts": [{"id": "a", "username": "alice", "items": items}],
    })
    .to_string()
    .into_bytes()
}

#[tokio::test]
async fn a_transfer_waits_through_a_lock_for_ten_minutes_and_no_longer() {
    let dir = tempfile::tempdir().unwrap();
    enrolled(dir.path()).await;
    let clock = Arc::new(ManualClock::new());
    let client = DernClient::with_session_clock(home_of(&dir), app(), clock.clone());
    assert_eq!(client.received_passkey_count(), 0);

    // It arrives while Dern is locked: only the number can be read.
    assert_eq!(client.receive_passkeys(document(37)).await.unwrap(), 37);
    assert_eq!(client.received_passkey_count(), 37);
    let error = client.received_passkeys().await.unwrap_err();
    assert_eq!(error.to_string(), "Dern is locked");
    let choice = PasskeyChoice {
        id: 0,
        vault: String::new(),
    };
    assert!(client.import_received_passkeys(vec![choice]).await.is_err());

    // Unlocking stops the countdown, and locking starts a new one.
    clock.advance(599);
    client.unlock(key()).await.unwrap();
    let received = client.received_passkeys().await.unwrap();
    assert_eq!(received.len(), 37);
    assert_eq!(received[0].status, ReceivedPasskeyStatus::Damaged);
    clock.advance(200);
    assert_eq!(client.received_passkey_count(), 37);
    client.lock_with_reason(LockReason::Background).await;
    // A second lock never lengthens it.
    clock.advance(599);
    client.lock_with_reason(LockReason::OsLocked).await;
    assert_eq!(client.received_passkey_count(), 37);
    clock.advance(1);
    assert_eq!(client.received_passkey_count(), 0);
    client.unlock(key()).await.unwrap();
    assert_eq!(client.received_passkeys().await.unwrap(), vec![]);
}

#[tokio::test]
async fn an_unlock_after_the_time_is_up_finds_nothing() {
    let dir = tempfile::tempdir().unwrap();
    enrolled(dir.path()).await;
    let clock = Arc::new(ManualClock::new());
    let client = DernClient::with_session_clock(home_of(&dir), app(), clock.clone());
    client.receive_passkeys(document(1)).await.unwrap();
    clock.advance(600);
    client.unlock(key()).await.unwrap();
    assert_eq!(client.received_passkeys().await.unwrap(), vec![]);
}

#[tokio::test]
async fn the_wipe_needs_no_call() {
    let dir = tempfile::tempdir().unwrap();
    enrolled(dir.path()).await;
    let clock = Arc::new(ManualClock::new());
    let client = DernClient::with_session_clock(home_of(&dir), app(), clock.clone());
    client.receive_passkeys(document(1)).await.unwrap();
    clock.advance(600);
    tokio::time::pause();
    tokio::time::sleep(std::time::Duration::from_secs(31)).await;
    // Turning the clock back shows it is gone, not only out of time.
    clock.reboot(0, ManualClock::START_BOOT);
    assert_eq!(client.received_passkey_count(), 0);
}

#[tokio::test]
async fn a_discard_a_reset_or_an_empty_document_leaves_nothing_behind() {
    let dir = tempfile::tempdir().unwrap();
    enrolled(dir.path()).await;
    let client = DernClient::with_session_clock(home_of(&dir), app(), Arc::new(ManualClock::new()));
    client.receive_passkeys(document(2)).await.unwrap();
    // A document without a passkey, or not a document, changes nothing.
    assert_eq!(client.receive_passkeys(document(0)).await.unwrap(), 0);
    assert!(client.receive_passkeys(vec![0xff]).await.is_err());
    assert!(client.receive_passkeys(b"{}".to_vec()).await.is_err());
    assert_eq!(client.received_passkey_count(), 2);
    client.discard_received_passkeys();
    assert_eq!(client.received_passkey_count(), 0);
    client.receive_passkeys(document(2)).await.unwrap();
    client.lock_with_reason(LockReason::AccountReset).await;
    assert_eq!(client.received_passkey_count(), 0);
}
