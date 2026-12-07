//! Known-answer tests for the post-quantum primitives and the key derivations
//! built on them.
//!
//! Account keys are derived deterministically from a recovery kit through
//! ML-DSA-65 and X-Wing, both pre-1.0 crates pinned exactly in the workspace
//! `Cargo.toml`. If a dependency bump or a draft change alters seed expansion,
//! encapsulation or signing, every envelope and recovery kit could silently
//! stop opening. These tests pin the published vectors (NIST ACVP for ML-DSA,
//! draft-connolly-cfrg-xwing-kem-06 for X-Wing) and Dern's own derived values,
//! so such a change fails CI instead.
//!
//! Do not update an expected value here to make a bump pass: a mismatch means
//! existing user data is at risk and needs a migration plan.

use dern_core::crypto::{KemKey, MlDsaKey, Opener as _, Signer as _};
use dern_core::encoding::{hex, sha256};
use dern_core::recovery::RecoveryKit;
use ml_dsa::{ExpandedSigningKeyBytes, MlDsa65};
use serde::Deserialize;
use x_wing::Decapsulate as _;

fn unhex(s: &str) -> Vec<u8> {
    assert!(s.len().is_multiple_of(2), "odd-length hex");
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).expect("valid hex"))
        .collect()
}

fn digest(bytes: &[u8]) -> String {
    hex(&sha256(bytes))
}

#[derive(Deserialize)]
struct XWingVector {
    seed: String,
    eseed: String,
    ss: String,
    sk: String,
    pk: String,
    ct: String,
}

/// X-Wing draft-06 vectors, through Dern's `KemKey` for key generation and
/// decapsulation, and through the crate for deterministic encapsulation.
#[test]
fn x_wing_draft_06_vectors() {
    let vectors: Vec<XWingVector> =
        serde_json::from_str(include_str!("kat/x-wing-draft-06.json")).unwrap();
    assert_eq!(vectors.len(), 3);
    for v in vectors {
        // `KemKey` stores the 32-byte X-Wing seed, which is the draft's `sk`
        // and the first 32 bytes of the key-generation randomness.
        let sk: [u8; 32] = unhex(&v.sk).try_into().unwrap();
        assert_eq!(&unhex(&v.seed)[..32], sk.as_slice());
        let key = KemKey::from_secret(sk);
        assert_eq!(key.public_key().as_slice(), unhex(&v.pk).as_slice());

        let ek = x_wing::EncapsulationKey::try_from(unhex(&v.pk).as_slice()).unwrap();
        let eseed: [u8; 64] = unhex(&v.eseed).try_into().unwrap();
        let (ct, ss) = ek.encapsulate_deterministic(&eseed.into());
        assert_eq!(ct.as_slice(), unhex(&v.ct).as_slice());
        assert_eq!(ss.as_slice(), unhex(&v.ss).as_slice());

        let dk = x_wing::DecapsulationKey::from(sk);
        assert_eq!(
            dk.decapsulate_slice(&unhex(&v.ct)).unwrap().as_slice(),
            unhex(&v.ss).as_slice()
        );
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AcvpVectors {
    key_gen: Vec<AcvpKeyGen>,
    sig_gen: Vec<AcvpSigGen>,
}

#[derive(Deserialize)]
struct AcvpKeyGen {
    seed: String,
    pk: String,
    sk: String,
}

#[derive(Deserialize)]
struct AcvpSigGen {
    message: String,
    context: String,
    pk: String,
    sk: String,
    signature: String,
}

/// ML-DSA-65 key generation (through Dern's `MlDsaKey`) and external, pure,
/// deterministic signing (the mode `MlDsaKey::sign` uses) against NIST ACVP.
#[test]
#[allow(deprecated)] // `to_expanded`/`from_expanded` are how ACVP encodes `sk`.
fn ml_dsa_65_acvp_vectors() {
    let vectors: AcvpVectors =
        serde_json::from_str(include_str!("kat/ml-dsa-65-acvp.json")).unwrap();
    assert!(!vectors.key_gen.is_empty() && !vectors.sig_gen.is_empty());

    for v in vectors.key_gen {
        let seed: [u8; 32] = unhex(&v.seed).try_into().unwrap();
        let key = MlDsaKey::from_seed(&seed);
        assert_eq!(key.verifying_key().as_slice(), unhex(&v.pk).as_slice());
        let sk = ml_dsa::SigningKey::<MlDsa65>::from_seed(&seed.into());
        assert_eq!(
            sk.expanded_key().to_expanded().as_slice(),
            unhex(&v.sk).as_slice()
        );
    }

    for v in vectors.sig_gen {
        let enc = ExpandedSigningKeyBytes::<MlDsa65>::try_from(unhex(&v.sk).as_slice()).unwrap();
        let sk = ml_dsa::ExpandedSigningKey::<MlDsa65>::from_expanded(&enc);
        assert_eq!(
            sk.verifying_key().encode().as_slice(),
            unhex(&v.pk).as_slice()
        );
        let sig = sk
            .sign_deterministic(&unhex(&v.message), &unhex(&v.context))
            .unwrap();
        assert_eq!(sig.encode().as_slice(), unhex(&v.signature).as_slice());
    }
}

/// A fixed recovery kit must always derive the same account keys. If this
/// changes, every existing recovery kit stops opening its account.
#[test]
fn recovery_kit_derives_pinned_account_keys() {
    let kit = RecoveryKit::parse(
        "DERN-0001-0203-0405-0607-0809-0a0b-0c0d-0e0f-1011-1213-1415-1617-1819-1a1b-1c1d-1e1f",
    )
    .unwrap();
    let keys = kit.account_keys();
    assert_eq!(
        digest(keys.root().verifying_key().as_slice()),
        "ab667cd59941104b42d4dcbaa809629554005a9ebe573902b1a08b39af5b8b86"
    );
    assert_eq!(
        digest(keys.account().public_key().as_slice()),
        "d2b6cbe44e1062f8d930b2136a77c0c932b30f1157d94e73e85cafed23ad6110"
    );
    assert_eq!(
        digest(&keys.export()),
        "84b328c141f43d767266671b3ad482014bcd2a425cc2450b1b086f5d7cd9ea58"
    );
}

/// Dern signs with a fixed context, deterministically. A fixed seed and
/// message must give the same signature, and it must verify.
#[test]
fn dern_signature_is_pinned() {
    let key = MlDsaKey::from_seed(&[0x5a; 32]);
    let sig = key.sign(b"dern known-answer message");
    assert_eq!(
        digest(key.verifying_key().as_slice()),
        "3c0c693a14b7ad8fcc0272eacce507b514d865a06e8058087130f50ff43cc09b"
    );
    assert_eq!(
        digest(sig.as_slice()),
        "d428208412642d44e923f960622899b5cc8218bf14932839ad15afcddb491e81"
    );
    key.verifying_key()
        .verify("kat", b"dern known-answer message", &sig)
        .unwrap();
}
