//! End-to-end test against a local atproto network.
//!
//! Start one with `cd devnet && npm install && npm start` (Node 24+), then run:
//!
//! ```sh
//! KIST_DEVNET=$PWD/devnet/devnet.json cargo test -p kist-atproto --test devnet -- --nocapture
//! ```
//!
//! Without `KIST_DEVNET` the test is skipped.

use std::collections::BTreeMap;
use std::sync::Arc;

use kist_atproto::{AtprotoNetwork, PlcResolver, Session, Xrpc};
use kist_core::engine::{Engine, ItemInput, PERSONAL_SKEY};
use kist_core::item::ItemType;
use kist_core::membership::Role;
use kist_core::nsid;
use kist_core::ports::memory::MemoryTrust;
use kist_core::ports::{Directory as _, SpacePolicy, SystemClock};
use kist_core::vault::VaultRef;

type DevEngine = Engine<AtprotoNetwork, MemoryTrust, SystemClock>;

async fn network(devnet: &serde_json::Value, who: &str) -> AtprotoNetwork {
    let a = &devnet["accounts"][who];
    let session = Session::login(
        Xrpc::new(),
        a["pds"].as_str().unwrap(),
        a["handle"].as_str().unwrap(),
        a["password"].as_str().unwrap(),
    )
    .await
    .unwrap();
    AtprotoNetwork::new(
        session,
        Arc::new(PlcResolver::new(devnet["plc"].as_str().unwrap())),
    )
}

fn secret(name: &str, value: &str) -> ItemInput {
    ItemInput {
        name: name.into(),
        kind: ItemType::parse("#Secret").unwrap(),
        fields: BTreeMap::from([("value".into(), value.into())]),
        notes: None,
    }
}

#[tokio::test]
async fn full_flow_against_real_pdses() {
    let Ok(path) = std::env::var("KIST_DEVNET") else {
        eprintln!("KIST_DEVNET not set; skipping");
        return;
    };
    let devnet: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let alice_did = devnet["accounts"]["alice"]["did"]
        .as_str()
        .unwrap()
        .to_owned();
    let bob_did = devnet["accounts"]["bob"]["did"]
        .as_str()
        .unwrap()
        .to_owned();

    let (alice, _kit): (DevEngine, _) = Engine::init_account(
        network(&devnet, "alice").await,
        MemoryTrust::default(),
        SystemClock,
        "alice-laptop",
    )
    .await
    .expect("alice init");
    let (bob, _): (DevEngine, _) = Engine::init_account(
        network(&devnet, "bob").await,
        MemoryTrust::default(),
        SystemClock,
        "bob-laptop",
    )
    .await
    .expect("bob init");
    eprintln!("accounts initialised");

    // Personal vault on a real PDS.
    let personal = VaultRef::parse(&format!(
        "at:space/{alice_did}/{}/{PERSONAL_SKEY}",
        nsid::VAULT_SPACE
    ))
    .unwrap();
    alice
        .put_item(&personal, secret("github", "pw1"))
        .await
        .expect("put personal");
    let view = alice.open_vault(&personal).await.expect("open personal");
    assert_eq!(
        view.item("github").unwrap().plaintext.fields["value"],
        "pw1"
    );
    eprintln!("personal vault ok");

    // Shared vault across two PDSes.
    let team = alice
        .create_vault("Team", SpacePolicy::Members, None)
        .await
        .expect("create team");
    alice
        .put_item(&team, secret("aws", "root"))
        .await
        .expect("put team");
    // Handles on another dev PDS do not resolve (no DNS), so share by DID.
    let alice_handle = devnet["accounts"]["alice"]["handle"].as_str().unwrap();
    assert_eq!(
        alice.network().resolve_handle(alice_handle).await.unwrap(),
        alice_did
    );
    alice
        .share(&team, &bob_did, Role::Writer, None)
        .await
        .expect("share");
    eprintln!("shared");

    let bob_view = bob.open_vault(&team).await.expect("bob opens team");
    assert_eq!(
        bob_view.item("aws").unwrap().plaintext.fields["value"],
        "root"
    );
    bob.put_item(&team, secret("gcp", "from-bob"))
        .await
        .expect("bob writes");
    let view = alice
        .open_vault(&team)
        .await
        .expect("alice reads bob's write");
    assert_eq!(
        view.item("gcp").unwrap().plaintext.fields["value"],
        "from-bob"
    );
    eprintln!("cross-PDS read/write ok; warnings: {:?}", view.warnings);

    // Removal rotates the key and cuts bob off.
    assert_eq!(alice.unshare(&team, &bob_did).await.expect("unshare"), 2);
    let view = alice.open_vault(&team).await.expect("alice after rotation");
    assert_eq!(view.epoch(), 2);
    assert!(view.item("gcp").unwrap().plaintext.needs_rotation);
    assert!(bob.open_vault(&team).await.is_err(), "bob must lose access");
    eprintln!("rotation ok");
}
