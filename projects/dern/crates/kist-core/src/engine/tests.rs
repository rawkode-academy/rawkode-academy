//! End-to-end scenarios against the in-memory network.

use std::collections::BTreeMap;

use super::*;
use crate::pairing::{
    Joiner, JoinerContext, JoinerEffect, JoinerEvent, PairingMessage, PairingSecret, Sponsor,
    SponsorContext, SponsorEffect, SponsorEvent,
};
use crate::ports::memory::{MemoryClient, MemoryNetwork, MemoryTrust};
use crate::ports::{Publisher as _, SystemClock};

type TestEngine = Engine<MemoryClient, MemoryTrust, SystemClock>;

async fn account(net: &MemoryNetwork, did: &str) -> (TestEngine, RecoveryKit) {
    Engine::init_account(
        net.client(did, &format!("{did}.test")),
        MemoryTrust::default(),
        SystemClock,
        "laptop",
    )
    .await
    .unwrap()
}

fn login(name: &str, password: &str) -> ItemInput {
    ItemInput {
        name: name.into(),
        kind: ItemKind::Login,
        fields: BTreeMap::from([("password".into(), password.into())]),
        notes: None,
    }
}

fn personal(did: &str) -> VaultRef {
    VaultRef::parse(&format!(
        "at:space/{did}/{}/{PERSONAL_SKEY}",
        nsid::VAULT_SPACE
    ))
    .unwrap()
}

#[tokio::test]
async fn personal_vault_round_trip_and_updates() {
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:alice").await;
    let v = personal("did:alice");
    alice.put_item(&v, login("github", "one")).await.unwrap();
    alice.put_item(&v, login("github", "two")).await.unwrap();
    let view = alice.open_vault(&v).await.unwrap();
    assert_eq!(view.name, "Personal");
    let item = view.item("github").unwrap();
    assert_eq!(item.record.version, 2);
    assert_eq!(item.plaintext.fields["password"], "two");
    alice.delete_item(&v, "github").await.unwrap();
    assert!(alice.open_vault(&v).await.unwrap().item("github").is_err());
}

#[tokio::test]
async fn detects_rollback_and_tampering() {
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:alice").await;
    let v = personal("did:alice");
    let first = alice.put_item(&v, login("bank", "old")).await.unwrap();
    alice.put_item(&v, login("bank", "new")).await.unwrap();
    alice.open_vault(&v).await.unwrap();

    // A PDS that hides the newest version is caught.
    net.tamper(&v, "did:alice", |recs| {
        recs.retain(|(c, k), _| {
            !(c == nsid::ITEM && *k == ItemRecord::rkey_for(&first.item_id, 2))
        });
    });
    assert!(matches!(
        alice.open_vault(&v).await,
        Err(Error::Rollback(_))
    ));

    // So is one that flips a ciphertext bit.
    let net2 = MemoryNetwork::new();
    let (bob, _) = account(&net2, "did:bob").await;
    let v2 = personal("did:bob");
    let rec = bob.put_item(&v2, login("mail", "pw")).await.unwrap();
    bob.open_vault(&v2).await.unwrap();
    net2.tamper(&v2, "did:bob", |recs| {
        let key = (nsid::ITEM.to_owned(), ItemRecord::rkey_for(&rec.item_id, 1));
        let ct = recs[&key]["ct"].as_str().unwrap().to_owned();
        let flipped = if ct.starts_with('A') {
            ct.replacen('A', "B", 1)
        } else {
            format!("A{}", &ct[1..])
        };
        recs.get_mut(&key).unwrap()["ct"] = serde_json::Value::String(flipped);
    });
    assert!(matches!(bob.open_vault(&v2).await, Err(Error::Rollback(_))));
}

#[tokio::test]
async fn sharing_and_removal_rotate_keys() {
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:alice").await;
    let (bob, _) = account(&net, "did:bob").await;
    let team = alice
        .create_vault("Team", SpacePolicy::Members, None)
        .await
        .unwrap();
    alice
        .put_item(&team, login("aws", "root-pw"))
        .await
        .unwrap();
    alice.share(&team, "did:bob", Role::Writer).await.unwrap();

    let bob_view = bob.open_vault(&team).await.unwrap();
    assert_eq!(bob_view.name, "Team");
    assert_eq!(
        bob_view.item("aws").unwrap().plaintext.fields["password"],
        "root-pw"
    );
    bob.put_item(&team, login("gcp", "bob-wrote-this"))
        .await
        .unwrap();
    assert_eq!(
        alice
            .open_vault(&team)
            .await
            .unwrap()
            .item("gcp")
            .unwrap()
            .plaintext
            .fields["password"],
        "bob-wrote-this"
    );

    let epoch = alice.unshare(&team, "did:bob").await.unwrap();
    assert_eq!(epoch, 2);
    let view = alice.open_vault(&team).await.unwrap();
    assert_eq!(view.epoch(), 2);
    assert!(view.item("aws").unwrap().plaintext.needs_rotation);
    assert!(
        view.item("gcp").unwrap().plaintext.needs_rotation,
        "bob's item survives his removal"
    );
    assert!(bob.open_vault(&team).await.is_err());
}

#[tokio::test]
async fn writers_cannot_change_membership_and_readers_cannot_write() {
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:alice").await;
    let (bob, _) = account(&net, "did:bob").await;
    let (carol, _) = account(&net, "did:carol").await;
    let team = alice
        .create_vault("Team", SpacePolicy::Members, None)
        .await
        .unwrap();
    alice.share(&team, "did:bob", Role::Writer).await.unwrap();
    alice.share(&team, "did:carol", Role::Reader).await.unwrap();
    assert!(matches!(
        bob.share(&team, "did:carol", Role::Owner).await,
        Err(Error::NotAuthorized(_))
    ));
    assert!(matches!(
        carol.put_item(&team, login("x", "y")).await,
        Err(Error::NotAuthorized(_))
    ));
}

#[tokio::test]
async fn pairing_enrolls_a_device_that_can_open_vaults() {
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:alice").await;
    let v = personal("did:alice");
    alice.put_item(&v, login("github", "pw")).await.unwrap();

    let secret = PairingSecret::generate();
    let (root, _) = alice.my_records().await.unwrap();
    let sponsor = Sponsor::new(SponsorContext {
        secret: secret.clone(),
        did: "did:alice".into(),
        account: alice.identity().account().unwrap().clone(),
        root,
        now: 1,
    });
    let joiner = Joiner::new(JoinerContext {
        secret,
        keys: DeviceKeys::generate(),
        name: "phone".into(),
        kind: DeviceKind::Full,
    });

    // Drive both machines, carrying messages between them by hand.
    let (mut joiner, fx) = joiner.handle(JoinerEvent::Begin).unwrap();
    let mut to_sponsor: Vec<PairingMessage> = fx
        .into_iter()
        .filter_map(|e| match e {
            JoinerEffect::Send(m) => Some(m),
            _ => None,
        })
        .collect();
    let mut sponsor = sponsor;
    let mut identity = None;
    while !sponsor.is_terminal() {
        let mut to_joiner = vec![];
        for msg in to_sponsor.drain(..) {
            let (s, fx) = sponsor.handle(SponsorEvent::Received(msg)).unwrap();
            sponsor = s;
            for e in fx {
                match e {
                    SponsorEffect::AskApproval(_) => {
                        let (s, fx2) = sponsor.handle(SponsorEvent::Approved).unwrap();
                        sponsor = s;
                        for e2 in fx2 {
                            match e2 {
                                SponsorEffect::PublishDevice(c) => {
                                    alice.network().publish_device(&c).await.unwrap();
                                }
                                SponsorEffect::Send(m) => to_joiner.push(m),
                                _ => {}
                            }
                        }
                    }
                    SponsorEffect::WrapVaultKeys(device) => {
                        assert_eq!(alice.wrap_for_new_device(&device).await.unwrap(), 1);
                    }
                    _ => {}
                }
            }
        }
        for msg in to_joiner {
            let (j, fx) = joiner.handle(JoinerEvent::Received(msg)).unwrap();
            joiner = j;
            for e in fx {
                match e {
                    JoinerEffect::Send(m) => to_sponsor.push(m),
                    JoinerEffect::StoreIdentity(id, _) => identity = Some(*id),
                    JoinerEffect::ShowSas(_) => {}
                }
            }
        }
    }

    let phone = Engine::new(
        net.client("did:alice", "did:alice.test"),
        MemoryTrust::default(),
        SystemClock,
        identity.unwrap(),
    );
    let view = phone.open_vault(&v).await.unwrap();
    assert_eq!(
        view.item("github").unwrap().plaintext.fields["password"],
        "pw"
    );
}

#[tokio::test]
async fn recovery_kit_restores_access_on_a_new_device() {
    let net = MemoryNetwork::new();
    let (alice, kit) = account(&net, "did:alice").await;
    let v = personal("did:alice");
    alice.put_item(&v, login("github", "pw")).await.unwrap();
    drop(alice);

    let restored = Engine::recover(
        net.client("did:alice", "did:alice.test"),
        MemoryTrust::default(),
        SystemClock,
        &kit,
        "new laptop",
    )
    .await
    .unwrap();
    let view = restored.open_vault(&v).await.unwrap();
    assert_eq!(
        view.item("github").unwrap().plaintext.fields["password"],
        "pw"
    );
    assert!(
        Engine::recover(
            net.client("did:alice", "x"),
            MemoryTrust::default(),
            SystemClock,
            &RecoveryKit::generate(),
            "evil"
        )
        .await
        .is_err()
    );
}

#[tokio::test]
async fn revoked_devices_lose_access_to_new_epochs() {
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:alice").await;
    let v = personal("did:alice");
    alice.put_item(&v, login("github", "pw")).await.unwrap();

    let stolen = DeviceKeys::generate();
    alice
        .certify(&stolen.public(), "stolen phone", DeviceKind::Full)
        .await
        .unwrap();
    alice.open_vault(&v).await.unwrap(); // repairs envelopes for the new device
    let thief = Engine::new(
        net.client("did:alice", "did:alice.test"),
        MemoryTrust::default(),
        SystemClock,
        LocalIdentity {
            did: "did:alice".into(),
            device: stolen.clone(),
            kind: DeviceKind::Full,
            name: "stolen".into(),
            account: None,
        },
    );
    assert!(thief.open_vault(&v).await.is_ok());

    let rotated = alice.revoke_device(&stolen.id()).await.unwrap();
    assert_eq!(rotated.len(), 1);
    assert!(thief.open_vault(&v).await.is_err());
    assert_eq!(alice.open_vault(&v).await.unwrap().epoch(), 2);
}

#[tokio::test]
async fn bundles_deliver_env_to_machines() {
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:alice").await;
    let prod = alice
        .create_vault("api/prod", SpacePolicy::Members, None)
        .await
        .unwrap();
    alice
        .put_item(
            &prod,
            ItemInput {
                name: "api".into(),
                kind: ItemKind::Env,
                fields: BTreeMap::from([("DATABASE_URL".into(), "postgres://prod".into())]),
                notes: None,
            },
        )
        .await
        .unwrap();
    let machine = DeviceKeys::generate();
    let b = alice
        .seal_bundle(&prod, &MachinePublic::of(&machine), 3600)
        .await
        .unwrap();
    let anchor = alice.trust_anchor().await.unwrap();
    let env = bundle::open(&b, &machine, &anchor, SystemClock.now()).unwrap();
    assert_eq!(env["DATABASE_URL"], "postgres://prod");
}
