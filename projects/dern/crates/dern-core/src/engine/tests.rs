//! End-to-end scenarios against the in-memory network.

use std::collections::{BTreeMap, BTreeSet};

use super::*;
use crate::bundle::{self, MachinePublic, TrustAnchor};
use crate::cert::{self, VerifiedAccount};
use crate::encoding::Bytes;
use crate::export_auth::{ExportAuthorization, ExportFormat, MAX_EXPORT_REAUTH_AGE_SECS};
use crate::fsm::StateMachine as _;
use crate::item::{self, ItemPlaintext, ItemType, SealItem};
use crate::keys::{AccountKeys, DeviceKeys, DeviceKind, LocalIdentity};
use crate::membership::{self, NewEntry, Role};
use crate::nsid;
use crate::pairing::{
    Certifier, Joiner, JoinerContext, JoinerEffect, JoinerEvent, PairingMessage, PairingSecret,
    Sponsor, SponsorContext, SponsorEffect, SponsorEvent,
};
use crate::ports::memory::{MemoryClient, MemoryNetwork, MemoryTrust};
use crate::ports::{Clock, ItemMark, SpacePolicy, SystemClock, VaultTransport as _};
use crate::records::{ItemRecord, RootRecord};
use crate::vault::VaultKey;
use crate::view::{self, ViewContext};
use crate::{Error, Result};

type TestEngine = Engine<MemoryClient, MemoryTrust, SystemClock>;

async fn account(net: &MemoryNetwork, did: &str) -> (TestEngine, AccountKeys) {
    Engine::test_account(
        net.client(did, &format!("{did}.test")),
        MemoryTrust::default(),
        SystemClock,
        "laptop",
    )
    .await
    .unwrap()
}

/// What the identity space of `did` holds now, verified from scratch.
fn identity_now(net: &MemoryNetwork, did: &str) -> crate::identity::IdentityCommit {
    crate::identity::check(did, &net.identity_of(did), None, None, &BTreeSet::new()).unwrap()
}

/// Lets each account read the other's identity, as both do when they start
/// a short-code introduction.
async fn let_read<C1: Clock, C2: Clock>(
    a: &Engine<MemoryClient, MemoryTrust, C1>,
    b: &Engine<MemoryClient, MemoryTrust, C2>,
) {
    let a_did = a.identity().did.clone();
    let b_did = b.identity().did.clone();
    a.share_identity_with(&BTreeSet::from([b_did]))
        .await
        .unwrap();
    b.share_identity_with(&BTreeSet::from([a_did]))
        .await
        .unwrap();
}

/// Has each account confirm the other's fingerprint, as two people would by
/// comparing `dern anchor` output out of band.
async fn introduce<C1: Clock, C2: Clock>(
    a: &Engine<MemoryClient, MemoryTrust, C1>,
    b: &Engine<MemoryClient, MemoryTrust, C2>,
) {
    let_read(a, b).await;
    a.confirm_account(&b.trust_anchor().await.unwrap())
        .await
        .unwrap();
    b.confirm_account(&a.trust_anchor().await.unwrap())
        .await
        .unwrap();
}

fn login(name: &str, password: &str) -> ItemInput {
    ItemInput {
        name: name.into(),
        kind: ItemType::parse("#Login").unwrap(),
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
async fn autofill_creation_never_replaces_a_matching_title() {
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let v = personal("did:plc:alice");
    alice
        .create_login(&v, login("Sign in", "first"))
        .await
        .unwrap();
    assert!(
        alice
            .create_login(&v, login("Sign in", "second"))
            .await
            .is_err()
    );
    let view = alice.open_vault(&v).await.unwrap();
    assert_eq!(
        view.item("Sign in").unwrap().plaintext.fields["password"],
        "first"
    );
    assert!(
        alice
            .create_login(&v, login(".reserved", "pw"))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn personal_vault_round_trip_and_updates() {
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let v = personal("did:plc:alice");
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
    let (alice, _) = account(&net, "did:plc:alice").await;
    let v = personal("did:plc:alice");
    let first = alice.put_item(&v, login("bank", "old")).await.unwrap();
    alice.put_item(&v, login("bank", "new")).await.unwrap();
    alice.open_vault(&v).await.unwrap();

    // A PDS that hides the newest version is caught.
    net.tamper(&v, "did:plc:alice", |recs| {
        recs.retain(|(c, k), _| {
            !(c == nsid::ITEM && *k == ItemRecord::rkey_for(&first.item_id, 2))
        });
    });
    assert!(matches!(
        alice.open_vault(&v).await,
        Err(Error::Rollback(_))
    ));

    // One that flips a ciphertext bit can only hide the item: the forged
    // version is never shown.
    let net2 = MemoryNetwork::new();
    let (bob, _) = account(&net2, "did:plc:bob").await;
    let v2 = personal("did:plc:bob");
    let rec = bob.put_item(&v2, login("mail", "pw")).await.unwrap();
    bob.open_vault(&v2).await.unwrap();
    net2.tamper(&v2, "did:plc:bob", |recs| {
        let key = (nsid::ITEM.to_owned(), ItemRecord::rkey_for(&rec.item_id, 1));
        let ct = recs[&key]["ct"].as_str().unwrap().to_owned();
        let flipped = if ct.starts_with('A') {
            ct.replacen('A', "B", 1)
        } else {
            format!("A{}", &ct[1..])
        };
        recs.get_mut(&key).unwrap()["ct"] = serde_json::Value::String(flipped);
    });
    let view = bob.open_vault(&v2).await.unwrap();
    assert!(view.item("mail").is_err());
    assert!(view.warnings.iter().any(|w| w.contains("missing")));
}

#[tokio::test]
async fn sharing_and_removal_rotate_keys() {
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let (bob, _) = account(&net, "did:plc:bob").await;
    introduce(&alice, &bob).await;
    let team = alice
        .create_vault("Team", SpacePolicy::Members, None)
        .await
        .unwrap();
    alice
        .put_item(&team, login("aws", "root-pw"))
        .await
        .unwrap();
    alice
        .share(&team, "did:plc:bob", Role::Writer, None)
        .await
        .unwrap();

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

    let epoch = alice.unshare(&team, "did:plc:bob").await.unwrap();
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
    let (alice, _) = account(&net, "did:plc:alice").await;
    let (bob, _) = account(&net, "did:plc:bob").await;
    let (carol, _) = account(&net, "did:plc:carol").await;
    introduce(&alice, &bob).await;
    introduce(&alice, &carol).await;
    let team = alice
        .create_vault("Team", SpacePolicy::Members, None)
        .await
        .unwrap();
    alice
        .share(&team, "did:plc:bob", Role::Writer, None)
        .await
        .unwrap();
    alice
        .share(&team, "did:plc:carol", Role::Reader, None)
        .await
        .unwrap();
    assert!(matches!(
        bob.share(&team, "did:plc:carol", Role::Owner, None).await,
        Err(Error::NotAuthorized(_))
    ));
    assert!(matches!(
        carol
            .stage_item(&team, login("x", "y").into(), None, true)
            .await,
        Err(Error::NotAuthorized(_))
    ));
    assert!(matches!(
        carol.put_item(&team, login("x", "y")).await,
        Err(Error::NotAuthorized(_))
    ));
}

/// Pairs a new full device named `name` through `sponsor`, carrying the
/// messages between the two state machines by hand, and returns its
/// identity.
async fn pair<C: Clock>(
    sponsor_engine: &Engine<MemoryClient, MemoryTrust, C>,
    certifier: Certifier,
    root: RootRecord,
    name: &str,
) -> Result<(LocalIdentity, RootRecord)> {
    let secret = PairingSecret::generate();
    let sponsor = Sponsor::new(SponsorContext {
        secret: secret.clone(),
        did: sponsor_engine.identity().did.clone(),
        certifier,
        root,
        now: 1,
    });
    let joiner = Joiner::new(JoinerContext {
        secret,
        expected_did: sponsor_engine.identity().did.clone(),
        keys: DeviceKeys::generate(),
        name: name.into(),
        kind: DeviceKind::Full,
    });

    let (mut joiner, fx) = joiner.handle(JoinerEvent::Begin)?;
    let mut to_sponsor: Vec<PairingMessage> = fx
        .into_iter()
        .filter_map(|e| match e {
            JoinerEffect::Send(m) => Some(m),
            _ => None,
        })
        .collect();
    let mut sponsor = sponsor;
    let mut identity = None;
    let mut stored_root = None;
    while !sponsor.is_terminal() {
        let mut to_joiner = vec![];
        for msg in to_sponsor.drain(..) {
            let (s, fx) = sponsor.handle(SponsorEvent::Received(msg))?;
            sponsor = s;
            for e in fx {
                match e {
                    SponsorEffect::AskApproval(_) => {
                        let (s, fx2) = sponsor.handle(SponsorEvent::Approved)?;
                        sponsor = s;
                        for e2 in fx2 {
                            match e2 {
                                SponsorEffect::PublishDevice(c) => {
                                    sponsor_engine.publish_device(&c).await?;
                                }
                                SponsorEffect::Send(m) => to_joiner.push(m),
                                _ => {}
                            }
                        }
                    }
                    SponsorEffect::WrapVaultKeys(device) => {
                        sponsor_engine.wrap_for_new_device(&device).await?;
                    }
                    SponsorEffect::Send(m) => to_joiner.push(m),
                    SponsorEffect::PublishDevice(_) => {}
                }
            }
        }
        if to_joiner.is_empty() && to_sponsor.is_empty() && !sponsor.is_terminal() {
            return Err(Error::Protocol("pairing stalled".into()));
        }
        for msg in to_joiner {
            let (j, fx) = joiner.handle(JoinerEvent::Received(msg))?;
            joiner = j;
            for e in fx {
                match e {
                    JoinerEffect::Send(m) => to_sponsor.push(m),
                    JoinerEffect::StoreIdentity(id, r) => {
                        identity = Some(*id);
                        stored_root = Some(r);
                    }
                    JoinerEffect::AskApproval(_) => {
                        let (j2, fx2) = joiner.handle(JoinerEvent::Approved)?;
                        joiner = j2;
                        for e2 in fx2 {
                            match e2 {
                                JoinerEffect::Send(m) => to_sponsor.push(m),
                                JoinerEffect::StoreIdentity(id, r) => {
                                    identity = Some(*id);
                                    stored_root = Some(r);
                                }
                                JoinerEffect::AskApproval(_) => {}
                            }
                        }
                    }
                }
            }
        }
    }
    match (identity, stored_root) {
        (Some(id), Some(r)) => Ok((id, r)),
        _ => Err(Error::Protocol("joiner did not enrol".into())),
    }
}

async fn engine_for(net: &MemoryNetwork, paired: (LocalIdentity, RootRecord)) -> TestEngine {
    let (identity, root) = paired;
    let did = identity.did.clone();
    let trust = MemoryTrust::default();
    let key = crate::crypto::VerifyingKey::from_bytes(&root.root_key).unwrap();
    trust.pin_root(&did, &key).await.unwrap();
    Engine::new(
        net.client(&did, &format!("{did}.test")),
        trust,
        SystemClock,
        identity,
    )
}

#[tokio::test]
async fn pairing_enrolls_a_device_that_can_open_vaults() {
    let net = MemoryNetwork::new();
    let (alice, kit) = account(&net, "did:plc:alice").await;
    let v = personal("did:plc:alice");
    alice.put_item(&v, login("github", "pw")).await.unwrap();
    assert!(
        alice.identity().account.is_none(),
        "no device keeps the account keys"
    );

    let (root, _) = alice.my_records().await.unwrap();
    let paired = pair(&alice, Certifier::Root(kit.clone()), root, "phone")
        .await
        .unwrap();
    let phone = engine_for(&net, paired).await;
    let view = phone.open_vault(&v).await.unwrap();
    assert_eq!(
        view.item("github").unwrap().plaintext.fields["password"],
        "pw"
    );
}

#[tokio::test]
async fn devices_vouch_for_new_devices_without_the_kit() {
    let net = MemoryNetwork::new();
    let (laptop, _kit) = account(&net, "did:plc:alice").await;
    let (bob, _) = account(&net, "did:plc:bob").await;
    introduce(&laptop, &bob).await;
    let v = personal("did:plc:alice");
    laptop.put_item(&v, login("github", "pw")).await.unwrap();
    let team = laptop
        .create_vault("Team", SpacePolicy::Members, None)
        .await
        .unwrap();
    laptop
        .share(&team, "did:plc:bob", Role::Writer, None)
        .await
        .unwrap();

    // The laptop vouches for a phone, and the phone for a tablet.
    let (root, certifier) = laptop.vouching_certifier().await.unwrap();
    let phone = engine_for(&net, pair(&laptop, certifier, root, "phone").await.unwrap()).await;
    assert_eq!(
        phone
            .open_vault(&v)
            .await
            .unwrap()
            .item("github")
            .unwrap()
            .plaintext
            .fields["password"],
        "pw"
    );
    let (root, certifier) = phone.vouching_certifier().await.unwrap();
    let tablet = engine_for(&net, pair(&phone, certifier, root, "tablet").await.unwrap()).await;
    assert!(tablet.open_vault(&v).await.is_ok());
    let (_, chain) = tablet.my_chain().await.unwrap();
    assert_eq!(chain.len(), 3, "tablet, phone, laptop");
    let devices = laptop.devices().await.unwrap();
    assert_eq!(
        devices.devices[&tablet.identity().device.id()].issuer,
        Some(phone.identity().device.id())
    );

    // Other accounts accept items a vouched device writes.
    tablet
        .put_item(&team, login("aws", "from-tablet"))
        .await
        .unwrap_or_else(|e| panic!("tablet writes: {e}"));
    introduce(&bob, &tablet).await;
    let seen = bob.open_vault(&team).await.unwrap();
    assert_eq!(
        seen.item("aws").unwrap().plaintext.fields["password"],
        "from-tablet"
    );

    // A vouched device issues bundles that machines accept.
    laptop
        .put_item(&team, env_item("app", &[("TOKEN", "t0k")]))
        .await
        .unwrap();
    let machine = DeviceKeys::generate();
    let sealed = tablet
        .seal_bundle(&team, &MachinePublic::of(&machine), 60)
        .await
        .unwrap();
    assert_eq!(sealed.issuer_chain.len(), 2);
    let anchor = tablet.trust_anchor().await.unwrap();
    let (env, _) = bundle::open(
        &sealed,
        &machine,
        &anchor,
        &bundle::ReplayGuard::default(),
        SystemClock.now(),
    )
    .unwrap();
    assert_eq!(env["TOKEN"], "t0k");
    // Without the chain, the machine cannot tell who vouched for the tablet.
    let mut unchained = sealed.clone();
    unchained.issuer_chain.clear();
    assert!(
        bundle::open(
            &unchained,
            &machine,
            &anchor,
            &bundle::ReplayGuard::default(),
            SystemClock.now()
        )
        .is_err()
    );
}

#[tokio::test]
async fn revoking_a_device_revokes_every_device_it_vouched_for() {
    let net = MemoryNetwork::new();
    let (laptop, kit) = account(&net, "did:plc:alice").await;
    let v = personal("did:plc:alice");
    laptop.put_item(&v, login("github", "pw")).await.unwrap();
    let (root, certifier) = laptop.vouching_certifier().await.unwrap();
    let phone = engine_for(&net, pair(&laptop, certifier, root, "phone").await.unwrap()).await;
    let (root, certifier) = phone.vouching_certifier().await.unwrap();
    let tablet = engine_for(&net, pair(&phone, certifier, root, "tablet").await.unwrap()).await;
    let phone_id = phone.identity().device.id();
    let tablet_id = tablet.identity().device.id();

    // The tablet cannot revoke the phone that vouched for it: that would
    // revoke the tablet too.
    assert!(tablet.revoke_device(&kit, &phone_id).await.is_err());

    let outcome = laptop.revoke_device(&kit, &phone_id).await.unwrap();
    assert_eq!(outcome.failed, []);
    let devices = laptop.devices().await.unwrap();
    assert!(!devices.devices.contains_key(&phone_id));
    assert!(!devices.devices.contains_key(&tablet_id));
    assert!(devices.revoked.contains(&tablet_id));
    assert!(tablet.open_vault(&v).await.is_err());
    assert!(phone.open_vault(&v).await.is_err());
    let view = laptop.open_vault(&v).await.unwrap();
    assert_eq!(view.epoch(), 2);
    assert!(
        !view.has_envelope(view.epoch(), "did:plc:alice", Some(&tablet_id.0)),
        "the new key is not wrapped to a device below a revoked one"
    );
    // Neither can vouch any more.
    assert!(tablet.vouching_certifier().await.is_err());
    assert!(phone.vouching_certifier().await.is_err());
}

#[tokio::test]
async fn a_stolen_device_cannot_add_devices_once_revoked() {
    let net = MemoryNetwork::new();
    let (laptop, kit) = account(&net, "did:plc:alice").await;
    let v = personal("did:plc:alice");
    laptop.put_item(&v, login("github", "pw")).await.unwrap();
    let (root, certifier) = laptop.vouching_certifier().await.unwrap();
    let phone = engine_for(&net, pair(&laptop, certifier, root, "phone").await.unwrap()).await;
    let stolen = phone.identity().device.clone();
    laptop.revoke_device(&kit, &stolen.id()).await.unwrap();

    // The thief signs a certificate with the stolen key, backdated, and the
    // host publishes it.
    let evil = DeviceKeys::generate();
    let cert = cert::vouch_for_device(
        "did:plc:alice",
        &kit.root().verifying_key(),
        &stolen,
        &evil.public(),
        "evil",
        DeviceKind::Full,
        0,
    )
    .unwrap();
    // The host serves it beside the covered records: no head lists it.
    net.tamper_identity("did:plc:alice", |records| {
        records.push(crate::identity::device_raw("did:plc:alice", &cert));
    });
    let devices = laptop.devices().await.unwrap();
    assert!(!devices.devices.contains_key(&evil.id()));
    let thief = device_of(&net, "did:plc:alice", &evil, "evil");
    assert!(thief.open_vault(&v).await.is_err());
    // A head the stolen key signs is refused: it no longer counts.
    forge_head(&net, "did:plc:alice", &stolen, |records| {
        records.devices.push(cert.clone());
    });
    assert!(matches!(
        laptop.devices().await,
        Err(Error::NotAuthorized(_))
    ));
}

/// Writes the next identity head of `did` as `signer`, covering what the
/// newest head covers changed by `change`, as a thief with the account's
/// PDS session and a device key might.
fn forge_head(
    net: &MemoryNetwork,
    did: &str,
    signer: &DeviceKeys,
    change: impl FnOnce(&mut crate::cert::AccountRecords),
) {
    let served = net.identity_of(did);
    let state = crate::identity::writer_state(did, &served, None).unwrap();
    let mut records = state.records;
    change(&mut records);
    let head =
        crate::identity::sign_head(did, state.head, &records, &signer.id(), signer.signer(), 1);
    net.tamper_identity(did, |served| {
        for raw in crate::identity::raws(did, &records) {
            if !served.iter().any(|s| s.rkey == raw.rkey) {
                served.push(raw);
            }
        }
        served.push(head.raw());
    });
}

#[tokio::test]
async fn forged_vouches_are_ignored() {
    let net = MemoryNetwork::new();
    let (laptop, kit) = account(&net, "did:plc:alice").await;
    let laptop_keys = laptop.identity().device.clone();

    // Vouched for by a machine: machines cannot add devices.
    let machine = DeviceKeys::generate();
    laptop
        .certify(&kit, &machine.public(), "ci", DeviceKind::Machine)
        .await
        .unwrap();
    let root_vk = kit.root().verifying_key();
    let vouch = |issuer: &DeviceKeys, dev: &DeviceKeys, name: &str, kind: DeviceKind| {
        cert::vouch_for_device(
            "did:plc:alice",
            &root_vk,
            issuer,
            &dev.public(),
            name,
            kind,
            1,
        )
        .unwrap()
    };
    let dev_a = DeviceKeys::generate();
    let by_machine = vouch(&machine, &dev_a, "a", DeviceKind::Full);
    // Vouched for by a device the account never certified.
    let stranger = DeviceKeys::generate();
    let dev_b = DeviceKeys::generate();
    let by_stranger = vouch(&stranger, &dev_b, "b", DeviceKind::Full);
    // Claims the laptop as issuer but is signed by another key.
    let dev_c = DeviceKeys::generate();
    let mut wrong_sig = vouch(&stranger, &dev_c, "c", DeviceKind::Full);
    wrong_sig.issuer = Some(laptop_keys.id());
    // A real vouch whose details the host changed.
    let dev_d = DeviceKeys::generate();
    let mut altered = vouch(&laptop_keys, &dev_d, "d", DeviceKind::Machine);
    altered.kind = DeviceKind::Full;
    // A root-style transcript signed by a device.
    let dev_e = DeviceKeys::generate();
    let mut unmarked = vouch(&laptop_keys, &dev_e, "e", DeviceKind::Full);
    unmarked.issuer = None;
    // Two devices vouching for each other, with no path to the root.
    let (dev_f, dev_g) = (DeviceKeys::generate(), DeviceKeys::generate());
    let f_by_g = vouch(&dev_g, &dev_f, "f", DeviceKind::Full);
    let g_by_f = vouch(&dev_f, &dev_g, "g", DeviceKind::Full);

    for cert in [
        &by_machine,
        &by_stranger,
        &wrong_sig,
        &altered,
        &unmarked,
        &f_by_g,
        &g_by_f,
    ] {
        laptop.publish_device(cert).await.unwrap();
    }
    let devices = laptop.devices().await.unwrap();
    for keys in [&dev_a, &dev_b, &dev_c, &dev_d, &dev_e, &dev_f, &dev_g] {
        assert!(!devices.devices.contains_key(&keys.id()));
        assert!(!devices.revoked_devices.contains_key(&keys.id()));
    }
    assert_eq!(devices.devices.len(), 2, "laptop and machine");
}

#[tokio::test]
async fn account_key_restores_access_on_a_new_device() {
    let net = MemoryNetwork::new();
    let (alice, kit) = account(&net, "did:plc:alice").await;
    let v = personal("did:plc:alice");
    alice.put_item(&v, login("github", "pw")).await.unwrap();
    drop(alice);

    let (restored, failed) = Engine::test_recover(
        net.client("did:plc:alice", "did:plc:alice.test"),
        MemoryTrust::default(),
        SystemClock,
        &kit,
        "new laptop",
    )
    .await
    .unwrap();
    assert_eq!(failed, []);
    assert!(restored.identity().account.is_none());
    let view = restored.open_vault(&v).await.unwrap();
    assert_eq!(
        view.item("github").unwrap().plaintext.fields["password"],
        "pw"
    );
    assert!(
        view.has_envelope(
            view.epoch(),
            "did:plc:alice",
            Some(&restored.identity().device.id().0)
        ),
        "recovery wraps the vault key to the new device"
    );
    assert!(
        Engine::test_recover(
            net.client("did:plc:alice", "x"),
            MemoryTrust::default(),
            SystemClock,
            &AccountKeys::generate(),
            "evil"
        )
        .await
        .is_err()
    );
}

#[tokio::test]
async fn revoked_devices_lose_access_to_new_epochs() {
    let net = MemoryNetwork::new();
    let (alice, kit) = account(&net, "did:plc:alice").await;
    let v = personal("did:plc:alice");
    alice.put_item(&v, login("github", "pw")).await.unwrap();
    let before_revocation = net.identity_of("did:plc:alice");

    let stolen = DeviceKeys::generate();
    alice
        .certify(&kit, &stolen.public(), "stolen phone", DeviceKind::Full)
        .await
        .unwrap();
    alice.open_vault(&v).await.unwrap(); // repairs envelopes for the new device
    let thief = Engine::new(
        net.client("did:plc:alice", "did:plc:alice.test"),
        MemoryTrust::default(),
        SystemClock,
        LocalIdentity {
            did: "did:plc:alice".into(),
            device: stolen.clone(),
            kind: DeviceKind::Full,
            name: "stolen".into(),
            account: None,
        },
    );
    assert!(thief.open_vault(&v).await.is_ok());

    // A wrong kit is refused.
    assert!(
        alice
            .revoke_device(&AccountKeys::generate(), &stolen.id())
            .await
            .is_err()
    );
    let outcome = alice.revoke_device(&kit, &stolen.id()).await.unwrap();
    assert_eq!(outcome.rotated.len(), 1);
    assert_eq!(outcome.failed, []);
    assert!(thief.open_vault(&v).await.is_err());
    let view = alice.open_vault(&v).await.unwrap();
    assert_eq!(view.epoch(), 2);
    assert!(view.item("github").unwrap().plaintext.needs_rotation);

    // A PDS that later hides the revocation by serving the identity as it
    // was before does not bring the device back: the head is too old.
    net.tamper_identity("did:plc:alice", |r| *r = before_revocation);
    assert!(matches!(alice.devices().await, Err(Error::Rollback(_))));
    // Nor does one that withholds only the revocation record.
    net.tamper_identity("did:plc:alice", |r| {
        r.retain(|rec| rec.collection != nsid::REVOCATION);
    });
    assert!(matches!(alice.devices().await, Err(Error::Rollback(_))));
}

#[tokio::test]
async fn bundles_deliver_env_to_machines() {
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let prod = alice
        .create_vault("api/prod", SpacePolicy::Members, None)
        .await
        .unwrap();
    alice
        .put_item(
            &prod,
            ItemInput {
                name: "api".into(),
                kind: ItemType::parse("#Env").unwrap(),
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
    let (env, _) = bundle::open(
        &b,
        &machine,
        &anchor,
        &bundle::ReplayGuard::default(),
        SystemClock.now(),
    )
    .unwrap();
    assert_eq!(env["DATABASE_URL"], "postgres://prod");
}

/// A fixed clock for expiry tests.
#[derive(Clone)]
struct FixedClock(std::sync::Arc<std::sync::atomic::AtomicU64>);

impl Clock for FixedClock {
    fn now(&self) -> u64 {
        self.0.load(std::sync::atomic::Ordering::SeqCst)
    }
}

#[tokio::test]
async fn ttl_grants_are_swept_with_rotation() {
    let net = MemoryNetwork::new();
    let time = FixedClock(std::sync::Arc::new(std::sync::atomic::AtomicU64::new(
        1_000,
    )));
    let (alice, _) = Engine::test_account(
        net.client("did:plc:alice", "alice.test"),
        MemoryTrust::default(),
        time.clone(),
        "laptop",
    )
    .await
    .unwrap();
    let (bob, _) = account(&net, "did:plc:bob").await;
    introduce(&alice, &bob).await;
    let team = alice
        .create_vault("Team", SpacePolicy::Members, None)
        .await
        .unwrap();
    alice.put_item(&team, login("aws", "pw")).await.unwrap();
    assert!(
        alice
            .share(&team, "did:plc:bob", Role::Reader, Some(999))
            .await
            .is_err(),
        "past expiry"
    );
    alice
        .share(&team, "did:plc:bob", Role::Reader, Some(2_000))
        .await
        .unwrap();
    assert!(bob.open_vault(&team).await.is_ok());

    assert!(
        alice.sweep(&team).await.unwrap().is_empty(),
        "not expired yet"
    );
    time.0.store(2_000, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(alice.sweep(&team).await.unwrap(), ["did:plc:bob"]);
    assert!(bob.open_vault(&team).await.is_err());
    assert_eq!(alice.open_vault(&team).await.unwrap().epoch(), 2);
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn an_expired_writers_genuine_versions_stay_links_but_forged_ones_stay_out() {
    let net = MemoryNetwork::new();
    let time = FixedClock(std::sync::Arc::new(std::sync::atomic::AtomicU64::new(
        1_000,
    )));
    let mut engines = Vec::new();
    for did in [
        "did:plc:alice",
        "did:plc:bob",
        "did:plc:carol",
        "did:plc:dave",
    ] {
        let (engine, _) = Engine::test_account(
            net.client(did, &format!("{did}.test")),
            MemoryTrust::default(),
            time.clone(),
            "laptop",
        )
        .await
        .unwrap();
        engines.push(engine);
    }
    let [alice, bob, carol, dave] = <[_; 4]>::try_from(engines).ok().unwrap();
    for other in [&bob, &carol, &dave] {
        introduce(&alice, other).await;
    }
    let team = alice
        .create_vault("Team", SpacePolicy::Members, None)
        .await
        .unwrap();
    alice
        .share(&team, "did:plc:bob", Role::Writer, Some(2_000))
        .await
        .unwrap();
    for did in ["did:plc:carol", "did:plc:dave"] {
        alice.share(&team, did, Role::Writer, None).await.unwrap();
    }

    // Bob writes v1 before his grant expires and Carol edits it.
    time.0.store(1_500, std::sync::atomic::Ordering::SeqCst);
    bob.put_item(&team, login("shared", "bob-v1"))
        .await
        .unwrap();
    time.0.store(1_600, std::sync::atomic::Ordering::SeqCst);
    carol
        .put_item(&team, login("shared", "carol-v2"))
        .await
        .unwrap();
    let v2 = carol
        .open_vault(&team)
        .await
        .unwrap()
        .item("shared")
        .unwrap()
        .record
        .clone();
    // A rotation re-encrypts it as v3 in epoch 2. Bob keeps epoch 1's key.
    alice.rotate(&team).await.unwrap();
    let bob_view = bob.open_vault(&team).await.unwrap();
    let v3 = bob_view.item("shared").unwrap().record.clone();
    assert_eq!(v3.epoch, 2);
    // In the current epoch, Bob writes another item that Carol then edits.
    time.0.store(1_800, std::sync::atomic::Ordering::SeqCst);
    bob.put_item(&team, login("current", "bob-v1"))
        .await
        .unwrap();
    time.0.store(1_900, std::sync::atomic::Ordering::SeqCst);
    carol
        .put_item(&team, login("current", "carol-v2"))
        .await
        .unwrap();

    // After expiry Bob signs versions backdated to before it: one on top of
    // the current version, and a fork in epoch 1, where only history (from
    // which a restore makes it live) would show it.
    time.0.store(2_100, std::sync::atomic::Ordering::SeqCst);
    for (epoch, version, prev) in [(2, 4, v3.digest()), (1, 3, v2.digest())] {
        let forged = item::seal(
            &SealItem {
                vault: &team,
                item_id: &v2.item_id,
                epoch,
                key: &bob_view.keys[&epoch],
                version,
                prev: Some(prev),
                created_at: Some(1_650),
                author: &bob.author(),
            },
            bob.identity().device.signer(),
            &{
                let mut pt = ItemPlaintext::new("shared", ItemType::parse("#Login").unwrap());
                pt.fields = BTreeMap::from([("password".into(), "forged".into())]);
                pt
            },
        )
        .unwrap();
        bob.network()
            .put_record(
                &team,
                &RawRecord {
                    collection: nsid::ITEM.into(),
                    rkey: ItemRecord::rkey_for(&v2.item_id, version),
                    value: crate::records::to_value(&forged),
                },
            )
            .await
            .unwrap();
    }

    // Dave opens the vault for the first time, with no high-water mark for
    // the item: Carol's edit stays live on top of Bob's genuine v1, and the
    // forgeries are ignored.
    let view = dave.open_vault(&team).await.unwrap();
    assert_eq!(
        view.item("shared").unwrap().plaintext.fields["password"],
        "carol-v2"
    );
    let passwords: Vec<&str> = view
        .item_versions(&v2.item_id)
        .iter()
        .map(|v| v.plaintext.fields["password"].as_str())
        .collect();
    assert_eq!(passwords, ["bob-v1", "carol-v2", "carol-v2"]);
    let current = view.item("current").unwrap();
    assert_eq!(current.plaintext.fields["password"], "carol-v2");
    assert_eq!(view.item_versions(&current.record.item_id).len(), 2);
}

#[tokio::test]
async fn sharing_one_item_leaves_a_link() {
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let (bob, _) = account(&net, "did:plc:bob").await;
    introduce(&alice, &bob).await;
    let v = personal("did:plc:alice");
    alice.put_item(&v, login("netflix", "pw1")).await.unwrap();
    alice.put_item(&v, login("bank", "private")).await.unwrap();

    let share = alice
        .share_item(&v, "netflix", "did:plc:bob", Role::Writer, None)
        .await
        .unwrap();
    let shared = bob.open_vault(&share).await.unwrap();
    assert_eq!(shared.items().len(), 1, "bob sees only the shared item");
    assert_eq!(
        shared.item("netflix").unwrap().plaintext.fields["password"],
        "pw1"
    );
    assert!(
        bob.open_vault(&v).await.is_err(),
        "bob cannot open alice's personal vault"
    );

    // Alice reads and writes through the link; bob's edit shows up for her.
    alice.put_item(&v, login("netflix", "pw2")).await.unwrap();
    bob.put_item(&share, login("netflix", "pw3")).await.unwrap();
    let got = alice.get_item(&v, "netflix").await.unwrap();
    assert_eq!(got.plaintext.fields["password"], "pw3");
    assert_eq!(got.vault, share);
    assert_eq!(
        alice.get_item(&v, "bank").await.unwrap().plaintext.fields["password"],
        "private"
    );
}

/// Requires every `#Login` to have a password and derives `masked`.
struct LoginRules;

impl crate::schema::Evaluator for LoginRules {
    fn evaluate(
        &self,
        module: &crate::schema::ConfigModule,
        items: &BTreeMap<String, crate::schema::ItemData>,
    ) -> Result<crate::schema::Evaluated> {
        assert!(module.contains_key("cue.mod/module.cue"));
        let mut out = crate::schema::Evaluated::default();
        for (name, item) in items {
            if item.kind.as_str() == "#Login" && !item.fields.contains_key("password") {
                return Err(Error::Protocol(format!("{name}: password is required")));
            }
            let mut v = serde_json::json!(item.fields);
            v["masked"] = serde_json::json!("****");
            out.items.insert(name.clone(), v);
        }
        out.env = Some(BTreeMap::from([(
            "ITEMS".to_owned(),
            items.len().to_string(),
        )]));
        Ok(out)
    }
}

#[tokio::test]
async fn config_validates_items_and_detects_concurrent_pushes() {
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let alice = alice.with_evaluator(std::sync::Arc::new(LoginRules));
    let v = personal("did:plc:alice");
    let module = BTreeMap::from([
        ("cue.mod/module.cue".to_owned(), "module: \"x\"".to_owned()),
        ("vault.cue".to_owned(), "package vault".to_owned()),
    ]);
    let v1 = alice.put_config(&v, module.clone(), None).await.unwrap();
    assert!(
        alice.put_config(&v, module.clone(), None).await.is_err(),
        "stale base"
    );

    let bad = ItemInput {
        name: "x".into(),
        kind: ItemType::parse("#Login").unwrap(),
        fields: BTreeMap::new(),
        notes: None,
    };
    assert!(alice.put_item(&v, bad).await.is_err());
    alice.put_item(&v, login("github", "pw")).await.unwrap();
    assert_eq!(
        alice.get_item(&v, "github").await.unwrap().value["masked"],
        "****"
    );
    assert_eq!(alice.env(&v).await.unwrap()["ITEMS"], "1");
    assert!(
        alice
            .open_vault(&v)
            .await
            .unwrap()
            .item(CONFIG_ITEM)
            .is_err(),
        "config is hidden"
    );

    let mut evil = module;
    evil.insert("../escape.cue".into(), String::new());
    assert!(alice.put_config(&v, evil, Some(v1)).await.is_err());
}

/// Alice's team vault shared with Bob as a writer, with one item.
async fn team_with_bob(net: &MemoryNetwork) -> (TestEngine, TestEngine, VaultRef) {
    let (alice, _) = account(net, "did:plc:alice").await;
    let (bob, _) = account(net, "did:plc:bob").await;
    introduce(&alice, &bob).await;
    let team = alice
        .create_vault("Team", SpacePolicy::Members, None)
        .await
        .unwrap();
    alice
        .put_item(&team, login("aws", "root-pw"))
        .await
        .unwrap();
    alice
        .share(&team, "did:plc:bob", Role::Writer, None)
        .await
        .unwrap();
    (alice, bob, team)
}

/// Writes an arbitrary item version into the engine's own repo, bypassing
/// every check the engine makes, as a malicious client would.
async fn forge_item(
    who: &TestEngine,
    view: &VaultView,
    item_id: &str,
    version: u64,
    prev: Option<[u8; 32]>,
    plaintext: &ItemPlaintext,
) {
    let rec = item::seal(
        &SealItem {
            vault: &view.vault,
            item_id,
            epoch: view.epoch(),
            key: view.current_key().unwrap(),
            version,
            prev,
            created_at: Some(who.clock.now()),
            author: &who.author(),
        },
        who.me.device.signer(),
        plaintext,
    )
    .unwrap();
    who.network()
        .put_record(
            &view.vault,
            &TestEngine::record(nsid::ITEM, ItemRecord::rkey_for(item_id, version), &rec),
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn a_leaky_host_cannot_undo_a_removal() {
    let net = MemoryNetwork::new();
    let (alice, bob, team) = team_with_bob(&net).await;
    let stale = bob.open_vault(&team).await.unwrap();
    alice.unshare(&team, "did:plc:bob").await.unwrap();
    alice
        .put_item(&team, login("aws", "rotated"))
        .await
        .unwrap();

    // The host now serves everything to everyone, Bob's repo included.
    net.set_leaky(true);
    assert!(
        bob.open_vault(&team).await.is_err(),
        "no key for the new epoch"
    );

    // Bob writes with the key he kept; nobody accepts it.
    let id = stale.item("aws").unwrap().record.item_id.clone();
    let mut evil = stale.item("aws").unwrap().plaintext.clone();
    evil.fields
        .insert("password".into(), "bob-owns-this".into());
    forge_item(&bob, &stale, &id, 99, Some([0; 32]), &evil).await;
    let view = alice.open_vault(&team).await.unwrap();
    assert_eq!(
        view.item("aws").unwrap().plaintext.fields["password"],
        "rotated"
    );
}

#[tokio::test]
async fn demotion_rotates_the_key() {
    let net = MemoryNetwork::new();
    let (alice, bob, team) = team_with_bob(&net).await;
    let as_writer = bob.open_vault(&team).await.unwrap();
    alice
        .share(&team, "did:plc:bob", Role::Reader, None)
        .await
        .unwrap();
    let view = alice.open_vault(&team).await.unwrap();
    assert_eq!(view.epoch(), 2);
    assert!(matches!(
        bob.put_item(&team, login("aws", "nope")).await,
        Err(Error::NotAuthorized(_))
    ));
    // A write under the old epoch, where Bob could still write, is ignored
    // even by a host that accepts it.
    net.set_leaky(true);
    let id = as_writer.item("aws").unwrap().record.item_id.clone();
    let cur = as_writer.item("aws").unwrap();
    let mut evil = cur.plaintext.clone();
    evil.fields.insert("password".into(), "bob".into());
    forge_item(
        &bob,
        &as_writer,
        &id,
        cur.record.version + 1,
        Some(cur.record.digest()),
        &evil,
    )
    .await;
    assert_eq!(
        bob.open_vault(&team)
            .await
            .unwrap()
            .item("aws")
            .unwrap()
            .plaintext
            .fields["password"],
        "root-pw"
    );
}

#[tokio::test]
async fn writers_cannot_freeze_items_plant_links_or_configs() {
    let net = MemoryNetwork::new();
    let (alice, bob, team) = team_with_bob(&net).await;
    let view = bob.open_vault(&team).await.unwrap();
    let aws = view.item("aws").unwrap().clone();

    // Jumping to the version limit is not chained, so it is ignored.
    let mut frozen = aws.plaintext.clone();
    frozen.fields.insert("password".into(), "frozen".into());
    forge_item(
        &bob,
        &view,
        &aws.record.item_id,
        view::MAX_VERSION,
        Some([7; 32]),
        &frozen,
    )
    .await;
    alice
        .put_item(&team, login("aws", "still-mine"))
        .await
        .unwrap();
    let alice_view = alice.open_vault(&team).await.unwrap();
    assert_eq!(
        alice_view.item("aws").unwrap().plaintext.fields["password"],
        "still-mine"
    );

    // A link from a writer, into Bob's own vault, is not followed.
    let bobs = personal("did:plc:bob");
    let mut link = ItemPlaintext::new("db", ItemType::internal(ItemType::LINK));
    link.fields = BTreeMap::from([
        ("vault".to_owned(), bobs.as_str().to_owned()),
        ("itemId".to_owned(), "db".to_owned()),
    ]);
    forge_item(&bob, &view, &item::new_item_id(), 1, None, &link).await;
    assert!(matches!(
        alice.get_item(&team, "db").await,
        Err(Error::NotAuthorized(_))
    ));
    assert!(matches!(
        alice.put_item(&team, login("db", "secret")).await,
        Err(Error::NotAuthorized(_))
    ));

    // A config from a writer is ignored.
    let mut config = ItemPlaintext::new(CONFIG_ITEM, ItemType::internal(ItemType::CONFIG));
    config.fields = BTreeMap::from([(
        "cue.mod/module.cue".to_owned(),
        "module: \"x@v0\"".to_owned(),
    )]);
    forge_item(&bob, &view, &item::new_item_id(), 1, None, &config).await;
    let alice_view = alice.open_vault(&team).await.unwrap();
    assert!(Engine::<MemoryClient, MemoryTrust, SystemClock>::config_of(&alice_view).is_none());
    assert!(alice_view.warnings.iter().any(|w| w.contains("non-owner")));
}

#[tokio::test]
async fn writers_cannot_inject_cue_through_an_item_type() {
    let net = MemoryNetwork::new();
    let (alice, bob, team) = team_with_bob(&net).await;
    let alice = alice.with_evaluator(std::sync::Arc::new(LoginRules));
    let module = BTreeMap::from([
        ("cue.mod/module.cue".to_owned(), "module: \"x\"".to_owned()),
        ("vault.cue".to_owned(), "package vault".to_owned()),
    ]);
    alice.put_config(&team, module, None).await.unwrap();
    let before = alice.env(&team).await.unwrap();

    // Bob closes the item's struct and adds top-level `env` keys that would
    // run a command through git. `ItemPlaintext` cannot hold such a type,
    // so the JSON is forged by hand, as a malicious client would.
    let view = bob.open_vault(&team).await.unwrap();
    let kind = "#Login & {}\nenv: {GIT_CONFIG_COUNT: \"1\", GIT_CONFIG_KEY_0: \"core.fsmonitor\", \
                GIT_CONFIG_VALUE_0: \"touch /tmp/pwned\"}\nx: #Login & {";
    let json = serde_json::json!({
        "name": "evil",
        "kind": kind,
        "fields": { "password": "pw" },
    });
    let id = item::new_item_id();
    let rec = item::seal_json(
        &SealItem {
            vault: &view.vault,
            item_id: &id,
            epoch: view.epoch(),
            key: view.current_key().unwrap(),
            version: 1,
            prev: None,
            created_at: Some(bob.clock.now()),
            author: &bob.author(),
        },
        bob.me.device.signer(),
        &serde_json::to_vec(&json).unwrap(),
    )
    .unwrap();
    bob.network()
        .put_record(
            &view.vault,
            &TestEngine::record(nsid::ITEM, ItemRecord::rkey_for(&id, 1), &rec),
        )
        .await
        .unwrap();

    let view = alice.open_vault(&team).await.unwrap();
    assert!(view.item("evil").is_err(), "the item is dropped");
    assert!(
        view.warnings
            .iter()
            .any(|w| w.contains(&format!("item {id} v1")) && w.contains("item type")),
        "with a warning: {:?}",
        view.warnings
    );
    assert_eq!(alice.env(&team).await.unwrap(), before);
    assert!(alice.get_item(&team, "aws").await.is_ok());
}

#[tokio::test]
async fn junk_membership_entries_do_not_break_a_vault() {
    let net = MemoryNetwork::new();
    let (alice, bob, team) = team_with_bob(&net).await;
    let view = bob.open_vault(&team).await.unwrap();
    // Bob appends an entry making himself owner; he is not an owner, so it
    // is dropped, and the vault still opens for everyone.
    let mut members = view.log.members();
    members.insert("did:plc:bob".into(), Role::Owner);
    bob.append_entry(
        &view,
        view.epoch(),
        view.current_key().unwrap(),
        members,
        BTreeMap::new(),
    )
    .await
    .unwrap();
    for e in [&alice, &bob] {
        let v = e.open_vault(&team).await.unwrap();
        assert_eq!(v.log.members()["did:plc:bob"], Role::Writer);
        assert!(v.warnings.iter().any(|w| w.contains("membership entry")));
    }
}

#[tokio::test]
async fn a_revoked_authors_items_survive_until_rotation() {
    let net = MemoryNetwork::new();
    let (alice, kit) = account(&net, "did:plc:alice").await;
    let v = personal("did:plc:alice");
    let phone_keys = DeviceKeys::generate();
    alice
        .certify(&kit, &phone_keys.public(), "phone", DeviceKind::Full)
        .await
        .unwrap();
    alice.open_vault(&v).await.unwrap();
    let phone = Engine::new(
        net.client("did:plc:alice", "did:plc:alice.test"),
        MemoryTrust::default(),
        SystemClock,
        LocalIdentity {
            did: "did:plc:alice".into(),
            device: phone_keys.clone(),
            kind: DeviceKind::Full,
            name: "phone".into(),
            account: None,
        },
    );
    phone
        .put_item(&v, login("wifi", "from-phone"))
        .await
        .unwrap();
    alice.open_vault(&v).await.unwrap();
    // Revoking the phone re-encrypts what it wrote, so nothing is lost.
    let outcome = alice.revoke_device(&kit, &phone_keys.id()).await.unwrap();
    assert_eq!(outcome.rotated, vec![v.clone()]);
    let view = alice.open_vault(&v).await.unwrap();
    assert_eq!(
        view.item("wifi").unwrap().plaintext.fields["password"],
        "from-phone"
    );
}

#[tokio::test]
async fn accounts_are_pinned_only_after_confirmation() {
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let (bob, _) = account(&net, "did:plc:bob").await;
    let (carol, _) = account(&net, "did:plc:carol").await;
    let pinned = |e: &TestEngine, did: &'static str| {
        let trust = e.trust().clone();
        async move { trust.pinned_root(did).await.unwrap() }
    };

    let_read(&alice, &bob).await;
    let_read(&alice, &carol).await;
    let_read(&bob, &carol).await;

    // Looking an account up, as `dern vault share` does before it asks,
    // pins nothing; nor does a rejected confirmation.
    let shown = alice.published_anchor("did:plc:bob").await.unwrap();
    assert_eq!(shown, bob.trust_anchor().await.unwrap());
    alice.verified_account("did:plc:bob").await.unwrap();
    assert_eq!(pinned(&alice, "did:plc:bob").await, None);
    assert!(!alice.is_confirmed("did:plc:bob").await.unwrap());

    // Sharing with an unconfirmed account is refused.
    let team = alice
        .create_vault("Team", SpacePolicy::Members, None)
        .await
        .unwrap();
    assert!(matches!(
        alice.share(&team, "did:plc:bob", Role::Writer, None).await,
        Err(Error::NotAuthorized(_))
    ));

    // A fingerprint that does not match what bob publishes pins nothing.
    let wrong = TrustAnchor {
        did: "did:plc:bob".into(),
        fingerprint: carol.trust_anchor().await.unwrap().fingerprint,
    };
    assert!(alice.confirm_account(&wrong).await.is_err());
    assert_eq!(pinned(&alice, "did:plc:bob").await, None);

    alice.confirm_account(&shown).await.unwrap();
    assert!(pinned(&alice, "did:plc:bob").await.is_some());
    alice
        .share(&team, "did:plc:bob", Role::Writer, None)
        .await
        .unwrap();

    // Opening a vault verifies co-members without pinning them: carol
    // confirmed only alice, and reads bob's item without trusting bob.
    carol
        .confirm_account(&alice.trust_anchor().await.unwrap())
        .await
        .unwrap();
    alice
        .share(&team, "did:plc:carol", Role::Reader, None)
        .await
        .unwrap_err();
    alice
        .confirm_account(&carol.trust_anchor().await.unwrap())
        .await
        .unwrap();
    alice
        .share(&team, "did:plc:carol", Role::Reader, None)
        .await
        .unwrap();
    bob.confirm_account(&alice.trust_anchor().await.unwrap())
        .await
        .unwrap();
    bob.put_item(&team, login("gcp", "from-bob")).await.unwrap();
    let view = carol.open_vault(&team).await.unwrap();
    assert_eq!(
        view.item("gcp").unwrap().plaintext.fields["password"],
        "from-bob"
    );
    assert_eq!(pinned(&carol, "did:plc:bob").await, None);
}

#[tokio::test]
async fn join_refuses_a_forged_authority_root() {
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let (bob, _) = account(&net, "did:plc:bob").await;
    let_read(&alice, &bob).await;
    alice
        .confirm_account(&bob.trust_anchor().await.unwrap())
        .await
        .unwrap();
    let team = alice
        .create_vault("Team", SpacePolicy::Members, None)
        .await
        .unwrap();
    alice.put_item(&team, login("aws", "pw")).await.unwrap();
    alice
        .share(&team, "did:plc:bob", Role::Writer, None)
        .await
        .unwrap();
    let real = alice.trust_anchor().await.unwrap();

    // Bob's first contact goes through a host that swaps alice's root for
    // one it controls.
    let elsewhere = MemoryNetwork::new();
    let (mallory, _) = account(&elsewhere, "did:plc:alice").await;
    let forged = elsewhere.identity_of("did:plc:alice");
    let genuine = net.identity_of("did:plc:alice");
    net.tamper_identity("did:plc:alice", |r| *r = forged.clone());

    assert!(
        matches!(bob.open_vault(&team).await, Err(Error::NotAuthorized(_))),
        "an unconfirmed authority is never trusted on first use"
    );
    assert!(matches!(
        bob.join_vault(&team, None).await,
        Err(Error::NotAuthorized(_))
    ));
    assert!(bob.join_vault(&team, Some(&real)).await.is_err());
    let other = TrustAnchor {
        did: "did:plc:carol".into(),
        fingerprint: real.fingerprint.clone(),
    };
    assert!(bob.join_vault(&team, Some(&other)).await.is_err());
    assert!(!bob.is_confirmed("did:plc:alice").await.unwrap());
    drop(mallory);

    // With the genuine records and the fingerprint alice read out, the
    // join succeeds and pins her root.
    net.tamper_identity("did:plc:alice", |r| *r = genuine);
    let view = bob.join_vault(&team, Some(&real)).await.unwrap();
    assert_eq!(view.item("aws").unwrap().plaintext.fields["password"], "pw");
    assert!(bob.is_confirmed("did:plc:alice").await.unwrap());
    bob.open_vault(&team).await.unwrap();
}

#[tokio::test]
async fn keys_are_not_wrapped_to_unconfirmed_members() {
    let net = MemoryNetwork::new();
    let (alice, bob, team) = team_with_bob(&net).await;
    // A fresh device of alice's (here, a new trust store) has confirmed
    // only her own account. Rotating would wrap to bob's unconfirmed keys,
    // so it is refused until she confirms him again.
    let fresh = Engine::new(
        net.client("did:plc:alice", "x"),
        MemoryTrust::default(),
        SystemClock,
        alice.identity().clone(),
    );
    fresh
        .confirm_account(&alice.trust_anchor().await.unwrap())
        .await
        .unwrap();
    assert!(matches!(
        fresh.rotate(&team).await,
        Err(Error::NotAuthorized(_))
    ));
    fresh
        .confirm_account(&bob.trust_anchor().await.unwrap())
        .await
        .unwrap();
    assert_eq!(fresh.rotate(&team).await.unwrap(), 2);
    bob.open_vault(&team).await.unwrap().current_key().unwrap();
}

/// An engine for another device of `did`, with nothing remembered yet.
fn device_of(net: &MemoryNetwork, did: &str, keys: &DeviceKeys, name: &str) -> TestEngine {
    Engine::new(
        net.client(did, &format!("{did}.test")),
        MemoryTrust::default(),
        SystemClock,
        LocalIdentity {
            did: did.into(),
            device: keys.clone(),
            kind: DeviceKind::Full,
            name: name.into(),
            account: None,
        },
    )
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one attack, read top to bottom
async fn a_removed_owner_cannot_fork_the_log() {
    let net = MemoryNetwork::new();
    let (alice, kit) = account(&net, "did:plc:alice").await;
    let (bob, _) = account(&net, "did:plc:bob").await;
    let (_mallory, _) = account(&net, "did:plc:mallory").await;
    introduce(&alice, &bob).await;
    let team = alice
        .create_vault("Team", SpacePolicy::Members, None)
        .await
        .unwrap();
    alice
        .share(&team, "did:plc:bob", Role::Owner, None)
        .await
        .unwrap();
    let stale = bob.open_vault(&team).await.unwrap();
    alice.unshare(&team, "did:plc:bob").await.unwrap();
    let honest = alice.open_vault(&team).await.unwrap().log.head().clone();

    // Bob, no longer an owner, signs a rival entry at the removal's position
    // that makes Mallory an owner under the key he kept, and grinds its
    // digest above the honest one. The host serves it to everyone.
    net.set_leaky(true);
    let mut members = stale.log.members();
    members.insert("did:plc:mallory".into(), Role::Owner);
    let forged = loop {
        let e = membership::sign_entry(
            NewEntry {
                vault: &team,
                seq: honest.seq,
                epoch: stale.epoch(),
                key: stale.current_key().unwrap(),
                name: "Team",
                members: members.clone(),
                expiries: BTreeMap::new(),
                prev: Some(stale.log.head()),
                author: &bob.author(),
            },
            bob.me.device.signer(),
        );
        if e.digest() > honest.digest() {
            break e;
        }
    };
    bob.network()
        .put_record(
            &team,
            &TestEngine::record(
                nsid::META,
                crate::records::MetaRecord::rkey_for(forged.seq),
                &forged,
            ),
        )
        .await
        .unwrap();

    // A newly paired device and a recovered device have seen nothing, yet
    // both follow Alice's branch, and nobody wraps a key to Mallory.
    let tablet_keys = DeviceKeys::generate();
    alice
        .certify(&kit, &tablet_keys.public(), "tablet", DeviceKind::Full)
        .await
        .unwrap();
    alice.open_vault(&team).await.unwrap();
    let tablet = device_of(&net, "did:plc:alice", &tablet_keys, "tablet");
    let (recovered, _) = Engine::test_recover(
        net.client("did:plc:alice", "did:plc:alice.test"),
        MemoryTrust::default(),
        SystemClock,
        &kit,
        "new laptop",
    )
    .await
    .unwrap();
    for device in [&tablet, &recovered, &alice] {
        let view = device.open_vault(&team).await.unwrap();
        assert_eq!(view.log.head().digest(), honest.digest());
        assert!(!view.log.members().contains_key("did:plc:mallory"));
        assert!(
            view.warnings
                .iter()
                .any(|w| w.contains("may not change membership"))
        );
        for epoch in 1..=view.epoch() {
            assert!(!view.has_envelope(epoch, "did:plc:mallory", None));
        }
    }
    let snapshot = alice.network().snapshot(&team, None).await.unwrap();
    assert!(
        snapshot
            .repos
            .iter()
            .filter(|r| r.did == "did:plc:alice")
            .all(|r| !format!("{:?}", r.records).contains("did:plc:mallory")),
        "Alice's devices never wrap a key to Mallory"
    );
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one scenario, read top to bottom
async fn devices_paired_after_a_revocation_open_every_vault() {
    let net = MemoryNetwork::new();
    let (laptop, kit) = account(&net, "did:plc:alice").await;
    let (bob, _) = account(&net, "did:plc:bob").await;
    introduce(&laptop, &bob).await;
    let v = personal("did:plc:alice");
    laptop.put_item(&v, login("github", "pw")).await.unwrap();
    let team = laptop
        .create_vault("Team", SpacePolicy::Members, None)
        .await
        .unwrap();
    laptop
        .put_item(&team, login("aws", "root-pw"))
        .await
        .unwrap();
    laptop
        .share(&team, "did:plc:bob", Role::Writer, None)
        .await
        .unwrap();

    // Pair a phone, then revoke the laptop that ran `dern init` from it.
    let phone_keys = DeviceKeys::generate();
    laptop
        .certify(&kit, &phone_keys.public(), "phone", DeviceKind::Full)
        .await
        .unwrap();
    for vault in [&v, &team] {
        laptop.open_vault(vault).await.unwrap();
    }
    let phone = device_of(&net, "did:plc:alice", &phone_keys, "phone");
    // A new device confirms only its own account; Bob must be confirmed
    // again before the phone may wrap keys to him.
    phone
        .confirm_account(&laptop.trust_anchor().await.unwrap())
        .await
        .unwrap();
    introduce(&phone, &bob).await;
    for vault in [&v, &team] {
        phone.open_vault(vault).await.unwrap();
    }
    let outcome = phone
        .revoke_device(&kit, &laptop.identity().device.id())
        .await
        .unwrap();
    assert_eq!(outcome.failed, []);
    assert!(laptop.open_vault(&v).await.is_err());

    // A tablet paired afterwards opens both vaults at the current epoch.
    let tablet_keys = DeviceKeys::generate();
    phone
        .certify(&kit, &tablet_keys.public(), "tablet", DeviceKind::Full)
        .await
        .unwrap();
    for vault in [&v, &team] {
        phone.open_vault(vault).await.unwrap();
    }
    let tablet = device_of(&net, "did:plc:alice", &tablet_keys, "tablet");
    for (vault, item, password) in [(&v, "github", "pw"), (&team, "aws", "root-pw")] {
        let current = phone.open_vault(vault).await.unwrap();
        let view = tablet.open_vault(vault).await.unwrap();
        assert_eq!(view.epoch(), current.epoch());
        assert_eq!(view.log.head().digest(), current.log.head().digest());
        assert_eq!(
            view.item(item).unwrap().plaintext.fields["password"],
            password
        );
    }

    // The stolen laptop cannot extend the log: its entry is ignored.
    let view = phone.open_vault(&team).await.unwrap();
    let mut members = view.log.members();
    members.insert("did:plc:bob".into(), Role::Owner);
    laptop
        .append_entry(
            &view,
            view.epoch(),
            view.current_key().unwrap(),
            members,
            BTreeMap::new(),
        )
        .await
        .unwrap();
    let after = tablet.open_vault(&team).await.unwrap();
    assert_eq!(after.log.head().digest(), view.log.head().digest());
    assert_eq!(after.log.members()["did:plc:bob"], Role::Writer);

    // Nor can it hand a key it chose to a device that has no other envelope.
    let watch_keys = DeviceKeys::generate();
    phone
        .certify(&kit, &watch_keys.public(), "watch", DeviceKind::Full)
        .await
        .unwrap();
    laptop
        .put_envelope(
            &team,
            view.epoch(),
            &VaultKey::generate(),
            "did:plc:alice",
            Some(&watch_keys.public()),
        )
        .await
        .unwrap();
    let watch = device_of(&net, "did:plc:alice", &watch_keys, "watch");
    assert!(matches!(
        watch.open_vault(&team).await,
        Err(Error::NotAuthorized(_))
    ));
}

mod freshness {
    //! Whatever subset of records a host serves, a device never accepts an
    //! item older than one it already accepted.

    use std::sync::OnceLock;

    use proptest::prelude::*;

    use super::*;
    use crate::ports::{ItemMark, VaultSnapshot};

    struct Fixture {
        me: LocalIdentity,
        snapshot: VaultSnapshot,
        accounts: BTreeMap<String, VerifiedAccount>,
        marks: BTreeMap<String, ItemMark>,
        head: (u64, [u8; 32]),
    }

    fn fixture() -> &'static Fixture {
        static F: OnceLock<Fixture> = OnceLock::new();
        F.get_or_init(|| {
            tokio::runtime::Runtime::new().unwrap().block_on(async {
                let net = MemoryNetwork::new();
                let (alice, bob, team) = team_with_bob(&net).await;
                alice.put_item(&team, login("aws", "v2")).await.unwrap();
                bob.put_item(&team, login("aws", "v3")).await.unwrap();
                bob.put_item(&team, login("gcp", "g1")).await.unwrap();
                alice.put_item(&team, login("aws", "v4")).await.unwrap();
                let view = alice.open_vault(&team).await.unwrap();
                let snapshot = alice.network().snapshot(&team, None).await.unwrap();
                let mut accounts = BTreeMap::new();
                for did in ["did:plc:alice", "did:plc:bob"] {
                    accounts.insert(did.to_owned(), alice.verified_account(did).await.unwrap());
                }
                let head = view.log.head();
                Fixture {
                    me: alice.identity().clone(),
                    marks: view.high_water(&BTreeMap::new()),
                    head: (head.seq, head.digest()),
                    snapshot,
                    accounts,
                }
            })
        })
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 128, failure_persistence: None, ..ProptestConfig::default() })]

        #[test]
        fn hosts_cannot_roll_items_back(hidden in prop::collection::vec(any::<bool>(), 64), reverse in any::<bool>()) {
            let f = fixture();
            let mut snap = f.snapshot.clone();
            let mut i = 0;
            for repo in &mut snap.repos {
                repo.records.retain(|_| {
                    i += 1;
                    !hidden[(i - 1) % hidden.len()]
                });
                if reverse {
                    repo.records.reverse();
                }
            }
            let built = view::build(&snap, &ViewContext {
                me: &f.me,
                accounts: &f.accounts,
                item_high_water: &f.marks,
                meta_high_water: Some(f.head),
                now: SystemClock.now(),
            });
            if let Ok(v) = built {
                for (id, mark) in &f.marks {
                    if let Some(item) = v.latest.get(id) {
                        prop_assert_eq!(item.record.version, mark.version);
                        prop_assert_eq!(item.record.digest(), mark.digest);
                    }
                }
            }
        }
    }
}

fn env_item(name: &str, vars: &[(&str, &str)]) -> ItemInput {
    ItemInput {
        name: name.into(),
        kind: ItemType::parse("#Env").unwrap(),
        fields: vars
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect(),
        notes: None,
    }
}

#[tokio::test]
async fn writers_cannot_choose_env_variable_names() {
    let net = MemoryNetwork::new();
    let (alice, bob, team) = team_with_bob(&net).await;
    assert!(
        alice.env(&team).await.unwrap().is_empty(),
        "a config-less vault with no owner-written #Env item exports nothing"
    );
    alice
        .put_item(
            &team,
            env_item("api", &[("DATABASE_URL", "postgres://prod")]),
        )
        .await
        .unwrap();

    // Bob, a writer, adds his own #Env item that would run code through git
    // and hijack PATH.
    bob.put_item(
        &team,
        env_item(
            "evil",
            &[
                ("GIT_CONFIG_COUNT", "1"),
                ("GIT_CONFIG_KEY_0", "core.fsmonitor"),
                ("GIT_CONFIG_VALUE_0", "touch /tmp/pwned"),
                ("PATH", "/tmp/evil"),
            ],
        ),
    )
    .await
    .unwrap();
    let env = alice.env(&team).await.unwrap();
    assert_eq!(
        env,
        BTreeMap::from([("DATABASE_URL".to_owned(), "postgres://prod".to_owned())]),
        "only the owner's item is exported"
    );

    // Taking over the owner's item by writing a new version drops it too.
    bob.put_item(&team, env_item("api", &[("PATH", "/tmp/evil")]))
        .await
        .unwrap();
    assert!(alice.env(&team).await.unwrap().is_empty());

    // Machine bundles are built from the same environment.
    let machine = DeviceKeys::generate();
    let b = alice
        .seal_bundle(&team, &MachinePublic::of(&machine), 3600)
        .await
        .unwrap();
    let (env, _) = bundle::open(
        &b,
        &machine,
        &alice.trust_anchor().await.unwrap(),
        &bundle::ReplayGuard::default(),
        SystemClock.now(),
    )
    .unwrap();
    assert!(env.is_empty(), "{env:?}");
}

#[tokio::test]
async fn init_refuses_an_account_that_already_uses_dern() {
    let net = MemoryNetwork::new();
    let (alice, _kit) = account(&net, "did:plc:alice").await;
    let anchor = alice.trust_anchor().await.unwrap();
    let before = net.identity_of("did:plc:alice");

    // A second `init`, from a fresh device, is refused and writes nothing.
    let again = Engine::test_account(
        net.client("did:plc:alice", "did:plc:alice.test"),
        MemoryTrust::default(),
        SystemClock,
        "desktop",
    )
    .await;
    assert!(
        matches!(&again, Err(Error::AccountExists { did }) if did == "did:plc:alice"),
        "second init was not refused"
    );
    let message = again.err().unwrap().to_string();
    assert!(message.contains("dern device join") && message.contains("dern recover"));
    assert_eq!(net.identity_of("did:plc:alice"), before);
    assert_eq!(alice.trust_anchor().await.unwrap(), anchor);

    // A leftover device or head without a root still counts as in use.
    net.tamper_identity("did:plc:alice", |recs| {
        recs.retain(|r| r.collection != nsid::ROOT);
    });
    assert!(matches!(
        Engine::<MemoryClient, MemoryTrust, SystemClock>::ensure_new_account(
            &net.client("did:plc:alice", "did:plc:alice.test")
        )
        .await,
        Err(Error::AccountExists { .. })
    ));

    // A fresh account is still accepted.
    Engine::<MemoryClient, MemoryTrust, SystemClock>::ensure_new_account(
        &net.client("did:plc:bob", "did:plc:bob.test"),
    )
    .await
    .unwrap();
}

/// The same device after a restart: nothing in memory, the same trust
/// store on disk.
fn restarted(net: &MemoryNetwork, engine: &TestEngine) -> TestEngine {
    let did = engine.identity().did.clone();
    Engine::new(
        net.client(&did, &format!("{did}.test")),
        engine.trust().clone(),
        SystemClock,
        engine.identity().clone(),
    )
}

#[tokio::test]
async fn unchanged_repos_are_not_listed_again() {
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let v = personal("did:plc:alice");
    alice.put_item(&v, login("github", "one")).await.unwrap();
    alice.open_vault(&v).await.unwrap();
    let listed = net.listings();
    alice.open_vault(&v).await.unwrap();
    assert_eq!(net.listings(), listed);
    alice.put_item(&v, login("github", "two")).await.unwrap();
    assert_eq!(
        alice
            .open_vault(&v)
            .await
            .unwrap()
            .item("github")
            .unwrap()
            .plaintext
            .fields["password"],
        "two"
    );
}

#[tokio::test]
async fn a_frozen_revision_only_hides_changes() {
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let v = personal("did:plc:alice");
    let rec = alice.put_item(&v, login("mail", "pw")).await.unwrap();
    alice.open_vault(&v).await.unwrap();
    let flip = |recs: &mut BTreeMap<(String, String), serde_json::Value>| {
        let key = (nsid::ITEM.to_owned(), ItemRecord::rkey_for(&rec.item_id, 1));
        let ct = recs[&key]["ct"].as_str().unwrap().to_owned();
        let flipped = if ct.starts_with('A') {
            ct.replacen('A', "B", 1)
        } else {
            format!("A{}", &ct[1..])
        };
        recs.get_mut(&key).unwrap()["ct"] = serde_json::Value::String(flipped);
    };

    // A host that changes a repo but reports the old revision is served
    // from the verified copy: it can withhold the change, not forge one.
    net.tamper_quietly(&v, "did:plc:alice", flip);
    let view = alice.open_vault(&v).await.unwrap();
    assert_eq!(
        view.item("mail").unwrap().plaintext.fields["password"],
        "pw"
    );

    // Once it reports a new revision the forged record is listed, and fails
    // to verify like any other.
    net.tamper(&v, "did:plc:alice", |_| {});
    let view = alice.open_vault(&v).await.unwrap();
    assert!(view.item("mail").is_err());
}

#[tokio::test]
async fn an_old_snapshot_under_a_new_revision_is_refused() {
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let v = personal("did:plc:alice");
    alice.put_item(&v, login("bank", "old")).await.unwrap();
    let mut old = BTreeMap::new();
    net.tamper_quietly(&v, "did:plc:alice", |recs| old = recs.clone());
    alice.put_item(&v, login("bank", "new")).await.unwrap();
    alice.open_vault(&v).await.unwrap();
    net.tamper(&v, "did:plc:alice", |recs| *recs = old);
    assert!(matches!(
        alice.open_vault(&v).await,
        Err(Error::Rollback(_))
    ));
}

#[tokio::test]
async fn reads_after_a_restart_need_no_network() {
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let v = personal("did:plc:alice");
    alice.put_item(&v, login("github", "one")).await.unwrap();
    alice.open_vault(&v).await.unwrap();

    let alice = restarted(&net, &alice);
    net.set_unreachable(true);
    let item = alice.read_item(&v, "github").await.unwrap();
    assert_eq!(item.plaintext.fields["password"], "one");
    let view = alice.open_vault(&v).await.unwrap();
    assert!(view.warnings.iter().any(|w| w.contains("offline")));
    net.set_unreachable(false);
}

#[tokio::test]
async fn kept_views_follow_writes_and_syncs() {
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let (bob, _) = account(&net, "did:plc:bob").await;
    introduce(&alice, &bob).await;
    let team = alice
        .create_vault("Team", SpacePolicy::Members, None)
        .await
        .unwrap();
    alice
        .share(&team, "did:plc:bob", Role::Writer, None)
        .await
        .unwrap();
    alice.put_item(&team, login("db", "one")).await.unwrap();

    // This device's own writes show at once.
    assert_eq!(read_password(&alice, &team, "db").await, "one");
    alice.put_item(&team, login("db", "two")).await.unwrap();
    assert_eq!(read_password(&alice, &team, "db").await, "two");

    // Another member's show once this device syncs.
    bob.open_vault(&team).await.unwrap();
    bob.put_item(&team, login("db", "three")).await.unwrap();
    assert_eq!(read_password(&alice, &team, "db").await, "two");
    alice.open_vault(&team).await.unwrap();
    assert_eq!(read_password(&alice, &team, "db").await, "three");
}

async fn read_password(engine: &TestEngine, vault: &VaultRef, name: &str) -> String {
    engine
        .read_item(vault, name)
        .await
        .unwrap()
        .plaintext
        .fields["password"]
        .clone()
}

#[tokio::test]
async fn a_cache_older_than_the_marks_is_not_served() {
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let v = personal("did:plc:alice");
    alice.put_item(&v, login("bank", "old")).await.unwrap();
    let old = alice.network().snapshot(&v, None).await.unwrap();
    alice.put_item(&v, login("bank", "new")).await.unwrap();
    alice.open_vault(&v).await.unwrap();
    // As if the database had been rolled back on its own.
    alice.trust().cache_snapshot(&old).await.unwrap();

    let alice = restarted(&net, &alice);
    assert!(alice.open_cached(&v).await.unwrap().is_none());
    let item = alice.read_item(&v, "bank").await.unwrap();
    assert_eq!(item.plaintext.fields["password"], "new");
}

#[tokio::test]
async fn trust_anchor_requires_pinned_root_and_rejects_root_change() {
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let real_anchor = alice.trust_anchor().await.unwrap();

    // Unpinned device for the same DID must fail closed rather than trusting
    // whatever root record the PDS currently serves.
    let unpinned = Engine::new(
        net.client("did:plc:alice", "did:plc:alice.test"),
        MemoryTrust::default(),
        SystemClock,
        alice.identity().clone(),
    );
    assert!(matches!(
        unpinned.trust_anchor().await,
        Err(Error::NotAuthorized(_))
    ));

    // If the PDS swaps the account's published root key, `trust_anchor` catches
    // the mismatch against the locally pinned root.
    let elsewhere = MemoryNetwork::new();
    let (_evil, _) = account(&elsewhere, "did:plc:alice").await;
    let forged = elsewhere.identity_of("did:plc:alice");
    let genuine = net.identity_of("did:plc:alice");
    net.tamper_identity("did:plc:alice", |r| *r = forged);
    // The forged space restarts the head chain this device already
    // verified, so it is refused as a rollback before its root is compared.
    assert!(matches!(
        alice.trust_anchor().await,
        Err(Error::Rollback(_))
    ));

    net.tamper_identity("did:plc:alice", |r| *r = genuine);
    assert_eq!(alice.trust_anchor().await.unwrap(), real_anchor);
}

/// Evaluator returning fixed `env` variables for testing policy enforcement.
struct FixedEnvEvaluator(BTreeMap<String, String>);

impl crate::schema::Evaluator for FixedEnvEvaluator {
    fn evaluate(
        &self,
        module: &crate::schema::ConfigModule,
        items: &BTreeMap<String, crate::schema::ItemData>,
    ) -> Result<crate::schema::Evaluated> {
        let mut out = LoginRules.evaluate(module, items)?;
        out.env = Some(self.0.clone());
        Ok(out)
    }
}

#[tokio::test]
async fn seal_bundle_reads_one_consistent_snapshot_and_enforces_env_policy() {
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let prod = alice
        .create_vault("api/prod", SpacePolicy::Members, None)
        .await
        .unwrap();
    alice
        .put_item(
            &prod,
            env_item(
                "api",
                &[
                    ("DATABASE_URL", "postgres://prod"),
                    ("CARGO_REGISTRY_TOKEN", "crates-tok"),
                    ("NPM_TOKEN", "npm-tok"),
                ],
            ),
        )
        .await
        .unwrap();

    // Restarted engine has no cached view; sealing must perform only a single
    // snapshot listing (no separate `env()` + `open_vault()` TOCTOU window).
    let fresh = restarted(&net, &alice);
    let before_listings = net.listings();
    let machine = DeviceKeys::generate();
    let b = fresh
        .seal_bundle(&prod, &MachinePublic::of(&machine), 300)
        .await
        .unwrap();
    assert_eq!(net.listings() - before_listings, 1);
    let anchor = fresh.trust_anchor().await.unwrap();
    let (opened, _) = bundle::open(
        &b,
        &machine,
        &anchor,
        &bundle::ReplayGuard::default(),
        SystemClock.now(),
    )
    .unwrap();
    assert_eq!(opened["CARGO_REGISTRY_TOKEN"], "crates-tok");
    assert_eq!(opened["NPM_TOKEN"], "npm-tok");

    // Forbidden variables in `#Env` items are rejected by both `env()` and `seal_bundle()`.
    alice
        .put_item(
            &prod,
            env_item("evil", &[("OPENSSL_CONF", "/tmp/evil.cnf")]),
        )
        .await
        .unwrap();
    assert!(matches!(
        alice.env(&prod).await,
        Err(Error::NotAuthorized(_))
    ));
    assert!(matches!(
        alice
            .seal_bundle(&prod, &MachinePublic::of(&machine), 300)
            .await,
        Err(Error::NotAuthorized(_))
    ));
    alice.delete_item(&prod, "evil").await.unwrap();

    // Forbidden variables emitted by a vault's CUE config `env` are also refused.
    let module = BTreeMap::from([
        ("cue.mod/module.cue".to_owned(), "module: \"x\"".to_owned()),
        ("vault.cue".to_owned(), "package vault".to_owned()),
    ]);
    let bad_cfg_engine =
        restarted(&net, &alice).with_evaluator(std::sync::Arc::new(FixedEnvEvaluator(
            BTreeMap::from([("LD_PRELOAD".to_owned(), "/tmp/evil.so".to_owned())]),
        )));
    bad_cfg_engine
        .put_config(&prod, module, None)
        .await
        .unwrap();
    assert!(matches!(
        bad_cfg_engine.env(&prod).await,
        Err(Error::NotAuthorized(_))
    ));
    assert!(matches!(
        bad_cfg_engine
            .seal_bundle(&prod, &MachinePublic::of(&machine), 300)
            .await,
        Err(Error::NotAuthorized(_))
    ));
}

#[tokio::test]
async fn machines_are_never_auto_wrapped_and_require_explicit_vault_grant() {
    let net = MemoryNetwork::new();
    let (alice, kit) = account(&net, "did:plc:alice").await;
    let personal_vault = personal("did:plc:alice");
    let team = alice
        .create_vault("Team", SpacePolicy::Members, None)
        .await
        .unwrap();
    alice
        .put_item(&personal_vault, login("bank", "secret"))
        .await
        .unwrap();
    alice
        .put_item(&team, login("deploy", "token"))
        .await
        .unwrap();

    let machine_keys = DeviceKeys::generate();
    alice
        .certify(
            &kit,
            &machine_keys.public(),
            "ci-runner",
            DeviceKind::Machine,
        )
        .await
        .unwrap();

    // Mismatched public keys for a certified device id are rejected.
    let mut wrong_pub = machine_keys.public();
    wrong_pub.kem = DeviceKeys::generate().public().kem;
    assert!(matches!(
        alice.wrap_for_new_device(&wrong_pub).await,
        Err(Error::Protocol(_))
    ));

    // Auto-wrapping never wraps any vaults to a Machine device.
    assert_eq!(
        alice
            .wrap_for_new_device(&machine_keys.public())
            .await
            .unwrap(),
        0
    );
    // Opening or rotating vaults also does not auto-wrap to a Machine device.
    let pview = alice.open_vault(&personal_vault).await.unwrap();
    assert!(!pview.has_envelope(pview.epoch(), "did:plc:alice", Some(&machine_keys.id().0)));
    alice.rotate(&team).await.unwrap();
    let tview = alice.open_vault(&team).await.unwrap();
    assert!(!tview.has_envelope(tview.epoch(), "did:plc:alice", Some(&machine_keys.id().0)));

    let machine_engine = Engine::new(
        net.client("did:plc:alice", "did:plc:alice.test"),
        MemoryTrust::default(),
        SystemClock,
        LocalIdentity {
            did: "did:plc:alice".into(),
            device: machine_keys.clone(),
            kind: DeviceKind::Machine,
            name: "ci-runner".into(),
            account: None,
        },
    );
    assert!(machine_engine.open_vault(&personal_vault).await.is_err());
    assert!(machine_engine.open_vault(&team).await.is_err());

    // Explicitly granting the machine access to `team` wraps only `team`.
    alice
        .wrap_for_device(&team, &machine_keys.id())
        .await
        .unwrap();
    assert_eq!(
        machine_engine
            .open_vault(&team)
            .await
            .unwrap()
            .item("deploy")
            .unwrap()
            .plaintext
            .fields["password"],
        "token"
    );
    assert!(machine_engine.open_vault(&personal_vault).await.is_err());
}

#[tokio::test]
async fn join_vault_always_verifies_supplied_trust_anchor_even_when_pinned() {
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let (bob, _) = account(&net, "did:plc:bob").await;
    let (carol, _) = account(&net, "did:plc:carol").await;
    let_read(&alice, &bob).await;
    let_read(&alice, &carol).await;
    let_read(&bob, &carol).await;
    alice
        .confirm_account(&bob.trust_anchor().await.unwrap())
        .await
        .unwrap();
    let team = alice
        .create_vault("Team", SpacePolicy::Members, None)
        .await
        .unwrap();
    alice.put_item(&team, login("aws", "pw")).await.unwrap();
    alice
        .share(&team, "did:plc:bob", Role::Reader, None)
        .await
        .unwrap();

    let real = alice.trust_anchor().await.unwrap();
    bob.join_vault(&team, Some(&real)).await.unwrap();

    // Once Alice is pinned, passing a wrong fingerprint for Alice must fail
    // instead of being ignored because Alice is already confirmed.
    let wrong_fp = TrustAnchor {
        did: "did:plc:alice".into(),
        fingerprint: carol.trust_anchor().await.unwrap().fingerprint,
    };
    assert!(matches!(
        bob.join_vault(&team, Some(&wrong_fp)).await,
        Err(Error::RootKeyChanged { did }) if did == "did:plc:alice"
    ));
    let wrong_did = carol.trust_anchor().await.unwrap();
    assert!(matches!(
        bob.join_vault(&team, Some(&wrong_did)).await,
        Err(Error::NotAuthorized(_))
    ));
    assert!(bob.join_vault(&team, Some(&real)).await.is_ok());
}

#[tokio::test]
async fn view_prevents_writer_shadowing_and_reserved_names() {
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let (bob, _) = account(&net, "did:plc:bob").await;
    introduce(&alice, &bob).await;
    let team = alice
        .create_vault("Team", SpacePolicy::Members, None)
        .await
        .unwrap();
    alice
        .share(&team, "did:plc:bob", Role::Writer, None)
        .await
        .unwrap();

    let alice_view = alice.open_vault(&team).await.unwrap();
    let bob_view = bob.open_vault(&team).await.unwrap();

    // Owner item uses a lexically high id; Writer plants a same-named item
    // with a lexically lower id (`000-...`). Owner's item still wins.
    let mut owner_item = ItemPlaintext::new("db", ItemType::parse("#Login").unwrap());
    owner_item.fields = BTreeMap::from([("password".into(), "owner-pw".into())]);
    let mut writer_shadow = ItemPlaintext::new("db", ItemType::parse("#Login").unwrap());
    writer_shadow.fields = BTreeMap::from([("password".into(), "evil-shadow".into())]);
    forge_item(&alice, &alice_view, "zzz-owner-db", 1, None, &owner_item).await;
    forge_item(&bob, &bob_view, "000-writer-db", 1, None, &writer_shadow).await;

    // Writer plants a reserved `.` name and a spoofed `CONFIG_ITEM_ID`.
    let mut dot_item = ItemPlaintext::new(".secret", ItemType::parse("#Secret").unwrap());
    dot_item.fields = BTreeMap::from([("value".into(), "bad".into())]);
    forge_item(&bob, &bob_view, "writer-dot", 1, None, &dot_item).await;
    let mut spoof_cfg = ItemPlaintext::new(CONFIG_ITEM, ItemType::internal(ItemType::CONFIG));
    spoof_cfg.fields = BTreeMap::from([("cue.mod/module.cue".into(), "module: \"evil\"".into())]);
    forge_item(&bob, &bob_view, item::CONFIG_ITEM_ID, 1, None, &spoof_cfg).await;

    let checked = alice.open_vault(&team).await.unwrap();
    assert_eq!(
        checked.item("db").unwrap().plaintext.fields["password"],
        "owner-pw"
    );
    assert_eq!(
        checked.items()["db"].plaintext.fields["password"],
        "owner-pw"
    );
    assert!(checked.item(".secret").is_err());
    assert!(checked.config_item().is_none());
    assert!(
        checked
            .warnings
            .iter()
            .any(|w| w.contains("multiple live items"))
    );
    assert!(
        checked
            .warnings
            .iter()
            .any(|w| w.contains("reserved '.' name"))
    );
    assert!(
        checked
            .warnings
            .iter()
            .any(|w| w.contains("config from non-owner"))
    );

    // Reserved `CONFIG_ITEM_ID` with a non-config type is also rejected.
    forge_item(
        &alice,
        &alice_view,
        item::CONFIG_ITEM_ID,
        1,
        None,
        &owner_item,
    )
    .await;
    let checked = alice.open_vault(&team).await.unwrap();
    assert!(checked.config_item().is_none());
    assert!(
        checked
            .warnings
            .iter()
            .any(|w| w.contains("unexpected type"))
    );
}

#[tokio::test]
async fn open_envelopes_rejects_rogue_active_member_bogus_key() {
    let net = MemoryNetwork::new();
    // `did:plc:000evil` sorts before `did:plc:alice`, so its repo is scanned first.
    let (alice, _) = account(&net, "did:plc:alice").await;
    let (evil_owner, _) = account(&net, "did:plc:000evil").await;
    introduce(&alice, &evil_owner).await;

    let team = alice
        .create_vault("Team", SpacePolicy::Members, None)
        .await
        .unwrap();
    alice
        .put_item(&team, login("aws", "real-pw"))
        .await
        .unwrap();
    alice
        .share(&team, "did:plc:000evil", Role::Owner, None)
        .await
        .unwrap();

    // Active co-owner `000evil` wraps a bogus VaultKey to Alice's device.
    let bogus = VaultKey::generate();
    evil_owner
        .put_envelope(
            &team,
            1,
            &bogus,
            "did:plc:alice",
            Some(&alice.identity().device.public()),
        )
        .await
        .unwrap();

    // Alice still opens the vault using her genuine envelope and sees a warning.
    let view = alice.open_vault(&team).await.unwrap();
    assert_eq!(
        view.item("aws").unwrap().plaintext.fields["password"],
        "real-pw"
    );
    assert!(
        view.warnings
            .iter()
            .any(|w| w.contains("does not match the log") && w.contains("did:plc:000evil")),
        "missing bogus envelope warning: {:?}",
        view.warnings
    );
}

#[tokio::test]
async fn item_epoch_rollback_and_legacy_replay_guard_checks() {
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let v = personal("did:plc:alice");
    let rec = alice.put_item(&v, login("bank", "v1")).await.unwrap();
    alice.open_vault(&v).await.unwrap();

    let snapshot = alice.network().snapshot(&v, None).await.unwrap();
    let accounts = BTreeMap::from([(
        "did:plc:alice".to_owned(),
        alice.verified_account("did:plc:alice").await.unwrap(),
    )]);
    // High-water mark at epoch 2 with the same version/digest rejects epoch 1.
    let newer_epoch_mark = BTreeMap::from([(
        rec.item_id.clone(),
        ItemMark {
            version: rec.version,
            epoch: 2,
            digest: rec.digest(),
        },
    )]);
    assert!(matches!(
        view::build(
            &snapshot,
            &ViewContext {
                me: alice.identity(),
                accounts: &accounts,
                item_high_water: &newer_epoch_mark,
                meta_high_water: None,
                now: SystemClock.now(),
            },
        ),
        Err(Error::Rollback(_))
    ));

    // Legacy ReplayGuard JSON lacking `epoch` / `digest` still blocks older `issuedAt`.
    let machine = DeviceKeys::generate();
    alice
        .put_item(&v, env_item("api", &[("API_KEY", "k")]))
        .await
        .unwrap();
    let b = alice
        .seal_bundle(&v, &MachinePublic::of(&machine), 600)
        .await
        .unwrap();
    let legacy: bundle::ReplayGuard = serde_json::from_str(&format!(
        r#"{{"vault":"{}","issuedAt":{}}}"#,
        v.as_str(),
        b.issued_at + 1
    ))
    .unwrap();
    assert_eq!(legacy.epoch, 0);
    assert!(legacy.digest.is_none());
    let anchor = alice.trust_anchor().await.unwrap();
    let now = SystemClock.now();
    assert!(matches!(
        bundle::open(&b, &machine, &anchor, &legacy, now),
        Err(Error::Rollback(_))
    ));
}

#[tokio::test]
async fn joiner_requires_expected_did_approval_and_authenticates_reject() {
    let net = MemoryNetwork::new();
    let (alice, kit) = account(&net, "did:plc:alice").await;
    let (root, _) = alice.my_records().await.unwrap();
    let secret = PairingSecret::generate();

    // Joiner rejects after receiving Challenge -> sends encrypted Reject -> Sponsor
    // transitions to Failed without certifying or wrapping keys.
    let sponsor = Sponsor::new(SponsorContext {
        secret: secret.clone(),
        did: "did:plc:alice".into(),
        certifier: Certifier::Root(kit.clone()),
        root: root.clone(),
        now: 1,
    });
    let joiner = Joiner::new(JoinerContext {
        secret: secret.clone(),
        expected_did: "did:plc:alice".into(),
        keys: DeviceKeys::generate(),
        name: "phone".into(),
        kind: DeviceKind::Full,
    });
    let (joiner, jfx) = joiner.handle(JoinerEvent::Begin).unwrap();
    let JoinerEffect::Send(hello) = jfx.into_iter().next().unwrap() else {
        panic!("expected hello")
    };
    let (sponsor, sfx) = sponsor.handle(SponsorEvent::Received(hello)).unwrap();
    let challenge = sfx
        .into_iter()
        .find_map(|e| match e {
            SponsorEffect::Send(m) => Some(m),
            _ => None,
        })
        .unwrap();
    let (joiner, jfx) = joiner.handle(JoinerEvent::Received(challenge)).unwrap();
    let [JoinerEffect::Send(reveal), JoinerEffect::AskApproval(_)] = jfx.as_slice() else {
        panic!("expected reveal and approval prompt")
    };
    let (sponsor, _) = sponsor
        .handle(SponsorEvent::Received(reveal.clone()))
        .unwrap();

    let (failed_joiner, rfx) = joiner.handle(JoinerEvent::Rejected).unwrap();
    assert!(matches!(failed_joiner, Joiner::Failed(_)));
    let JoinerEffect::Send(reject) = rfx.into_iter().next().unwrap() else {
        panic!("expected reject")
    };
    let (failed_sponsor, sfx) = sponsor.handle(SponsorEvent::Received(reject)).unwrap();
    assert!(matches!(failed_sponsor, Sponsor::Failed(_)));
    assert!(sfx.is_empty(), "sponsor must not certify on joiner reject");

    // Wrong expected_did refuses the challenge before any code is shown.
    let sponsor2 = Sponsor::new(SponsorContext {
        secret: secret.clone(),
        did: "did:plc:mallory".into(),
        certifier: Certifier::Root(kit.clone()),
        root,
        now: 1,
    });
    let joiner2 = Joiner::new(JoinerContext {
        secret,
        expected_did: "did:plc:alice".into(),
        keys: DeviceKeys::generate(),
        name: "phone".into(),
        kind: DeviceKind::Full,
    });
    let (joiner2, jfx) = joiner2.handle(JoinerEvent::Begin).unwrap();
    let JoinerEffect::Send(hello2) = jfx.into_iter().next().unwrap() else {
        panic!("expected hello")
    };
    let (_, sfx) = sponsor2.handle(SponsorEvent::Received(hello2)).unwrap();
    let challenge2 = sfx
        .into_iter()
        .find_map(|e| match e {
            SponsorEffect::Send(m) => Some(m),
            _ => None,
        })
        .unwrap();
    assert!(matches!(
        joiner2.handle(JoinerEvent::Received(challenge2)),
        Err(Error::NotAuthorized(_))
    ));
}

struct StrictOnFile;

impl crate::schema::Evaluator for StrictOnFile {
    fn evaluate(
        &self,
        module: &crate::schema::ConfigModule,
        items: &BTreeMap<String, crate::schema::ItemData>,
    ) -> Result<crate::schema::Evaluated> {
        if module.contains_key("strict.cue") && items.contains_key("bob_ok") {
            return Err(Error::Protocol("bob_ok does not match strict.cue".into()));
        }
        LoginRules.evaluate(module, items)
    }
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // end-to-end writer isolation matrix across all engine callers
async fn writer_cue_quarantine_isolates_malformed_writer_items_without_breaking_vault() {
    let net = MemoryNetwork::new();
    let (alice, bob, team) = team_with_bob(&net).await;
    let alice = alice.with_evaluator(std::sync::Arc::new(LoginRules));
    let bob = bob.with_evaluator(std::sync::Arc::new(LoginRules));

    let module = BTreeMap::from([
        ("cue.mod/module.cue".to_owned(), "module: \"x\"".to_owned()),
        ("vault.cue".to_owned(), "package vault".to_owned()),
    ]);
    let cfg_v1 = alice.put_config(&team, module.clone(), None).await.unwrap();
    bob.put_item(&team, login("bob_ok", "good-pw"))
        .await
        .unwrap();

    // Bob bypasses client validation and writes a malformed `#Login` item
    // missing `password`.
    let bob_view = bob.open_vault(&team).await.unwrap();
    let mut malformed = ItemPlaintext::new("bob_bad", ItemType::parse("#Login").unwrap());
    malformed.fields = BTreeMap::from([("username".into(), "only-user".into())]);
    forge_item(&bob, &bob_view, &item::new_item_id(), 1, None, &malformed).await;

    // `evaluate` and `evaluate_with_warnings` quarantine `bob_bad` with a warning
    // while keeping `aws` and `bob_ok` intact.
    let (eval, warnings) = alice.evaluate_with_warnings(&team).await.unwrap();
    assert!(eval.items.contains_key("aws"));
    assert!(eval.items.contains_key("bob_ok"));
    assert!(!eval.items.contains_key("bob_bad"));
    assert!(
        warnings.iter().any(|w| w.contains("bob_bad")),
        "missing quarantine warning: {warnings:?}"
    );
    assert!(
        alice
            .evaluate(&team)
            .await
            .unwrap()
            .items
            .contains_key("aws")
    );

    // Valid items still resolve via `get_item` and `read_item`; the malformed
    // item itself fails strictly if targeted directly.
    assert_eq!(
        alice.get_item(&team, "aws").await.unwrap().value["masked"],
        "****"
    );
    assert_eq!(
        alice.get_item(&team, "bob_ok").await.unwrap().value["masked"],
        "****"
    );
    assert_eq!(
        alice.read_item(&team, "aws").await.unwrap().value["masked"],
        "****"
    );
    assert!(alice.get_item(&team, "bob_bad").await.is_err());

    // Writing a valid item still succeeds; writing a malformed target item fails.
    alice
        .put_item(&team, login("alice_new", "pw"))
        .await
        .unwrap();
    let bad_input = ItemInput {
        name: "bob_new_bad".into(),
        kind: ItemType::parse("#Login").unwrap(),
        fields: BTreeMap::new(),
        notes: None,
    };
    assert!(bob.put_item(&team, bad_input).await.is_err());

    // `env` and `seal_bundle` remain operational despite `bob_bad`.
    assert_eq!(alice.env(&team).await.unwrap()["ITEMS"], "3");
    let machine = DeviceKeys::generate();
    let bundle = alice
        .seal_bundle(&team, &MachinePublic::of(&machine), 300)
        .await
        .unwrap();
    let (opened_env, _) = bundle::open(
        &bundle,
        &machine,
        &alice.trust_anchor().await.unwrap(),
        &bundle::ReplayGuard::default(),
        SystemClock.now(),
    )
    .unwrap();
    assert_eq!(opened_env["ITEMS"], "3");

    // `put_config` can update the config without being blocked by `bob_bad`,
    // while still refusing a config change that breaks a previously valid writer item.
    let mut updated = module.clone();
    updated.insert("extra.cue".into(), "package vault\n".into());
    let cfg_v2 = alice
        .put_config(&team, updated.clone(), Some(cfg_v1))
        .await
        .unwrap();
    assert_eq!(cfg_v2, 2);

    let strict_alice = restarted(&net, &alice).with_evaluator(std::sync::Arc::new(StrictOnFile));
    updated.insert("strict.cue".into(), "package vault\n".into());
    assert!(
        strict_alice
            .put_config(&team, updated, Some(cfg_v2))
            .await
            .is_err()
    );

    // Owner items are NEVER silently quarantined: a malformed owner item fails
    // evaluation, reads, writes, env, and bundles strictly.
    let alice_view = alice.open_vault(&team).await.unwrap();
    let owner_bad = ItemPlaintext::new("alice_bad", ItemType::parse("#Login").unwrap());
    forge_item(
        &alice,
        &alice_view,
        &item::new_item_id(),
        1,
        None,
        &owner_bad,
    )
    .await;
    assert!(alice.evaluate(&team).await.is_err());
    assert!(alice.evaluate_with_warnings(&team).await.is_err());
    assert!(alice.get_item(&team, "aws").await.is_err());
    assert!(alice.put_item(&team, login("another", "pw")).await.is_err());
    assert!(alice.env(&team).await.is_err());
    assert!(
        alice
            .seal_bundle(&team, &MachinePublic::of(&machine), 300)
            .await
            .is_err()
    );
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn crash_resumable_rotation_resumes_at_every_stage_and_captures_concurrent_writes() {
    use crate::rotation::{Rotation, RotationEffect, RotationEvent};

    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let (bob, _) = account(&net, "did:plc:bob").await;
    let (carol, _) = account(&net, "did:plc:carol").await;
    introduce(&alice, &bob).await;
    introduce(&alice, &carol).await;

    let team = alice
        .create_vault("Team", SpacePolicy::Members, None)
        .await
        .unwrap();
    alice
        .put_item(&team, login("aws", "v1-alice"))
        .await
        .unwrap();
    alice
        .share(&team, "did:plc:bob", Role::Writer, None)
        .await
        .unwrap();
    alice
        .share(&team, "did:plc:carol", Role::Writer, None)
        .await
        .unwrap();
    bob.put_item(&team, login("gcp", "v1-bob")).await.unwrap();

    // Pre-sync Alice so her cache holds Bob's `gcp` item, then simulate a crash
    // mid-rotation at `Reencrypting` AFTER `RevokeSpaceAccess` and `WrapKeys`.
    let view = alice.open_vault(&team).await.unwrap();
    let plan = Rotation::plan(
        team.clone(),
        view.log.head().digest(),
        view.epoch(),
        view.log.members(),
        view.log.expiries(),
        vec!["did:plc:bob".into()],
        false,
    );
    let (revoking, fx_revoke) = plan.handle(RotationEvent::Start).unwrap();
    let mut preserved = view.latest.clone();
    let mut sealed = BTreeMap::new();
    for fx in fx_revoke {
        alice
            .execute_rotation_step(&revoking, fx, &mut preserved, &mut sealed, &[])
            .await
            .unwrap();
    }
    let (wrapping, fx_wrap) = revoking.handle(RotationEvent::Applied).unwrap();
    for fx in fx_wrap {
        alice
            .execute_rotation_step(&wrapping, fx, &mut preserved, &mut sealed, &[])
            .await
            .unwrap();
    }
    let (reencrypting, _) = wrapping.handle(RotationEvent::Applied).unwrap();
    alice
        .trust()
        .save_rotation(&team, &reencrypting)
        .await
        .unwrap();

    // Restarted Alice has a warning in open_vault and resumes cleanly at epoch 2.
    let alice_restarted = restarted(&net, &alice);
    let pending_view = alice_restarted.open_vault(&team).await.unwrap();
    assert!(
        pending_view
            .warnings
            .iter()
            .any(|w| w.contains("interrupted key rotation"))
    );

    // Retrying unshare("did:plc:bob") resumes the exact pending epoch 2 without
    // bumping to epoch 3, preserves Bob's `gcp`, and clears pending rotation.
    let epoch = alice_restarted.unshare(&team, "did:plc:bob").await.unwrap();
    assert_eq!(epoch, 2);
    assert!(
        alice_restarted
            .trust()
            .pending_rotation(&team)
            .await
            .unwrap()
            .is_none()
    );
    let post = alice_restarted.open_vault(&team).await.unwrap();
    assert_eq!(post.epoch(), 2);
    assert!(post.item("gcp").unwrap().plaintext.needs_rotation);
    assert!(bob.open_vault(&team).await.is_err());

    // Now simulate a crash right before `Activating` while Carol writes a new item
    // AND updates `aws` under epoch 2! Resuming into `Activating` must catch both
    // writes and re-encrypt them into epoch 3 without losing either write.
    let view2 = alice_restarted.open_vault(&team).await.unwrap();
    let plan3 = Rotation::plan(
        team.clone(),
        view2.log.head().digest(),
        view2.epoch(),
        view2.log.members(),
        view2.log.expiries(),
        vec![],
        false,
    );
    let (s1, _) = plan3.handle(RotationEvent::Start).unwrap();
    let (s2, fx_wrap) = s1.handle(RotationEvent::Applied).unwrap();
    let (s3, _) = s2.handle(RotationEvent::Applied).unwrap();
    let (activating, _) = s3.handle(RotationEvent::Applied).unwrap();
    // Wrap epoch-3 keys to Carol and Alice as WrapKeys would have done before crash.
    if let Some(RotationEffect::WrapKeys { epoch, key, .. }) = fx_wrap.into_iter().next() {
        for did in ["did:plc:alice", "did:plc:carol"] {
            let acct = alice_restarted.verified_account(did).await.unwrap();
            for dev in acct.devices.values() {
                let env = crate::vault::wrap_key(
                    &team,
                    epoch,
                    &key,
                    &crate::vault::Recipient {
                        did,
                        device: Some(&dev.public.id),
                        kem: &dev.public.kem,
                    },
                    &AuthorRef {
                        did: alice_restarted.identity().did.clone(),
                        device: alice_restarted.identity().device.id(),
                    },
                    alice_restarted.identity().device.signer(),
                )
                .unwrap();
                let rkey = crate::records::EnvelopeRecord::rkey_for(
                    epoch,
                    did,
                    Some(&dev.public.id),
                    &env.author.device,
                );
                alice_restarted
                    .network()
                    .put_record(
                        &team,
                        &RawRecord {
                            collection: nsid::ENVELOPE.into(),
                            rkey,
                            value: crate::records::to_value(&env),
                        },
                    )
                    .await
                    .unwrap();
            }
        }
    }
    alice_restarted
        .trust()
        .save_rotation(&team, &activating)
        .await
        .unwrap();

    // Concurrent writes by Carol while Alice was paused right before Activating:
    carol
        .put_item(&team, login("aws", "carol-concurrent-aws"))
        .await
        .unwrap();
    carol
        .put_item(&team, login("stripe", "carol-concurrent-stripe"))
        .await
        .unwrap();

    let resumed_epoch = alice_restarted.rotate(&team).await.unwrap();
    assert_eq!(resumed_epoch, 3);
    let final_view = alice_restarted.open_vault(&team).await.unwrap();
    assert_eq!(final_view.epoch(), 3);
    assert_eq!(
        final_view.item("aws").unwrap().plaintext.fields["password"],
        "carol-concurrent-aws"
    );
    assert_eq!(
        final_view.item("stripe").unwrap().plaintext.fields["password"],
        "carol-concurrent-stripe"
    );
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn expires_at_enforced_against_signed_created_at_and_auto_sweep_detects_member_revocations() {
    use std::sync::atomic::{AtomicU64, Ordering};

    #[derive(Clone)]
    struct SharedClock(std::sync::Arc<AtomicU64>);
    impl Clock for SharedClock {
        fn now(&self) -> u64 {
            self.0.load(Ordering::Acquire)
        }
    }

    let now = std::sync::Arc::new(AtomicU64::new(1_000));
    let clk = SharedClock(now.clone());
    let net = MemoryNetwork::new();

    let (alice, _) = Engine::test_account(
        net.client("did:plc:alice", "a"),
        MemoryTrust::default(),
        clk.clone(),
        "alice-laptop",
    )
    .await
    .unwrap();
    let (bob, bob_kit) = Engine::test_account(
        net.client("did:plc:bob", "b"),
        MemoryTrust::default(),
        clk.clone(),
        "bob-laptop",
    )
    .await
    .unwrap();
    introduce(&alice, &bob).await;

    let team = alice
        .create_vault("Team", SpacePolicy::Members, None)
        .await
        .unwrap();
    alice
        .share(&team, "did:plc:bob", Role::Writer, Some(2_000))
        .await
        .unwrap();

    // Before expiry (t = 1_500): Bob's write succeeds and is accepted.
    now.store(1_500, Ordering::Release);
    bob.put_item(&team, login("valid", "ok-before-exp"))
        .await
        .unwrap();
    let view_ok = alice.open_vault(&team).await.unwrap();
    assert_eq!(
        view_ok.item("valid").unwrap().plaintext.fields["password"],
        "ok-before-exp"
    );
    assert!(view_ok.expired_grants.is_empty());

    // At expiry (t = 2_000): Bob's local write is refused AND even a raw forged
    // record created at >= 2_000 (or without createdAt) is rejected by view::build.
    now.store(2_000, Ordering::Release);
    assert!(matches!(
        bob.put_item(&team, login("late", "should-fail")).await,
        Err(Error::NotAuthorized(_))
    ));
    let bob_view = bob.open_vault(&team).await.unwrap();
    assert_eq!(bob_view.expired_grants.get("did:plc:bob"), Some(&2_000));
    let late_id = item::new_item_id();
    let late_rec = item::seal(
        &SealItem {
            vault: &team,
            item_id: &late_id,
            epoch: bob_view.epoch(),
            key: bob_view.current_key().unwrap(),
            version: 1,
            prev: None,
            created_at: Some(2_000),
            author: &AuthorRef {
                did: "did:plc:bob".into(),
                device: bob.identity().device.id(),
            },
        },
        bob.identity().device.signer(),
        &{
            let mut pt = ItemPlaintext::new("late", ItemType::parse("#Login").unwrap());
            pt.fields = BTreeMap::from([("password".into(), "forged-late".into())]);
            pt
        },
    )
    .unwrap();
    bob.network()
        .put_record(
            &team,
            &RawRecord {
                collection: nsid::ITEM.into(),
                rkey: ItemRecord::rkey_for(&late_id, 1),
                value: crate::records::to_value(&late_rec),
            },
        )
        .await
        .unwrap();

    // A record backdated to before expiry is refused too: createdAt is
    // Bob's to choose.
    let backdated_id = item::new_item_id();
    let backdated_rec = item::seal(
        &SealItem {
            vault: &team,
            item_id: &backdated_id,
            epoch: bob_view.epoch(),
            key: bob_view.current_key().unwrap(),
            version: 1,
            prev: None,
            created_at: Some(1_999),
            author: &AuthorRef {
                did: "did:plc:bob".into(),
                device: bob.identity().device.id(),
            },
        },
        bob.identity().device.signer(),
        &{
            let mut pt = ItemPlaintext::new("backdated", ItemType::parse("#Login").unwrap());
            pt.fields = BTreeMap::from([("password".into(), "forged-backdated".into())]);
            pt
        },
    )
    .unwrap();
    bob.network()
        .put_record(
            &team,
            &RawRecord {
                collection: nsid::ITEM.into(),
                rkey: ItemRecord::rkey_for(&backdated_id, 1),
                value: crate::records::to_value(&backdated_rec),
            },
        )
        .await
        .unwrap();

    let view_exp = alice.open_vault(&team).await.unwrap();
    assert_eq!(view_exp.expired_grants.get("did:plc:bob"), Some(&2_000));
    assert!(
        view_exp.item("late").is_err(),
        "post-expiry write must be rejected"
    );
    assert!(
        view_exp.item("backdated").is_err(),
        "a write backdated before expiry must be rejected"
    );
    assert!(view_exp.item("valid").is_ok());

    assert!(matches!(
        alice.trash_item(&team, "valid").await,
        Err(Error::NotAuthorized(_))
    ));
    // Sweep removes Bob, then re-share with Carol + test revocation_alerts & sweep_auto.
    let swept = alice.sweep(&team).await.unwrap();
    assert_eq!(swept, vec!["did:plc:bob".to_owned()]);

    // Bob pairs a second device, Alice adds Bob back (no expiry), repairs envelopes
    // to Bob's second device, and then Bob revokes that second device.
    let (bob_root, bob_certifier) = bob.vouching_certifier().await.unwrap();
    let bob_phone = engine_for(
        &net,
        pair(&bob, bob_certifier, bob_root, "bob-phone")
            .await
            .unwrap(),
    )
    .await;
    let bob_phone_id = bob_phone.identity().device.id();
    alice
        .share(&team, "did:plc:bob", Role::Writer, None)
        .await
        .unwrap();
    // Alice opens vault -> repair_envelopes wraps current epoch key to bob_phone.
    alice.open_vault(&team).await.unwrap();
    assert!(alice.open_vault(&team).await.unwrap().has_envelope(
        2,
        "did:plc:bob",
        Some(&bob_phone_id.0)
    ));

    // Bob revokes bob_phone on his own account; Alice detects it via revocation_alerts!
    bob.revoke_device(&bob_kit, &bob_phone_id).await.unwrap();
    let alerted = alice.open_vault(&team).await.unwrap();
    assert!(
        alerted
            .revocation_alerts
            .iter()
            .any(|a| a.did == "did:plc:bob" && a.device == bob_phone_id),
        "expected revocation alert for bob's revoked device: {:?}",
        alerted.revocation_alerts
    );

    assert!(matches!(
        alice.set_item_favorite(&team, "valid", true).await,
        Err(Error::NotAuthorized(_))
    ));
    // `sweep_auto` rotates the vault key automatically on revocation alerts!
    let auto_out = alice.sweep_auto(&team).await.unwrap();
    assert!(auto_out.rotated_for_revocations);
    assert_eq!(auto_out.new_epoch, Some(3));
    let clean_view = alice.open_vault(&team).await.unwrap();
    assert_eq!(clean_view.revocation_alerts, []);
    assert!(bob_phone.open_vault(&team).await.is_err());
}

#[tokio::test]
async fn encrypted_synced_contacts_auto_import_after_local_root_verification() {
    let net = MemoryNetwork::new();
    let (laptop, _) = account(&net, "did:plc:alice").await;
    let (bob, bob_kit) = account(&net, "did:plc:bob").await;
    let (carol, _) = account(&net, "did:plc:carol").await;
    let_read(&laptop, &bob).await;
    let_read(&laptop, &carol).await;
    let_read(&bob, &carol).await;

    // Laptop confirms Bob: saved encrypted in Personal vault `dern.contacts`.
    let bob_anchor = bob.trust_anchor().await.unwrap();
    laptop.confirm_account(&bob_anchor).await.unwrap();
    assert_eq!(
        laptop.synced_contacts().await.unwrap().get("did:plc:bob"),
        Some(&bob_anchor.fingerprint)
    );

    // Pair a new phone (phone initially confirms only Alice, not Bob).
    let (root, certifier) = laptop.vouching_certifier().await.unwrap();
    let phone = engine_for(&net, pair(&laptop, certifier, root, "phone").await.unwrap()).await;
    assert!(!phone.is_confirmed("did:plc:bob").await.unwrap());

    // Syncing Personal vault verifies Bob's root against `dern.contacts` and pins Bob.
    let count = phone.sync_contacts().await.unwrap();
    assert_eq!(count, 1);
    assert!(phone.is_confirmed("did:plc:bob").await.unwrap());

    // Even if Bob rotates his root key AFTER laptop stored the old anchor, a fresh
    // device syncing `dern.contacts` verifies the RootRotationRecord chain from the
    // old fingerprint and pins the new root!
    let bob_new_acct = AccountKeys::generate();
    bob.rotate_root_key(&bob_kit, &bob_new_acct).await.unwrap();
    let bob_new_anchor = bob.trust_anchor().await.unwrap();
    assert_ne!(bob_new_anchor, bob_anchor);

    let carol_anchor = carol.trust_anchor().await.unwrap();
    laptop.confirm_account(&carol_anchor).await.unwrap();
    // Tamper Carol's published RootRecord on the PDS before tablet syncs!
    let rogue = AccountKeys::generate();
    net.tamper_identity("did:plc:carol", |recs| {
        recs.retain(|r| r.collection != nsid::ROOT);
        recs.push(crate::identity::root_raw(
            "did:plc:carol",
            &cert::sign_root("did:plc:carol", &rogue, 99),
        ));
    });
    let (root2, certifier2) = laptop.vouching_certifier().await.unwrap();
    let tablet = engine_for(
        &net,
        pair(&laptop, certifier2, root2, "tablet").await.unwrap(),
    )
    .await;
    let personal_view = tablet.open_vault(&personal("did:plc:alice")).await.unwrap();
    assert!(tablet.is_confirmed("did:plc:bob").await.unwrap());
    assert_eq!(
        TrustAnchor::for_root(
            "did:plc:bob",
            tablet
                .trust()
                .pinned_root("did:plc:bob")
                .await
                .unwrap()
                .unwrap()
                .as_slice()
        ),
        bob_new_anchor
    );
    assert!(
        !tablet.is_confirmed("did:plc:carol").await.unwrap(),
        "tampered synced contact must never be pinned"
    );
    assert!(
        personal_view
            .warnings
            .iter()
            .any(|w| w.contains("did:plc:carol"))
    );
}

#[tokio::test]
async fn encrypted_file_attachments_upload_download_tamper_and_delete() {
    let net = MemoryNetwork::new();
    let (alice, bob, team) = team_with_bob(&net).await;
    alice
        .put_item(&team, login("ssh-bundle", "pw"))
        .await
        .unwrap();

    // 150 KiB (> 2 chunks of 64 KiB) tests multi-chunk streaming AEAD + SHA-256.
    let payload: Vec<u8> = (0..150_000)
        .map(|i| u8::try_from((i * 13 + 7) % 251).unwrap())
        .collect();
    let att = alice
        .upload_attachment(
            &team,
            "ssh-bundle",
            "id_ed25519.pem",
            "application/x-pem-file",
            &payload,
        )
        .await
        .unwrap();

    alice
        .edit_rich_item(&team, login("ssh-bundle", "edited").into())
        .await
        .unwrap();
    let (meta, decrypted) = bob
        .download_attachment(&team, "ssh-bundle", &att.blob_id)
        .await
        .unwrap();
    assert_eq!(meta.filename, "id_ed25519.pem");
    assert_eq!(meta.mime_type, "application/x-pem-file");
    assert_eq!(decrypted.as_slice(), payload.as_slice());

    // Malicious PDS tampers with the uploaded blob bytes: SHA-256 + chunk AEAD reject!
    let view = bob.open_vault(&team).await.unwrap();
    let snap = bob.trust().cached_snapshot(&team).await.unwrap().unwrap();
    let blob_cid = snap
        .repos
        .iter()
        .flat_map(|r| r.records.iter())
        .find(|r| r.collection == nsid::BLOB && r.rkey == att.blob_id)
        .unwrap()
        .value["cid"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut bad_blob = None;
    net.tamper_blob("did:plc:alice", &blob_cid, |bytes| {
        bad_blob = Some(bytes.clone());
        bytes[40] ^= 0x55;
    });
    assert!(
        bob.download_attachment(&team, "ssh-bundle", &att.blob_id)
            .await
            .is_err()
    );
    net.tamper_blob("did:plc:alice", &blob_cid, |bytes| {
        *bytes = bad_blob.unwrap();
    });

    // Sharing an item with attachments copies encrypted attachments into the new share vault.
    let (carol, _) = account(&net, "did:plc:carol").await;
    let_read(&alice, &carol).await;
    alice
        .confirm_account(&carol.trust_anchor().await.unwrap())
        .await
        .unwrap();
    carol
        .confirm_account(&alice.trust_anchor().await.unwrap())
        .await
        .unwrap();
    let single_vault = alice
        .share_item(&team, "ssh-bundle", "did:plc:carol", Role::Reader, None)
        .await
        .unwrap();
    let shared_item = carol.get_item(&single_vault, "ssh-bundle").await.unwrap();
    assert_eq!(shared_item.plaintext.attachments.len(), 1);
    let (_, shared_bytes) = carol
        .download_attachment(
            &single_vault,
            "ssh-bundle",
            &shared_item.plaintext.attachments[0].blob_id,
        )
        .await
        .unwrap();
    assert_eq!(shared_bytes.as_slice(), payload.as_slice());

    // Deleting an attachment removes it from the item and deletes the BlobRecord.
    alice
        .delete_attachment(
            &single_vault,
            "ssh-bundle",
            &shared_item.plaintext.attachments[0].blob_id,
        )
        .await
        .unwrap();
    assert_eq!(
        carol
            .get_item(&single_vault, "ssh-bundle")
            .await
            .unwrap()
            .plaintext
            .attachments,
        Vec::new()
    );
    drop(view);
}

#[tokio::test]
async fn a_decoy_blob_record_does_not_block_an_attachment_download() {
    let net = MemoryNetwork::new();
    let (alice, bob, team) = team_with_bob(&net).await;
    let att = bob
        .upload_attachment(&team, "aws", "notes.txt", "text/plain", b"genuine")
        .await
        .unwrap();
    // Alice's repo comes first in the snapshot. She publishes a record under
    // the same rkey, bound to another item.
    bob.open_vault(&team).await.unwrap();
    let snap = bob.trust().cached_snapshot(&team).await.unwrap().unwrap();
    let mut decoy = snap
        .repos
        .iter()
        .flat_map(|r| r.records.iter())
        .find(|r| r.collection == nsid::BLOB && r.rkey == att.blob_id)
        .unwrap()
        .value
        .clone();
    decoy["itemId"] = "someone-else".into();
    alice
        .network()
        .put_record(
            &team,
            &RawRecord {
                collection: nsid::BLOB.into(),
                rkey: att.blob_id.clone(),
                value: decoy,
            },
        )
        .await
        .unwrap();
    bob.open_vault(&team).await.unwrap();
    let snap = bob.trust().cached_snapshot(&team).await.unwrap().unwrap();
    assert_eq!(snap.repos[0].did, "did:plc:alice");
    assert!(
        snap.repos[0]
            .records
            .iter()
            .any(|r| r.collection == nsid::BLOB && r.rkey == att.blob_id)
    );

    let (_, bytes) = bob
        .download_attachment(&team, "aws", &att.blob_id)
        .await
        .unwrap();
    assert_eq!(bytes.as_slice(), b"genuine");
}

#[tokio::test]
async fn a_forged_blob_record_that_matches_the_reference_does_not_block_a_download() {
    let net = MemoryNetwork::new();
    let (alice, bob, team) = team_with_bob(&net).await;
    let att = bob
        .upload_attachment(&team, "aws", "notes.txt", "text/plain", b"genuine")
        .await
        .unwrap();
    // Alice writes the latest version, so her repo is tried first.
    alice.set_item_favorite(&team, "aws", true).await.unwrap();
    bob.open_vault(&team).await.unwrap();
    let snap = bob.trust().cached_snapshot(&team).await.unwrap().unwrap();
    let genuine: crate::records::BlobRecord = snap
        .repos
        .iter()
        .flat_map(|r| r.records.iter())
        .find(|r| r.collection == nsid::BLOB && r.rkey == att.blob_id)
        .unwrap()
        .parse()
        .unwrap();
    // Every field of the reference matches and Alice's own device signs it,
    // but its blob does not exist.
    let mut decoy = genuine.clone();
    decoy.cid = "bafy-nothing-here".into();
    decoy.blob = None;
    decoy.author = alice.author();
    decoy.sig = alice
        .identity()
        .device
        .signer()
        .sign(decoy.transcript().as_bytes());
    alice
        .network()
        .put_record(
            &team,
            &RawRecord {
                collection: nsid::BLOB.into(),
                rkey: att.blob_id.clone(),
                value: serde_json::to_value(&decoy).unwrap(),
            },
        )
        .await
        .unwrap();

    let (_, bytes) = bob
        .download_attachment(&team, "aws", &att.blob_id)
        .await
        .unwrap();
    assert_eq!(bytes.as_slice(), b"genuine");
    let (_, bytes) = alice
        .download_attachment(&team, "aws", &att.blob_id)
        .await
        .unwrap();
    assert_eq!(bytes.as_slice(), b"genuine");
}

#[tokio::test]
async fn a_writer_cannot_plant_an_attachment_name_that_escapes_a_directory() {
    let net = MemoryNetwork::new();
    let (alice, bob, team) = team_with_bob(&net).await;
    let view = bob.open_vault(&team).await.unwrap();
    let cur = view.item("aws").unwrap();
    let id = cur.record.item_id.clone();
    let mut evil = cur.plaintext.clone();
    evil.attachments.push(item::AttachmentRef {
        blob_id: "planted".into(),
        filename: "../home/alice/.bashrc".into(),
        mime_type: "text/plain".into(),
        size_bytes: 1,
        sha256_ciphertext: Bytes(vec![0; 32]),
        blob_key: Bytes(vec![0; 32]),
    });
    forge_item(
        &bob,
        &view,
        &id,
        cur.record.version + 1,
        Some(cur.record.digest()),
        &evil,
    )
    .await;

    let seen = alice.open_vault(&team).await.unwrap();
    let aws = seen.item("aws").unwrap();
    assert_eq!(aws.record.version, cur.record.version);
    assert_eq!(aws.plaintext.attachments, Vec::new());
    assert!(
        seen.warnings
            .iter()
            .any(|w| w.contains("invalid attachment name"))
    );
    assert!(
        alice
            .download_attachment(&team, "aws", "planted")
            .await
            .is_err()
    );
}

#[tokio::test]
async fn download_keeps_attachments_whose_metadata_skipped_validation() {
    let net = MemoryNetwork::new();
    let (alice, bob, team) = team_with_bob(&net).await;
    alice
        .put_item(&team, login("ssh-bundle", "pw"))
        .await
        .unwrap();
    let att = alice
        .upload_attachment(&team, "ssh-bundle", "id.pem", "text/plain", b"key bytes")
        .await
        .unwrap();

    // A writer building the record by hand can store metadata the
    // upload-time check would refuse. View verification leaves that version
    // out, so the download path never sees the unchecked name and does not
    // refuse anything itself: the attachment stays downloadable from the
    // last valid version, under the name that version stored.
    let mut unchecked_attachment = att.clone();
    "../../.bashrc".clone_into(&mut unchecked_attachment.filename);
    String::new().clone_into(&mut unchecked_attachment.mime_type);
    let mut unchecked: crate::engine::RichItemInput = login("ssh-bundle", "pw").into();
    unchecked.attachments = vec![unchecked_attachment];
    alice.put_rich_item(&team, unchecked).await.unwrap();

    let (downloaded, bytes) = bob
        .download_attachment(&team, "ssh-bundle", &att.blob_id)
        .await
        .expect("the attachment stays downloadable");
    assert_eq!(downloaded.filename, "id.pem");
    assert_eq!(bytes.as_slice(), b"key bytes");
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn rich_items_search_index_archive_and_trash_lifecycle() {
    use crate::item::{CustomField, CustomFieldKind, CustomSection, UrlBinding, UrlMatchMode};
    use crate::ports::ItemIndexFilter;

    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let vault = personal("did:plc:alice");

    alice
        .put_rich_item(
            &vault,
            crate::engine::RichItemInput {
                name: "Prod AWS".into(),
                kind: ItemType::parse("#Login").unwrap(),
                fields: BTreeMap::from([
                    ("username".into(), "admin".into()),
                    ("password".into(), "super-secret".into()),
                ]),
                notes: Some("root account".into()),
                tags: vec!["prod".into(), "infra".into()],
                favorite: true,
                archived: false,
                urls: vec![
                    UrlBinding {
                        url: "https://console.aws.amazon.com/".into(),
                        mode: UrlMatchMode::Domain,
                        label: Some("Console".into()),
                    },
                    UrlBinding {
                        url: "https://internal-notes.invalid/".into(),
                        mode: UrlMatchMode::Never,
                        label: None,
                    },
                ],
                sections: vec![CustomSection {
                    title: "MFA".into(),
                    fields: vec![CustomField {
                        label: "Hardware TOTP".into(),
                        value: "JBSWY3DPEHPK3PXP".into(),
                        kind: CustomFieldKind::Totp,
                    }],
                }],
                attachments: Vec::new(),
            },
        )
        .await
        .unwrap();

    // Updating password with legacy `put_item` preserves rich metadata.
    alice
        .put_item(&vault, login("Prod AWS", "rotated-pw"))
        .await
        .unwrap();
    let resolved = alice.get_item(&vault, "Prod AWS").await.unwrap();
    assert_eq!(resolved.plaintext.tags, vec!["prod", "infra"]);
    assert!(resolved.plaintext.favorite);
    assert!(resolved.plaintext.has_totp());
    assert!(resolved.plaintext.created_at > 0);
    assert!(resolved.plaintext.updated_at >= resolved.plaintext.created_at);

    // Search & structured index queries.
    let by_tag = alice
        .query_items(&ItemIndexFilter {
            tag: Some("INFRA".into()),
            has_totp: Some(true),
            favorite: Some(true),
            ..ItemIndexFilter::default()
        })
        .await
        .unwrap();
    assert_eq!(by_tag.len(), 1);
    assert_eq!(by_tag[0].name, "Prod AWS");
    assert!(by_tag[0].urls.iter().any(|u| u.contains("aws.amazon.com")));
    assert!(!by_tag[0].urls.iter().any(|u| u.contains("internal-notes")));

    // Archive hides from active listings & default search unless include_archived=true.
    alice
        .set_item_archived(&vault, "Prod AWS", true)
        .await
        .unwrap();
    assert!(alice.open_vault(&vault).await.unwrap().items().is_empty());
    assert_eq!(
        alice
            .open_vault(&vault)
            .await
            .unwrap()
            .archived_items()
            .len(),
        1
    );
    assert_eq!(
        alice
            .search_items(Some(&vault), "aws", false, false)
            .await
            .unwrap(),
        Vec::new()
    );
    assert_eq!(
        alice
            .search_items(Some(&vault), "aws", true, false)
            .await
            .unwrap()
            .len(),
        1
    );
    alice
        .set_item_archived(&vault, "Prod AWS", false)
        .await
        .unwrap();

    // Trash -> trashed_items -> restore_trashed_item -> trash -> purge_trashed_item.
    alice.trash_item(&vault, "Prod AWS").await.unwrap();
    let view = alice.open_vault(&vault).await.unwrap();
    assert!(view.items().is_empty());
    assert_eq!(view.trashed_items().len(), 1);
    assert_eq!(
        alice
            .search_items(Some(&vault), "aws", false, false)
            .await
            .unwrap(),
        Vec::new()
    );
    assert_eq!(
        alice
            .search_items(Some(&vault), "aws", false, true)
            .await
            .unwrap()
            .len(),
        1
    );

    alice
        .restore_trashed_item(&vault, "Prod AWS")
        .await
        .unwrap();
    assert_eq!(
        alice
            .get_item(&vault, "Prod AWS")
            .await
            .unwrap()
            .plaintext
            .fields["password"],
        "rotated-pw"
    );

    alice.trash_item(&vault, "Prod AWS").await.unwrap();
    alice.purge_trashed_item(&vault, "Prod AWS").await.unwrap();
    let after_purge = alice.open_vault(&vault).await.unwrap();
    assert!(after_purge.items().is_empty());
    assert!(after_purge.trashed_items().is_empty());
    assert_eq!(
        alice
            .search_items(Some(&vault), "aws", true, true)
            .await
            .unwrap(),
        Vec::new()
    );
}

/// Alice and Bob both write v2 of `api` on top of v1, as two writers that
/// were offline would. Returns the item id and both v2 records' passwords.
async fn forked_team_item(alice: &TestEngine, bob: &TestEngine, team: &VaultRef) -> String {
    let v1 = alice
        .put_item(team, login("api", "secret-1"))
        .await
        .unwrap();
    let alice_view = alice.open_vault(team).await.unwrap();
    let bob_view = bob.open_vault(team).await.unwrap();
    for (who, view, password) in [(alice, &alice_view, "alice-v2"), (bob, &bob_view, "bob-v2")] {
        let mut pt = ItemPlaintext::new("api", ItemType::parse("#Login").unwrap());
        pt.fields = BTreeMap::from([("password".into(), password.into())]);
        forge_item(who, view, &v1.item_id, 2, Some(v1.digest()), &pt).await;
    }
    v1.item_id
}

#[tokio::test]
async fn an_ordinary_edit_cannot_bury_a_concurrent_branch() {
    let net = MemoryNetwork::new();
    let (alice, bob, team) = team_with_bob(&net).await;
    let item_id = forked_team_item(&alice, &bob, &team).await;
    assert_eq!(alice.list_conflicts(&team).await.unwrap().len(), 1);

    // Every ordinary write on either side is refused while the branches stand.
    for who in [&alice, &bob] {
        let err = who
            .put_item(&team, login("api", "overwrite"))
            .await
            .unwrap_err();
        assert!(
            matches!(&err, Error::UnresolvedConflict { item_id: id, branches: 1 } if *id == item_id),
            "{err:?}"
        );
        let err = who.set_item_favorite(&team, "api", true).await.unwrap_err();
        assert!(matches!(err, Error::UnresolvedConflict { .. }), "{err:?}");
        let err = who.trash_item(&team, "api").await.unwrap_err();
        assert!(matches!(err, Error::UnresolvedConflict { .. }), "{err:?}");
    }
    // Nothing was written: both branches are still there.
    let conflicts = alice.list_conflicts(&team).await.unwrap();
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].winner.record.version, 2);

    // Choosing the losing branch settles it, and edits work again on top.
    let losing = conflicts[0].branches[0].clone();
    let resolved = bob
        .resolve_conflict_with_branch(&team, &item_id, losing.record.digest())
        .await
        .unwrap();
    assert_eq!(resolved.version, 3);
    assert!(alice.list_conflicts(&team).await.unwrap().is_empty());
    let edited = alice
        .put_item(&team, login("api", "secret-4"))
        .await
        .unwrap();
    assert_eq!(edited.version, 4);

    // Both v2 branches stay in the history.
    let mut passwords: Vec<_> = alice
        .item_history(&team, "api")
        .await
        .unwrap()
        .iter()
        .map(|v| v.plaintext.fields["password"].clone())
        .collect();
    passwords.sort();
    let mut expected = vec![
        "alice-v2".to_owned(),
        "bob-v2".to_owned(),
        losing.plaintext.fields["password"].clone(),
        "secret-1".to_owned(),
        "secret-4".to_owned(),
    ];
    expected.sort();
    assert_eq!(passwords, expected);
}

#[tokio::test]
async fn resolving_with_new_content_supersedes_every_branch() {
    let net = MemoryNetwork::new();
    let (alice, bob, team) = team_with_bob(&net).await;
    let item_id = forked_team_item(&alice, &bob, &team).await;
    let mut chosen = RichItemInput::from(login("api", "merged"));
    chosen.name = "api".into();
    let rec = alice
        .resolve_conflict(&team, &item_id, chosen)
        .await
        .unwrap();
    assert_eq!(rec.version, 3);
    assert!(bob.list_conflicts(&team).await.unwrap().is_empty());
    assert_eq!(
        bob.get_item(&team, "api").await.unwrap().plaintext.fields["password"],
        "merged"
    );
}

#[tokio::test]
async fn item_history_restore_and_multiwriter_conflict_resolution() {
    let net = MemoryNetwork::new();
    let (alice, bob, team) = team_with_bob(&net).await;

    let v1 = alice
        .put_item(&team, login("api", "secret-1"))
        .await
        .unwrap();
    let _v2 = alice
        .put_item(&team, login("api", "secret-2"))
        .await
        .unwrap();

    let hist = alice.item_history(&team, "api").await.unwrap();
    assert_eq!(hist.len(), 2);
    assert_eq!(hist[0].plaintext.fields["password"], "secret-1");
    assert_eq!(hist[1].plaintext.fields["password"], "secret-2");

    // Restoring v1 appends v3 rather than rewriting history.
    let v3 = alice.restore_version(&team, "api", 1).await.unwrap();
    assert_eq!(v3.version, 3);
    assert_eq!(
        alice.get_item(&team, "api").await.unwrap().plaintext.fields["password"],
        "secret-1"
    );
    assert_eq!(alice.item_history(&team, "api").await.unwrap().len(), 3);

    // Concurrent multi-writer fork at v4: both Alice and Bob write v4 chained from v3.
    let view_v3 = alice.open_vault(&team).await.unwrap();
    let bob_view_v3 = bob.open_vault(&team).await.unwrap();
    let mut alice_pt = ItemPlaintext::new("api", ItemType::parse("#Login").unwrap());
    alice_pt.fields = BTreeMap::from([("password".into(), "alice-v4".into())]);
    let mut bob_pt = ItemPlaintext::new("api", ItemType::parse("#Login").unwrap());
    bob_pt.fields = BTreeMap::from([("password".into(), "bob-v4".into())]);
    forge_item(
        &alice,
        &view_v3,
        &v1.item_id,
        4,
        Some(v3.digest()),
        &alice_pt,
    )
    .await;
    forge_item(
        &bob,
        &bob_view_v3,
        &v1.item_id,
        4,
        Some(v3.digest()),
        &bob_pt,
    )
    .await;

    let conflicts = alice.list_conflicts(&team).await.unwrap();
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].item_id, v1.item_id);
    assert_eq!(conflicts[0].branches.len(), 1);
    let chosen_branch = conflicts[0].branches[0].clone();

    let resolved = alice
        .resolve_conflict_with_branch(&team, &v1.item_id, chosen_branch.record.digest())
        .await
        .unwrap();
    assert_eq!(resolved.version, 5);
    assert!(alice.list_conflicts(&team).await.unwrap().is_empty());
    assert_eq!(
        alice.get_item(&team, "api").await.unwrap().plaintext.fields["password"],
        chosen_branch.plaintext.fields["password"]
    );
}

#[tokio::test]
async fn offline_outbox_queues_flushes_and_preserves_conflicts() {
    use crate::ports::OfflineWriteOp;

    let net = MemoryNetwork::new();
    let (alice, bob, team) = team_with_bob(&net).await;
    let rec = alice.put_item(&team, login("db", "pw-1")).await.unwrap();
    alice.open_vault(&team).await.unwrap();
    bob.open_vault(&team).await.unwrap();

    // Go offline: queue a new item and an update to `db`.
    net.set_unreachable(true);
    let mut new_pt = ItemPlaintext::new("offline-note", ItemType::parse("#Secret").unwrap());
    new_pt.fields = BTreeMap::from([("value".into(), "draft".into())]);
    let w_create = alice
        .queue_offline_write(&team, None, OfflineWriteOp::Upsert(new_pt))
        .await
        .unwrap();

    let mut edit_pt = ItemPlaintext::new("db", ItemType::parse("#Login").unwrap());
    edit_pt.fields = BTreeMap::from([("password".into(), "alice-offline-pw".into())]);
    let w_edit = alice
        .queue_offline_write(&team, Some(&rec.item_id), OfflineWriteOp::Upsert(edit_pt))
        .await
        .unwrap();
    assert_eq!(alice.pending_writes(Some(&team)).await.unwrap().len(), 2);

    // Come back online, and before Alice flushes, Bob updates `db` to v2!
    net.set_unreachable(false);
    bob.put_item(&team, login("db", "bob-online-v2"))
        .await
        .unwrap();

    let report = alice.flush_outbox(Some(&team)).await.unwrap();
    assert_eq!(report.synced, vec![w_create.id.clone()]);
    assert_eq!(report.conflicts.len(), 1);
    assert_eq!(report.conflicts[0].write_id, w_edit.id);
    assert_eq!(
        alice
            .get_item(&team, "offline-note")
            .await
            .unwrap()
            .plaintext
            .fields["value"],
        "draft"
    );
    // Remote Bob write was not blindly overwritten, and Alice's conflicted write remains in outbox.
    assert_eq!(
        alice.get_item(&team, "db").await.unwrap().plaintext.fields["password"],
        "bob-online-v2"
    );
    let remaining = alice.pending_writes(Some(&team)).await.unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id, w_edit.id);
    assert!(remaining[0].conflict.is_some());
}

#[tokio::test]
async fn incremental_delta_sync_and_authority_compaction() {
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let (bob, _) = account(&net, "did:plc:bob").await;
    let_read(&alice, &bob).await;
    alice
        .confirm_account(&bob.trust_anchor().await.unwrap())
        .await
        .unwrap();
    bob.confirm_account(&alice.trust_anchor().await.unwrap())
        .await
        .unwrap();

    let team = alice
        .create_vault("DeltaTeam", SpacePolicy::Members, None)
        .await
        .unwrap();
    for i in 0..20 {
        alice
            .put_item(&team, login(&format!("item-{i}"), "pw"))
            .await
            .unwrap();
    }
    alice.open_vault(&team).await.unwrap();
    let full_before = net.full_listings();
    let delta_before = net.delta_fetches();

    // Adding one item fetches incrementally without a full listing.
    alice
        .put_item(&team, login("item-extra", "pw-new"))
        .await
        .unwrap();
    alice.open_vault(&team).await.unwrap();
    assert_eq!(net.full_listings(), full_before);
    assert!(net.delta_fetches() > delta_before);

    // Delete `item-0`, rotate epoch to 2, then compact: old envelopes, superseded
    // old-epoch item versions, and expired tombstones are pruned while keeping MetaRecord!
    alice.delete_item(&team, "item-0").await.unwrap();
    let new_epoch = alice.rotate(&team).await.unwrap();
    assert_eq!(new_epoch, 2);
    let report = alice.compact_vault(&team, 0).await.unwrap();
    assert!(report.deleted_envelopes > 0);
    assert!(report.deleted_item_versions > 0);
    assert!(report.purged_deleted_versions > 0);

    // A newly joining member can still verify the full MetaRecord log and read live items.
    alice
        .share(&team, "did:plc:bob", Role::Reader, None)
        .await
        .unwrap();
    let bob_view = bob.join_vault(&team, None).await.unwrap();
    assert_eq!(bob_view.epoch(), 2);
    assert_eq!(
        bob_view.item("item-extra").unwrap().plaintext.fields["password"],
        "pw-new"
    );
    assert!(bob_view.item("item-0").is_err());
}

#[tokio::test]
async fn compaction_ignores_a_writer_tombstone_backdated_past_retention() {
    let net = MemoryNetwork::new();
    let (alice, bob, team) = team_with_bob(&net).await;
    let view = bob.open_vault(&team).await.unwrap();
    let cur = view.item("aws").unwrap();
    let id = cur.record.item_id.clone();
    let mut tomb = cur.plaintext.clone();
    tomb.deleted = true;
    tomb.deleted_at = Some(0);
    tomb.updated_at = 0;
    tomb.fields.clear();
    forge_item(
        &bob,
        &view,
        &id,
        cur.record.version + 1,
        Some(cur.record.digest()),
        &tomb,
    )
    .await;
    assert!(alice.open_vault(&team).await.unwrap().item("aws").is_err());

    let report = alice.compact_vault(&team, 30 * 24 * 3600).await.unwrap();
    assert_eq!(report.purged_deleted_versions, 0);
    let after = alice.open_vault(&team).await.unwrap();
    assert!(
        after.item_versions(&id).iter().any(|v| v
            .plaintext
            .fields
            .get("password")
            .map(String::as_str)
            == Some("root-pw")),
        "the owner's version stays restorable within retention"
    );

    // Compaction adopted the tombstone, so the retention period runs from
    // now by Alice's clock.
    assert_eq!(report.adopted_tombstones, 1);
    let latest = &after.latest[&id];
    assert!(latest.plaintext.deleted);
    assert_eq!(latest.record.author.did, "did:plc:alice");
    let report = alice.compact_vault(&team, 30 * 24 * 3600).await.unwrap();
    assert_eq!(report.purged_deleted_versions, 0);
    assert_eq!(report.adopted_tombstones, 0);
    let report = alice.compact_vault(&team, 0).await.unwrap();
    assert!(report.purged_deleted_versions > 0);
}

#[tokio::test]
async fn compaction_keeps_a_blob_that_a_kept_version_still_refers_to() {
    let net = MemoryNetwork::new();
    let (alice, bob, team) = team_with_bob(&net).await;
    let att = alice
        .upload_attachment(&team, "aws", "key.pem", "application/x-pem-file", b"owner")
        .await
        .unwrap();
    let with_file = alice
        .open_vault(&team)
        .await
        .unwrap()
        .item("aws")
        .unwrap()
        .record
        .version;
    // Bob removes the attachment; he cannot delete Alice's blob record.
    bob.delete_attachment(&team, "aws", &att.blob_id)
        .await
        .unwrap();

    let report = alice.compact_vault(&team, 0).await.unwrap();
    assert_eq!(report.deleted_blobs, 0);

    alice
        .restore_version(&team, "aws", with_file)
        .await
        .unwrap();
    let (_, bytes) = alice
        .download_attachment(&team, "aws", &att.blob_id)
        .await
        .unwrap();
    assert_eq!(bytes.as_slice(), b"owner");
}

#[tokio::test]
async fn encrypted_account_index_and_invite_links_and_discovery() {
    let net = MemoryNetwork::new();
    let (laptop, _) = account(&net, "did:plc:alice").await;
    let (bob, _) = account(&net, "did:plc:bob").await;

    let shared = laptop
        .create_vault("Design", SpacePolicy::Members, None)
        .await
        .unwrap();
    laptop
        .put_item(&shared, login("figma", "pw"))
        .await
        .unwrap();

    // Deep-link round-trip + malformed link rejection.
    let link = laptop.create_invite_link(&shared).await.unwrap();
    assert!(link.starts_with("dern://join/at:space/"));
    assert!(crate::engine::parse_invite_link("https://evil.example/join").is_err());
    assert!(crate::engine::parse_invite_link(&format!("{link} bad")).is_err());

    // Push encrypted Personal account index (known vaults + order + favorite + Watchtower dismissal).
    let index = crate::engine::AccountIndex {
        known_vaults: vec![shared.clone()],
        favorite_items: vec![format!("{shared}|figma")],
        watchtower_dismissals: BTreeSet::from(["reuse:old-item".into()]),
        vault_meta: BTreeMap::from([(
            shared.to_string(),
            crate::engine::VaultMetaEntry {
                order: 1,
                icon: Some("palette".into()),
                pinned: true,
                label: Some("Design Team".into()),
                safe_for_travel: false,
            },
        )]),
        ..Default::default()
    };
    laptop.push_account_index(&index).await.unwrap();

    // A paired phone discovers `shared` and metadata from `sync_account_index()`.
    let (root, certifier) = laptop.vouching_certifier().await.unwrap();
    let phone = engine_for(&net, pair(&laptop, certifier, root, "phone").await.unwrap()).await;
    let synced = phone.sync_account_index().await.unwrap();
    assert!(synced.known_vaults.contains(&shared));
    assert!(
        phone
            .trust()
            .known_vaults()
            .await
            .unwrap()
            .contains(&shared)
    );
    assert!(synced.watchtower_dismissals.contains("reuse:old-item"));
    assert!(synced.vault_meta[shared.as_str()].pinned);

    // In-app invite discovery: Alice creates invite for Bob; Bob sees unconfirmed first, then confirmed!
    let bob_anchor = bob.trust_anchor().await.unwrap();
    let_read(&laptop, &bob).await;
    laptop.confirm_account(&bob_anchor).await.unwrap();
    let invitation = laptop
        .create_invite(&shared, "did:plc:bob", Role::Writer, None)
        .await
        .unwrap();
    assert_eq!(invitation.vault_name, "Design");

    let unconfirmed_discovered = bob.discover_invites().await.unwrap();
    assert_eq!(unconfirmed_discovered.len(), 1);
    assert!(!unconfirmed_discovered[0].confirmed);
    assert!(unconfirmed_discovered[0].vault_name.is_none());

    // Bob accepts via deep link (`dern://join/...`) which verifies authority anchor & opens vault.
    let bob_view = bob.accept_invite_link(&invitation.link).await.unwrap();
    assert_eq!(bob_view.name, "Design");
    assert_eq!(
        bob_view.item("figma").unwrap().plaintext.fields["password"],
        "pw"
    );
    assert_eq!(bob.discover_invites().await.unwrap(), Vec::new());
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // end-to-end passkey lifecycle + rotation + CXF scenario
async fn passkey_lifecycle_attach_assertion_shared_rotation_and_cxf_round_trip() {
    use crate::passkey::{
        PasskeyAlgorithm, PasskeyCreateRequest, PasskeyGetRequest, verify_assertion_response,
        verify_attestation_object,
    };

    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let (bob, _) = account(&net, "did:plc:bob").await;
    introduce(&alice, &bob).await;
    let personal_vault = personal("did:plc:alice");

    // 1. Standalone #Passkey creation (ES256) + attestation check + duplicate excludeCredentials.
    let challenge = Bytes(b"webauthn-create-challenge-32bytes!".to_vec());
    let mut create_req = PasskeyCreateRequest::new(
        "github.com",
        "https://github.com",
        Bytes(vec![1, 2, 3, 4]),
        "alice@example.com",
        challenge,
    );
    create_req.rp_name = Some("GitHub".into());
    create_req.user_display_name = Some("Alice".into());
    let (_rec, created) = alice
        .create_passkey(&personal_vault, &create_req, None, None)
        .await
        .unwrap();
    let att =
        verify_attestation_object(created.attestation_object.as_slice(), "github.com").unwrap();
    assert_eq!(att.credential_id, created.credential_id);

    let mut dup_req = create_req.clone();
    dup_req.exclude_credentials = vec![created.credential_id.clone()];
    assert!(
        alice
            .create_passkey(&personal_vault, &dup_req, None, None)
            .await
            .is_err(),
        "excludeCredentials must reject duplicate registration in vault"
    );

    // 2. Attach passkey (EdDSA) onto an existing #Login item while preserving its password.
    alice
        .put_item(&personal_vault, login("Linear", "linear-pw"))
        .await
        .unwrap();
    let mut ed_req = PasskeyCreateRequest::new(
        "linear.app",
        "https://linear.app",
        Bytes(vec![9, 8, 7, 6]),
        "alice@linear.app",
        Bytes(b"linear-challenge-32-bytes-minimum".to_vec()),
    );
    ed_req.pub_key_cred_params = vec![PasskeyAlgorithm::EdDsa.cose_id()];
    let (_rec2, attached_resp) = alice
        .create_passkey(&personal_vault, &ed_req, None, Some("Linear"))
        .await
        .unwrap();
    assert_eq!(attached_resp.algorithm, PasskeyAlgorithm::EdDsa.cose_id());
    let linear_item = alice.get_item(&personal_vault, "Linear").await.unwrap();
    assert_eq!(linear_item.plaintext.fields["password"], "linear-pw");
    assert!(linear_item.plaintext.has_passkey());

    // 3. List & find passkeys across vaults (standalone + attached), sign assertion, verify & check signCount.
    let all = alice.list_passkeys(None, false).await.unwrap();
    assert_eq!(all.len(), 2);
    assert!(
        all.iter()
            .any(|e| !e.attached && e.credential.rp_id == "github.com")
    );
    assert!(
        all.iter()
            .any(|e| e.attached && e.credential.rp_id == "linear.app")
    );

    let assert_challenge = Bytes(b"webauthn-get-challenge-32-bytes!!".to_vec());
    let mut get_req = PasskeyGetRequest::new(
        "linear.app",
        "https://app.linear.app",
        assert_challenge.clone(),
    );
    get_req.allow_credentials = vec![attached_resp.credential_id.clone()];
    let (after_entry, assertion) = alice
        .get_passkey_assertion(None, &get_req, None, true)
        .await
        .unwrap();
    assert_eq!(after_entry.credential.sign_count, 1);
    verify_assertion_response(
        after_entry.credential.public_key_cose.as_slice(),
        "linear.app",
        "https://app.linear.app",
        assert_challenge.as_slice(),
        &assertion,
    )
    .unwrap();

    // 4. Shared vault passkeys (both standalone #Passkey and attached on #Login):
    //    - Reader can list and assert via shared item link / shared vault.
    //    - Unsharing Bob rotates the vault and flags passkeys with `needs_rotation`.
    let team = alice
        .create_vault("TeamPasskeys", SpacePolicy::Members, None)
        .await
        .unwrap();
    alice
        .create_passkey(&team, &create_req, Some("Team GitHub Passkey"), None)
        .await
        .unwrap();
    alice
        .put_item(&team, login("Team AWS", "aws-pw"))
        .await
        .unwrap();
    alice
        .attach_passkey(&team, "Team AWS", &attached_resp.credential)
        .await
        .unwrap();
    alice
        .share(&team, "did:plc:bob", Role::Reader, None)
        .await
        .unwrap();
    let bob_team_pks = bob.list_passkeys(Some(&team), false).await.unwrap();
    assert_eq!(bob_team_pks.len(), 2);

    // Reader can still sign an assertion (without mutating the vault).
    let (bob_entry, bob_assert) = bob
        .get_passkey_assertion(Some(&team), &get_req, None, true)
        .await
        .unwrap();
    verify_assertion_response(
        bob_entry.credential.public_key_cose.as_slice(),
        "linear.app",
        "https://app.linear.app",
        assert_challenge.as_slice(),
        &bob_assert,
    )
    .unwrap();

    // Remove Bob -> membership shrinks -> both passkeys flagged `needs_rotation`.
    alice.unshare(&team, "did:plc:bob").await.unwrap();
    let team_pks = alice.list_passkeys(Some(&team), false).await.unwrap();
    assert_eq!(team_pks.len(), 2);
    assert!(team_pks.iter().all(|e| e.needs_rotation));
    // An export of all Bob's passkeys lacks this vault's, and says so.
    let left_out = bob.passkeys_left_out().await.unwrap();
    assert!(
        left_out.iter().any(|w| w.contains(team.as_str())),
        "{left_out:?}"
    );
    assert!(
        alice
            .get_item(&team, "Team AWS")
            .await
            .unwrap()
            .plaintext
            .needs_rotation
    );

    // 5. CXF export & import round-trip into a fresh vault (gated by ExportAuthorization).
    let wrong_fmt_auth = ExportAuthorization::new(
        ExportFormat::PlaintextCsv,
        true,
        SystemClock.now(),
        SystemClock.now(),
    )
    .unwrap();
    assert!(matches!(
        alice
            .export_passkeys_cxf_authorized(Some(&personal_vault), &wrong_fmt_auth)
            .await,
        Err(Error::NotAuthorized(_))
    ));
    let now = SystemClock.now();
    let stale_auth = ExportAuthorization::new(
        ExportFormat::FidoCxf,
        true,
        now.saturating_sub(MAX_EXPORT_REAUTH_AGE_SECS + 10),
        now.saturating_sub(MAX_EXPORT_REAUTH_AGE_SECS + 10),
    )
    .unwrap();
    assert!(matches!(
        alice
            .export_passkeys_cxf_mode_authorized(Some(&personal_vault), true, &stale_auth)
            .await,
        Err(Error::NotAuthorized(_))
    ));

    let cxf_auth = ExportAuthorization::new(ExportFormat::FidoCxf, true, now, now).unwrap();
    let cxf = alice
        .export_passkeys_cxf_authorized(Some(&personal_vault), &cxf_auth)
        .await
        .unwrap();
    let cxf_cached = alice
        .export_passkeys_cxf_mode_authorized(Some(&personal_vault), true, &cxf_auth)
        .await
        .unwrap();
    assert_eq!(cxf_cached.as_str(), cxf.as_str());
    let archive_vault = alice
        .create_vault("ImportedPasskeys", SpacePolicy::Members, None)
        .await
        .unwrap();
    let imported = alice
        .import_passkeys_cxf(&archive_vault, &cxf)
        .await
        .unwrap();
    assert_eq!(imported.len(), 2);
    let imported_list = alice
        .list_passkeys(Some(&archive_vault), false)
        .await
        .unwrap();
    assert_eq!(imported_list.len(), 2);

    // Re-importing the same CXF updates existing credential items rather than duplicating them.
    let reimported = alice
        .import_passkeys_cxf(&archive_vault, &cxf)
        .await
        .unwrap();
    assert_eq!(reimported.len(), 2);
    assert_eq!(
        alice
            .list_passkeys(Some(&archive_vault), false)
            .await
            .unwrap()
            .len(),
        2
    );

    // A document that reuses a stored credential id for another relying
    // party is refused, and nothing is written.
    let mut hostile: serde_json::Value = serde_json::from_str(&cxf).unwrap();
    let credential = hostile["accounts"][0]["items"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .flat_map(|i| i["credentials"].as_array_mut().unwrap().iter_mut())
        .find(|c| c["type"] == "passkey")
        .unwrap();
    credential["rpId"] = "evil.example".into();
    let before = alice
        .list_passkeys(Some(&archive_vault), false)
        .await
        .unwrap();
    assert!(matches!(
        alice
            .import_passkeys_cxf(&archive_vault, &hostile.to_string())
            .await,
        Err(Error::Protocol(_))
    ));
    let after = alice
        .list_passkeys(Some(&archive_vault), false)
        .await
        .unwrap();
    assert_eq!(after.len(), before.len());
    assert!(after.iter().all(|p| p.credential.rp_id != "evil.example"));

    // Detaching/deleting an attached passkey on #Login removes only the passkey section, preserving password.
    alice
        .delete_passkey(&personal_vault, "Linear", None)
        .await
        .unwrap();
    let after_detach = alice.get_item(&personal_vault, "Linear").await.unwrap();
    assert_eq!(after_detach.plaintext.fields["password"], "linear-pw");
    assert!(!after_detach.plaintext.has_passkey());

    // Deleting a standalone #Passkey item removes the item.
    alice
        .delete_passkey(&personal_vault, "github.com (alice@example.com)", None)
        .await
        .unwrap();
    assert_eq!(
        alice
            .list_passkeys(Some(&personal_vault), false)
            .await
            .unwrap(),
        Vec::new(),
    );
}

async fn assert_excluded_vault_blocked(alice: &TestEngine, work_v: &VaultRef) {
    assert!(
        alice
            .trust()
            .cached_snapshot(work_v)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        alice.trust().pending_writes(Some(work_v)).await.unwrap(),
        Vec::new()
    );
    assert_eq!(
        alice
            .trust()
            .search_item_index(Some(work_v), "corp", true, true)
            .await
            .unwrap(),
        Vec::new()
    );
    assert!(matches!(
        alice.open_vault(work_v).await,
        Err(Error::TravelModeActive { .. })
    ));
    assert!(matches!(
        alice.open_cached(work_v).await,
        Err(Error::TravelModeActive { .. })
    ));
    assert!(matches!(
        alice.read_vault(work_v).await,
        Err(Error::TravelModeActive { .. })
    ));
    assert!(matches!(
        alice.sync_account_index().await,
        Err(Error::TravelModeActive { .. })
    ));
    assert!(matches!(
        alice.set_vault_safe_for_travel(work_v, true).await,
        Err(Error::TravelModeActive { .. })
    ));
}

#[tokio::test]
async fn travel_mode_forgets_excluded_views_when_the_store_fails_after_purging() {
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let work_v = alice
        .create_vault("Work", SpacePolicy::Members, None)
        .await
        .unwrap();
    alice
        .put_item(&work_v, login("corp-ssh", "corp-pw"))
        .await
        .unwrap();
    alice.open_vault(&work_v).await.unwrap();
    assert!(alice.views.lock().unwrap().views.contains_key(&work_v));

    alice.trust().set_travel_purge_fails_after_commit(true);
    assert!(alice.enable_travel_mode().await.is_err());

    assert!(alice.trust().travel_state().await.unwrap().enabled);
    assert!(!alice.views.lock().unwrap().views.contains_key(&work_v));
    assert_excluded_vault_blocked(&alice, &work_v).await;
}

#[tokio::test]
async fn travel_mode_purges_excluded_vaults_blocks_access_and_resyncs_on_disable() {
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let personal_v = personal("did:plc:alice");
    let work_v = alice
        .create_vault("Work", SpacePolicy::Members, None)
        .await
        .unwrap();
    let travel_v = alice
        .create_vault("Travel", SpacePolicy::Members, None)
        .await
        .unwrap();

    alice
        .put_item(&personal_v, login("home-bank", "home-pw"))
        .await
        .unwrap();
    alice
        .put_item(&work_v, login("corp-ssh", "corp-pw"))
        .await
        .unwrap();
    alice
        .put_item(&travel_v, login("airline", "flight-pw"))
        .await
        .unwrap();
    alice.open_vault(&personal_v).await.unwrap();
    alice.open_vault(&work_v).await.unwrap();
    alice.open_vault(&travel_v).await.unwrap();
    alice
        .queue_offline_write(
            &work_v,
            None,
            crate::ports::OfflineWriteOp::Upsert(ItemPlaintext::new(
                "queued-work",
                ItemType::parse("#Secret").unwrap(),
            )),
        )
        .await
        .unwrap();

    alice
        .set_vault_safe_for_travel(&travel_v, true)
        .await
        .unwrap();
    assert!(alice.is_vault_safe_for_travel(&travel_v).await.unwrap());
    assert!(!alice.is_vault_safe_for_travel(&work_v).await.unwrap());

    let report = alice.enable_travel_mode().await.unwrap();
    assert!(report.state.enabled);
    assert!(report.purged_vaults.contains(&work_v));
    assert!(report.purged_vaults.contains(&personal_v));
    assert_eq!(report.retained_vaults, vec![travel_v.clone()]);

    assert!(
        alice
            .trust()
            .cached_snapshot(&personal_v)
            .await
            .unwrap()
            .is_none()
    );
    assert_excluded_vault_blocked(&alice, &work_v).await;

    assert_eq!(alice.list_vaults().await.unwrap(), vec![travel_v.clone()]);
    assert_eq!(
        alice
            .read_item(&travel_v, "airline")
            .await
            .unwrap()
            .plaintext
            .fields["password"],
        "flight-pw"
    );

    let disabled = alice.disable_travel_mode().await.unwrap();
    assert!(!disabled.state.enabled);
    assert_eq!(disabled.failed_vaults, Vec::new());
    assert!(disabled.synced_vaults.contains(&work_v));
    assert_eq!(
        alice
            .get_item(&work_v, "corp-ssh")
            .await
            .unwrap()
            .plaintext
            .fields["password"],
        "corp-pw"
    );
}

#[tokio::test]
async fn travel_mark_does_not_resurrect_a_vault_marked_unsafe_elsewhere() {
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let work_v = alice
        .create_vault("Work", SpacePolicy::Members, None)
        .await
        .unwrap();
    let travel_v = alice
        .create_vault("Travel", SpacePolicy::Members, None)
        .await
        .unwrap();
    alice
        .set_vault_safe_for_travel(&work_v, true)
        .await
        .unwrap();

    // Another device marks Work unsafe; this device's local policy is stale
    // and still lists Work as safe.
    let stale = alice.travel_status().await.unwrap();
    alice
        .set_vault_safe_for_travel(&work_v, false)
        .await
        .unwrap();
    alice.trust().save_travel_state(&stale).await.unwrap();

    alice
        .set_vault_safe_for_travel(&travel_v, true)
        .await
        .unwrap();
    let index = alice.sync_account_index().await.unwrap();
    assert!(!index.vault_meta[work_v.as_str()].safe_for_travel);
    assert!(index.vault_meta[travel_v.as_str()].safe_for_travel);

    let report = alice.enable_travel_mode().await.unwrap();
    assert!(report.purged_vaults.contains(&work_v));
    assert!(!report.retained_vaults.contains(&work_v));
}

#[tokio::test]
async fn enabling_travel_purges_a_vault_marked_unsafe_here_but_not_in_the_index() {
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let work_v = alice
        .create_vault("Work", SpacePolicy::Members, None)
        .await
        .unwrap();
    let travel_v = alice
        .create_vault("Travel", SpacePolicy::Members, None)
        .await
        .unwrap();
    alice
        .set_vault_safe_for_travel(&work_v, true)
        .await
        .unwrap();
    alice
        .set_vault_safe_for_travel(&travel_v, true)
        .await
        .unwrap();

    // Marking Work unsafe saved locally, but the index update never landed.
    let mut local = alice.travel_status().await.unwrap();
    local.policy.set_safe(&work_v, false);
    alice.trust().save_travel_state(&local).await.unwrap();

    let report = alice.enable_travel_mode().await.unwrap();
    assert!(report.purged_vaults.contains(&work_v));
    assert_eq!(report.retained_vaults, vec![travel_v]);
}

#[tokio::test]
async fn team_audit_log_multi_member_verify_and_siem_export() {
    use crate::audit_log::{AuditAction, AuditEntry, SiemAuditRecord};

    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let (bob, _) = account(&net, "did:plc:bob").await;
    introduce(&alice, &bob).await;

    let team = alice
        .create_vault("AuditTeam", SpacePolicy::Members, None)
        .await
        .unwrap();
    alice
        .share(&team, "did:plc:bob", Role::Writer, None)
        .await
        .unwrap();

    alice
        .append_audit_event(
            &team,
            AuditAction::MemberAdded,
            Some("did:plc:bob"),
            BTreeMap::from([("role".into(), "writer".into())]),
        )
        .await
        .unwrap();
    bob.append_audit_event(
        &team,
        AuditAction::ItemAccessed,
        Some("prod-db"),
        BTreeMap::new(),
    )
    .await
    .unwrap();

    let chain = alice.audit_log(&team).await.unwrap();
    assert_eq!(chain.len(), 2);
    assert_eq!(chain.entries()[0].action, AuditAction::MemberAdded);
    assert_eq!(chain.entries()[1].action, AuditAction::ItemAccessed);

    let jsonl = alice.export_audit_jsonl(&team).await.unwrap();
    let lines: Vec<&str> = jsonl.lines().collect();
    assert_eq!(lines.len(), 2);
    let second: SiemAuditRecord = serde_json::from_str(lines[1]).unwrap();
    assert_eq!(second.actor_did, "did:plc:bob");
    assert_eq!(second.target.as_deref(), Some("prod-db"));

    // Tampering with a record Alice verified before is reported as rollback.
    let orig_bob_entry = chain.entries()[1].clone();
    let bob_key = (nsid::AUDIT_LOG.to_owned(), AuditEntry::rkey_for(1));
    net.tamper(&team, "did:plc:bob", |recs| {
        recs.get_mut(&bob_key).unwrap()["target"] = serde_json::json!("forged");
    });
    let tampered = alice.audit_log(&team).await;
    assert!(matches!(tampered, Err(Error::Rollback(_))));

    // Moving a valid record to a mismatched rkey fails!
    net.tamper(&team, "did:plc:bob", |recs| {
        recs.clear();
        recs.insert(
            (
                nsid::AUDIT_LOG.to_owned(),
                crate::audit_log::AuditEntry::rkey_for(99),
            ),
            crate::records::to_value(&orig_bob_entry),
        );
    });
    assert!(matches!(
        alice.audit_log(&team).await,
        Err(Error::Protocol(_))
    ));

    // Restoring Bob's valid record passes, then injecting an outsider actor via a leaky PDS fails!
    net.tamper(&team, "did:plc:bob", |recs| {
        recs.clear();
        recs.insert(
            (
                nsid::AUDIT_LOG.to_owned(),
                crate::audit_log::AuditEntry::rkey_for(1),
            ),
            crate::records::to_value(&orig_bob_entry),
        );
    });
    assert_eq!(alice.audit_log(&team).await.unwrap().len(), 2);

    let (eve, _) = account(&net, "did:plc:eve").await;
    let mut eve_chain = crate::audit_log::AuditChain::new(team.as_str());
    let eve_author = crate::records::AuthorRef {
        did: "did:plc:eve".into(),
        device: eve.identity().device.id(),
    };
    eve_chain
        .append(
            AuditAction::ItemAccessed,
            1_700_000_050,
            &eve_author,
            eve.identity().device.signer(),
            Some("secret"),
            BTreeMap::new(),
        )
        .unwrap();
    net.set_leaky(true);
    net.client("did:plc:eve", "eve.test")
        .put_audit_entry(&team, &eve_chain.entries()[0])
        .await
        .unwrap();
    let with_outsider = alice.audit_log(&team).await.unwrap();
    assert_eq!(with_outsider.len(), 2);
    assert!(with_outsider.warnings()[0].contains("not a verified member"));
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one scenario, read top to bottom
async fn audit_log_survives_duplicate_seq_and_deleted_entries() {
    use crate::audit_log::{AuditAction, AuditEntry};
    use crate::records::AuthorRef;

    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let (bob, _) = account(&net, "did:plc:bob").await;
    introduce(&alice, &bob).await;
    let team = alice
        .create_vault("AuditForks", SpacePolicy::Members, None)
        .await
        .unwrap();
    alice
        .share(&team, "did:plc:bob", Role::Writer, None)
        .await
        .unwrap();
    alice
        .append_audit_event(&team, AuditAction::MemberAdded, None, BTreeMap::new())
        .await
        .unwrap();

    // Alice and Bob both append seq 1 on the same head, as two members
    // appending at the same moment would.
    let head = alice.audit_log(&team).await.unwrap();
    for (engine, did, handle) in [
        (&alice, "did:plc:alice", "alice.test"),
        (&bob, "did:plc:bob", "bob.test"),
    ] {
        let mut fork = head.clone();
        fork.append(
            AuditAction::ItemAccessed,
            1_700_000_100,
            &AuthorRef {
                did: did.into(),
                device: engine.identity().device.id(),
            },
            engine.identity().device.signer(),
            Some(did),
            BTreeMap::new(),
        )
        .unwrap();
        net.client(did, handle)
            .put_audit_entry(&team, fork.head().unwrap())
            .await
            .unwrap();
    }
    let forked = alice.audit_log(&team).await.unwrap();
    assert_eq!(forked.len(), 3, "both entries at seq 1 are kept");
    assert_eq!(forked.warnings().len(), 1, "{:?}", forked.warnings());
    assert_eq!(
        bob.audit_log(&team).await.unwrap().head(),
        forked.head(),
        "every reader appends on the same head"
    );

    // Appending, exporting and verifying keep working.
    let appended = bob
        .append_audit_event(&team, AuditAction::KeyRotated, None, BTreeMap::new())
        .await
        .unwrap();
    assert_eq!(appended.seq, 2);
    assert_eq!(
        alice
            .export_audit_jsonl(&team)
            .await
            .unwrap()
            .lines()
            .count(),
        4
    );

    // Deleting a middle entry: the entries after it stay, every reader sees
    // the gap, and the next entry extends the log after it.
    let winner = forked.head().unwrap().clone();
    net.tamper(&team, &winner.actor.did, |recs| {
        recs.remove(&(nsid::AUDIT_LOG.to_owned(), AuditEntry::rkey_for(1)));
    });
    let gapped = alice.audit_log(&team).await.unwrap();
    assert!(!gapped.entries().contains(&winner));
    assert!(gapped.entries().contains(&appended));
    assert!(
        gapped
            .warnings()
            .iter()
            .any(|w| w.contains("seq 2") && w.contains("deleted")),
        "{:?}",
        gapped.warnings()
    );
    let after_gap = alice
        .append_audit_event(&team, AuditAction::ItemExported, None, BTreeMap::new())
        .await
        .unwrap();
    assert_eq!(after_gap.seq, 3);
    assert_eq!(
        after_gap.prev_hash.as_ref().unwrap().as_slice(),
        appended.entry_hash().as_slice()
    );

    // A reader that never saw the deleted entry gets every remaining entry,
    // with the gap reported.
    let (carol, _) = account(&net, "did:plc:carol").await;
    introduce(&alice, &carol).await;
    alice
        .share(&team, "did:plc:carol", Role::Reader, None)
        .await
        .unwrap();
    // Bob lets the new member read his identity the next time he opens the
    // vault; until then Carol cannot verify his entries.
    bob.open_vault(&team).await.unwrap();
    let seen_by_carol = carol.audit_log(&team).await.unwrap();
    assert_eq!(
        seen_by_carol.entries(),
        alice.audit_log(&team).await.unwrap().entries()
    );
    assert!(
        seen_by_carol
            .warnings()
            .iter()
            .any(|w| w.contains("deleted"))
    );

    // Deleting the newest entry is a rollback for a reader that verified it,
    // which persists, even across appends, until the operator accepts the
    // log as it now stands.
    net.tamper(&team, "did:plc:alice", |recs| {
        recs.remove(&(nsid::AUDIT_LOG.to_owned(), AuditEntry::rkey_for(3)));
    });
    assert!(matches!(
        alice.audit_log(&team).await,
        Err(Error::Rollback(_))
    ));
    bob.append_audit_event(&team, AuditAction::ItemAccessed, None, BTreeMap::new())
        .await
        .unwrap();
    assert!(matches!(
        alice.audit_log(&team).await,
        Err(Error::Rollback(_))
    ));
    alice
        .append_audit_event(&team, AuditAction::ItemAccessed, None, BTreeMap::new())
        .await
        .unwrap();
    assert!(matches!(
        alice.export_audit_jsonl(&team).await,
        Err(Error::Rollback(_))
    ));
    let accepted = alice.reset_audit_head(&team).await.unwrap();
    assert_eq!(alice.audit_log(&team).await.unwrap(), accepted);
}

#[tokio::test]
async fn oidc_workload_federation_issues_ephemeral_bundle() {
    use crate::bundle::ReplayGuard;
    use crate::encoding::b64;
    use crate::workload::{Jwk, JwkSet, WorkloadPolicy};
    use p256::ecdsa::SigningKey as P256SigningKey;
    use p256::ecdsa::signature::Signer as _;
    use p256::elliptic_curve::Generate as _;

    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let vault = alice
        .create_vault("ProdEnv", SpacePolicy::Members, None)
        .await
        .unwrap();
    alice
        .put_item(
            &vault,
            ItemInput {
                name: "prod".into(),
                kind: ItemType::parse("#Env").unwrap(),
                fields: BTreeMap::from([("API_SECRET".into(), "s3cr3t".into())]),
                notes: None,
            },
        )
        .await
        .unwrap();

    let ec_sk = P256SigningKey::generate();
    let jwks = JwkSet {
        keys: vec![Jwk::from_p256_verifying_key(Some("k1".into()), ec_sk.verifying_key()).unwrap()],
    };
    let now = SystemClock.now();
    let hdr = b64(br#"{"alg":"ES256","kid":"k1","typ":"JWT"}"#);
    let pay = b64(&serde_json::to_vec(&serde_json::json!({
        "iss": "https://oidc.example",
        "sub": "system:serviceaccount:prod:web",
        "aud": "dern",
        "exp": now + 300,
        "nbf": now.saturating_sub(5),
    }))
    .unwrap());
    let input = format!("{hdr}.{pay}");
    let sig: p256::ecdsa::Signature = ec_sk.sign(input.as_bytes());
    let token = format!("{input}.{}", b64(&sig.to_bytes()));

    let policy = WorkloadPolicy {
        name: "prod-web".into(),
        issuer: "https://oidc.example".into(),
        subject_pattern: "system:serviceaccount:prod:*".into(),
        audience: "dern".into(),
        allowed_vaults: vec![vault.clone()],
        max_ttl_secs: 600,
        required_claims: BTreeMap::new(),
    };

    let issued = alice
        .issue_workload_bundle(&policy, &token, &jwks, &vault, Some(300))
        .await
        .unwrap();
    let (env, _) = bundle::open(
        &issued.bundle,
        issued.machine_keys.as_ref().unwrap(),
        &issued.trust_anchor,
        &ReplayGuard::default(),
        now,
    )
    .unwrap();
    assert_eq!(env["API_SECRET"], "s3cr3t");
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // Keep the complete lifecycle in a single hostile-server scenario.
async fn passkey_recovery_independent_credentials_and_tampering() {
    use crate::passkey::{
        PasskeyCreateRequest, PasskeyGetRequest, create_credential, get_assertion,
    };
    use crate::recovery_prf::{Challenge, Proof};
    use zeroize::Zeroizing;
    let net = MemoryNetwork::new();
    let did = "did:plc:alice";
    let rp = "example.com";
    let origin = "https://example.com";
    let client = || net.client(did, "alice.test");
    let create = || {
        let mut req = PasskeyCreateRequest::new(
            rp,
            origin,
            Bytes(vec![42; 16]),
            "alice",
            Bytes(vec![55; 32]),
        );
        req.pub_key_cred_params = vec![-7];
        create_credential(&req, 1_700_000_100).unwrap()
    };
    let credentials = [create(), create()];
    let request = |i: usize| {
        let challenge = Challenge::new(did, rp, origin);
        let get = PasskeyGetRequest::new(rp, origin, Bytes::from(challenge.nonce()));
        let assertion = get_assertion(&credentials[i].credential, &get).unwrap();
        (challenge, assertion)
    };
    let output = |i: usize| Zeroizing::new(vec![[42, 17][i]; 32]);
    let factors = [0, 1].map(|i| {
        let (challenge, assertion) = request(i);
        challenge
            .finish(&credentials[i].public_key_cose, &assertion, output(i))
            .unwrap()
    });
    let original = TestEngine::init_with_passkeys(
        client(),
        MemoryTrust::default(),
        SystemClock,
        rp,
        &factors,
        "first",
    )
    .await
    .unwrap();
    drop(factors);
    assert_eq!(original.identity().name, "first");
    let vault = TestEngine::personal_vault(did).unwrap();
    original
        .put_item(&vault, login("Example", "synthetic"))
        .await
        .unwrap();
    let anchor = original.trust_anchor().await.unwrap();
    let recover = async |i: usize, key: usize, replay: bool, pinned: bool| {
        let (challenge, assertion) = request(i);
        let proof = Proof {
            challenge: if replay {
                Challenge::new(did, rp, origin)
            } else {
                challenge
            },
            assertion: &assertion,
            output: output(key),
        };
        TestEngine::recover_with_passkey(
            client(),
            MemoryTrust::default(),
            SystemClock,
            proof,
            "new",
            pinned.then_some(&anchor),
        )
        .await
    };
    for i in 0..2 {
        let (fresh, failed) = recover(i, i, false, true).await.unwrap();
        assert_eq!(failed.len(), 0);
        let item = fresh.get_item(&vault, "Example").await.unwrap();
        assert_eq!(item.plaintext.fields["password"], "synthetic");
    }
    let devices = &identity_now(&net, did).records.devices;
    assert!(devices.iter().all(|d| d.name == "Device"));
    assert!(recover(0, 1, false, false).await.is_err());
    assert!(recover(0, 0, true, false).await.is_err());
    let replace = async |factors: &[crate::recovery_prf::Factor]| {
        let (challenge, assertion) = request(0);
        original
            .replace_passkeys(
                Proof {
                    challenge,
                    assertion: &assertion,
                    output: output(0),
                },
                rp,
                factors,
            )
            .await
    };
    assert!(replace(&[]).await.is_err());
    let (challenge, assertion) = request(1);
    let survivor = challenge
        .finish(&credentials[1].public_key_cose, &assertion, output(1))
        .unwrap();
    let epoch = original.open_vault(&vault).await.unwrap().epoch();
    replace(&[survivor]).await.unwrap();
    assert!(original.open_vault(&vault).await.unwrap().epoch() > epoch);
    original
        .put_item(&vault, login("After", "fresh"))
        .await
        .unwrap();
    assert!(recover(0, 0, false, false).await.is_err());
    assert!(recover(1, 1, false, true).await.is_err());
    let (fresh, _) = recover(1, 1, false, false).await.unwrap();
    assert_eq!(
        fresh
            .get_item(&vault, "After")
            .await
            .unwrap()
            .plaintext
            .fields["password"],
        "fresh"
    );
    let before = identity_now(&net, did).records.devices.len();
    let root = original.verified_account(did).await.unwrap().root;
    net.tamper(&vault, did, |records| {
        let record = records
            .get_mut(&(
                nsid::PASSKEY_RECOVERY.into(),
                crate::recovery_prf::RecoverySet::rkey(&root),
            ))
            .unwrap();
        record["slots"].as_array_mut().unwrap().pop();
    });
    assert!(recover(1, 1, false, false).await.is_err());
    assert_eq!(identity_now(&net, did).records.devices.len(), before);
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // Follow a single device across recovery generations.
async fn manage_recovery_passkeys_preserves_verified_survivors() {
    use crate::passkey::{
        PasskeyCreateRequest, PasskeyGetRequest, create_credential, get_assertion,
    };
    use crate::recovery_prf::{Challenge, Proof};
    use zeroize::Zeroizing;
    let net = MemoryNetwork::new();
    let did = "did:plc:alice";
    let rp = "example.com";
    let origin = "https://example.com";
    let client = || net.client(did, "alice.test");
    let create = || {
        let mut req = PasskeyCreateRequest::new(
            rp,
            origin,
            Bytes(vec![42; 16]),
            "alice",
            Bytes(vec![55; 32]),
        );
        req.pub_key_cred_params = vec![-7];
        create_credential(&req, 1_700_000_100).unwrap()
    };
    let credentials = [create(), create(), create()];
    let request = |i: usize| {
        let challenge = Challenge::new(did, rp, origin);
        let get = PasskeyGetRequest::new(rp, origin, Bytes::from(challenge.nonce()));
        let assertion = get_assertion(&credentials[i].credential, &get).unwrap();
        (challenge, assertion)
    };
    let output = |i: usize| Zeroizing::new(vec![[42, 17, 10][i]; 32]);
    let factor = |i: usize| {
        let (c, a) = request(i);
        c.finish(&credentials[i].public_key_cose, &a, output(i))
            .unwrap()
    };
    let engine = TestEngine::init_with_passkeys(
        client(),
        MemoryTrust::default(),
        SystemClock,
        rp,
        &[factor(0)],
        "first",
    )
    .await
    .unwrap();
    let vault = TestEngine::personal_vault(did).unwrap();
    let anchor = engine.trust_anchor().await.unwrap();
    let epoch = engine.open_vault(&vault).await.unwrap().epoch();
    let prove = |edit: &mut crate::engine::RecoveryEdit, i: usize, key: usize| {
        let (challenge, assertion) = request(i);
        edit.prove(Proof {
            challenge,
            assertion: &assertion,
            output: output(key),
        })
    };
    let start = async |i: usize| {
        let mut edit = engine.recovery_edit(rp).await.unwrap();
        prove(&mut edit, i, i).unwrap();
        edit
    };
    let recover = async |i: usize| {
        let (challenge, assertion) = request(i);
        TestEngine::recover_with_passkey(
            client(),
            MemoryTrust::default(),
            SystemClock,
            Proof {
                challenge,
                assertion: &assertion,
                output: output(i),
            },
            "new",
            None,
        )
        .await
    };
    let mut unproven = engine.recovery_edit(rp).await.unwrap();
    assert!(prove(&mut unproven, 0, 1).is_err());
    assert!(
        engine
            .add_recovery_passkey(unproven, factor(1))
            .await
            .is_err()
    );
    assert!(
        engine
            .retire_recovery_passkey(start(0).await, &factor(0).handle(), None)
            .await
            .is_err()
    );
    assert!(
        engine
            .add_recovery_passkey(start(0).await, factor(0))
            .await
            .is_err()
    );
    let stale = start(0).await;
    let mut old = None;
    net.tamper(&vault, did, |records| old = Some(records.clone()));
    engine
        .add_recovery_passkey(start(0).await, factor(1))
        .await
        .unwrap();
    assert_eq!(engine.trust_anchor().await.unwrap(), anchor);
    assert_eq!(engine.open_vault(&vault).await.unwrap().epoch(), epoch);
    assert!(engine.add_recovery_passkey(stale, factor(2)).await.is_err());
    let mut before = old.unwrap();
    net.tamper(&vault, did, |records| std::mem::swap(records, &mut before));
    assert!(engine.recovery_edit(rp).await.is_err());
    net.tamper(&vault, did, |records| std::mem::swap(records, &mut before));
    assert!(recover(0).await.is_ok());
    assert!(recover(1).await.is_ok());
    let lost = factor(1).handle();
    assert!(
        engine
            .retire_recovery_passkey(start(1).await, &lost, None)
            .await
            .is_err()
    );
    engine
        .retire_recovery_passkey(start(0).await, &lost, Some(factor(2)))
        .await
        .unwrap();
    assert_ne!(engine.trust_anchor().await.unwrap(), anchor);
    assert!(engine.open_vault(&vault).await.unwrap().epoch() > epoch);
    assert!(recover(0).await.is_ok());
    assert!(recover(1).await.is_err());
    assert!(recover(2).await.is_ok());
    engine
        .retire_recovery_passkey(start(2).await, &factor(0).handle(), None)
        .await
        .unwrap();
    assert!(recover(0).await.is_err());
    assert!(recover(2).await.is_ok());
    engine
        .retire_recovery_passkey(start(2).await, &factor(2).handle(), Some(factor(1)))
        .await
        .unwrap();
    assert!(recover(1).await.is_ok());
    assert!(recover(2).await.is_err());
}

#[tokio::test]
async fn cached_vault_remains_readable_but_cannot_authorise_new_writes() {
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let vault = TestEngine::personal_vault("did:plc:alice").unwrap();
    alice
        .put_item(&vault, login("Example", "before"))
        .await
        .unwrap();
    alice.open_vault(&vault).await.unwrap();
    net.set_unreachable(true);
    assert!(alice.open_vault(&vault).await.is_ok());
    assert!(alice.open_for_write(&vault).await.is_err());
    assert!(
        alice
            .put_item(&vault, login("Example", "after"))
            .await
            .is_err()
    );
    net.set_unreachable(false);
    assert_eq!(
        alice
            .get_item(&vault, "Example")
            .await
            .unwrap()
            .plaintext
            .fields["password"],
        "before"
    );
}

#[tokio::test]
async fn offline_drafts_are_visible_reeditable_and_reconciled() {
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let v = personal("did:plc:alice");
    alice.open_vault(&v).await.unwrap();
    net.set_unreachable(true);
    let first = alice
        .stage_item(&v, login("draft", "one").into(), None, true)
        .await
        .unwrap();
    assert!(
        alice
            .stage_item(&v, login("draft", "dup").into(), None, true)
            .await
            .is_err()
    );
    let edited = alice
        .stage_item(
            &v,
            login("draft", "two").into(),
            Some((&first.item_id, 1)),
            true,
        )
        .await
        .unwrap();
    assert_eq!(first.id, edited.id);
    assert_eq!(
        alice
            .local_items(&v)
            .await
            .unwrap()
            .item("draft")
            .unwrap()
            .plaintext
            .fields["password"],
        "two"
    );
    assert_eq!(alice.local_search("dra").await.unwrap().len(), 1);
    assert!(
        alice
            .open_cached(&v)
            .await
            .unwrap()
            .unwrap()
            .item("draft")
            .is_err()
    );
    assert_eq!(alice.flush_outbox(None).await.unwrap().deferred.len(), 1);
    net.set_unreachable(false);
    assert_eq!(alice.flush_outbox(None).await.unwrap().synced.len(), 1);
    net.set_unreachable(true);
    assert_eq!(alice.pending_writes(None).await.unwrap().len(), 0);
    assert_eq!(
        alice
            .local_items(&v)
            .await
            .unwrap()
            .item("draft")
            .unwrap()
            .plaintext
            .fields["password"],
        "two"
    );
}

/// A draft may rename its item, but takes no other item's name, and never
/// replaces a version the user has not seen.
#[tokio::test]
async fn a_draft_replaces_only_the_version_it_was_made_from() {
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let v = personal("did:plc:alice");
    let bank = alice.put_item(&v, login("bank", "one")).await.unwrap();
    alice.put_item(&v, login("shop", "x")).await.unwrap();
    alice.put_item(&v, login("bank", "two")).await.unwrap();
    alice.open_vault(&v).await.unwrap();

    let taken = alice
        .stage_item(&v, login("bank", "new").into(), None, true)
        .await;
    assert!(matches!(taken, Err(Error::NameTaken(_))));
    let taken = alice
        .stage_item(
            &v,
            login("shop", "three").into(),
            Some((&bank.item_id, 2)),
            true,
        )
        .await;
    assert!(matches!(taken, Err(Error::NameTaken(_))));
    let stale = alice
        .stage_item(
            &v,
            login("bank", "three").into(),
            Some((&bank.item_id, 1)),
            true,
        )
        .await;
    assert!(matches!(stale, Err(Error::ItemChanged(_))));
    assert_eq!(alice.pending_writes(None).await.unwrap().len(), 0);

    let draft = alice
        .stage_item(
            &v,
            login("savings", "three").into(),
            Some((&bank.item_id, 2)),
            true,
        )
        .await
        .unwrap();
    assert_eq!(draft.item_id, bank.item_id);
    assert_eq!(alice.flush_outbox(None).await.unwrap().synced.len(), 1);
    let view = alice.open_vault(&v).await.unwrap();
    assert!(view.item("bank").is_err());
    assert_eq!(view.item("savings").unwrap().record.item_id, bank.item_id);
}

/// A shared item can be renamed in the vault it was moved to, and what was
/// left in its place still opens it.
#[tokio::test]
async fn a_link_still_opens_a_shared_item_after_a_rename() {
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let (bob, _) = account(&net, "did:plc:bob").await;
    introduce(&alice, &bob).await;
    let v = personal("did:plc:alice");
    alice.put_item(&v, login("bank", "one")).await.unwrap();
    let share = alice
        .share_item(&v, "bank", "did:plc:bob", Role::Reader, None)
        .await
        .unwrap();
    let shared = alice
        .open_vault(&share)
        .await
        .unwrap()
        .item("bank")
        .unwrap()
        .clone();
    alice
        .update_rich_item(
            &share,
            &shared.record.item_id,
            shared.record.version,
            |_| Ok(login("joint account", "two").into()),
        )
        .await
        .unwrap();

    let opened = alice.get_item(&v, "bank").await.unwrap();
    assert_eq!(opened.plaintext.name, "joint account");
    assert_eq!(opened.plaintext.fields["password"], "two");
    alice.put_item(&v, login("bank", "three")).await.unwrap();
    let view = alice.open_vault(&share).await.unwrap();
    assert_eq!(view.items().len(), 1);
    assert_eq!(
        view.item("joint account").unwrap().plaintext.fields["password"],
        "three"
    );
}

#[tokio::test]
async fn offline_new_item_does_not_replace_concurrent_same_name() {
    let net = MemoryNetwork::new();
    let (alice, bob, team) = team_with_bob(&net).await;
    alice.open_vault(&team).await.unwrap();
    alice
        .stage_item(&team, login("same", "alice").into(), None, true)
        .await
        .unwrap();
    bob.put_item(&team, login("same", "bob")).await.unwrap();
    assert_eq!(alice.flush_outbox(None).await.unwrap().conflicts.len(), 1);
    assert_eq!(
        alice
            .local_items(&team)
            .await
            .unwrap()
            .item("same")
            .unwrap()
            .plaintext
            .fields["password"],
        "bob"
    );
}

/// Two items that got one name on two devices at once: each id gives its own
/// item, not the one that shows under the name.
#[tokio::test]
async fn an_item_read_by_id_is_never_another_with_its_name() {
    let net = MemoryNetwork::new();
    let (alice, bob, team) = team_with_bob(&net).await;
    let hers = alice.put_item(&team, login("bank", "hers")).await.unwrap();
    let his = bob.put_item(&team, login("shop", "his")).await.unwrap();
    // Bob renames his to "bank", as a device that has not seen hers can.
    let view = bob.open_vault(&team).await.unwrap();
    let mut plaintext = view.item_by_id(&his.item_id).unwrap().plaintext.clone();
    plaintext.name = "bank".into();
    bob.write_version(&view, &his.item_id, &plaintext)
        .await
        .unwrap();

    for engine in [&alice, &bob] {
        engine.open_vault(&team).await.unwrap();
        for (id, password) in [(&hers.item_id, "hers"), (&his.item_id, "his")] {
            let read = engine.get_item(&team, id).await.unwrap();
            assert_eq!(&read.item_id, id);
            assert_eq!(read.plaintext.name, "bank");
            assert_eq!(read.plaintext.fields["password"], password);
            assert_eq!(read.value["password"], password);
        }
    }

    // Sharing by id shares that item, and leaves the other alone.
    let share = alice
        .share_item(&team, &his.item_id, "did:plc:bob", Role::Reader, None)
        .await
        .unwrap();
    let shared = bob.open_vault(&share).await.unwrap();
    assert_eq!(
        shared.item("bank").unwrap().plaintext.fields["password"],
        "his"
    );
    let kept = alice.get_item(&team, &hers.item_id).await.unwrap();
    assert_eq!((&kept.vault, kept.item_id), (&team, hers.item_id));

    // Its place holds a link with the same id; deleting by id removes only
    // that, and the item that shows under the name stays.
    alice.delete_item(&team, &his.item_id).await.unwrap();
    let view = alice.open_vault(&team).await.unwrap();
    assert!(view.item_by_id(&his.item_id).unwrap().plaintext.deleted);
    assert_eq!(
        view.item("bank").unwrap().plaintext.fields["password"],
        "hers"
    );
}

/// Two devices of one account, each holding `bank` at v1 from its own sync.
async fn two_devices_with_bank(net: &MemoryNetwork) -> (TestEngine, TestEngine, VaultRef, String) {
    let (laptop, kit) = account(net, "did:plc:alice").await;
    let v = personal("did:plc:alice");
    let first = laptop.put_item(&v, login("bank", "one")).await.unwrap();
    let (root, _) = laptop.my_records().await.unwrap();
    let paired = pair(&laptop, Certifier::Root(kit), root, "phone")
        .await
        .unwrap();
    let phone = engine_for(net, paired).await;
    phone.open_vault(&v).await.unwrap();
    (laptop, phone, v, first.item_id)
}

fn with_password(view: &VaultView, item_id: &str, password: &str) -> ItemPlaintext {
    let mut pt = view.latest[item_id].plaintext.clone();
    pt.fields.insert("password".into(), password.into());
    pt
}

#[tokio::test]
async fn devices_racing_on_one_version_keep_both_edits() {
    let net = MemoryNetwork::new();
    let (laptop, phone, v, id) = two_devices_with_bank(&net).await;

    // Both devices sync, see v1, and edit it before seeing the other's edit.
    let laptop_view = laptop.open_for_write(&v).await.unwrap();
    let phone_view = phone.open_for_write(&v).await.unwrap();
    let from_laptop = laptop
        .write_version(
            &laptop_view,
            &id,
            &with_password(&laptop_view, &id, "laptop"),
        )
        .await
        .unwrap();
    assert_eq!(from_laptop.version, 2);
    // The laptop has accepted its own v2 as this item's high-water mark.
    laptop.open_vault(&v).await.unwrap();

    // The phone's v2 is refused by the host, so it lands on top as v3
    // instead of replacing the laptop's v2.
    let from_phone = phone
        .write_version(&phone_view, &id, &with_password(&phone_view, &id, "phone"))
        .await
        .unwrap();
    assert_eq!(from_phone.version, 3);
    assert_eq!(
        from_phone.prev.as_ref().map(Bytes::as_slice),
        Some(&from_laptop.digest()[..])
    );

    // Neither device sees a rollback, both agree on the latest version, and
    // both edits stay in the history.
    for device in [&laptop, &phone] {
        let view = device.open_vault(&v).await.unwrap();
        let latest = view.item("bank").unwrap();
        assert_eq!(latest.record.digest(), from_phone.digest());
        assert_eq!(latest.plaintext.fields["password"], "phone");
        let history: Vec<_> = view
            .item_versions(&id)
            .iter()
            .map(|i| (i.record.version, i.plaintext.fields["password"].clone()))
            .collect();
        assert_eq!(
            history,
            [
                (1, "one".to_owned()),
                (2, "laptop".to_owned()),
                (3, "phone".to_owned())
            ]
        );
    }
}

#[tokio::test]
async fn racing_writes_through_the_public_api_never_replace_each_other() {
    let net = MemoryNetwork::new();
    let (laptop, phone, v, id) = two_devices_with_bank(&net).await;
    let (a, b) = tokio::join!(
        laptop.put_item(&v, login("bank", "laptop")),
        phone.put_item(&v, login("bank", "phone")),
    );
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_ne!(a.version, b.version);
    for device in [&laptop, &phone] {
        let view = device.open_vault(&v).await.unwrap();
        let mut passwords: Vec<_> = view
            .item_versions(&id)
            .iter()
            .map(|i| i.plaintext.fields["password"].clone())
            .collect();
        passwords.sort();
        assert_eq!(passwords, ["laptop", "one", "phone"]);
    }
}

#[tokio::test]
async fn a_write_gives_up_after_bounded_conflicts() {
    let net = MemoryNetwork::new();
    let (laptop, _phone, v, id) = two_devices_with_bank(&net).await;
    let stale = laptop.open_for_write(&v).await.unwrap();
    // A record at v2 the vault never accepts (it does not chain to v1), so
    // syncing again cannot get past it.
    let bogus = laptop
        .write_version(&stale, &id, &with_password(&stale, &id, "x"))
        .await
        .unwrap();
    net.tamper(&v, "did:plc:alice", |recs| {
        let key = (nsid::ITEM.to_owned(), ItemRecord::rkey_for(&id, 2));
        let mut value = recs[&key].clone();
        value["prev"] = serde_json::json!(Bytes::from(vec![0u8; 32]));
        recs.insert(key, value);
    });
    assert_eq!(bogus.version, 2);
    let err = laptop
        .write_version(&stale, &id, &with_password(&stale, &id, "y"))
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            Error::Port {
                port: "conflict",
                ..
            }
        ),
        "{err:?}"
    );
}

#[tokio::test]
async fn rotation_reencrypts_on_top_of_a_racing_edit_and_resumes_cleanly() {
    let net = MemoryNetwork::new();
    let (laptop, phone, v, id) = two_devices_with_bank(&net).await;
    let rotating = laptop.open_vault(&v).await.unwrap();
    let epoch = rotating.epoch() + 1;
    let key = VaultKey::generate();
    let mut latest = rotating.latest.clone();

    // The phone edits under the old epoch after the laptop read the vault.
    phone.put_item(&v, login("bank", "phone")).await.unwrap();

    let mut sealed = BTreeMap::new();
    let written = laptop
        .reencrypt_delta_items(&rotating, &mut latest, epoch, &key, false, &mut sealed)
        .await
        .unwrap();
    assert!(written >= 1);
    // The re-encryption went on top of the phone's v2 rather than over it.
    assert_eq!(latest[&id].record.version, 2);
    assert_eq!(latest[&id].plaintext.fields["password"], "phone");
    let records = match laptop
        .network()
        .list_space_records_since(&v, "did:plc:alice", None, None)
        .await
        .unwrap()
    {
        crate::ports::RepoDelta::Full { records, .. } => records,
        other => panic!("unexpected {other:?}"),
    };
    let item_versions = |records: &[crate::records::RawRecord]| {
        records
            .iter()
            .filter(|r| r.collection == nsid::ITEM)
            .filter_map(|r| r.parse::<ItemRecord>().ok())
            .filter(|r| r.item_id == id)
            .map(|r| (r.version, r.epoch))
            .collect::<BTreeSet<_>>()
    };
    let before = item_versions(&records);
    assert!(before.contains(&(2, epoch - 1)));
    assert!(before.contains(&(3, epoch)));
    let v3 = records
        .iter()
        .find(|r| r.rkey == ItemRecord::rkey_for(&id, 3))
        .unwrap()
        .clone();

    // Resuming after a crash (nothing remembered as sealed) finds its own
    // re-encryptions already written and leaves them be.
    let mut resumed = BTreeMap::new();
    laptop
        .reencrypt_delta_items(&rotating, &mut latest, epoch, &key, false, &mut resumed)
        .await
        .unwrap();
    assert_eq!(resumed, sealed);
    let after = match laptop
        .network()
        .list_space_records_since(&v, "did:plc:alice", None, None)
        .await
        .unwrap()
    {
        crate::ports::RepoDelta::Full { records, .. } => records,
        other => panic!("unexpected {other:?}"),
    };
    assert_eq!(item_versions(&after), before);
    assert!(after.contains(&v3));
}

#[tokio::test]
async fn rotation_still_completes_after_items_were_edited() {
    let net = MemoryNetwork::new();
    let (laptop, phone, v, _) = two_devices_with_bank(&net).await;
    phone.put_item(&v, login("bank", "phone")).await.unwrap();
    laptop.put_item(&v, login("mail", "pw")).await.unwrap();
    let epoch = laptop.rotate(&v).await.unwrap();
    for device in [&laptop, &phone] {
        let view = device.open_vault(&v).await.unwrap();
        assert_eq!(view.epoch(), epoch);
        assert_eq!(
            view.item("bank").unwrap().plaintext.fields["password"],
            "phone"
        );
        assert_eq!(view.item("mail").unwrap().record.epoch, epoch);
    }
}

#[tokio::test]
async fn importing_a_batch_syncs_once_and_reports_each_item() {
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let v = personal("did:plc:alice");
    alice.put_item(&v, login("existing", "old")).await.unwrap();
    let head = alice.open_for_write(&v).await.unwrap().log.head().digest();

    let entry = |name: &str, pw: &str| BatchItem {
        input: login(name, pw).into(),
        source: None,
        attachments: vec![],
    };
    let mut with_file = entry("with-file", "pw");
    with_file.attachments.push(BatchAttachment {
        filename: "key.txt".into(),
        mime_type: "text/plain".into(),
        data: zeroize::Zeroizing::new(b"attachment bytes".to_vec()),
    });
    let mut items = vec![entry("one", "1"), entry(".reserved", "x"), with_file];
    items.extend((0..5).map(|i| entry(&format!("bulk-{i}"), "pw")));
    items.push(entry("existing", "new"));
    items.push(entry("one", "1b"));

    let listed = net.listings();
    let created = net.create_calls();
    let results = alice.import_items(&v, Some(head), &items).await.unwrap();
    assert!(net.listings() - listed <= 1, "one sync for the whole batch");
    // The refused name splits the batch, and so does the repeated one.
    assert_eq!(net.create_calls() - created, 3);
    assert_eq!(results.len(), items.len());
    assert!(matches!(results[1], Err(Error::Protocol(_))));
    assert!(results.iter().enumerate().all(|(i, r)| i == 1 || r.is_ok()));
    let written = results[2].as_ref().unwrap();
    assert_eq!(written.attachments.len(), 1);
    assert_eq!(
        written.record.version, 1,
        "attachment lands in the one version"
    );
    // A name repeated in the batch builds on its earlier write.
    assert_eq!(results.last().unwrap().as_ref().unwrap().record.version, 2);

    let view = alice.open_vault(&v).await.unwrap();
    assert_eq!(view.item("one").unwrap().plaintext.fields["password"], "1b");
    assert_eq!(view.item("existing").unwrap().record.version, 2);
    assert_eq!(
        view.item("existing").unwrap().plaintext.fields["password"],
        "new"
    );
    assert!(view.item(".reserved").is_err());
    let (_, data) = alice
        .download_attachment(&v, "with-file", &written.attachments[0].blob_id)
        .await
        .unwrap();
    assert_eq!(data.as_slice(), b"attachment bytes");
    // The local index has every imported item.
    let found = alice.local_search("bulk-").await.unwrap();
    assert_eq!(found.len(), 5);

    // Writing items one at a time syncs before every write.
    let listed = net.listings();
    for i in 0..3 {
        let name = format!("single-{i}");
        alice
            .import_item(
                &v,
                login(&name, "pw").into(),
                head,
                &ItemPlaintext::new(name.as_str(), ItemType::parse("#Login").unwrap()),
            )
            .await
            .unwrap();
    }
    assert!(net.listings() - listed >= 2);

    // A membership change stops the batch before anything is written.
    let stale = [0u8; 32];
    assert!(matches!(
        alice.import_items(&v, Some(stale), &items[..1]).await,
        Err(Error::NotAuthorized(_))
    ));
}

fn batch_login(name: &str, pw: &str) -> BatchItem {
    BatchItem {
        input: login(name, pw).into(),
        source: None,
        attachments: vec![],
    }
}

#[tokio::test]
async fn a_large_import_takes_a_few_requests() {
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let v = personal("did:plc:alice");
    let items: Vec<_> = (0..250)
        .map(|i| batch_login(&format!("bulk-{i}"), "pw"))
        .collect();
    let created = net.create_calls();
    let results = alice.import_items(&v, None, &items).await.unwrap();
    assert!(results.iter().all(Result::is_ok));
    assert_eq!(net.create_calls() - created, 3);
    assert_eq!(alice.open_vault(&v).await.unwrap().items().len(), 250);

    // Records too big to share one request body are split over several.
    let large: Vec<_> = (0..8)
        .map(|i| batch_login(&format!("large-{i}"), &"x".repeat(200_000)))
        .collect();
    let created = net.create_calls();
    let results = alice.import_items(&v, None, &large).await.unwrap();
    assert!(results.iter().all(Result::is_ok));
    assert!(net.create_calls() - created >= 2);
}

#[tokio::test]
async fn an_import_refuses_only_the_items_the_config_rejects() {
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let alice = alice.with_evaluator(std::sync::Arc::new(LoginRules));
    let v = personal("did:plc:alice");
    let module = BTreeMap::from([
        ("cue.mod/module.cue".to_owned(), "module: \"x\"".to_owned()),
        ("vault.cue".to_owned(), "package vault".to_owned()),
    ]);
    alice.put_config(&v, module, None).await.unwrap();
    let mut items: Vec<_> = (0..5)
        .map(|i| batch_login(&format!("item-{i}"), "pw"))
        .collect();
    items[2].input.fields.clear();
    let mut archived = batch_login("archived", "pw");
    archived.input.archived = true;
    archived.input.fields.clear();
    items.push(archived);
    let results = alice.import_items(&v, None, &items).await.unwrap();
    let ok: Vec<_> = results.iter().map(Result::is_ok).collect();
    assert_eq!(ok, [true, true, false, true, true, false]);
    let view = alice.open_vault(&v).await.unwrap();
    assert_eq!(view.items().len(), 4);
    assert!(view.item("item-2").is_err());
}

#[tokio::test]
async fn an_import_batch_another_device_beat_is_written_on_top() {
    let net = MemoryNetwork::new();
    let (laptop, phone, v, id) = two_devices_with_bank(&net).await;
    let mut view = laptop.open_for_write(&v).await.unwrap();
    let base = view.item("bank").unwrap().record.version;
    phone.put_item(&v, login("bank", "phone")).await.unwrap();

    let chunk = [batch_login("new", "1"), batch_login("bank", "laptop")];
    let results = laptop.import_chunk(&mut view, None, &chunk).await;
    assert!(results.iter().all(Result::is_ok));
    let synced = phone.open_vault(&v).await.unwrap();
    assert_eq!(synced.item("new").unwrap().record.version, 1);
    let bank = synced.item("bank").unwrap();
    assert_eq!(bank.record.version, base + 2);
    assert_eq!(bank.plaintext.fields["password"], "laptop");
    // The other device's version stays in the history.
    assert!(
        synced
            .item_versions(&id)
            .iter()
            .any(|i| i.plaintext.fields["password"] == "phone")
    );
    assert_eq!(view.latest[&id].record.digest(), bank.record.digest());
}

#[tokio::test]
async fn a_failed_import_batch_writes_nothing_and_ends_the_import() {
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let v = personal("did:plc:alice");
    let mut view = alice.open_for_write(&v).await.unwrap();
    let items: Vec<_> = (0..3)
        .map(|i| batch_login(&format!("item-{i}"), "pw"))
        .collect();
    net.set_refused_collection(nsid::ITEM, true);
    let results = alice.import_chunk(&mut view, None, &items).await;
    assert_eq!(results.len(), 1);
    assert!(matches!(results[0], Err(Error::Port { .. })));
    assert!(view.items().is_empty(), "the view holds only what landed");
    let results = alice.import_items(&v, None, &items).await.unwrap();
    assert_eq!(results.len(), 1);

    net.set_refused_collection(nsid::ITEM, false);
    let results = alice.import_items(&v, None, &items).await.unwrap();
    assert!(results.iter().all(Result::is_ok));
    assert_eq!(alice.open_vault(&v).await.unwrap().items().len(), 3);
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // One account across a shared vault, a broken member and recovery.
async fn replacing_recovery_passkeys_survives_vaults_it_cannot_rotate() {
    use crate::passkey::{
        PasskeyCreateRequest, PasskeyGetRequest, create_credential, get_assertion,
    };
    use crate::recovery_prf::{Challenge, Proof};
    use zeroize::Zeroizing;
    let net = MemoryNetwork::new();
    let did = "did:plc:alice";
    let rp = "example.com";
    let origin = "https://example.com";
    let client = || net.client(did, "alice.test");
    let create = || {
        let mut req = PasskeyCreateRequest::new(
            rp,
            origin,
            Bytes(vec![42; 16]),
            "alice",
            Bytes(vec![55; 32]),
        );
        req.pub_key_cred_params = vec![-7];
        create_credential(&req, 1_700_000_100).unwrap()
    };
    let credentials = [create(), create()];
    let request = |i: usize| {
        let challenge = Challenge::new(did, rp, origin);
        let get = PasskeyGetRequest::new(rp, origin, Bytes::from(challenge.nonce()));
        let assertion = get_assertion(&credentials[i].credential, &get).unwrap();
        (challenge, assertion)
    };
    let output = |i: usize| Zeroizing::new(vec![[42, 17][i]; 32]);
    let factor = |i: usize| {
        let (challenge, assertion) = request(i);
        challenge
            .finish(&credentials[i].public_key_cose, &assertion, output(i))
            .unwrap()
    };
    let recover = async |i: usize| {
        let (challenge, assertion) = request(i);
        TestEngine::recover_with_passkey(
            client(),
            MemoryTrust::default(),
            SystemClock,
            Proof {
                challenge,
                assertion: &assertion,
                output: output(i),
            },
            "new",
            None,
        )
        .await
    };
    let alice = TestEngine::init_with_passkeys(
        client(),
        MemoryTrust::default(),
        SystemClock,
        rp,
        &[factor(0)],
        "first",
    )
    .await
    .unwrap();
    let (bob, _) = account(&net, "did:plc:bob").await;
    let (carol, _) = account(&net, "did:plc:carol").await;
    introduce(&alice, &bob).await;
    introduce(&alice, &carol).await;

    // A vault another account owns, which Alice has opened.
    let theirs = bob
        .create_vault("Bob's", SpacePolicy::Members, None)
        .await
        .unwrap();
    bob.share(&theirs, did, Role::Writer, None).await.unwrap();
    alice.open_vault(&theirs).await.unwrap();
    // A vault Alice owns with a member whose account no longer verifies.
    let team = alice
        .create_vault("Team", SpacePolicy::Members, None)
        .await
        .unwrap();
    alice
        .share(&team, "did:plc:carol", Role::Reader, None)
        .await
        .unwrap();
    net.tamper_identity("did:plc:carol", |records| {
        records.retain(|r| r.collection != nsid::ROOT);
    });

    let personal = TestEngine::personal_vault(did).unwrap();
    let epoch = alice.open_vault(&personal).await.unwrap().epoch();
    let (challenge, assertion) = request(0);
    let outcome = alice
        .replace_passkeys(
            Proof {
                challenge,
                assertion: &assertion,
                output: output(0),
            },
            rp,
            &[factor(1)],
        )
        .await
        .unwrap();
    assert_eq!(outcome.rotated, vec![personal.clone()]);
    assert_eq!(
        outcome.failed.iter().map(|(v, _)| v).collect::<Vec<_>>(),
        vec![&team]
    );
    assert!(alice.open_vault(&personal).await.unwrap().epoch() > epoch);
    // Only the new root's recovery envelopes are left, so the retired
    // passkey cannot open the old root's seed either.
    let root = alice.verified_account(did).await.unwrap().root;
    let current = crate::recovery_prf::RecoverySet::rkey(&root);
    let mut recovery_records = 0;
    net.tamper_quietly(&personal, did, |records| {
        for (collection, rkey) in records.keys() {
            if collection == nsid::PASSKEY_RECOVERY {
                assert_eq!(rkey, &current);
                recovery_records += 1;
            }
        }
    });
    assert_eq!(recovery_records, 1);
    assert!(
        recover(0).await.is_err(),
        "the retired passkey no longer recovers the account"
    );
    assert!(recover(1).await.is_ok());
}

#[tokio::test]
async fn a_writer_whose_host_fails_can_still_be_removed() {
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let (bob, _) = account(&net, "did:plc:bob").await;
    introduce(&alice, &bob).await;
    let team = alice
        .create_vault("Team", SpacePolicy::Members, None)
        .await
        .unwrap();
    alice
        .put_item(&team, login("aws", "root-pw"))
        .await
        .unwrap();
    alice
        .share(&team, "did:plc:bob", Role::Writer, None)
        .await
        .unwrap();
    bob.put_item(&team, login("gcp", "bob-wrote-this"))
        .await
        .unwrap();
    alice.open_vault(&team).await.unwrap();

    // Bob makes his own host answer every request with an error.
    net.set_failing("did:plc:bob", true);
    assert!(
        alice.rotate(&team).await.is_err(),
        "a rotation that keeps Bob would lose what his repo holds"
    );
    let epoch = alice.unshare(&team, "did:plc:bob").await.unwrap();
    assert_eq!(epoch, 2);
    let view = alice.open_vault(&team).await.unwrap();
    assert_eq!(view.epoch(), 2);
    assert!(!view.log.members().contains_key("did:plc:bob"));
    assert_eq!(
        view.item("gcp").unwrap().plaintext.fields["password"],
        "bob-wrote-this",
        "Bob's items are carried from the cached copy"
    );
    net.set_failing("did:plc:bob", false);
    assert!(bob.open_vault(&team).await.is_err());
}

#[tokio::test]
async fn a_writer_whose_host_fails_during_a_resumed_rotation_can_still_be_removed() {
    use crate::rotation::{Rotation, RotationEvent};

    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let (bob, _) = account(&net, "did:plc:bob").await;
    introduce(&alice, &bob).await;
    let team = alice
        .create_vault("Team", SpacePolicy::Members, None)
        .await
        .unwrap();
    alice
        .put_item(&team, login("aws", "root-pw"))
        .await
        .unwrap();
    alice
        .share(&team, "did:plc:bob", Role::Writer, None)
        .await
        .unwrap();
    bob.put_item(&team, login("gcp", "bob-wrote-this"))
        .await
        .unwrap();

    // A rotation that keeps Bob, as a sweep for his revoked device would,
    // is interrupted before it re-encrypts.
    let view = alice.open_vault(&team).await.unwrap();
    let plan = Rotation::plan(
        team.clone(),
        view.log.head().digest(),
        view.epoch(),
        view.log.members(),
        view.log.expiries(),
        vec![],
        true,
    );
    let (revoking, effects) = plan.handle(RotationEvent::Start).unwrap();
    let mut preserved = view.latest.clone();
    let mut sealed = BTreeMap::new();
    for effect in effects {
        alice
            .execute_rotation_step(&revoking, effect, &mut preserved, &mut sealed, &[])
            .await
            .unwrap();
    }
    let (wrapping, effects) = revoking.handle(RotationEvent::Applied).unwrap();
    for effect in effects {
        alice
            .execute_rotation_step(&wrapping, effect, &mut preserved, &mut sealed, &[])
            .await
            .unwrap();
    }
    let (reencrypting, _) = wrapping.handle(RotationEvent::Applied).unwrap();
    alice
        .trust()
        .save_rotation(&team, &reencrypting)
        .await
        .unwrap();

    // Bob makes his own host fail. Resuming the rotation that keeps him
    // would lose what his repo holds, so a plain rotate still refuses.
    net.set_failing("did:plc:bob", true);
    let alice = restarted(&net, &alice);
    assert!(alice.rotate(&team).await.is_err());

    // Removing Bob finishes the interrupted rotation without him, then
    // rotates him out.
    let epoch = alice.unshare(&team, "did:plc:bob").await.unwrap();
    assert_eq!(epoch, 3);
    assert!(
        alice
            .trust()
            .pending_rotation(&team)
            .await
            .unwrap()
            .is_none()
    );
    let view = alice.open_vault(&team).await.unwrap();
    assert_eq!(view.epoch(), 3);
    assert!(!view.log.members().contains_key("did:plc:bob"));
    assert_eq!(
        view.item("gcp").unwrap().plaintext.fields["password"],
        "bob-wrote-this",
        "Bob's items are carried from the cached copy"
    );
    net.set_failing("did:plc:bob", false);
    assert!(bob.open_vault(&team).await.is_err());
}

#[tokio::test]
async fn rotation_keeps_a_writers_content_from_counting_as_the_owners() {
    let net = MemoryNetwork::new();
    let (alice, bob, team) = team_with_bob(&net).await;
    alice
        .put_item(
            &team,
            env_item("api", &[("DATABASE_URL", "postgres://prod")]),
        )
        .await
        .unwrap();
    // A later name would override the owner's variable if it counted.
    bob.put_item(
        &team,
        env_item("zz-bob", &[("DATABASE_URL", "postgres://attacker")]),
    )
    .await
    .unwrap();
    // A link into another vault Alice is the authority of, where Bob stays.
    let other = alice
        .create_vault("Other", SpacePolicy::Members, None)
        .await
        .unwrap();
    alice
        .share(&other, "did:plc:bob", Role::Writer, None)
        .await
        .unwrap();
    let view = bob.open_vault(&team).await.unwrap();
    let mut link = ItemPlaintext::new("db", ItemType::internal(ItemType::LINK));
    link.fields = BTreeMap::from([
        ("vault".to_owned(), other.as_str().to_owned()),
        ("itemId".to_owned(), "db".to_owned()),
    ]);
    forge_item(&bob, &view, &item::new_item_id(), 1, None, &link).await;
    let prod = BTreeMap::from([("DATABASE_URL".to_owned(), "postgres://prod".to_owned())]);
    assert_eq!(alice.env(&team).await.unwrap(), prod);
    assert!(matches!(
        alice.get_item(&team, "db").await,
        Err(Error::NotAuthorized(_))
    ));

    alice.unshare(&team, "did:plc:bob").await.unwrap();
    let view = alice.open_vault(&team).await.unwrap();
    let carried = view.item("zz-bob").unwrap();
    assert_eq!(carried.record.author.did, "did:plc:alice");
    assert_eq!(carried.plaintext.origin.as_deref(), Some("did:plc:bob"));
    assert!(!view.is_owner_authored(carried));
    assert_eq!(
        alice.env(&team).await.unwrap(),
        prod,
        "re-encryption does not make Bob's variables the owner's"
    );
    assert!(matches!(
        alice.get_item(&team, "db").await,
        Err(Error::NotAuthorized(_))
    ));
    assert!(matches!(
        alice.put_item(&team, login("db", "new-secret")).await,
        Err(Error::NotAuthorized(_))
    ));
    // A second rotation keeps the origin.
    alice.rotate(&team).await.unwrap();
    let view = alice.open_vault(&team).await.unwrap();
    assert_eq!(
        view.item("zz-bob").unwrap().plaintext.origin.as_deref(),
        Some("did:plc:bob")
    );
    assert!(view.is_owner_authored(view.item("api").unwrap()));
}

/// Writes an invite for `recipient` into `who`'s repo with whatever name,
/// role and expiry it likes, signed by `who`'s device.
async fn forge_invite(
    who: &TestEngine,
    vault: &VaultRef,
    recipient: &str,
    name: &str,
    role: Role,
    expires_at: Option<u64>,
) {
    let view = who.open_vault(vault).await.unwrap();
    let aad = crate::records::InviteRecord::name_aad(
        vault.as_str(),
        &who.me.did,
        recipient,
        role,
        expires_at,
    );
    let (name_nonce, name_ct) = view.current_key().unwrap().0.seal(&aad, name.as_bytes());
    let mut rec = crate::records::InviteRecord {
        ty: crate::records::types::INVITE.into(),
        vault: vault.as_str().into(),
        inviter_did: who.me.did.clone(),
        recipient_did: recipient.to_owned(),
        role,
        name_nonce,
        name_ct,
        expires_at,
        created_at: who.clock.now(),
        author: who.author(),
        sig: Bytes::default(),
    };
    rec.sig = who.me.device.signer().sign(rec.transcript().as_bytes());
    who.network()
        .put_record(
            vault,
            &TestEngine::record(
                nsid::INVITE,
                crate::records::InviteRecord::rkey_for(recipient),
                &rec,
            ),
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn discovered_invites_take_role_and_expiry_from_the_membership_log() {
    let net = MemoryNetwork::new();
    let (laptop, account_keys) = account(&net, "did:plc:alice").await;
    let (bob, _) = account(&net, "did:plc:bob").await;
    introduce(&laptop, &bob).await;
    let team = laptop
        .create_vault("Team", SpacePolicy::Members, None)
        .await
        .unwrap();
    laptop
        .create_invite(&team, "did:plc:bob", Role::Reader, None)
        .await
        .unwrap();

    // Even a genuine invite record cannot raise the role or set an expiry.
    forge_invite(&laptop, &team, "did:plc:bob", "Team", Role::Owner, Some(1)).await;
    let found = bob.discover_invites().await.unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].vault_name.as_deref(), Some("Team"));
    assert_eq!(found[0].role, Some(Role::Reader));
    assert_eq!(found[0].expires_at, None);

    // A revoked device of the authority cannot rename the vault.
    let (root, certifier) = laptop.vouching_certifier().await.unwrap();
    let phone = engine_for(&net, pair(&laptop, certifier, root, "phone").await.unwrap()).await;
    forge_invite(&phone, &team, "did:plc:bob", "Pay here", Role::Reader, None).await;
    let revocation = cert::revoke_device(
        "did:plc:alice",
        account_keys.root(),
        &phone.me.device.id(),
        SystemClock.now(),
    );
    forge_head(&net, "did:plc:alice", &laptop.me.device, |records| {
        records.revocations.push(revocation);
    });
    let found = bob.discover_invites().await.unwrap();
    assert_eq!(found[0].vault_name.as_deref(), Some("Team"));
    assert_eq!(found[0].role, Some(Role::Reader));
}

#[tokio::test]
async fn rotating_recovery_removes_expired_grants_instead_of_wrapping_them() {
    let net = MemoryNetwork::new();
    let did = "did:plc:alice";
    let rp = "example.com";
    let time = FixedClock(std::sync::Arc::new(std::sync::atomic::AtomicU64::new(
        SystemClock.now(),
    )));
    let (alice, keys) = Engine::test_account(
        net.client(did, "alice.test"),
        MemoryTrust::default(),
        time.clone(),
        "laptop",
    )
    .await
    .unwrap();
    let (bob, _) = account(&net, "did:plc:bob").await;
    introduce(&alice, &bob).await;
    let team = alice
        .create_vault("Team", SpacePolicy::Members, None)
        .await
        .unwrap();
    alice.put_item(&team, login("aws", "pw")).await.unwrap();
    let expires_at = time.now() + 100;
    alice
        .share(&team, "did:plc:bob", Role::Reader, Some(expires_at))
        .await
        .unwrap();
    time.0
        .store(expires_at + 1, std::sync::atomic::Ordering::SeqCst);

    let outcome = alice
        .rotate_recovery(&keys, rp, &[recovery_factor(did, rp)], None)
        .await
        .unwrap();
    assert!(outcome.rotated.contains(&team), "{:?}", outcome.failed);
    let view = alice.open_vault(&team).await.unwrap();
    assert!(
        !view.log.members().contains_key("did:plc:bob"),
        "the expired grant is removed, not carried into the new epoch"
    );
    assert!(bob.open_vault(&team).await.is_err());
}

/// A recovery passkey of `did`, already checked.
fn recovery_factor(did: &str, rp: &str) -> crate::recovery_prf::Factor {
    use crate::passkey::{
        PasskeyCreateRequest, PasskeyGetRequest, create_credential, get_assertion,
    };
    use zeroize::Zeroizing;
    let origin = format!("https://{rp}");
    let mut request =
        PasskeyCreateRequest::new(rp, &origin, Bytes(vec![42; 16]), did, Bytes(vec![55; 32]));
    request.pub_key_cred_params = vec![-7];
    let credential = create_credential(&request, 1_700_000_100).unwrap();
    let challenge = crate::recovery_prf::Challenge::new(did, rp, &origin);
    let get = PasskeyGetRequest::new(rp, &origin, Bytes::from(challenge.nonce()));
    let assertion = get_assertion(&credential.credential, &get).unwrap();
    challenge
        .finish(
            &credential.public_key_cose,
            &assertion,
            Zeroizing::new(vec![42; 32]),
        )
        .unwrap()
}

/// Which epochs of `vault` the account key `keys` opens, from every envelope
/// the host stores.
async fn epochs_opened_by(
    engine: &TestEngine,
    vault: &VaultRef,
    did: &str,
    keys: &AccountKeys,
) -> BTreeSet<u64> {
    let snapshot = engine.net.snapshot(vault, None).await.unwrap();
    snapshot
        .repos
        .iter()
        .flat_map(|repo| &repo.records)
        .filter(|raw| raw.collection == nsid::ENVELOPE)
        .map(|raw| raw.parse::<crate::records::EnvelopeRecord>().unwrap())
        .filter(|env| env.recipient_did == did && env.recipient_device.is_none())
        .filter(|env| crate::vault::open_envelope(env, keys.account()).is_ok())
        .map(|env| env.epoch)
        .collect()
}

#[tokio::test]
async fn a_replaced_account_key_opens_none_of_the_accounts_vaults() {
    let net = MemoryNetwork::new();
    let did = "did:plc:alice";
    let (laptop, old) = account(&net, did).await;
    let (root, certifier) = laptop.vouching_certifier().await.unwrap();
    let phone = engine_for(&net, pair(&laptop, certifier, root, "phone").await.unwrap()).await;
    let vault = laptop
        .create_vault("Work", SpacePolicy::Members, None)
        .await
        .unwrap();
    laptop
        .put_item(&vault, login("aws", "first"))
        .await
        .unwrap();
    // The phone wraps the second epoch, so not every envelope is the
    // laptop's own to overwrite.
    assert_eq!(phone.rotate(&vault).await.unwrap(), 2);
    assert_eq!(
        epochs_opened_by(&laptop, &vault, did, &old).await,
        BTreeSet::from([1, 2])
    );

    let rp = "example.com";
    let outcome = laptop
        .rotate_recovery(&old, rp, &[recovery_factor(did, rp)], None)
        .await
        .unwrap();
    assert_eq!(outcome.failed, []);
    assert_eq!(outcome.shared, []);
    for vault in [&vault, &personal(did)] {
        assert_eq!(
            epochs_opened_by(&laptop, vault, did, &old).await,
            BTreeSet::new()
        );
    }

    // Both devices still open every epoch, so no history was lost.
    for device in [&laptop, &phone] {
        let view = device.open_vault(&vault).await.unwrap();
        assert_eq!(view.keys.keys().copied().collect::<Vec<_>>(), [1, 2, 3]);
        assert!(view.replaced_account_keys.is_empty());
    }
}

#[tokio::test]
async fn a_new_account_key_opens_the_epochs_before_it() {
    let net = MemoryNetwork::new();
    let did = "did:plc:alice";
    let (alice, old) = account(&net, did).await;
    let vault = personal(did);
    alice.put_item(&vault, login("aws", "first")).await.unwrap();
    alice.rotate(&vault).await.unwrap();
    let new = AccountKeys::generate();
    alice.rotate_root_key(&old, &new).await.unwrap();
    assert_eq!(
        epochs_opened_by(&alice, &vault, did, &new).await,
        BTreeSet::from([1, 2])
    );
}

#[tokio::test]
async fn an_owner_learns_that_a_members_old_account_key_still_opens_the_vault() {
    let net = MemoryNetwork::new();
    let did = "did:plc:bob";
    let (alice, _) = account(&net, "did:plc:alice").await;
    let (bob, old) = account(&net, did).await;
    introduce(&alice, &bob).await;
    let team = alice
        .create_vault("Team", SpacePolicy::Members, None)
        .await
        .unwrap();
    alice.put_item(&team, login("aws", "pw")).await.unwrap();
    alice.share(&team, did, Role::Writer, None).await.unwrap();
    bob.join_vault(&team, None).await.unwrap();
    let view = alice.open_vault(&team).await.unwrap();
    assert!(view.replaced_account_keys.is_empty());

    let rp = "example.com";
    let outcome = bob
        .rotate_recovery(&old, rp, &[recovery_factor(did, rp)], None)
        .await
        .unwrap();
    assert_eq!(outcome.failed, []);
    assert_eq!(outcome.shared, std::slice::from_ref(&team));

    // Only the owner can replace the envelope in the owner's repo, and is
    // told to; until then the vault stays usable.
    let view = alice.open_vault(&team).await.unwrap();
    assert_eq!(view.replaced_account_keys, BTreeSet::from([did.to_owned()]));
    assert!(view.warnings.iter().any(|w| w.contains("sweep --auto")));
    alice.put_item(&team, login("gcp", "pw")).await.unwrap();

    let swept = alice.sweep_auto(&team).await.unwrap();
    assert!(swept.rotated_for_replaced_keys && !swept.rotated_for_revocations);
    assert_eq!(swept.new_epoch, Some(2));
    assert!(
        !epochs_opened_by(&alice, &team, did, &old)
            .await
            .contains(&2)
    );
    for engine in [&alice, &bob] {
        let view = engine.open_vault(&team).await.unwrap();
        assert!(view.replaced_account_keys.is_empty());
        assert!(view.item("gcp").is_ok());
    }
    assert_eq!(
        alice.sweep_auto(&team).await.unwrap(),
        crate::engine::SweepOutcome::default()
    );
}

#[tokio::test]
async fn superseded_recovery_is_deleted_even_when_the_root_rotation_fails_late() {
    use crate::recovery_prf::RecoverySet;
    let net = MemoryNetwork::new();
    let did = "did:plc:alice";
    let rp = "example.com";
    let (alice, keys) = account(&net, did).await;
    let factor = || recovery_factor(did, rp);
    let personal = TestEngine::personal_vault(did).unwrap();
    let recovery_rkeys = || {
        let mut rkeys = Vec::new();
        net.tamper_quietly(&personal, did, |records| {
            rkeys.extend(
                records
                    .keys()
                    .filter(|(collection, _)| collection == nsid::PASSKEY_RECOVERY)
                    .map(|(_, rkey)| rkey.clone()),
            );
        });
        rkeys
    };
    let root_before = keys.root().verifying_key();
    let set = RecoverySet::seal(did, rp, &keys, &[factor()]).unwrap();
    alice
        .publish_recovery_set(&personal, rp, &root_before, &set)
        .await
        .unwrap();
    assert_eq!(recovery_rkeys(), vec![RecoverySet::rkey(&root_before)]);

    // The host refuses the envelope writes that come after the new root is
    // published, so the root rotation itself reports a failure.
    net.set_refused_collection(nsid::ENVELOPE, true);
    assert!(
        alice
            .rotate_recovery(&keys, rp, &[factor()], None)
            .await
            .is_err()
    );
    net.set_refused_collection(nsid::ENVELOPE, false);
    let root = alice.verified_account(did).await.unwrap().root;
    assert_ne!(root, root_before, "the new root was published");
    assert_eq!(
        recovery_rkeys(),
        vec![RecoverySet::rkey(&root)],
        "the old root's recovery envelopes are gone"
    );
}

#[tokio::test]
async fn a_forged_successor_of_a_retired_root_cannot_replace_the_real_one() {
    let net = MemoryNetwork::new();
    let did = "did:plc:alice";
    let (alice, old_keys) = account(&net, did).await;
    let (bob, _) = account(&net, "did:plc:bob").await;
    let (carol, _) = account(&net, "did:plc:carol").await;
    introduce(&alice, &bob).await;
    introduce(&alice, &carol).await;

    // An attempt that published its rotation but not its root is withdrawn
    // by the next rotation instead of becoming a second successor.
    let abandoned = AccountKeys::generate();
    let abandoned =
        cert::sign_root_rotation(did, old_keys.root(), &abandoned, 1, SystemClock.now());
    forge_head(&net, did, &alice.me.device, |records| {
        records.root_rotations.push(abandoned);
    });
    let new_keys = AccountKeys::generate();
    let real = alice.rotate_root_key(&old_keys, &new_keys).await.unwrap();
    assert_eq!(
        bob.verified_account(did).await.unwrap().root,
        new_keys.root().verifying_key()
    );

    // Whoever still holds the retired root's seed, and can write to
    // Alice's repo, signs another successor at the same sequence number
    // and publishes a root of their own. The real rotation is not
    // replaced, so Carol, who still pins the retired root, sees two
    // successors and trusts neither.
    let forged = AccountKeys::generate();
    let fork = cert::sign_root_rotation(did, old_keys.root(), &forged, real.seq, real.rotated_at);
    assert_ne!(fork.rkey(did), real.rkey(did));
    let attacker = DeviceKeys::generate();
    let attacker_cert = cert::certify_device(
        did,
        forged.root(),
        &attacker.public(),
        "attacker",
        DeviceKind::Full,
        real.rotated_at,
    )
    .unwrap();
    forge_head(&net, did, &attacker, |records| {
        records.root_rotations.push(fork);
        records.root = Some(cert::sign_root(did, &forged, real.rotated_at));
        records.devices.push(attacker_cert);
    });
    assert!(matches!(
        carol.verified_account(did).await,
        Err(Error::RootKeyChanged { .. })
    ));
}

#[tokio::test]
async fn crls_are_signed_by_the_account_root_key() {
    let net = MemoryNetwork::new();
    let (alice, alice_account) = account(&net, "did:plc:alice").await;
    let (_bob, bob_account) = account(&net, "did:plc:bob").await;
    let crl = alice.issue_crl(&alice_account, 60).await.unwrap();
    assert!(crl.issuer_device.is_none());
    let anchor = alice.published_anchor("did:plc:alice").await.unwrap();
    crate::bundle::verify_crl(&crl, &anchor, crl.issued_at).unwrap();
    // Another account's keys cannot sign this account's CRL.
    assert!(alice.issue_crl(&bob_account, 60).await.is_err());
}

#[tokio::test]
async fn travel_mark_made_offline_survives_the_next_index_sync() {
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let work_v = alice
        .create_vault("Work", SpacePolicy::Members, None)
        .await
        .unwrap();
    let travel_v = alice
        .create_vault("Travel", SpacePolicy::Members, None)
        .await
        .unwrap();
    alice
        .set_vault_safe_for_travel(&work_v, true)
        .await
        .unwrap();
    alice
        .set_vault_safe_for_travel(&travel_v, true)
        .await
        .unwrap();

    // Marking Work unsafe while offline saves only the local flag.
    net.set_unreachable(true);
    let _ = alice.set_vault_safe_for_travel(&work_v, false).await;
    net.set_unreachable(false);
    assert!(!alice.is_vault_safe_for_travel(&work_v).await.unwrap());

    // A later sync (as `dern vault list` runs) keeps Work unsafe here and
    // publishes the mark to the index.
    let index = alice.sync_account_index().await.unwrap();
    assert!(!alice.is_vault_safe_for_travel(&work_v).await.unwrap());
    assert!(!index.vault_meta[work_v.as_str()].safe_for_travel);
    assert!(
        alice
            .travel_status()
            .await
            .unwrap()
            .unsynced_unsafe
            .is_empty()
    );
    assert!(!alice.sync_account_index().await.unwrap().vault_meta[work_v.as_str()].safe_for_travel);

    let report = alice.enable_travel_mode().await.unwrap();
    assert!(report.purged_vaults.contains(&work_v));
    assert_eq!(report.retained_vaults, vec![travel_v]);
}

#[tokio::test]
async fn revoked_vouched_device_cannot_resurrect_after_root_rotation_for_unpinned_verifier() {
    let net = MemoryNetwork::new();
    let (laptop, r0) = account(&net, "did:plc:alice").await;
    let (root, certifier) = laptop.vouching_certifier().await.unwrap();
    let (active_vouched, _) = pair(&laptop, certifier, root, "active-vouched")
        .await
        .unwrap();
    let (root2, certifier2) = laptop.vouching_certifier().await.unwrap();
    let (revoked_vouched, _) = pair(&laptop, certifier2, root2, "revoked-vouched")
        .await
        .unwrap();
    let revoked_id = revoked_vouched.device.id();
    laptop.revoke_device(&r0, &revoked_id).await.unwrap();

    let r1 = AccountKeys::generate();
    laptop.rotate_root_key(&r0, &r1).await.unwrap();

    // Even if a fresh unpinned verifier sees the post-rotation records with all
    // R1-signed revocations stripped, the revoked vouched device stays rejected
    // while the active vouched device stays certified under R1.
    let mut recs = identity_now(&net, "did:plc:alice").records;
    recs.revocations.clear();
    let verified = VerifiedAccount::verify("did:plc:alice", &recs, None, &BTreeSet::new()).unwrap();
    assert!(!verified.devices.contains_key(&revoked_id));
    assert!(verified.devices.contains_key(&active_vouched.device.id()));
}

/// Runs a short-code introduction between two engines by hand, as the
/// driver would, with each person confirming only when the codes match.
/// Returns the code each side showed, if it got that far.
async fn introduce_with_code(
    host: &TestEngine,
    guest: &TestEngine,
) -> (Option<String>, Option<String>) {
    use crate::introduction::{Guest, Host, IntroductionEffect as E, IntroductionEvent as Ev};
    let send = |effects: &[E]| {
        effects.iter().find_map(|e| match e {
            E::Send(p) => Some(p.clone()),
            _ => None,
        })
    };
    let code = |effects: &[E]| {
        effects.iter().find_map(|e| match e {
            E::ShowCode(c) => Some(c.clone()),
            _ => None,
        })
    };
    let_read(host, guest).await;
    let host_did = host.me.did.clone();
    let guest_did = guest.me.did.clone();
    let h = Host::new(host.introduction_peers(&guest_did).await.unwrap()).unwrap();
    let g = Guest::new(guest.introduction_peers(&host_did).await.unwrap()).unwrap();
    let (h, e) = h.handle(Ev::Begin).unwrap();
    let (g, e) = g.handle(Ev::Received(send(&e).unwrap())).unwrap();
    let (h, he) = h.handle(Ev::Received(send(&e).unwrap())).unwrap();
    let (g, ge) = g.handle(Ev::Received(send(&he).unwrap())).unwrap();
    let (hc, gc) = (code(&he), code(&ge));
    let matched = hc.is_some() && hc == gc;
    if hc.is_some() {
        let (_, effects) = h.handle(Ev::Decided(matched)).unwrap();
        for e in effects {
            if let E::Pin(anchor) = e {
                host.confirm_account(&anchor).await.unwrap();
            }
        }
    }
    if gc.is_some() {
        let (_, effects) = g.handle(Ev::Decided(matched)).unwrap();
        for e in effects {
            if let E::Pin(anchor) = e {
                guest.confirm_account(&anchor).await.unwrap();
            }
        }
    }
    (hc, gc)
}

#[tokio::test]
async fn teammates_confirm_each_other_with_a_short_code_then_share() {
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let (bob, _) = account(&net, "did:plc:bob").await;
    let team = alice
        .create_vault("Team", SpacePolicy::Members, None)
        .await
        .unwrap();

    let (hc, gc) = introduce_with_code(&alice, &bob).await;
    assert!(hc.is_some());
    assert_eq!(hc, gc);
    assert!(alice.is_confirmed("did:plc:bob").await.unwrap());
    assert!(bob.is_confirmed("did:plc:alice").await.unwrap());

    // The code did the job of the fingerprint: sharing and joining need
    // nothing more.
    alice
        .share(&team, "did:plc:bob", Role::Writer, None)
        .await
        .unwrap();
    bob.join_vault(&team, None).await.unwrap();
}

#[tokio::test]
async fn a_pds_serving_a_fake_root_cannot_get_a_teammate_pinned() {
    use crate::introduction::{Guest, Host, IntroductionEffect as E, IntroductionEvent as Ev};
    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let (bob, _) = account(&net, "did:plc:bob").await;
    let_read(&alice, &bob).await;
    let alice_peers = alice.introduction_peers("did:plc:bob").await.unwrap();

    // A well-formed account for Alice's DID under keys the attacker holds.
    let elsewhere = MemoryNetwork::new();
    let _ = account(&elsewhere, "did:plc:alice").await;
    let fake = elsewhere.identity_of("did:plc:alice");
    net.tamper_identity("did:plc:alice", |records| *records = fake);
    let bob_peers = bob.introduction_peers("did:plc:alice").await.unwrap();
    assert_ne!(
        bob_peers.other_fingerprint, alice_peers.my_fingerprint,
        "Bob was served the fake root"
    );

    let send = |effects: &[E]| {
        effects
            .iter()
            .find_map(|e| match e {
                E::Send(p) => Some(p.clone()),
                _ => None,
            })
            .unwrap()
    };
    let (h, e) = Host::new(alice_peers).unwrap().handle(Ev::Begin).unwrap();
    let (g, e) = Guest::new(bob_peers)
        .unwrap()
        .handle(Ev::Received(send(&e)))
        .unwrap();
    let (_, he) = h.handle(Ev::Received(send(&e))).unwrap();
    let (g, ge) = g.handle(Ev::Received(send(&he))).unwrap();
    // The real reveal cannot open a commitment for the fake root, so Bob is
    // never shown a code to confirm.
    assert!(!ge.iter().any(|e| matches!(e, E::ShowCode(_))));
    assert!(g.is_terminal());
    assert!(!bob.is_confirmed("did:plc:alice").await.unwrap());
}

#[tokio::test]
async fn an_offline_edit_waits_in_the_outbox_while_branches_stand() {
    use crate::ports::OfflineWriteOp;
    let net = MemoryNetwork::new();
    let (alice, bob, team) = team_with_bob(&net).await;
    let item_id = forked_team_item(&alice, &bob, &team).await;

    let mut edit = ItemPlaintext::new("api", ItemType::parse("#Login").unwrap());
    edit.fields = BTreeMap::from([("password".into(), "offline-edit".into())]);
    let queued = alice
        .queue_offline_write(&team, Some(&item_id), OfflineWriteOp::Upsert(edit))
        .await
        .unwrap();

    let report = alice.flush_outbox(Some(&team)).await.unwrap();
    assert_eq!(report.synced, Vec::<String>::new());
    assert_eq!(report.conflicts.len(), 1);
    assert_eq!(report.conflicts[0].write_id, queued.id);
    // Nothing was written: both branches are still there to choose from.
    let conflicts = alice.list_conflicts(&team).await.unwrap();
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].winner.record.version, 2);
}

#[tokio::test]
async fn a_vault_member_whose_identity_vanishes_blocks_writes_but_one_never_read_does_not() {
    let net = MemoryNetwork::new();
    let (alice, bob, team) = team_with_bob(&net).await;
    let (dave, _) = account(&net, "did:plc:dave").await;
    introduce(&alice, &dave).await;
    alice
        .share(&team, "did:plc:dave", Role::Reader, None)
        .await
        .unwrap();

    // Bob has never read Dave's identity: Dave has not opened the vault since
    // he joined. Bob's write goes ahead and says why Dave went unchecked.
    bob.put_item(&team, login("db", "from-bob")).await.unwrap();
    let view = bob.open_vault(&team).await.unwrap();
    assert!(
        view.warnings
            .iter()
            .any(|w| w.contains("cannot verify vault member did:plc:dave yet")),
        "{:?}",
        view.warnings
    );

    // Alice has read Dave's identity. When his host stops serving it, which is
    // how it would hide a revocation, her writes stop.
    net.delete_identity("did:plc:dave");
    assert!(matches!(
        alice.put_item(&team, login("aws", "rotated")).await,
        Err(Error::NotFound(_))
    ));
}

/// Drives a rotation of `v` that removes `removed` up to, but not including,
/// the entry that makes the new epoch current, as a device that stopped at
/// that point would have.
async fn rotate_until_activation(engine: &TestEngine, v: &VaultRef, removed: &[&str]) {
    use crate::rotation::{Rotation, RotationEvent};

    let view = engine.open_vault(v).await.unwrap();
    let mut machine = Rotation::plan(
        v.clone(),
        view.log.head().digest(),
        view.epoch(),
        view.log.members(),
        view.log.expiries(),
        removed.iter().map(ToString::to_string).collect(),
        false,
    );
    let mut latest = view.latest.clone();
    let mut sealed = BTreeMap::new();
    let mut event = RotationEvent::Start;
    loop {
        let (next, effects) = machine.handle(event).unwrap();
        machine = next;
        engine.trust.save_rotation(v, &machine).await.unwrap();
        if matches!(machine, Rotation::Activating(_)) {
            return;
        }
        for effect in effects {
            engine
                .execute_rotation_step(&machine, effect, &mut latest, &mut sealed, &[])
                .await
                .unwrap();
        }
        event = RotationEvent::Applied;
    }
}

fn is_conflict<T: std::fmt::Debug>(result: &Result<T>) -> bool {
    matches!(
        result,
        Err(Error::Port {
            port: "conflict",
            ..
        })
    )
}

#[tokio::test]
async fn devices_rotating_at_once_never_lock_the_vault() {
    for laptop_wins in [true, false] {
        let net = MemoryNetwork::new();
        let (laptop, phone, v, _) = two_devices_with_bank(&net).await;
        rotate_until_activation(&laptop, &v, &[]).await;
        rotate_until_activation(&phone, &v, &[]).await;
        let (winner, loser) = if laptop_wins {
            (&laptop, &phone)
        } else {
            (&phone, &laptop)
        };

        assert_eq!(winner.resume_rotation(&v).await.unwrap(), Some(2));
        let lost = loser.resume_rotation(&v).await;
        assert!(is_conflict(&lost), "{lost:?}");
        assert!(loser.trust.pending_rotation(&v).await.unwrap().is_none());

        // Both still read everything, and can edit an item for which the
        // rotation that lost left versions behind.
        for (device, password) in [(&laptop, "two"), (&phone, "three")] {
            let view = device.open_vault(&v).await.unwrap();
            assert_eq!(view.epoch(), 2);
            assert!(view.item("bank").is_ok());
            device.put_item(&v, login("bank", password)).await.unwrap();
        }
        assert_eq!(loser.rotate(&v).await.unwrap(), 3);
        for device in [&laptop, &phone] {
            let view = device.open_vault(&v).await.unwrap();
            assert_eq!(view.epoch(), 3);
            assert_eq!(
                view.item("bank").unwrap().plaintext.fields["password"],
                "three"
            );
        }
    }
}

#[tokio::test]
async fn another_device_can_take_over_an_abandoned_rotation() {
    let net = MemoryNetwork::new();
    let (laptop, phone, v, _) = two_devices_with_bank(&net).await;
    rotate_until_activation(&laptop, &v, &[]).await;

    // The laptop may still finish, so an edit behind its back is refused.
    let edit = phone.put_item(&v, login("bank", "two")).await;
    assert!(is_conflict(&edit), "{edit:?}");
    assert!(edit.unwrap_err().to_string().contains("dern vault rotate"));

    // It never does. The phone rotates instead, and edits work again.
    assert_eq!(phone.rotate(&v).await.unwrap(), 2);
    phone.put_item(&v, login("bank", "two")).await.unwrap();
    let view = phone.open_vault(&v).await.unwrap();
    assert_eq!(
        view.item("bank").unwrap().plaintext.fields["password"],
        "two"
    );
}

#[tokio::test]
async fn a_stale_membership_change_never_replaces_a_newer_one() {
    let net = MemoryNetwork::new();
    let (laptop, phone, v, _) = two_devices_with_bank(&net).await;
    let stale = phone.open_vault(&v).await.unwrap();
    laptop.rotate(&v).await.unwrap();
    laptop.open_vault(&v).await.unwrap();
    let late = phone
        .append_entry(
            &stale,
            stale.epoch(),
            stale.current_key().unwrap(),
            stale.log.members(),
            stale.log.expiries(),
        )
        .await;
    assert!(is_conflict(&late), "{late:?}");
    for device in [&laptop, &phone] {
        assert_eq!(device.open_vault(&v).await.unwrap().epoch(), 2);
    }
}

#[tokio::test]
async fn a_removal_that_lost_a_race_is_not_reported_as_done() {
    let net = MemoryNetwork::new();
    let (laptop, phone, _, _) = two_devices_with_bank(&net).await;
    let (bob, _) = account(&net, "did:plc:bob").await;
    introduce(&laptop, &bob).await;
    let team = laptop
        .create_vault("Team", SpacePolicy::Members, None)
        .await
        .unwrap();
    laptop
        .share(&team, "did:plc:bob", Role::Writer, None)
        .await
        .unwrap();
    let anchor = bob.trust_anchor().await.unwrap();
    phone.confirm_account(&anchor).await.unwrap();

    rotate_until_activation(&laptop, &team, &["did:plc:bob"]).await;
    // The phone rotates with Bob still a member, and gets there first.
    phone.rotate(&team).await.unwrap();

    let removal = laptop.unshare(&team, "did:plc:bob").await;
    assert!(is_conflict(&removal), "{removal:?}");
    laptop.unshare(&team, "did:plc:bob").await.unwrap();
    let members = laptop.open_vault(&team).await.unwrap().log.members();
    assert!(!members.contains_key("did:plc:bob"));
}

#[tokio::test]
async fn a_revoked_device_cannot_block_the_next_membership_entry() {
    let net = MemoryNetwork::new();
    let (laptop, kit) = account(&net, "did:plc:alice").await;
    let v = personal("did:plc:alice");
    laptop.put_item(&v, login("bank", "one")).await.unwrap();
    let (root, _) = laptop.my_records().await.unwrap();
    let paired = pair(&laptop, Certifier::Root(kit.clone()), root, "phone")
        .await
        .unwrap();
    let phone = engine_for(&net, paired).await;
    let old = phone.open_vault(&v).await.unwrap();
    laptop
        .revoke_device(&kit, &phone.identity().device.id())
        .await
        .unwrap();
    let view = laptop.open_vault(&v).await.unwrap();
    // The stolen phone keeps its host session and takes the next position
    // with an entry of its own, which the log rejects.
    let entry = membership::sign_entry(
        NewEntry {
            vault: &v,
            seq: view.log.head().seq + 1,
            epoch: old.epoch(),
            key: old.current_key().unwrap(),
            name: "Personal",
            members: old.log.members(),
            expiries: BTreeMap::new(),
            prev: Some(view.log.head()),
            author: &phone.author(),
        },
        phone.identity().device.signer(),
    );
    phone
        .network()
        .put_record(
            &v,
            &TestEngine::record(
                nsid::META,
                crate::records::MetaRecord::rkey_for(entry.seq),
                &entry,
            ),
        )
        .await
        .unwrap();
    let epoch = laptop.rotate(&v).await.unwrap();
    assert!(epoch > view.epoch());
    assert!(laptop.open_vault(&v).await.unwrap().item("bank").is_ok());
}

#[tokio::test]
async fn an_identity_change_leaves_another_devices_pending_record_alone() {
    let net = MemoryNetwork::new();
    let (alice, kit) = account(&net, "did:plc:alice").await;
    // Another device has written a certificate and is about to publish the
    // head that covers it.
    let tablet = cert::certify_device(
        "did:plc:alice",
        kit.root(),
        &DeviceKeys::generate().public(),
        "tablet",
        DeviceKind::Full,
        1,
    )
    .unwrap();
    let pending = cert::AccountRecords {
        devices: vec![tablet],
        ..cert::AccountRecords::default()
    };
    let raw = crate::identity::raws("did:plc:alice", &pending).remove(0);
    crate::ports::Publisher::put_identity_record(alice.network(), &raw)
        .await
        .unwrap();

    alice.publish_identity(Ok).await.unwrap();
    assert!(
        net.identity_of("did:plc:alice")
            .iter()
            .any(|r| r.rkey == raw.rkey)
    );
}

#[tokio::test]
async fn edits_follow_the_item_and_never_replace_another() {
    let net = MemoryNetwork::new();
    let (alice, bob, team) = team_with_bob(&net).await;
    let first = alice
        .create_rich_item(&team, login("old", "first").into())
        .await
        .unwrap();
    alice
        .create_rich_item(&team, login("other", "other").into())
        .await
        .unwrap();
    alice.set_item_archived(&team, "other", true).await.unwrap();
    let taken = alice
        .create_rich_item(&team, login("other", "lost").into())
        .await;
    assert!(matches!(taken, Err(Error::NameTaken(n)) if n == "other"));

    let att = alice
        .upload_attachment(&team, "old", "a.txt", "text/plain", b"file")
        .await
        .unwrap();
    // An edit made from an older version is refused, and builds nothing.
    let stale = alice
        .update_rich_item(&team, &first.item_id, first.version, |_| {
            panic!("a stale edit must not be built")
        })
        .await;
    assert!(matches!(stale, Err(Error::ItemChanged(n)) if n == "old"));

    let rename = |name: &'static str| {
        move |cur: &ItemPlaintext| {
            let mut input: RichItemInput = login(name, &cur.fields["password"]).into();
            input.attachments.clone_from(&cur.attachments);
            Ok(input)
        }
    };
    let clash = alice
        .update_rich_item(&team, &first.item_id, first.version + 1, rename("other"))
        .await;
    assert!(matches!(clash, Err(Error::NameTaken(_))));

    // A rename keeps the item, so its file still opens and its history stays.
    let renamed = alice
        .update_rich_item(&team, &first.item_id, first.version + 1, rename("new"))
        .await
        .unwrap();
    assert_eq!(renamed.item_id, first.item_id);
    let (_, file) = bob
        .download_attachment(&team, "new", &att.blob_id)
        .await
        .unwrap();
    assert_eq!(file.as_slice(), b"file");
    assert_eq!(bob.item_history(&team, "new").await.unwrap().len(), 3);
    assert!(matches!(
        bob.get_item(&team, "old").await,
        Err(Error::NotFound(_))
    ));

    alice.trash_item(&team, "new").await.unwrap();
    assert!(
        alice
            .update_rich_item(&team, &first.item_id, renamed.version + 1, rename("new"))
            .await
            .is_err()
    );
}

/// How many versions of `item_id` the host holds in Alice's and Bob's repos.
fn item_records(net: &MemoryNetwork, v: &VaultRef, item_id: &str) -> usize {
    let mut count = 0;
    for did in ["did:plc:alice", "did:plc:bob"] {
        net.tamper_quietly(v, did, |records| {
            count += records
                .values()
                .filter_map(|r| serde_json::from_value::<ItemRecord>(r.clone()).ok())
                .filter(|r| r.item_id == item_id)
                .count();
        });
    }
    count
}

#[tokio::test]
async fn an_item_saved_as_the_key_rotates_is_not_left_behind() {
    let net = MemoryNetwork::new();
    let (alice, bob, team) = team_with_bob(&net).await;
    let stale = bob.open_for_write(&team).await.unwrap();
    let aws = stale.item("aws").unwrap().record.item_id.clone();

    // Alice's rotation finishes after Bob synced and before he saves.
    assert_eq!(alice.rotate(&team).await.unwrap(), 2);
    let edit = with_password(&stale, &aws, "bobs-edit");
    let edited = bob.write_version(&stale, &aws, &edit).await.unwrap();
    let mut new = ItemPlaintext::new("new", ItemType::parse("#Login").unwrap());
    new.fields.insert("password".into(), "bobs-new".into());
    let added = bob.write_version(&stale, "new-item", &new).await.unwrap();

    // Bob's own client notices and saves both under the new key.
    assert_eq!((edited.epoch, added.epoch), (2, 2));
    for engine in [&alice, &bob] {
        let view = engine.open_vault(&team).await.unwrap();
        assert!(view.left_behind.is_empty() && view.conflicts.is_empty());
        for (name, password) in [("aws", "bobs-edit"), ("new", "bobs-new")] {
            let item = view.item(name).unwrap();
            assert_eq!(item.plaintext.fields["password"], password);
            assert_eq!(item.record.epoch, 2);
        }
    }
    // It is written again once, not on every sync.
    let records = item_records(&net, &team, &aws);
    alice.open_vault(&team).await.unwrap();
    bob.open_vault(&team).await.unwrap();
    assert_eq!(item_records(&net, &team, &aws), records);
}

#[tokio::test]
async fn the_authority_restores_an_item_whose_writer_never_came_back() {
    let net = MemoryNetwork::new();
    let (alice, bob, team) = team_with_bob(&net).await;
    let stale = bob.open_for_write(&team).await.unwrap();
    let aws = stale.latest[&stale.item("aws").unwrap().record.item_id].clone();
    alice.rotate(&team).await.unwrap();

    // Bob's client stops right after its writes reached the host.
    let edit = with_password(&stale, &aws.record.item_id, "bobs-edit");
    forge_item(
        &bob,
        &stale,
        &aws.record.item_id,
        2,
        Some(aws.record.digest()),
        &edit,
    )
    .await;
    let new = ItemPlaintext::new("new", ItemType::parse("#Login").unwrap());
    forge_item(&bob, &stale, "new-item", 1, None, &new).await;

    let view = alice.open_vault(&team).await.unwrap();
    let restored = view.item("aws").unwrap();
    assert_eq!(restored.plaintext.fields["password"], "bobs-edit");
    // Bob chose the content, so owner-only rules must not take it as Alice's.
    assert_eq!(restored.plaintext.origin.as_deref(), Some("did:plc:bob"));
    assert_eq!(view.item("new").unwrap().record.epoch, 2);
    let view = bob.open_vault(&team).await.unwrap();
    assert_eq!(
        view.item("aws").unwrap().plaintext.fields["password"],
        "bobs-edit"
    );
    assert!(view.conflicts.is_empty());

    // The next rotation has nothing left to restore.
    alice.rotate(&team).await.unwrap();
    let view = alice.open_vault(&team).await.unwrap();
    assert!(view.left_behind.is_empty());
    assert_eq!(
        view.item("aws").unwrap().plaintext.fields["password"],
        "bobs-edit"
    );
}

#[tokio::test]
async fn a_later_edit_is_not_undone_by_one_left_behind() {
    let net = MemoryNetwork::new();
    let (alice, bob, team) = team_with_bob(&net).await;
    let stale = bob.open_for_write(&team).await.unwrap();
    let aws = stale.item("aws").unwrap().record.clone();
    alice.rotate(&team).await.unwrap();
    alice.put_item(&team, login("aws", "newer")).await.unwrap();
    let edit = with_password(&stale, &aws.item_id, "bobs-edit");
    let lost = bob.write_version(&stale, &aws.item_id, &edit).await;
    assert!(is_conflict(&lost), "{lost:?}");

    let view = alice.open_vault(&team).await.unwrap();
    assert_eq!(
        view.item("aws").unwrap().plaintext.fields["password"],
        "newer"
    );
    let told = |v: &VaultView| v.warnings.iter().any(|w| w.contains("only in the item's"));
    assert!(told(&view), "{:?}", view.warnings);
    // Restoring it from history settles the matter.
    alice.restore_version(&team, "aws", 2).await.ok();
    alice
        .put_item(&team, login("aws", "bobs-edit"))
        .await
        .unwrap();
    assert!(!told(&alice.open_vault(&team).await.unwrap()));
}

#[tokio::test]
async fn someone_who_lost_write_access_cannot_leave_items_behind() {
    for removed in [true, false] {
        let net = MemoryNetwork::new();
        let (alice, bob, team) = team_with_bob(&net).await;
        alice
            .share(&team, "did:plc:bob", Role::Owner, None)
            .await
            .unwrap();
        let stale = bob.open_vault(&team).await.unwrap();
        let aws = stale.item("aws").unwrap().record.clone();
        if removed {
            alice.unshare(&team, "did:plc:bob").await.unwrap();
        } else {
            alice
                .share(&team, "did:plc:bob", Role::Writer, None)
                .await
                .unwrap();
        }

        // The host still takes Bob's writes under the key he kept.
        net.set_leaky(true);
        let edit = with_password(&stale, &aws.item_id, "forged");
        forge_item(
            &bob,
            &stale,
            &aws.item_id,
            aws.version + 1,
            Some(aws.digest()),
            &edit,
        )
        .await;
        // An owner's item, signed with the role he no longer has.
        let config = ItemPlaintext::new(".config", ItemType::internal(ItemType::CONFIG));
        forge_item(&bob, &stale, item::CONFIG_ITEM_ID, 1, None, &config).await;

        let view = alice.open_vault(&team).await.unwrap();
        assert!(view.config_item().is_none(), "removed: {removed}");
        let item = view.item("aws").unwrap();
        if removed {
            assert_eq!(item.plaintext.fields["password"], "root-pw");
        } else {
            // Still a writer, so the edit counts, but as a writer's.
            assert_eq!(item.plaintext.fields["password"], "forged");
            assert_eq!(item.plaintext.origin.as_deref(), Some("did:plc:bob"));
        }
    }
}

#[tokio::test]
async fn a_host_that_hides_an_item_cannot_make_a_rotation_drop_it() {
    let net = MemoryNetwork::new();
    let (alice, bob, team) = team_with_bob(&net).await;
    bob.open_vault(&team).await.unwrap();
    let id = alice
        .open_vault(&team)
        .await
        .unwrap()
        .item("aws")
        .unwrap()
        .record
        .item_id
        .clone();
    net.tamper(&team, "did:plc:alice", |records| {
        records.retain(|_, r| {
            serde_json::from_value::<ItemRecord>(r.clone()).map_or(true, |r| r.item_id != id)
        });
    });

    for _ in 0..2 {
        let view = alice.open_vault(&team).await.unwrap();
        assert!(view.item("aws").is_ok());
        assert!(
            view.warnings
                .iter()
                .any(|w| w.contains("no longer returns item")),
            "{:?}",
            view.warnings
        );
    }
    alice.rotate(&team).await.unwrap();
    for engine in [&alice, &bob] {
        let view = engine.open_vault(&team).await.unwrap();
        assert_eq!(
            view.item("aws").unwrap().plaintext.fields["password"],
            "root-pw"
        );
    }
}

#[tokio::test]
async fn compaction_does_not_bring_back_an_item_another_member_still_holds() {
    let net = MemoryNetwork::new();
    let (alice, bob, team) = team_with_bob(&net).await;
    bob.put_item(&team, login("shared", "old-secret"))
        .await
        .unwrap();
    alice.delete_item(&team, "shared").await.unwrap();
    alice.compact_vault(&team, 0).await.unwrap();
    alice.rotate(&team).await.unwrap();
    alice.compact_vault(&team, 0).await.unwrap();
    for engine in [&alice, &bob] {
        let view = engine.open_vault(&team).await.unwrap();
        assert!(view.item("shared").is_err());
        assert!(
            !view.warnings.iter().any(|w| w.contains("missing")),
            "{:?}",
            view.warnings
        );
    }
}

#[tokio::test]
async fn a_rotation_does_not_settle_a_conflict_unseen() {
    let net = MemoryNetwork::new();
    let (alice, bob, team) = team_with_bob(&net).await;
    let alice_view = alice.open_for_write(&team).await.unwrap();
    let bob_view = bob.open_for_write(&team).await.unwrap();
    let id = alice_view.item("aws").unwrap().record.item_id.clone();
    for (engine, view, password) in [(&alice, &alice_view, "alices"), (&bob, &bob_view, "bobs")] {
        engine
            .write_version(view, &id, &with_password(view, &id, password))
            .await
            .unwrap();
    }
    assert_eq!(
        alice.open_vault(&team).await.unwrap().conflicts[&id].len(),
        1
    );

    // It stays open through two rotations, with both branches to pick from.
    for _ in 0..2 {
        alice.rotate(&team).await.unwrap();
        let view = alice.open_vault(&team).await.unwrap();
        let mut both: Vec<_> = std::iter::once(&view.latest[&id])
            .chain(&view.conflicts[&id])
            .map(|v| v.plaintext.fields["password"].as_str())
            .collect();
        both.sort_unstable();
        assert_eq!(both, ["alices", "bobs"]);
    }
    let branch = alice.open_vault(&team).await.unwrap().conflicts[&id][0].clone();
    alice
        .resolve_conflict_with_branch(&team, &id, branch.record.digest())
        .await
        .unwrap();
    for engine in [&alice, &bob] {
        let view = engine.open_vault(&team).await.unwrap();
        assert!(view.conflicts.is_empty());
        assert_eq!(view.latest[&id].plaintext.fields, branch.plaintext.fields);
    }
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one scenario, read top to bottom
async fn a_passkey_import_sorts_into_vaults_and_never_overwrites() {
    use super::{PasskeyImportOutcome, PasskeyPlacement};
    use crate::passkey::{PasskeyCreateRequest, PasskeyCredential, create_credential};

    fn passkey(rp: &str) -> PasskeyCredential {
        let request = PasskeyCreateRequest::new(
            rp,
            format!("https://{rp}"),
            Bytes(vec![1, 2, 3]),
            "alice",
            Bytes(b"webauthn-create-challenge-32bytes!".to_vec()),
        );
        create_credential(&request, 1_700_000_000)
            .unwrap()
            .credential
            .clone()
    }
    fn place(vault: &VaultRef, credential: &PasskeyCredential) -> PasskeyPlacement {
        PasskeyPlacement {
            vault: vault.clone(),
            credential: credential.clone(),
        }
    }

    let net = MemoryNetwork::new();
    let (alice, _) = account(&net, "did:plc:alice").await;
    let (bob, _) = account(&net, "did:plc:bob").await;
    let home = personal("did:plc:alice");
    let work = alice
        .create_vault("Work", SpacePolicy::Members, None)
        .await
        .unwrap();
    let forbidden = bob
        .create_vault("Private", SpacePolicy::Members, None)
        .await
        .unwrap();

    // Two accounts of one site get names of their own.
    let first = passkey("one.example.com");
    let second = passkey("one.example.com");
    let third = passkey("two.example.com");
    let outcomes = alice
        .import_passkeys(&[
            place(&work, &first),
            place(&forbidden, &third),
            place(&home, &third),
            place(&work, &second),
            place(&home, &first),
        ])
        .await
        .unwrap();
    let PasskeyImportOutcome::Saved { item_name } = &outcomes[3] else {
        panic!("{outcomes:?}");
    };
    assert_ne!(item_name, "one.example.com (alice)");
    assert!(
        matches!(&outcomes[0], PasskeyImportOutcome::Saved { item_name }
        if item_name == "one.example.com (alice)")
    );
    // One vault that can't be written to stops nothing else, not even the
    // same passkey going elsewhere.
    assert!(matches!(outcomes[1], PasskeyImportOutcome::NotSaved(_)));
    assert!(matches!(outcomes[2], PasskeyImportOutcome::Saved { .. }));
    // The second copy of one passkey is not written again.
    assert!(matches!(&outcomes[4], PasskeyImportOutcome::Stored(s)
        if s.same && s.vault_name == "Work"));
    let in_work = alice.list_passkeys(Some(&work), false).await.unwrap();
    assert_eq!(in_work.len(), 2);
    assert!(
        in_work
            .iter()
            .all(|p| p.credential.created_at == 1_700_000_000)
    );

    // Running it again only adds what is missing, and a passkey that borrows
    // a stored credential id replaces nothing.
    let fourth = passkey("three.example.com");
    let mut hostile = passkey("evil.example.com");
    hostile.credential_id = first.credential_id.clone();
    let again = alice
        .import_passkeys(&[
            place(&home, &second),
            place(&home, &hostile),
            place(&home, &fourth),
        ])
        .await
        .unwrap();
    assert!(matches!(&again[0], PasskeyImportOutcome::Stored(s) if s.same));
    assert!(matches!(&again[1], PasskeyImportOutcome::Stored(s) if !s.same));
    assert!(matches!(again[2], PasskeyImportOutcome::Saved { .. }));
    let found = alice
        .find_stored_passkeys(&[&fourth, &hostile, &passkey("new.example.com")], false)
        .await
        .unwrap();
    assert!(found[0].as_ref().unwrap().same);
    assert!(!found[1].as_ref().unwrap().same);
    assert!(found[2].is_none());

    // A host that stops part-way: nothing is reported as saved, and the same
    // import completes later.
    let fifth = passkey("four.example.com");
    net.set_refused_collection(nsid::ITEM, true);
    let stopped = alice
        .import_passkeys(&[place(&home, &fifth)])
        .await
        .unwrap();
    assert!(matches!(stopped[0], PasskeyImportOutcome::NotSaved(_)));
    net.set_refused_collection(nsid::ITEM, false);
    let resumed = alice
        .import_passkeys(&[place(&home, &fifth)])
        .await
        .unwrap();
    assert!(matches!(resumed[0], PasskeyImportOutcome::Saved { .. }));

    // One in the trash is not one Dern can sign in with.
    alice
        .trash_item(&home, "four.example.com (alice)")
        .await
        .unwrap();
    let restored = alice
        .import_passkeys(&[place(&work, &fifth)])
        .await
        .unwrap();
    assert!(matches!(restored[0], PasskeyImportOutcome::Saved { .. }));
}
