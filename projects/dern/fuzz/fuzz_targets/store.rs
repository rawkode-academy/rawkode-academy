//! Keyring wire/AAD decoding and Turso application-layer column AEAD
//! (`dern/v2/turso-col`) round-trip & tamper verification.
#![no_main]

use dern_core::crypto::SymmetricKey;
use dern_core::device::DeviceState;
use dern_core::encoding::unb64;
use dern_store::{
    AccountProfile, DeviceKeyProtector, KeyProtector, KeyringContents, PassphraseProtector,
    derive_column_key, open_column_blob, open_keyring_bytes, seal_column_blob,
};
use libfuzzer_sys::fuzz_target;

fn cheap_argon2_wire(raw: &[u8]) -> bool {
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(raw) else {
        return true;
    };
    let Some(sealed_b64) = v.get("sealed").and_then(|x| x.as_str()) else {
        return true;
    };
    let Ok(sealed_bytes) = unb64(sealed_b64) else {
        return true;
    };
    let Ok(env) = serde_json::from_slice::<serde_json::Value>(&sealed_bytes) else {
        return true;
    };
    let m_ok = env
        .get("m_cost")
        .and_then(|x| x.as_u64())
        .is_none_or(|m| m <= 16 * 1024);
    let t_ok = env
        .get("t_cost")
        .and_then(|x| x.as_u64())
        .is_none_or(|t| t <= 1);
    m_ok && t_ok
}

fuzz_target!(|data: &[u8]| {
    let Some((&mode, rest)) = data.split_first() else {
        return;
    };

    let db_key = SymmetricKey::from_bytes([0xA5; 32]);
    let col_key = derive_column_key(&db_key);
    let wrong_col_key = derive_column_key(&SymmetricKey::from_bytes([0x5A; 32]));

    match mode % 5 {
        0 => {
            // Arbitrary sealed column blobs must never panic and must fail auth.
            let table = match (mode >> 3) % 7 {
                0 => "snapshots",
                1 => "rotation_plans",
                2 => "item_index",
                3 => "write_outbox",
                4 => "sync_cursors",
                5 => "generator_history",
                _ => "travel_state",
            };
            let schema_ver = match mode & 6 {
                0 => 4,
                2 => 3,
                _ => 2,
            };
            let row_key = String::from_utf8_lossy(&rest[..rest.len().min(64)]);
            let _ = open_column_blob(&col_key, table, &row_key, schema_ver, rest);
        }
        1 => {
            // Round-trip + AAD binding + bitflip tamper checks for column AEAD across v2/v3/v4 tables.
            let table = match mode % 8 {
                0 => "snapshots",
                1 => "accounts",
                2 => "rotation_plans",
                3 => "item_index",
                4 => "write_outbox",
                5 => "sync_cursors",
                6 => "generator_history",
                _ => "travel_state",
            };
            let schema_ver = 4;
            let row_key = "at:space/did:plc:aaaaaaaaaaaaaaaaaaaaaaaa/academy.rawkode.dern.vault/v";
            let sealed = seal_column_blob(&col_key, table, row_key, schema_ver, rest);
            let opened = open_column_blob(&col_key, table, row_key, schema_ver, &sealed).unwrap();
            assert_eq!(opened.as_slice(), rest);

            // Wrong key, table, row_key, or schema_version must reject.
            assert!(open_column_blob(&wrong_col_key, table, row_key, schema_ver, &sealed).is_err());
            assert!(
                open_column_blob(&col_key, "other_table", row_key, schema_ver, &sealed).is_err()
            );
            assert!(open_column_blob(&col_key, table, "other-row", schema_ver, &sealed).is_err());
            assert!(open_column_blob(&col_key, table, row_key, 3, &sealed).is_err());
            assert!(open_column_blob(&col_key, table, row_key, 2, &sealed).is_err());
            assert!(open_column_blob(&col_key, table, row_key, 1, &sealed).is_err());

            // Bitflipping any byte in nonce or ciphertext/tag must reject.
            if !sealed.is_empty() {
                let mut tampered = sealed;
                let idx = usize::from(mode) % tampered.len();
                tampered[idx] ^= 0x01;
                assert!(open_column_blob(&col_key, table, row_key, schema_ver, &tampered).is_err());
            }
        }
        2 => {
            // Keyring wire/AAD decode & round-trip with DeviceKeyProtector (v3 rejects v1/v2 downgrade).
            let prot = DeviceKeyProtector::new([0x11; 32]);
            let _ = open_keyring_bytes(rest, &prot);
            let sealed = prot.seal(rest).unwrap();
            let opened = prot.open(&sealed).unwrap();
            assert_eq!(opened.as_slice(), rest);
            assert!(prot.open_version(1, &sealed).is_err());
            assert!(prot.open_version(2, &sealed).is_err());
        }
        3 => {
            // Multi-account AccountProfile add/switch/remove invariants.
            let mut contents = KeyringContents::fresh();
            if let Ok(s) = std::str::from_utf8(rest) {
                let mut parts = s.split('\n');
                let label = parts.next().unwrap_or("");
                let did = parts.next().unwrap_or("");
                let profile = AccountProfile::new(label, did, None, DeviceState::Fresh, None);
                if contents.add_profile(profile).is_ok() {
                    assert!(contents.active_profile().is_some());
                    assert_eq!(contents.active_did.as_deref(), Some(did));
                    contents.switch_profile(did).unwrap();
                    assert!(contents.remove_profile(did).is_some());
                    assert!(contents.profiles().is_empty());
                    assert_eq!(contents.active_did, None);
                }
            }
        }
        _ => {
            // Keyring wire/AAD decode with PassphraseProtector (bounded Argon2 cost).
            if cheap_argon2_wire(rest) {
                let prot = PassphraseProtector::new("fuzz-passphrase").unwrap();
                let _ = open_keyring_bytes(rest, &prot);
            }
        }
    }
});
