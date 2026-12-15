//! Watchtower's breach check: off until the user turns it on, sealed per
//! device, and never run by the native clients' audit without that choice.

use dern_mobile::DernClient;
use dern_store::{DeviceKeyProtector, Keyring};

mod common;

use common::{enrolled, home_of, key};

#[tokio::test]
async fn the_breach_check_is_off_by_default_and_the_choice_is_sealed() {
    let dir = tempfile::tempdir().unwrap();
    enrolled(dir.path()).await;
    let client = DernClient::new(home_of(&dir));

    // Locked: neither readable nor changeable.
    assert!(client.watchtower_breach_check_enabled().await.is_err());
    assert!(
        client
            .set_watchtower_breach_check_enabled(true)
            .await
            .is_err()
    );
    assert!(client.run_watchtower_audit(false).await.is_err());

    client.unlock(key()).await.unwrap();
    // Off on a keyring that never recorded a choice, and the audit then
    // runs without asking HIBP.
    assert!(!client.watchtower_breach_check_enabled().await.unwrap());
    let report = client.run_watchtower_audit(false).await.unwrap();
    assert!(report.summary.hibp_unavailable);
    assert_eq!(report.summary.breached_passwords, 0);
    assert!(report.summary.total_items_audited >= 1);

    client
        .set_watchtower_breach_check_enabled(true)
        .await
        .unwrap();
    assert!(client.watchtower_breach_check_enabled().await.unwrap());
    let ring = Keyring::new(
        dir.path().join("keyring.json"),
        DeviceKeyProtector::new([7; 32]),
    );
    assert_eq!(ring.load().unwrap().watchtower_breach_check, Some(true));

    // The choice survives a lock, and a fresh client on the same home reads it.
    client.lock().await;
    assert!(client.watchtower_breach_check_enabled().await.is_err());
    client.unlock(key()).await.unwrap();
    assert!(client.watchtower_breach_check_enabled().await.unwrap());
    let reopened = DernClient::new(home_of(&dir));
    reopened.unlock(key()).await.unwrap();
    assert!(reopened.watchtower_breach_check_enabled().await.unwrap());

    // Turning it off is recorded as a choice, not as the default.
    client
        .set_watchtower_breach_check_enabled(false)
        .await
        .unwrap();
    assert!(!client.watchtower_breach_check_enabled().await.unwrap());
    assert_eq!(ring.load().unwrap().watchtower_breach_check, Some(false));
    let report = client.run_watchtower_audit(true).await.unwrap();
    assert!(report.summary.hibp_unavailable);
}
