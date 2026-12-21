//! Identity spaces as a hostile PDS serves them: `identity::check`,
//! `identity::writer_state` and `identity::is_empty` over a genuine chain of
//! three heads with records dropped, duplicated, reordered, bit-flipped or
//! replaced by arbitrary JSON, against every marker and pin.
#![no_main]

use std::collections::BTreeSet;
use std::sync::OnceLock;

use dern_core::cert::{self, AccountRecords};
use dern_core::crypto::VerifyingKey;
use dern_core::identity::{self, IdentityHead, Marker};
use dern_core::keys::{AccountKeys, DeviceKeys, DeviceKind};
use dern_core::nsid;
use dern_core::records::RawRecord;
use libfuzzer_sys::fuzz_target;

const DID: &str = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";

struct Fixture {
    account: AccountKeys,
    attacker: AccountKeys,
    phone: DeviceKeys,
    // Every record and head the owner ever wrote, in order.
    served: Vec<RawRecord>,
    // Marker of each head, from the first.
    markers: Vec<Marker>,
}

/// Head 1: root and laptop. Head 2: adds the phone, vouched by the laptop.
/// Head 3, signed by the laptop: revokes the phone.
fn fixture() -> &'static Fixture {
    static F: OnceLock<Fixture> = OnceLock::new();
    F.get_or_init(|| {
        let account = AccountKeys::generate();
        let attacker = AccountKeys::generate();
        let laptop = DeviceKeys::generate();
        let phone = DeviceKeys::generate();
        let root = cert::sign_root(DID, &account, 1);
        let laptop_cert = cert::certify_device(
            DID,
            account.root(),
            &laptop.public(),
            "laptop",
            DeviceKind::Full,
            2,
        )
        .unwrap();
        let phone_cert = cert::vouch_for_device(
            DID,
            &account.root().verifying_key(),
            &laptop,
            &phone.public(),
            "phone",
            DeviceKind::Full,
            3,
        )
        .unwrap();
        let revocation = cert::revoke_device(DID, account.root(), &phone.id(), 4);

        let mut records = AccountRecords {
            root: Some(root),
            devices: vec![laptop_cert],
            ..AccountRecords::default()
        };
        let mut served = Vec::new();
        let mut markers: Vec<Marker> = Vec::new();
        let mut publish = |records: &AccountRecords, served: &mut Vec<RawRecord>| {
            let head = identity::sign_head(
                DID,
                markers.last().copied(),
                records,
                &laptop.id(),
                laptop.signer(),
                5,
            );
            for raw in identity::raws(DID, records) {
                if !served.iter().any(|s: &RawRecord| s.rkey == raw.rkey) {
                    served.push(raw);
                }
            }
            served.push(head.raw());
            markers.push((head.seq, head.digest(DID)));
        };
        publish(&records, &mut served);
        records.devices.push(phone_cert);
        publish(&records, &mut served);
        records.revocations.push(revocation);
        publish(&records, &mut served);
        Fixture {
            account,
            attacker,
            phone,
            served,
            markers,
        }
    })
}

fn flip(value: &mut serde_json::Value, at: usize) {
    if let Some(obj) = value.as_object_mut() {
        let keys: Vec<String> = obj.keys().cloned().collect();
        if keys.is_empty() {
            return;
        }
        let key = &keys[at % keys.len()];
        if let Some(serde_json::Value::String(s)) = obj.get_mut(key)
            && !s.is_empty()
        {
            let mut bytes = s.clone().into_bytes();
            let i = at % bytes.len();
            bytes[i] = if bytes[i] == b'A' { b'B' } else { b'A' };
            *s = String::from_utf8_lossy(&bytes).into_owned();
        } else {
            obj.remove(key);
        }
    }
}

fuzz_target!(|data: &[u8]| {
    let f = fixture();
    let Some((&flags, rest)) = data.split_first() else {
        return;
    };
    let mut served = f.served.clone();
    let marker = match flags & 0b11 {
        0 => None,
        n => Some(f.markers[usize::from(n) - 1]),
    };
    let pinned: Option<VerifyingKey> = match (flags >> 2) & 0b11 {
        0 => None,
        3 => Some(f.attacker.root().verifying_key()),
        _ => Some(f.account.root().verifying_key()),
    };
    let remembered = if flags & 0x10 == 0 {
        BTreeSet::new()
    } else {
        BTreeSet::from([f.phone.id()])
    };

    // Arbitrary JSON as a record in any identity collection.
    let json_from = flags & 0x20 != 0;
    let (ops, json) = if json_from {
        let split = rest.len() / 2;
        (&rest[..split], &rest[split..])
    } else {
        (rest, &[][..])
    };
    if let Ok(value) = serde_json::from_slice::<serde_json::Value>(json) {
        let collections = [
            nsid::ROOT,
            nsid::ROOT_ROTATION,
            nsid::DEVICE,
            nsid::REVOCATION,
            nsid::IDENTITY_HEAD,
        ];
        let collection = collections[usize::from(flags >> 6) % collections.len()];
        let rkey = match value.get("seq").and_then(serde_json::Value::as_u64) {
            Some(seq) if collection == nsid::IDENTITY_HEAD => IdentityHead::rkey_for(seq),
            _ => "r00".to_owned(),
        };
        served.push(RawRecord {
            collection: collection.to_owned(),
            rkey,
            value,
        });
    }

    for chunk in ops.chunks(2) {
        if served.is_empty() {
            break;
        }
        let at = usize::from(*chunk.get(1).unwrap_or(&0));
        let i = at % served.len();
        match chunk[0] % 4 {
            0 => {
                served.remove(i);
            }
            1 => {
                let dup = served[i].clone();
                served.push(dup);
            }
            2 => {
                let j = (at / 7) % served.len();
                served.swap(i, j);
            }
            _ => flip(&mut served[i].value, at / 3),
        }
    }

    let _ = identity::is_empty(DID, &served);
    let _ = identity::writer_state(DID, &served, marker);
    let Ok(commit) = identity::check(DID, &served, marker, pinned.as_ref(), &remembered) else {
        return;
    };
    // A pinned account keeps its pin: nothing in the fixture rotates it.
    if let Some(pin) = &pinned {
        assert_eq!(&commit.account.root, pin);
    }
    // The marker only counts for a pinned account, and then never goes back
    // or moves to another head at its position.
    match (pinned.is_some(), commit.head, marker) {
        (false, head, _) => assert!(head.is_none()),
        (true, Some(head), Some(old)) => {
            assert!(head.0 >= old.0);
            if head.0 == old.0 {
                assert_eq!(head, old);
            }
        }
        (true, None, _) => panic!("a pinned account must leave a marker"),
        (true, Some(_), None) => {}
    }
    // Once the revocation is seen, or remembered, the phone never counts.
    if (marker == Some(f.markers[2]) && pinned.is_some()) || !remembered.is_empty() {
        assert!(!commit.account.devices.contains_key(&f.phone.id()));
    }
    // The newest head is signed by a full device that counts.
    assert!(
        commit
            .account
            .devices
            .values()
            .any(|d| d.kind == DeviceKind::Full)
    );
});
