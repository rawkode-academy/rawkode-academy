//! Every parser of untrusted text and wire envelopes: tickets, Keyring wire/AAD,
//! `LocalIdentity::from_secret_json`, `totp`, `env_policy`, `validate_module_path`,
//! registration data, `passkey` (CBOR/COSE/PKCS#8/ML-DSA/CXF), `shamir` (`vsss-rs`),
//! `export_auth`, `inspect_dern_backup`, SSH private keys, and all ATProto record types.
#![no_main]

use std::sync::OnceLock;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use dern_agent::SshPrivateKey;
use dern_core::audit_log::AuditEntry;
use dern_core::bundle::{MachinePublic, SignedCrl, TrustAnchor};
use dern_core::encoding::{Bytes, unb64};
use dern_core::env_policy;
use dern_core::export_auth::{
    ExportAuthorization, ExportFormat, MAX_EXPORT_FUTURE_SKEW_SECS, MAX_EXPORT_REAUTH_AGE_SECS,
    verify_export_authorization,
};
use dern_core::generate;
use dern_core::item::ItemType;
use dern_core::keys::LocalIdentity;
use dern_core::passkey::{
    self, PasskeyAlgorithm, PasskeyAssertionResponse, PasskeyCreateRequest, PasskeyCreateResponse,
    PasskeyCredential, PasskeyGetRequest, PasskeyImport,
};
use dern_core::records::{
    BlobRecord, DeviceRecord, EnvelopeRecord, InviteRecord, ItemRecord, MetaRecord, RawRecord,
    RevocationRecord, RootRecord, RootRotationRecord,
};
use dern_core::schema::{self, ConfigModule};
use dern_core::shamir::{self, RecoveryShareRecord, ShamirShare};
use dern_core::totp;
use dern_core::vault::VaultRef;
use dern_core::workload::{JwkSet, OidcVerificationOptions, verify_oidc_jwt};
use dern_mobile::{inspect_dern_backup, totp_now, validate_totp_secret};
use dern_pairing::PairingTicket;
use dern_store::{DeviceKeyProtector, PassphraseProtector, open_keyring_bytes};
use libfuzzer_sys::fuzz_target;

const PASSKEY_CHALLENGE: &[u8] = b"fuzz-passkey-challenge-32-bytes!";

fn passkey_fixtures() -> &'static [(PasskeyCreateResponse, PasskeyAssertionResponse); 4] {
    static FIXTURES: OnceLock<[(PasskeyCreateResponse, PasskeyAssertionResponse); 4]> =
        OnceLock::new();
    FIXTURES.get_or_init(|| {
        let make = |alg_id: i64| {
            let created = passkey::create_credential(
                &PasskeyCreateRequest {
                    rp_id: "github.com".into(),
                    rp_name: Some("GitHub".into()),
                    origin: "https://github.com".into(),
                    user_handle: Bytes(vec![1, 2, 3, 4, 5, 6, 7, 8]),
                    user_name: "alice".into(),
                    user_display_name: Some("Alice".into()),
                    challenge: Bytes(PASSKEY_CHALLENGE.to_vec()),
                    pub_key_cred_params: vec![alg_id],
                    exclude_credentials: Vec::new(),
                    existing_credential_ids: Vec::new(),
                    cross_origin: false,
                    user_verified: true,
                },
                1_700_000_000,
            )
            .expect("create_credential fixture");
            let mut req = PasskeyGetRequest::new(
                "github.com",
                "https://github.com",
                Bytes(PASSKEY_CHALLENGE.to_vec()),
            );
            req.allow_credentials = vec![created.credential_id.clone()];
            let assertion =
                passkey::get_assertion(&created.credential, &req).expect("get_assertion fixture");
            (created, assertion)
        };
        [make(-48), make(-49), make(-7), make(-8)]
    })
}

fn flip_slice_byte(buf: &mut [u8], idx: usize, mask: u8) {
    if !buf.is_empty() {
        let pos = idx % buf.len();
        buf[pos] ^= mask.max(1);
    }
}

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

fn fuzz_totp_parsers(rest: &[u8]) {
    if rest.len() > 4096 {
        return;
    }
    let (now_secs, spec_bytes) = if rest.len() > 8 {
        let mut ts = [0u8; 8];
        ts.copy_from_slice(&rest[..8]);
        (u64::from_le_bytes(ts), &rest[8..])
    } else {
        (1_700_000_000, rest)
    };
    let Ok(s) = std::str::from_utf8(spec_bytes) else {
        return;
    };

    let validated = totp::validate_totp_secret(s);
    if validated.is_ok() {
        assert!(validate_totp_secret(s.to_owned()).is_ok());
        let code = totp::totp_at(s, now_secs).expect("validated TOTP spec must generate");
        assert!((6..=8).contains(&code.code.len()));
        assert!(code.code.bytes().all(|b| b.is_ascii_digit()));
        assert!((1..=3600).contains(&code.period));
        assert!((1..=code.period).contains(&code.remaining));
    }
    if let Ok(code) = totp::totp_at(s, now_secs) {
        assert!((6..=8).contains(&code.code.len()));
        assert!(code.code.bytes().all(|b| b.is_ascii_digit()));
        assert!((1..=3600).contains(&code.period));
        assert!((1..=code.period).contains(&code.remaining));
    }
    if let Ok(code) = totp_now(s.to_owned()) {
        assert!((6..=8).contains(&code.code.len()));
        assert!((1..=3600).contains(&code.period));
        assert!((1..=code.period).contains(&code.remaining));
    }
}

fn fuzz_passkey_parsers(rest: &[u8]) {
    // 1. Raw canonical CBOR + COSE public key parsing via attestationObject.
    let _ = passkey::verify_attestation_object(rest, "github.com");

    // 2. Arbitrary COSE / authData / signature verification.
    if rest.len() >= 40 {
        let split_a = usize::from(rest[0]) % rest.len().max(1);
        let split_b = usize::from(rest[1]) % rest.len().max(1);
        let (lo, hi) = if split_a <= split_b {
            (split_a, split_b)
        } else {
            (split_b, split_a)
        };
        let hash = [0x42u8; 32];
        let _ =
            passkey::verify_assertion(&rest[..lo], "github.com", &rest[lo..hi], &hash, &rest[hi..]);
    }

    // 3. Mutated real ML-DSA-44 / ML-DSA-65 / ES256 / EdDSA attestations & assertions.
    if let Some((&selector, ops)) = rest.split_first() {
        let fixtures = passkey_fixtures();
        let (created, assertion) = &fixtures[usize::from(selector) % fixtures.len()];
        let mut att = created.attestation_object.0.clone();
        let mut pk_cose = created.public_key_cose.0.clone();
        let mut auth_data = assertion.authenticator_data.0.clone();
        let mut sig = assertion.signature.0.clone();

        for chunk in ops.chunks(3) {
            let op = chunk[0];
            let idx = usize::from(*chunk.get(1).unwrap_or(&0));
            let mask = *chunk.get(2).unwrap_or(&1);
            match op % 4 {
                0 => flip_slice_byte(&mut att, idx, mask),
                1 => flip_slice_byte(&mut pk_cose, idx, mask),
                2 => flip_slice_byte(&mut auth_data, idx, mask),
                _ => flip_slice_byte(&mut sig, idx, mask),
            }
        }
        let _ = passkey::verify_attestation_object(&att, "github.com");
        let _ = passkey::verify_assertion(
            &pk_cose,
            "github.com",
            &auth_data,
            &assertion.client_data_hash,
            &sig,
        );

        let mut mutated_resp = assertion.clone();
        mutated_resp.authenticator_data = Bytes(auth_data);
        mutated_resp.signature = Bytes(sig);
        let _ = passkey::verify_assertion_response(
            &pk_cose,
            "github.com",
            "https://github.com",
            PASSKEY_CHALLENGE,
            &mutated_resp,
        );
    }

    // 4. Algorithm parser, RP/origin validation, CXF, and JSON PKCS#8 import.
    if rest.len() >= 8 {
        let mut alg_bytes = [0u8; 8];
        alg_bytes.copy_from_slice(&rest[..8]);
        if let Ok(alg) = PasskeyAlgorithm::from_cose_id(i64::from_le_bytes(alg_bytes)) {
            assert_eq!(PasskeyAlgorithm::parse(alg.name()).unwrap(), alg);
        }
    }
    if let Ok(s) = std::str::from_utf8(rest) {
        let _ = PasskeyAlgorithm::parse(s);
        let mut parts = s.split('\n');
        let rp = parts.next().unwrap_or("");
        let origin = parts.next().unwrap_or("");
        let _ = passkey::validate_rp_id(rp);
        let _ = passkey::validate_rp_and_origin(rp, origin);
        // Every credential is read or refused on its own; a whole import
        // succeeds only when none is refused.
        if let Ok(read) = passkey::read_cxf_passkeys(s) {
            let refused = read.iter().any(|p| p.credential.is_err());
            assert!(!refused || passkey::import_cxf(s).is_err());
        }
        if let Ok(creds) = passkey::import_cxf(s)
            && !creds.is_empty()
            && creds.len() <= 8
            && let Ok(cxf) = passkey::export_cxf(&creds, 1_700_000_000)
        {
            let reimported = passkey::import_cxf(&cxf).expect("exported CXF reimports");
            assert_eq!(reimported.len(), creds.len());
        }
        if let Ok(imp) = serde_json::from_str::<PasskeyImport>(s)
            && let Ok(cred) = PasskeyCredential::from_import(&imp)
        {
            let item = cred.to_item_plaintext(None);
            let round = PasskeyCredential::from_item_plaintext(&item).expect("item round-trip");
            assert_eq!(round.credential_id, cred.credential_id);
            assert_eq!(round.public_key_cose, cred.public_key_cose);
        }
    }
}

fn fuzz_shamir_parsers(rest: &[u8]) {
    if let Ok(s) = std::str::from_utf8(rest) {
        if let Ok(share) = ShamirShare::decode(s) {
            let again = ShamirShare::decode(&share.encode()).unwrap();
            assert_eq!(again.index, share.index);
            assert_eq!(again.commitment, share.commitment);
        }
        let decoded: Vec<ShamirShare> = s
            .lines()
            .filter(|l| !l.trim().is_empty())
            .take(16)
            .filter_map(|l| ShamirShare::decode(l).ok())
            .collect();
        if !decoded.is_empty() {
            let _ = shamir::combine_shares(&decoded);
        }
        if let Ok(shares) = serde_json::from_str::<Vec<ShamirShare>>(s)
            && shares.len() <= 16
        {
            let _ = shamir::combine_shares(&shares);
        }
    }

    // Structured split/combine/tamper invariants over vsss-rs GF(256).
    let Some((&params, payload)) = rest.split_first() else {
        return;
    };
    if payload.is_empty() || payload.len() > 64 {
        return;
    }
    let threshold = 2 + (params % 3); // 2..=4
    let total = (threshold + ((params >> 2) % 3)).min(6); // threshold..=6
    let Ok(shares) = shamir::split_secret(payload, threshold, total) else {
        return;
    };
    assert_eq!(shares.len(), usize::from(total));
    assert!(shamir::combine_shares(&shares[..usize::from(threshold - 1)]).is_err());
    let reconstructed = shamir::combine_shares(&shares[..usize::from(threshold)]).unwrap();
    assert_eq!(reconstructed.as_slice(), payload);
    let all_combined = shamir::combine_shares(&shares).unwrap();
    assert_eq!(all_combined.as_slice(), payload);

    // Tampering any share byte must be caught by digest or commitment/consistency checks.
    if let Some(last) = shares.last() {
        let mut tampered = last.clone();
        let idx = usize::from(params) % tampered.data.0.len();
        tampered.data.0[idx] ^= 0x01;
        let mut bad_set = shares[..usize::from(threshold)].to_vec();
        bad_set[0] = tampered;
        assert!(shamir::combine_shares(&bad_set).is_err());
    }
}

fn fuzz_export_auth_and_backup(rest: &[u8]) {
    let _ = inspect_dern_backup(rest.to_vec());
    if rest.len() >= 18 {
        let fmt = match rest[0] % 5 {
            0 => ExportFormat::PlaintextCsv,
            1 => ExportFormat::PlaintextJson,
            2 => ExportFormat::FidoCxf,
            3 => ExportFormat::SshPrivateKey,
            _ => ExportFormat::EncryptedBackup,
        };
        let ack = (rest[1] & 1) != 0;
        let mut ts_a = [0u8; 8];
        let mut ts_b = [0u8; 8];
        ts_a.copy_from_slice(&rest[2..10]);
        ts_b.copy_from_slice(&rest[10..18]);
        let reauth_at = u64::from_le_bytes(ts_a);
        let now = u64::from_le_bytes(ts_b);
        let res = ExportAuthorization::new(fmt, ack, reauth_at, now);
        if let Ok(auth) = res {
            assert!(ack);
            assert!(reauth_at > 0);
            assert!(now.saturating_sub(reauth_at) <= MAX_EXPORT_REAUTH_AGE_SECS);
            assert!(reauth_at.saturating_sub(now) <= MAX_EXPORT_FUTURE_SKEW_SECS);
            assert!(verify_export_authorization(&auth, fmt, now).is_ok());
        }
    }
}

/// Any vault member can write an `#SshKey` item. Its DER is fuzzed directly,
/// because the base64 around it would hide it from the fuzzer.
fn fuzz_ssh_private_key(rest: &[u8]) {
    if let Ok(text) = std::str::from_utf8(rest) {
        let _ = SshPrivateKey::from_pem(text);
    }
    let body = STANDARD.encode(rest);
    let text = format!("-----BEGIN PRIVATE KEY-----\n{body}\n-----END PRIVATE KEY-----");
    if let Ok(key) = SshPrivateKey::from_pem(&text) {
        let _ = key.sign_wire(b"fuzz", 0);
    }
}

fuzz_target!(|data: &[u8]| {
    let Some((&which, rest)) = data.split_first() else {
        return;
    };
    match which % 20 {
        0 => {
            if let Ok(s) = std::str::from_utf8(rest)
                && let Ok(v) = VaultRef::parse(s)
            {
                assert_eq!(VaultRef::parse(v.as_str()).unwrap(), v);
            }
        }
        1 | 2 => {
            let _ = dern_core::passkey::registration_key(rest, "dern.example", b"id");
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
        11 => fuzz_totp_parsers(rest),
        12 => {
            if let Ok(s) = std::str::from_utf8(rest) {
                if env_policy::validate_name(s).is_ok() {
                    assert!(!env_policy::is_forbidden(s));
                    assert!(!env_policy::is_dern_var(s));
                }
                let _ = env_policy::validate_value("VAR", s);
            }
        }
        13 => fuzz_passkey_parsers(rest),
        14 => {
            if let Ok(s) = std::str::from_utf8(rest) {
                let _ = generate::measure_strength(s);
                let _ = generate::shannon_entropy_bits(s);
            }
        }
        15 => fuzz_shamir_parsers(rest),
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
        17 => fuzz_export_auth_and_backup(rest),
        18 => fuzz_ssh_private_key(rest),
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
            let _ = raw.parse::<RootRotationRecord>();
            let _ = raw.parse::<BlobRecord>();
            let _ = raw.parse::<InviteRecord>();
            let _ = raw.parse::<AuditEntry>();
            let _ = raw.parse::<RecoveryShareRecord>();
            let _ = serde_json::from_value::<SignedCrl>(value);
        }
    }
});
