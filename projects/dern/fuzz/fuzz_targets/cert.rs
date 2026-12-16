//! Certificate chain verification, duplicate-cert first-valid-wins resolution,
//! `RootRotationRecord` transitions, and `remembered` revocations.
#![no_main]

use std::collections::BTreeSet;
use std::sync::OnceLock;

use dern_core::cert::{self, AccountRecords, VerifiedAccount};
use dern_core::crypto::VerifyingKey;
use dern_core::encoding::Bytes;
use dern_core::keys::{AccountKeys, DeviceId, DeviceKeys, DeviceKind};
use dern_core::records::{DeviceRecord, RevocationRecord, RootRecord, RootRotationRecord};
use libfuzzer_sys::fuzz_target;

const DID: &str = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";

struct Fixture {
    account1: AccountKeys,
    account2: AccountKeys,
    attacker_account: AccountKeys,
    root1: RootRecord,
    root2: RootRecord,
    rot1_to_2: RootRotationRecord,
    laptop: DeviceKeys,
    laptop_cert_r1: DeviceRecord,
    laptop_cert_r2: DeviceRecord,
    phone: DeviceKeys,
    phone_cert: DeviceRecord,
    tablet: DeviceKeys,
    tablet_cert: DeviceRecord,
    ci: DeviceKeys,
    ci_cert_r1: DeviceRecord,
    rev_laptop: RevocationRecord,
}

fn fixture() -> &'static Fixture {
    static F: OnceLock<Fixture> = OnceLock::new();
    F.get_or_init(|| {
        let account1 = AccountKeys::generate();
        let account2 = AccountKeys::generate();
        let attacker_account = AccountKeys::generate();
        let root1 = cert::sign_root(DID, &account1, 1);
        let root2 = cert::sign_root(DID, &account2, 10);
        let rot1_to_2 = cert::sign_root_rotation(DID, account1.root(), &account2, 1, 10);
        let laptop = DeviceKeys::generate();
        let laptop_cert_r1 = cert::certify_device(
            DID,
            account1.root(),
            &laptop.public(),
            "laptop",
            DeviceKind::Full,
            2,
        )
        .unwrap();
        let laptop_cert_r2 = cert::certify_device(
            DID,
            account2.root(),
            &laptop.public(),
            "laptop",
            DeviceKind::Full,
            11,
        )
        .unwrap();
        let r1_vk = account1.root().verifying_key();
        let phone = DeviceKeys::generate();
        let phone_cert =
            cert::vouch_for_device(DID, &r1_vk, &laptop, &phone.public(), "phone", DeviceKind::Full, 3)
                .unwrap();
        let tablet = DeviceKeys::generate();
        let tablet_cert =
            cert::vouch_for_device(DID, &r1_vk, &phone, &tablet.public(), "tablet", DeviceKind::Full, 4)
                .unwrap();
        let ci = DeviceKeys::generate();
        let ci_cert_r1 = cert::certify_device(
            DID,
            account1.root(),
            &ci.public(),
            "ci",
            DeviceKind::Machine,
            5,
        )
        .unwrap();
        let rev_laptop = cert::revoke_device(DID, account1.root(), &laptop.id(), 6);
        Fixture {
            account1,
            account2,
            attacker_account,
            root1,
            root2,
            rot1_to_2,
            laptop,
            laptop_cert_r1,
            laptop_cert_r2,
            phone,
            phone_cert,
            tablet,
            tablet_cert,
            ci,
            ci_cert_r1,
            rev_laptop,
        }
    })
}

fn flip(bytes: &mut Bytes, idx: usize) {
    if !bytes.0.is_empty() {
        let len = bytes.0.len();
        bytes.0[idx % len] ^= 0x01;
    }
}

fuzz_target!(|data: &[u8]| {
    let f = fixture();
    let Some((&flags, rest)) = data.split_first() else {
        return;
    };

    // 1. Arbitrary JSON AccountRecords against pinned root1.
    if let Ok(records) = serde_json::from_slice::<AccountRecords>(data) {
        let pin1 = f.account1.root().verifying_key();
        let remembered = BTreeSet::from([f.laptop.id()]);
        if let Ok(verified) = VerifiedAccount::verify(DID, &records, Some(&pin1), &remembered) {
            assert!(!verified.devices.contains_key(&f.laptop.id()));
            assert!(verified.revoked.contains(&f.laptop.id()));
            for (id, dev) in &verified.devices {
                assert!(!verified.revoked.contains(id));
                if let Some(iss) = &dev.issuer {
                    assert_ne!(iss, id);
                    assert_eq!(verified.devices[iss].kind, DeviceKind::Full);
                }
            }
        }
    }

    // 2. Structured mutations of certs, revocations, root rotations, and pins.
    let mut records = AccountRecords {
        root: Some(if flags & 1 == 0 {
            f.root1.clone()
        } else {
            f.root2.clone()
        }),
        devices: vec![
            f.laptop_cert_r1.clone(),
            f.phone_cert.clone(),
            f.tablet_cert.clone(),
            f.ci_cert_r1.clone(),
        ],
        revocations: vec![],
        root_rotations: if flags & 1 == 0 {
            vec![]
        } else {
            vec![f.rot1_to_2.clone()]
        },
    };
    if flags & 1 != 0 {
        records.devices.insert(0, f.laptop_cert_r2.clone());
    }

    let pinned: Option<VerifyingKey> = match (flags >> 1) & 0b11 {
        0 => None,
        1 => Some(f.account1.root().verifying_key()),
        2 => Some(f.account2.root().verifying_key()),
        _ => Some(f.attacker_account.root().verifying_key()),
    };

    let mut remembered = BTreeSet::new();
    for chunk in rest.chunks(3) {
        let op = chunk[0];
        let arg1 = *chunk.get(1).unwrap_or(&0);
        let arg2 = *chunk.get(2).unwrap_or(&0);
        match op % 11 {
            0 => {
                if !records.devices.is_empty() {
                    let i = usize::from(arg1) % records.devices.len();
                    let j = usize::from(arg2) % records.devices.len();
                    records.devices.swap(i, j);
                }
            }
            1 => {
                if !records.devices.is_empty() {
                    let i = usize::from(arg1) % records.devices.len();
                    records.devices.remove(i);
                }
            }
            2 => {
                if !records.devices.is_empty() {
                    let i = usize::from(arg1) % records.devices.len();
                    let mut dup = records.devices[i].clone();
                    if arg2 & 1 == 0 {
                        dup.kind = DeviceKind::Machine;
                    } else {
                        flip(&mut dup.sig, usize::from(arg2));
                    }
                    records.devices.insert(0, dup);
                }
            }
            3 => records.revocations.push(f.rev_laptop.clone()),
            4 => {
                let ids = [f.laptop.id(), f.phone.id(), f.tablet.id(), f.ci.id()];
                remembered.insert(ids[usize::from(arg1) % ids.len()].clone());
            }
            5 => {
                if let Some(rot) = records.root_rotations.get_mut(0) {
                    flip(&mut rot.sig, usize::from(arg1));
                }
            }
            6 => {
                let forged =
                    cert::sign_root_rotation(DID, f.attacker_account.root(), &f.account2, 1, 20);
                records.root_rotations.push(forged);
            }
            7 => {
                if let Some(r) = &mut records.root {
                    flip(&mut r.sig, usize::from(arg1));
                }
            }
            8 => {
                let fake_machine_child = cert::vouch_for_device(
                    DID,
                    &f.account1.root().verifying_key(),
                    &f.ci,
                    &DeviceKeys::generate().public(),
                    "bad",
                    DeviceKind::Full,
                    9,
                )
                .unwrap();
                records.devices.push(fake_machine_child);
            }
            9 => {
                if !records.devices.is_empty() {
                    let i = usize::from(arg1) % records.devices.len();
                    records.devices[i].issuer = Some(records.devices[i].device_id.clone());
                }
            }
            _ => {
                if !records.revocations.is_empty() {
                    let i = usize::from(arg1) % records.revocations.len();
                    flip(&mut records.revocations[i].sig, usize::from(arg2));
                }
            }
        }
    }

    if let Ok(verified) = VerifiedAccount::verify(DID, &records, pinned.as_ref(), &remembered) {
        // Remembered revocations always remain excluded.
        for rem in &remembered {
            assert!(!verified.devices.contains_key(rem));
            assert!(verified.revoked.contains(rem));
        }
        // Every accepted device is unrevoked and any parent issuer is an
        // unrevoked Full device distinct from the child.
        for (id, dev) in &verified.devices {
            assert!(!verified.revoked.contains(id));
            if let Some(iss) = &dev.issuer {
                assert_ne!(iss, id);
                let parent = verified.devices.get(iss).expect("issuer must be active");
                assert_eq!(parent.kind, DeviceKind::Full);
            }
        }
        // Attacker root key can never verify when pinned to an honest key.
        if pinned.is_some() {
            assert_ne!(verified.root, f.attacker_account.root().verifying_key());
        }
    }

    // 3. Offline verify_chain invariants on mutated chain + leaf.
    if let Some(root) = &records.root
        && let Some((leaf, chain)) = records.devices.split_last()
        && let Ok(v) = cert::verify_chain(DID, root, chain, leaf)
    {
        assert_eq!(v.name, leaf.name);
        assert_eq!(v.kind, leaf.kind);
        assert_eq!(v.public.id, leaf.device_id);
        let _: &DeviceId = &v.public.id;
    }
});
