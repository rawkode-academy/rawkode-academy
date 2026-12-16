//! A machine verifying and opening arbitrary/mutated bundles and SignedCrls:
//! never panics, enforces TrustAnchor, SignedCrl revocations, allowed_issuers,
//! ReplayGuard monotonicity, and env_policy.
#![no_main]

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use dern_core::bundle::{
    self, Bundle, IssueCrl, MachinePublic, ReplayGuard, SealBundle, SignedCrl, TrustAnchor,
};
use dern_core::cert;
use dern_core::encoding::Bytes;
use dern_core::env_policy;
use dern_core::keys::{AccountKeys, DeviceId, DeviceKeys, DeviceKind, LocalIdentity};
use dern_core::records::DeviceRecord;
use libfuzzer_sys::fuzz_target;

struct Fixture {
    issuer_dev: DeviceKeys,
    issuer_cert: DeviceRecord,
    vouched_dev: DeviceKeys,
    vouched_cert: DeviceRecord,
    machine: DeviceKeys,
    anchor: TrustAnchor,
    unknown_anchor: TrustAnchor,
    valid_bundle: Bundle,
    valid_crl: SignedCrl,
}

fn fixture() -> &'static Fixture {
    static F: OnceLock<Fixture> = OnceLock::new();
    F.get_or_init(|| {
        let account = AccountKeys::generate();
        let root = cert::sign_root("did:plc:alice", &account, 1);
        let issuer_dev = DeviceKeys::generate();
        let issuer_cert = cert::certify_device(
            "did:plc:alice",
            account.root(),
            &issuer_dev.public(),
            "laptop",
            DeviceKind::Full,
            2,
        )
        .unwrap();
        let vouched_dev = DeviceKeys::generate();
        let vouched_cert = cert::vouch_for_device(
            "did:plc:alice",
            &account.root().verifying_key(),
            &issuer_dev,
            &vouched_dev.public(),
            "phone",
            DeviceKind::Full,
            3,
        )
        .unwrap();
        let machine = DeviceKeys::generate();
        let anchor = TrustAnchor::for_root("did:plc:alice", root.root_key.as_slice());
        let unknown_anchor = TrustAnchor::for_root(
            "did:plc:alice",
            AccountKeys::generate().root().verifying_key().as_slice(),
        );
        let issuer_id = LocalIdentity {
            did: "did:plc:alice".into(),
            device: issuer_dev.clone(),
            kind: DeviceKind::Full,
            name: "laptop".into(),
            account: None,
        };
        let env = BTreeMap::from([("API_KEY".to_owned(), "secret-value".to_owned())]);
        let valid_bundle = bundle::seal(&SealBundle {
            vault: "at:space/did:plc:alice/academy.rawkode.dern.vault/prod",
            epoch: 2,
            env: &env,
            issuer: &issuer_id,
            issuer_root: &root,
            issuer_device: &issuer_cert,
            issuer_chain: &[],
            recipient: &MachinePublic::of(&machine),
            now: 1_000,
            ttl: 3_600,
        })
        .unwrap();
        let revoked = BTreeSet::from([vouched_dev.id()]);
        let valid_crl = bundle::issue_crl(&IssueCrl {
            issuer_did: "did:plc:alice",
            issuer_root: &root,
            revoked: &revoked,
            root: account.root(),
            now: 1_000,
            ttl: 3_600,
        })
        .unwrap();
        Fixture {
            issuer_dev,
            issuer_cert,
            vouched_dev,
            vouched_cert,
            machine,
            anchor,
            unknown_anchor,
            valid_bundle,
            valid_crl,
        }
    })
}

fn flip_bytes(bytes: &mut Bytes, idx: usize, mask: u8) {
    if !bytes.0.is_empty() {
        let len = bytes.0.len();
        bytes.0[idx % len] ^= mask.max(1);
    }
}

fuzz_target!(|data: &[u8]| {
    let f = fixture();
    let Some((&mode, rest)) = data.split_first() else {
        return;
    };

    // 1. Arbitrary JSON Bundle against unknown anchor and fixture anchor.
    if let Ok(b) = serde_json::from_slice::<Bundle>(data) {
        assert!(
            bundle::open(
                &b,
                &f.machine,
                &f.unknown_anchor,
                &ReplayGuard::default(),
                1_000
            )
            .is_err()
        );
        let _ = bundle::open_with_crl(
            &b,
            &f.machine,
            &f.anchor,
            &ReplayGuard::default(),
            Some(&f.valid_crl),
            None,
            1_000,
        );
    }

    // 2. Arbitrary JSON SignedCrl against fixture anchor.
    if let Ok(crl) = serde_json::from_slice::<SignedCrl>(data) {
        let _ = bundle::verify_crl(&crl, &f.anchor, 1_000);
    }

    // 3. Structured mutations of valid Bundle + SignedCrl + ReplayGuard + allowed_issuers.
    let mut b = f.valid_bundle.clone();
    let mut crl = f.valid_crl.clone();
    let mut guard = ReplayGuard::default();
    let mut now = 1_200u64;
    let mut use_crl = (mode & 1) != 0;
    let mut use_allowlist = (mode & 2) != 0;
    let mut allowlist = BTreeSet::from([f.issuer_dev.id()]);

    for chunk in rest.chunks(3) {
        let op = chunk[0];
        let arg1 = *chunk.get(1).unwrap_or(&0);
        let arg2 = *chunk.get(2).unwrap_or(&0);
        match op % 14 {
            0 => b.epoch = u64::from(arg1),
            1 => b.issued_at = 1_000u64.saturating_add(u64::from(arg1) * 10),
            2 => b.expires_at = b.issued_at.saturating_add(u64::from(arg1) * 60),
            3 => now = 900u64.saturating_add(u64::from(arg1) * 30),
            4 => flip_bytes(&mut b.sig, usize::from(arg1), arg2),
            5 => flip_bytes(&mut b.ct, usize::from(arg1), arg2),
            6 => flip_bytes(&mut b.enc, usize::from(arg1), arg2),
            7 => {
                b.issuer_device = f.vouched_cert.clone();
                b.issuer_chain = vec![f.issuer_cert.clone()];
            }
            8 => {
                if arg1 & 1 == 0 {
                    crl.revoked.insert(f.issuer_dev.id());
                } else {
                    crl.revoked.remove(&f.issuer_dev.id());
                }
            }
            9 => {
                crl.expires_at = crl.issued_at.saturating_add(u64::from(arg1) * 30);
            }
            10 => flip_bytes(&mut crl.sig, usize::from(arg1), arg2),
            11 => {
                guard.vault = Some(if arg1 & 1 == 0 {
                    b.vault.clone()
                } else {
                    "at:space/did:plc:alice/academy.rawkode.dern.vault/other".into()
                });
                guard.epoch = u64::from(arg2 % 5);
                guard.issued_at = 1_000u64.saturating_add(u64::from(arg1));
            }
            12 => {
                use_allowlist = true;
                if arg1 & 1 == 0 {
                    allowlist.clear();
                    allowlist.insert(DeviceId("other-dev".into()));
                } else {
                    allowlist.insert(f.vouched_dev.id());
                }
            }
            _ => {
                use_crl = (arg1 & 1) == 0;
                if arg2 & 1 == 0 {
                    // Re-sign the CRL with issuer_dev in the device-signed
                    // form, which machines must refuse.
                    crl.issuer_device = Some(f.issuer_cert.clone());
                    crl.issuer_chain = Vec::new();
                    crl.sig = f.issuer_dev.signer().sign(crl.transcript().as_bytes());
                }
            }
        }
    }

    let crl_opt = use_crl.then_some(&crl);
    let allowed_opt = use_allowlist.then_some(&allowlist);
    if let Ok((env, next_guard)) =
        bundle::open_with_crl(&b, &f.machine, &f.anchor, &guard, crl_opt, allowed_opt, now)
    {
        assert!(env_policy::validate_env(&env).is_ok());
        // The epoch floor binds while the bundle that set it could be live,
        // and the advance it allows is bounded; once it lapses, only a
        // strictly newer bundle is applied.
        if guard.epoch > 0 && b.issued_at <= guard.issued_at.saturating_add(bundle::MAX_TTL) {
            assert!(next_guard.epoch >= guard.epoch);
            assert!(next_guard.epoch - guard.epoch <= bundle::MAX_EPOCH_ADVANCE);
        } else if next_guard.epoch < guard.epoch {
            assert!(next_guard.issued_at > guard.issued_at);
        }
        if next_guard.epoch == guard.epoch {
            assert!(next_guard.issued_at >= guard.issued_at);
        }
        if let Some(c) = crl_opt {
            assert!(
                c.issuer_device.is_none(),
                "a device-signed crl was accepted"
            );
            assert!(!c.revoked.contains(&b.issuer_device.device_id));
            assert!(
                !b.issuer_chain
                    .iter()
                    .any(|r| c.revoked.contains(&r.device_id))
            );
            assert!(!c.revoked.contains(&b.recipient));
        }
        if let Some(allowed) = allowed_opt {
            assert!(allowed.contains(&b.issuer_device.device_id));
        }
    }
});
