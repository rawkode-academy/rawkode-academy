//! Keyring wire/AAD decoding and Turso application-layer column AEAD
//! (`dern/v2/turso-col`) round-trip & tamper verification.
#![no_main]

use dern_core::crypto::SymmetricKey;
use dern_core::encoding::unb64;
use dern_store::{
    DeviceKeyProtector, KeyProtector, PassphraseProtector, derive_column_key, open_column_blob,
    open_keyring_bytes, seal_column_blob,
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

    match mode % 4 {
        0 => {
            // Arbitrary sealed column blobs must never panic and must fail auth.
            let table = if mode & 4 == 0 {
                "snapshots"
            } else {
                "rotation_plans"
            };
            let row_key = String::from_utf8_lossy(&rest[..rest.len().min(64)]);
            let _ = open_column_blob(&col_key, table, &row_key, 2, rest);
        }
        1 => {
            // Round-trip + AAD binding + bitflip tamper checks for column AEAD.
            let table = match mode % 8 {
                1 => "snapshots",
                5 => "accounts",
                _ => "rotation_plans",
            };
            let row_key = "at:space/did:plc:aaaaaaaaaaaaaaaaaaaaaaaa/academy.rawkode.dern.vault/v";
            let sealed = seal_column_blob(&col_key, table, row_key, 2, rest);
            let opened = open_column_blob(&col_key, table, row_key, 2, &sealed).unwrap();
            assert_eq!(opened.as_slice(), rest);

            // Wrong key, table, row_key, or schema_version must reject.
            assert!(open_column_blob(&wrong_col_key, table, row_key, 2, &sealed).is_err());
            assert!(open_column_blob(&col_key, "other_table", row_key, 2, &sealed).is_err());
            assert!(open_column_blob(&col_key, table, "other-row", 2, &sealed).is_err());
            assert!(open_column_blob(&col_key, table, row_key, 1, &sealed).is_err());

            // Bitflipping any byte in nonce or ciphertext/tag must reject.
            if !sealed.is_empty() {
                let mut tampered = sealed;
                let idx = usize::from(mode) % tampered.len();
                tampered[idx] ^= 0x01;
                assert!(open_column_blob(&col_key, table, row_key, 2, &tampered).is_err());
            }
        }
        2 => {
            // Keyring wire/AAD decode & round-trip with DeviceKeyProtector.
            let prot = DeviceKeyProtector::new([0x11; 32]);
            let _ = open_keyring_bytes(rest, &prot);
            let sealed = prot.seal(rest).unwrap();
            let opened = prot.open(&sealed).unwrap();
            assert_eq!(opened.as_slice(), rest);
            assert!(prot.open_version(1, &sealed).is_err());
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
