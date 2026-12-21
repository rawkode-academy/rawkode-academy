//! End-to-end test against a local atproto network.
//!
//! Start one with `cd devnet && npm install && npm start` (Node 24+), then run:
//!
//! ```sh
//! DERN_DEVNET=$PWD/devnet/devnet.json cargo test -p dern-atproto --test devnet -- --nocapture
//! ```
//!
//! Without `DERN_DEVNET` the test is skipped.

use std::collections::BTreeMap;
use std::sync::Arc;

use dern_atproto::{AtprotoNetwork, PlcResolver, Session, Xrpc};
use dern_core::engine::{Engine, ItemInput, PERSONAL_SKEY};
use dern_core::item::ItemType;
use dern_core::membership::Role;
use dern_core::nsid;
use dern_core::pairing::{PairingMessage, PairingPost, PairingRole};
use dern_core::ports::memory::MemoryTrust;
use dern_core::ports::{Directory as _, PairingMailbox as _, SpacePolicy, SystemClock};
use dern_core::vault::VaultRef;
use dern_pairing::{IntroductionHooks, IntroductionTiming, drive_introduction};

type DevEngine = Engine<AtprotoNetwork, MemoryTrust, SystemClock>;

async fn network(devnet: &serde_json::Value, who: &str) -> AtprotoNetwork {
    let a = &devnet["accounts"][who];
    let session = Session::login(
        Xrpc::new().with_insecure_local(true),
        a["pds"].as_str().unwrap(),
        a["handle"].as_str().unwrap(),
        a["password"].as_str().unwrap(),
    )
    .await
    .unwrap();
    AtprotoNetwork::new(
        session,
        Arc::new(PlcResolver::new(devnet["plc"].as_str().unwrap()).with_insecure_local(true)),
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

fn account_did(devnet: &serde_json::Value, who: &str) -> String {
    devnet["accounts"][who]["did"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn full_flow_against_real_pdses() {
    let Ok(path) = std::env::var("DERN_DEVNET") else {
        eprintln!("DERN_DEVNET not set; skipping");
        return;
    };
    let devnet: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let alice_did = account_did(&devnet, "alice");
    let bob_did = account_did(&devnet, "bob");

    let (alice, _kit): (DevEngine, _) = Engine::test_account(
        network(&devnet, "alice").await,
        MemoryTrust::default(),
        SystemClock,
        "alice-laptop",
    )
    .await
    .expect("alice init");
    let (bob, _): (DevEngine, _) = Engine::test_account(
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
    let readers = [alice_did.clone()].into();
    bob.share_identity_with(&readers)
        .await
        .expect("bob lets alice read");
    alice
        .confirm_account(&bob.trust_anchor().await.expect("bob's anchor"))
        .await
        .expect("alice confirms bob");
    alice
        .share(&team, &bob_did, Role::Writer, None)
        .await
        .expect("share");
    eprintln!("shared");

    let alice_anchor = alice.trust_anchor().await.expect("alice's anchor");
    let bob_view = bob
        .join_vault(&team, Some(&alice_anchor))
        .await
        .expect("bob joins team");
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

    verify_attachments(&alice, &bob, &team).await;

    // Removal rotates the key and cuts bob off.
    assert_eq!(alice.unshare(&team, &bob_did).await.expect("unshare"), 2);
    let view = alice.open_vault(&team).await.expect("alice after rotation");
    assert_eq!(view.epoch(), 2);
    assert!(view.item("gcp").unwrap().plaintext.needs_rotation);
    assert!(bob.open_vault(&team).await.is_err(), "bob must lose access");
    eprintln!("rotation ok");

    verify_introduction(&alice, &bob).await;

    verify_purge_and_reinit(
        &devnet, &alice, &bob, &alice_did, &bob_did, &personal, &team,
    )
    .await;
}

/// Attachments written by each member are read back by both, so by the
/// author's own session and by a space credential on another PDS.
async fn verify_attachments(alice: &DevEngine, bob: &DevEngine, team: &VaultRef) {
    for (author, reader, item) in [(alice, bob, "aws"), (bob, alice, "gcp")] {
        // More than one encrypted chunk.
        let data: Vec<u8> = (0..200_000u32).map(|i| i.to_le_bytes()[0]).collect();
        let rec = author
            .upload_attachment(team, item, "key.bin", "application/octet-stream", &data)
            .await
            .expect("upload attachment");
        for engine in [author, reader] {
            let (_, read) = engine
                .download_attachment(team, item, &rec.blob_id)
                .await
                .expect("download attachment");
            assert!(read.as_slice() == data.as_slice(), "attachment differs");
        }
    }
    eprintln!("attachments ok");
}

/// Runs a short-code introduction between two accounts on different PDSes:
/// the host's member space, the guest writing into it and both reading the
/// other's repo there with space credentials.
async fn verify_introduction(alice: &DevEngine, bob: &DevEngine) {
    struct Yes;
    #[async_trait::async_trait]
    impl IntroductionHooks for Yes {
        async fn approve(&self, _: &str) -> bool {
            true
        }
    }
    let alice_did = alice.identity().did.clone();
    let bob_did = bob.identity().did.clone();
    let a_peers = alice
        .introduction_peers(&bob_did)
        .await
        .expect("alice peers");
    let b_peers = bob.introduction_peers(&alice_did).await.expect("bob peers");
    let timing = IntroductionTiming {
        poll: std::time::Duration::from_millis(200),
        timeout: std::time::Duration::from_secs(60),
    };
    let (a, b) = tokio::join!(
        drive_introduction(alice.network(), a_peers, &Yes, timing),
        drive_introduction(bob.network(), b_peers, &Yes, timing),
    );
    let a = a.expect("alice's side");
    let b = b.expect("bob's side");
    assert_eq!(a.did, bob_did);
    assert_eq!(b.did, alice_did);
    assert_eq!(a, bob.trust_anchor().await.unwrap());
    assert_eq!(b, alice.trust_anchor().await.unwrap());
    eprintln!("introduction ok");
}

async fn verify_purge_and_reinit(
    devnet: &serde_json::Value,
    alice: &DevEngine,
    bob: &DevEngine,
    alice_did: &str,
    bob_did: &str,
    personal: &VaultRef,
    team: &VaultRef,
) {
    let bob_report = bob
        .network()
        .purge_all_dern_records()
        .await
        .expect("bob purge");
    assert_eq!(bob_report.did, bob_did);
    // Identity records live in the identity space, not the public repo.
    assert_eq!(bob_report.deleted_public_records, 0);
    assert!(bob_report.deleted_identity_space.is_some());
    assert!(
        !bob_report
            .deleted_vault_spaces
            .contains(&team.as_str().to_owned())
    );
    alice
        .open_vault(team)
        .await
        .expect("alice still owns team after bob purge");

    verify_alice_purge(alice, alice_did, personal, team).await;
    verify_fresh_init_after_purge(devnet, personal, team).await;
}

async fn verify_alice_purge(
    alice: &DevEngine,
    alice_did: &str,
    personal: &VaultRef,
    team: &VaultRef,
) {
    alice
        .network()
        .open_session("purge-test-sess")
        .await
        .expect("open pairing space");
    alice
        .network()
        .post(
            "purge-test-sess",
            &PairingPost {
                from: PairingRole::Joiner,
                seq: 0,
                message: PairingMessage {
                    nonce: vec![1u8; 24].into(),
                    ct: vec![2u8; 16].into(),
                },
            },
        )
        .await
        .expect("post pairing message");

    let plan = alice
        .network()
        .plan_purge_pds()
        .await
        .expect("alice plan_purge_pds");
    assert!(!plan.is_empty());
    assert_eq!(plan.did, alice_did);
    assert_eq!(plan.total_public_records(), 0);
    assert!(plan.identity_space.is_some());
    assert!(
        plan.owned_vault_spaces
            .contains(&personal.as_str().to_owned())
    );
    assert!(plan.owned_vault_spaces.contains(&team.as_str().to_owned()));
    assert!(
        plan.pairing_spaces
            .iter()
            .any(|s| s.ends_with("/purge-test-sess"))
    );
    assert_eq!(plan.shared_vault_spaces, Vec::<String>::new());
    assert!(plan.own_space_record_count > 0);

    let report = alice
        .network()
        .purge_all_dern_records()
        .await
        .expect("alice purge_all_dern_records");
    assert_eq!(report.did, alice_did);
    assert_eq!(report.deleted_public_records, 0);
    assert_eq!(report.deleted_identity_space, plan.identity_space);
    assert_eq!(report.deleted_space_records, plan.own_space_record_count);
    assert_eq!(report.deleted_vault_spaces, plan.owned_vault_spaces);
    assert_eq!(report.deleted_pairing_spaces, plan.pairing_spaces);
    assert_eq!(report.skipped_shared_spaces, Vec::<String>::new());

    let after = alice
        .network()
        .plan_purge_pds()
        .await
        .expect("plan after purge");
    assert!(after.is_empty(), "expected empty PDS plan, got {after:?}");
    DevEngine::ensure_new_account(alice.network())
        .await
        .expect("ensure_new_account after purge");
    let second = alice
        .network()
        .purge_all_dern_records()
        .await
        .expect("idempotent second purge");
    assert!(
        second.is_empty(),
        "expected idempotent second purge, got {second:?}"
    );
}

async fn verify_fresh_init_after_purge(
    devnet: &serde_json::Value,
    personal: &VaultRef,
    team: &VaultRef,
) {
    let (alice_fresh, _): (DevEngine, _) = Engine::test_account(
        network(devnet, "alice").await,
        MemoryTrust::default(),
        SystemClock,
        "alice-reborn",
    )
    .await
    .expect("fresh init_account after purge");
    alice_fresh
        .put_item(personal, secret("reborn", "fresh-pw"))
        .await
        .expect("put item after fresh init");
    let fresh_view = alice_fresh
        .open_vault(personal)
        .await
        .expect("open personal after fresh init");
    assert_eq!(
        fresh_view.item("reborn").unwrap().plaintext.fields["value"],
        "fresh-pw"
    );
    assert!(fresh_view.item("github").is_err(), "old item must be gone");
    assert!(
        alice_fresh.open_vault(team).await.is_err(),
        "old team space must be gone"
    );
    eprintln!("pds purge + fresh init ok");
}
