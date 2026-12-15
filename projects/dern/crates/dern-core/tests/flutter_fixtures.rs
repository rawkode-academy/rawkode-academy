//! Values the Flutter app wrote in Dart, captured once before the Dart code
//! is deleted, so the Rust that replaces it keeps reading what users hold:
//!
//! - `fixtures/flutter-shamir.json`: shares split by `ShamirSharing` in
//!   `apps/flutter/lib/security/shamir.dart`;
//! - `fixtures/flutter-ssh-mldsa44-ed25519.json`: keys from the Dart
//!   `ssh-mldsa44-ed25519` generator in `apps/flutter/lib/security/generator.dart`.
//!
//! `fixtures/rust-shamir.json` goes the other way: shares split by
//! `dern_core::shamir::split_secret`, which `apps/flutter/test/rust_shamir_fixture_test.dart`
//! combines in Dart, and which this file pins.

use dern_core::generate::{SshKeypairCheck, check_ssh_keypair};
use dern_core::shamir::{ShamirShare, combine_shares};
use serde::Deserialize;
use ssh_key::{Algorithm, HashAlg, PrivateKey, PublicKey};

#[derive(Deserialize)]
struct SplitFixture {
    secret: String,
    threshold: u8,
    total: u8,
    shares: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SshFixture {
    comment: String,
    private_key_pem: String,
    public_key: String,
    fingerprint: String,
}

fn splits(json: &str) -> Vec<SplitFixture> {
    serde_json::from_str(json).unwrap()
}

/// Every `size`-element subset of `0..n` (`n <= 16`).
fn subsets(n: usize, size: usize) -> Vec<Vec<usize>> {
    (0u32..1 << n)
        .filter(|mask| mask.count_ones() as usize == size)
        .map(|mask| (0..n).filter(|i| mask & (1 << i) != 0).collect())
        .collect()
}

/// Combines every threshold subset when there are few, else a rotation
/// through all the shares, and checks that one share fewer is refused.
fn check_split(split: &SplitFixture) {
    let shares: Vec<ShamirShare> = split
        .shares
        .iter()
        .map(|s| ShamirShare::decode(s).unwrap())
        .collect();
    let n = usize::from(split.total);
    let m = usize::from(split.threshold);
    assert_eq!(shares.len(), n);
    assert!(shares.iter().all(|s| s.threshold == split.threshold));

    let mut chosen = subsets(n, m);
    if chosen.len() > 64 {
        chosen = (0..n)
            .map(|start| (0..m).map(|i| (start + i) % n).collect())
            .collect();
    }
    for subset in chosen {
        let picked: Vec<ShamirShare> = subset.iter().map(|&i| shares[i].clone()).collect();
        let recovered = combine_shares(&picked).unwrap();
        assert_eq!(
            recovered.as_slice(),
            split.secret.as_bytes(),
            "subset {subset:?}"
        );
        assert!(combine_shares(&picked[..m - 1]).is_err());
    }
    // Every share at once: the extra shares must lie on the same polynomial.
    assert_eq!(
        combine_shares(&shares).unwrap().as_slice(),
        split.secret.as_bytes()
    );
}

#[test]
fn shares_split_in_dart_combine_in_rust() {
    let fixtures = splits(include_str!("fixtures/flutter-shamir.json"));
    assert_eq!(fixtures.len(), 5);
    for split in &fixtures {
        check_split(split);
    }
}

#[test]
fn shares_split_in_rust_still_combine() {
    let fixtures = splits(include_str!("fixtures/rust-shamir.json"));
    assert_eq!(fixtures.len(), 3);
    for split in &fixtures {
        check_split(split);
    }
}

#[test]
fn a_tampered_dart_share_is_refused() {
    let split = &splits(include_str!("fixtures/flutter-shamir.json"))[1];
    let mut share = ShamirShare::decode(&split.shares[0]).unwrap();
    share.data.0[0] ^= 1;
    assert!(share.verify().is_err());
    assert!(ShamirShare::decode(&share.encode()).is_err());

    // A share whose digest is recomputed still fails the commitment.
    let mut forged = ShamirShare::decode(&split.shares[0]).unwrap();
    forged.data.0[0] ^= 1;
    let others: Vec<ShamirShare> = split.shares[1..3]
        .iter()
        .map(|s| ShamirShare::decode(s).unwrap())
        .collect();
    let mut set = vec![forged];
    set.extend(others);
    assert!(combine_shares(&set).is_err());
}

#[test]
fn dart_and_rust_shares_never_combine_together() {
    let dart = &splits(include_str!("fixtures/flutter-shamir.json"))[0];
    let rust = &splits(include_str!("fixtures/rust-shamir.json"))[0];
    // Same secret, same 2-of-3 parameters, two splits in two formats.
    assert_eq!(dart.secret, rust.secret);
    let mixed = [
        ShamirShare::decode(&dart.shares[0]).unwrap(),
        ShamirShare::decode(&rust.shares[1]).unwrap(),
    ];
    assert!(combine_shares(&mixed).is_err());
}

/// The public key line Flutter wrote into `#SshKey` items has the format the
/// agent reads and Rust now generates: `ssh-mldsa44-ed25519`, a 1344-byte key
/// (`ML-DSA-44` then `Ed25519`), the `SHA256:` fingerprint of the blob. It
/// parses and re-encodes byte for byte.
#[test]
fn dart_ssh_mldsa44_ed25519_public_keys_round_trip() {
    let fixtures: Vec<SshFixture> =
        serde_json::from_str(include_str!("fixtures/flutter-ssh-mldsa44-ed25519.json")).unwrap();
    assert_eq!(fixtures.len(), 2);
    for key in &fixtures {
        let public = PublicKey::from_openssh(&key.public_key).unwrap();
        assert_eq!(public.algorithm(), Algorithm::MlDsa44Ed25519);
        assert_eq!(public.comment().as_str_lossy(), key.comment);
        assert_eq!(public.to_openssh().unwrap(), key.public_key);
        assert_eq!(
            public.fingerprint(HashAlg::Sha256).to_string(),
            key.fingerprint
        );
    }
}

/// The Dart generator never made a keypair: it wrote random bytes as the
/// public key and as the seeds, and a 96-byte private string where the
/// format has the two 32-byte seeds. Such a private key does not parse, so
/// no client can sign with it; the Rust generator replaces it, and the
/// user has to generate a new key.
#[test]
fn dart_ssh_mldsa44_ed25519_private_keys_were_never_keypairs() {
    let fixtures: Vec<SshFixture> =
        serde_json::from_str(include_str!("fixtures/flutter-ssh-mldsa44-ed25519.json")).unwrap();
    for key in &fixtures {
        assert!(
            key.private_key_pem
                .starts_with("-----BEGIN OPENSSH PRIVATE KEY-----")
        );
        assert!(PrivateKey::from_openssh(key.private_key_pem.as_bytes()).is_err());
        // The check the item view runs flags every one of them.
        assert_eq!(
            check_ssh_keypair(&key.private_key_pem, Some(&key.public_key)),
            SshKeypairCheck::NotAKeypair
        );
    }
}
