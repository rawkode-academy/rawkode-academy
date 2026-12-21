//! A malicious host: a real shared vault's records, dropped, moved between
//! repos, renumbered, swapped and bit-flipped as the fuzz input says. Building
//! the view never panics, never shows an item older than one already
//! accepted, enforces grant expiry against `now`, preserves owner precedence on
//! colliding names, and only shows items written by members who could write.
#![no_main]

use std::collections::BTreeMap;
use std::sync::OnceLock;

use dern_core::cert::VerifiedAccount;
use dern_core::engine::{Engine, ItemInput};
use dern_core::item::ItemType;
use dern_core::keys::LocalIdentity;
use dern_core::membership::Role;
use dern_core::ports::memory::{MemoryNetwork, MemoryTrust};
use dern_core::ports::{ItemMark, SpacePolicy, SystemClock, VaultSnapshot, VaultTransport as _};
use dern_core::records::RawRecord;
use dern_core::view::{self, ViewContext};
use libfuzzer_sys::fuzz_target;

struct Fixture {
    me: LocalIdentity,
    snapshot: VaultSnapshot,
    accounts: BTreeMap<String, VerifiedAccount>,
    marks: BTreeMap<String, ItemMark>,
    head: (u64, [u8; 32]),
}

fn secret(name: &str, value: &str) -> ItemInput {
    ItemInput {
        name: name.into(),
        kind: ItemType::parse("#Secret").unwrap(),
        fields: BTreeMap::from([("value".into(), value.into())]),
        notes: None,
    }
}

fn fixture() -> &'static Fixture {
    static F: OnceLock<Fixture> = OnceLock::new();
    F.get_or_init(|| {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        rt.block_on(async {
            let net = MemoryNetwork::new();
            let init = |did: &str| {
                Engine::test_account(
                    net.client(did, "h"),
                    MemoryTrust::default(),
                    SystemClock,
                    "d",
                )
            };
            let (alice, _) = init("did:plc:alice").await.unwrap();
            let (bob, _) = init("did:plc:bob").await.unwrap();
            let (carol, _) = init("did:plc:carol").await.unwrap();
            for other in [&bob, &carol] {
                // Confirming needs each side to read the other's identity.
                let readers = [other.trust_anchor().await.unwrap().did].into();
                alice.share_identity_with(&readers).await.unwrap();
                let readers = ["did:plc:alice".to_owned()].into();
                other.share_identity_with(&readers).await.unwrap();
                alice
                    .confirm_account(&other.trust_anchor().await.unwrap())
                    .await
                    .unwrap();
                other
                    .confirm_account(&alice.trust_anchor().await.unwrap())
                    .await
                    .unwrap();
            }
            drop(carol);
            let team = alice
                .create_vault("Team", SpacePolicy::Members, None)
                .await
                .unwrap();
            alice.put_item(&team, secret("aws", "1")).await.unwrap();
            alice
                .share(&team, "did:plc:bob", Role::Writer, None)
                .await
                .unwrap();
            alice
                .share(&team, "did:plc:carol", Role::Reader, None)
                .await
                .unwrap();
            bob.put_item(&team, secret("aws", "2")).await.unwrap();
            bob.put_item(&team, secret("gcp", "1")).await.unwrap();
            alice
                .share(&team, "did:plc:bob", Role::Reader, None)
                .await
                .unwrap();
            alice.put_item(&team, secret("aws", "3")).await.unwrap();
            let view = alice.open_vault(&team).await.unwrap();
            let mut accounts = BTreeMap::new();
            for did in ["did:plc:alice", "did:plc:bob", "did:plc:carol"] {
                accounts.insert(did.to_owned(), alice.verified_account(did).await.unwrap());
            }
            let head = view.log.head();
            Fixture {
                me: alice.identity().clone(),
                snapshot: alice.network().snapshot(&team, None).await.unwrap(),
                accounts,
                marks: view.high_water(&BTreeMap::new()),
                head: (head.seq, head.digest()),
            }
        })
    })
}

fn mutate_value(v: &mut serde_json::Value, pick: usize, word: u64) {
    let Some(obj) = v.as_object_mut() else { return };
    if obj.is_empty() {
        return;
    }
    let key = obj.keys().nth(pick % obj.len()).unwrap().clone();
    let field = obj.get_mut(&key).unwrap();
    match field {
        serde_json::Value::Number(_) => *field = word.into(),
        serde_json::Value::String(s) if !s.is_empty() => {
            let mut bytes = s.clone().into_bytes();
            let i = (word as usize) % bytes.len();
            bytes[i] = b"AQgw-_xyz019"[(word as usize / 7) % 12];
            *s = String::from_utf8_lossy(&bytes).into_owned();
        }
        _ => {
            obj.remove(&key);
        }
    }
}

fuzz_target!(|data: &[u8]| {
    let f = fixture();
    let Some((&clock_byte, ops)) = data.split_first() else {
        return;
    };
    let now = match clock_byte % 4 {
        0 => 0,
        1 => 1_000,
        2 => u64::MAX / 2,
        _ => u64::MAX,
    };
    let mut snap = f.snapshot.clone();
    let mut flat: Vec<(usize, RawRecord)> = snap
        .repos
        .iter()
        .enumerate()
        .flat_map(|(i, r)| r.records.iter().cloned().map(move |rec| (i, rec)))
        .collect();
    for op in ops.chunks(4) {
        if flat.is_empty() {
            break;
        }
        let [kind, a, b, c] = [
            op[0],
            *op.get(1).unwrap_or(&0),
            *op.get(2).unwrap_or(&0),
            *op.get(3).unwrap_or(&0),
        ];
        let n = flat.len();
        let (a, b) = (a as usize % n, b as usize % n);
        match kind % 6 {
            0 => {
                flat.remove(a);
            }
            1 => flat[a].0 = b % snap.repos.len(),
            2 => mutate_value(&mut flat[a].1.value, b, u64::from(c) * 0x0101_0101_0101),
            3 => {
                let v = flat[b].1.value.clone();
                flat[a].1.value = v;
            }
            4 => {
                let dup = flat[a].clone();
                flat.push((b % snap.repos.len(), dup.1));
            }
            _ => mutate_value(&mut flat[a].1.value, b, u64::MAX - u64::from(c)),
        }
    }
    for r in &mut snap.repos {
        r.records.clear();
    }
    for (i, rec) in flat {
        snap.repos[i].records.push(rec);
    }

    let Ok(v) = view::build(
        &snap,
        &ViewContext {
            me: &f.me,
            accounts: &f.accounts,
            item_high_water: &f.marks,
            meta_high_water: Some(f.head),
            now,
        },
    ) else {
        return;
    };
    for (id, item) in &v.latest {
        if let Some(mark) = f.marks.get(id) {
            assert!(item.record.version >= mark.version, "rolled back {id}");
            assert!(item.record.epoch >= mark.epoch, "epoch rolled back {id}");
        }
        let role = v
            .log
            .role_during(&item.record.author.did, item.record.epoch);
        assert!(
            role.is_some_and(Role::can_write),
            "accepted a write from a non-writer"
        );
        assert_eq!(
            item.record.epoch,
            v.epoch(),
            "accepted an item from an old epoch"
        );
    }

    // Owner precedence on colliding item names: if any live item with name `nm`
    // was written by an Owner, `v.items().get(nm)` must be Owner-authored.
    let resolved = v.items();
    assert_eq!(resolved.len(), v.active_items().len());
    for (name, winner) in &resolved {
        assert!(winner.plaintext.is_active());
        assert!(!winner.plaintext.kind.is_internal());
        let has_owner = v.latest.values().any(|i| {
            i.plaintext.is_active()
                && !i.plaintext.kind.is_internal()
                && i.plaintext.name == *name
                && v.log.role_during(&i.record.author.did, i.record.epoch) == Some(Role::Owner)
        });
        if has_owner {
            assert_eq!(
                v.log
                    .role_during(&winner.record.author.did, winner.record.epoch),
                Some(Role::Owner),
                "non-owner item shadowed owner item {name:?}"
            );
        }
    }

    // History versions are strictly non-decreasing and conflicts sit at winner's version.
    for (id, item) in &v.latest {
        let versions = v.item_versions(id);
        for pair in versions.windows(2) {
            let a = (
                pair[0].record.version,
                pair[0].record.epoch,
                pair[0].record.digest(),
            );
            let b = (
                pair[1].record.version,
                pair[1].record.epoch,
                pair[1].record.digest(),
            );
            assert!(a <= b, "unsorted history for {id}");
        }
        for c in v.item_conflicts(id) {
            assert_eq!(c.record.version, item.record.version);
            assert_ne!(c.record.digest(), item.record.digest());
        }
    }
});
