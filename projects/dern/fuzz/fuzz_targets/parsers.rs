//! Every parser of untrusted text and wire envelopes: tickets, Keyring wire/AAD,
//! `LocalIdentity::from_secret_json`, `totp`, `env_policy`, `validate_module_path`,
//! `SecretKey::parse`, and all ATProto record types.
#![no_main]

use dern_core::audit_log::AuditEntry;
use dern_core::bundle::{MachinePublic, SignedCrl, TrustAnchor};
use dern_core::encoding::unb64;
use dern_core::env_policy;
use dern_core::generate;
use dern_core::item::ItemType;
use dern_core::keys::LocalIdentity;
use dern_core::passkey;
use dern_core::records::{
    BlobRecord, DeviceRecord, EnvelopeRecord, InviteRecord, ItemRecord, MetaRecord, RawRecord,
    RecoveryRecord, RevocationRecord, RootRecord, RootRotationRecord,
};
use dern_core::recovery::{RecoveryKit, SecretKey};
use dern_core::schema::{self, ConfigModule};
use dern_core::shamir::{RecoveryShareRecord, ShamirShare};
use dern_core::vault::VaultRef;
use dern_core::workload::{JwkSet, OidcVerificationOptions, verify_oidc_jwt};
use dern_mobile::totp_now;
use dern_pairing::PairingTicket;
use dern_store::{DeviceKeyProtector, PassphraseProtector, open_keyring_bytes};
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
        .is_none_or(|m| m <= 32 * 1024);
    let t_ok = env
        .get("t_cost")
        .and_then(|x| x.as_u64())
        .is_none_or(|t| t <= 2);
    m_ok && t_ok
}

fuzz_target!(|data: &[u8]| {
    let Some((&which, rest)) = data.split_first() else {
        return;
    };
    match which % 18 {
        0 => {
            if let Ok(s) = std::str::from_utf8(rest)
                && let Ok(v) = VaultRef::parse(s)
            {
                assert_eq!(VaultRef::parse(v.as_str()).unwrap(), v);
            }
        }
        1 => {
            if let Ok(s) = std::str::from_utf8(rest)
                && let Ok(kit) = RecoveryKit::parse(s)
            {
                let again = RecoveryKit::parse(&kit.display()).unwrap();
                assert_eq!(
                    again.account_keys().root().verifying_key(),
                    kit.account_keys().root().verifying_key()
                );
            }
        }
        2 => {
            if let Ok(s) = std::str::from_utf8(rest)
                && let Ok(sk) = SecretKey::parse(s)
            {
                assert_eq!(SecretKey::parse(&sk.display()).unwrap(), sk);
            }
        }
        3 => {
            if let Ok(s) = std::str::from_utf8(rest)
                && let Ok(m) = MachinePublic::decode(s)
            {
                assert_eq!(MachinePublic::decode(&m.encode()).unwrap(), m);
            }
        }
        4 => {
            if let Ok(s) = std::str::from_utf8(rest)
                && let Ok(a) = TrustAnchor::parse(s)
            {
                assert_eq!(TrustAnchor::parse(&a.to_string()).unwrap(), a);
            }
        }
        5 => {
            if let Ok(s) = std::str::from_utf8(rest) {
                if let Ok(t) = ItemType::parse(s) {
                    assert!(!t.is_internal());
                    assert!(t.definition().is_some());
                }
                if let Ok(t) = serde_json::from_str::<ItemType>(s) {
                    assert!(t.is_internal() || t.definition().is_some());
                }
            }
        }
        6 => {
            if let Ok(s) = std::str::from_utf8(rest) {
                if schema::validate_module_path(s).is_ok() {
                    assert!(!s.split('/').any(|p| p.is_empty() || p.starts_with('.')));
                    assert!(!s.contains('\\') && !s.contains(':'));
                }
                if let Ok(m) = serde_json::from_str::<ConfigModule>(s) {
                    let _ = schema::validate_module(&m);
                }
            }
        }
        7 => {
            if let Ok(s) = std::str::from_utf8(rest) {
                let _ = unb64(s);
            }
        }
        8 => {
            if let Ok(s) = std::str::from_utf8(rest)
                && let Ok(t) = PairingTicket::decode_at(s, 1_000)
            {
                if let Some(exp) = t.expires_at {
                    assert!(exp >= 1_000);
                }
                if let Some(did) = &t.did_hint {
                    assert!(did.starts_with("did:"));
                }
                let round = PairingTicket::decode_at(&t.encode(), 1_000).unwrap();
                assert_eq!(round.secret.expose(), t.secret.expose());
            }
        }
        9 => {
            let dev_prot = DeviceKeyProtector::new([0x42; 32]);
            let _ = open_keyring_bytes(rest, &dev_prot);
            if cheap_argon2_wire(rest) {
                let pass_prot = PassphraseProtector::new("fuzz-passphrase").unwrap();
                let _ = open_keyring_bytes(rest, &pass_prot);
            }
        }
        10 => {
            if let Ok(id) = LocalIdentity::from_secret_json(rest) {
                let round = LocalIdentity::from_secret_json(&id.to_secret_json()).unwrap();
                assert_eq!(round.device.public(), id.device.public());
            }
        }
        11 => {
            if rest.len() <= 4096
                && let Ok(s) = std::str::from_utf8(rest)
                && let Ok(code) = totp_now(s.to_owned())
            {
                assert!((6..=8).contains(&code.code.len()));
                assert!((1..=3600).contains(&code.period));
                assert!((1..=code.period).contains(&code.remaining));
            }
        }
        12 => {
            if let Ok(s) = std::str::from_utf8(rest) {
                if env_policy::validate_name(s).is_ok() {
                    assert!(!env_policy::is_forbidden(s));
                    assert!(!env_policy::is_dern_var(s));
                }
                let _ = env_policy::validate_value("VAR", s);
            }
        }
        13 => {
            if let Ok(s) = std::str::from_utf8(rest) {
                let mut parts = s.split('\n');
                let rp = parts.next().unwrap_or("");
                let origin = parts.next().unwrap_or("");
                let _ = passkey::validate_rp_id(rp);
                let _ = passkey::validate_rp_and_origin(rp, origin);
                let _ = passkey::import_cxf(s);
            }
        }
        14 => {
            if let Ok(s) = std::str::from_utf8(rest) {
                let _ = generate::measure_strength(s);
                let _ = generate::shannon_entropy_bits(s);
            }
        }
        15 => {
            if let Ok(s) = std::str::from_utf8(rest)
                && let Ok(share) = ShamirShare::decode(s)
            {
                let again = ShamirShare::decode(&share.encode()).unwrap();
                assert_eq!(again.index, share.index);
                assert_eq!(again.commitment, share.commitment);
            }
        }
        16 => {
            if let Ok(s) = std::str::from_utf8(rest) {
                let mut parts = s.splitn(2, '\n');
                let raw_jwks = parts.next().unwrap_or("");
                let raw_jwt = parts.next().unwrap_or(s);
                let jwks = JwkSet::from_json(raw_jwks).unwrap_or_default();
                let opts =
                    OidcVerificationOptions::new("https://iss.example", "dern", 1_700_000_000);
                let _ = verify_oidc_jwt(raw_jwt, &jwks, &opts);
            }
        }
        _ => {
            let Ok(value) = serde_json::from_slice::<serde_json::Value>(rest) else {
                return;
            };
            let raw = RawRecord {
                collection: String::new(),
                rkey: String::new(),
                value: value.clone(),
            };
            let _ = raw.parse::<RootRecord>();
            let _ = raw.parse::<DeviceRecord>();
            let _ = raw.parse::<RevocationRecord>();
            let _ = raw.parse::<MetaRecord>().map(|m| m.digest());
            let _ = raw.parse::<EnvelopeRecord>();
            let _ = raw.parse::<ItemRecord>().map(|i| i.digest());
            let _ = raw.parse::<RecoveryRecord>();
            let _ = raw.parse::<RootRotationRecord>();
            let _ = raw.parse::<BlobRecord>();
            let _ = raw.parse::<InviteRecord>();
            let _ = raw.parse::<AuditEntry>();
            let _ = raw.parse::<RecoveryShareRecord>();
            let _ = serde_json::from_value::<SignedCrl>(value);
        }
    }
});
