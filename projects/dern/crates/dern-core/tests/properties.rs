//! Property tests for Dern's core: encodings, parsers, cryptography, item
//! records, the membership log and the device lifecycle.

use std::collections::{BTreeMap, BTreeSet};

use dern_core::cert::{self, AccountRecords, VerifiedAccount};
use dern_core::crypto::{KemKey, MlDsaKey, Opener as _, Signer as _, SymmetricKey};
use dern_core::device::{DeviceEvent, DeviceState};
use dern_core::encoding::{Bytes, Transcript, b64, unb64};
use dern_core::fsm::StateMachine as _;
use dern_core::generate::{
    API_TOKEN_MAX_BYTES, API_TOKEN_MIN_BYTES, ApiTokenFormat, ApiTokenOptions, EFF_WORDLIST,
    PASSPHRASE_MAX_WORDS, PASSPHRASE_MIN_WORDS, PASSWORD_MAX_LEN, PASSWORD_MIN_LEN, PIN_MAX_LEN,
    PIN_MIN_LEN, PassphraseOptions, PasswordOptions, PinOptions, WordCase, generate_api_token,
    generate_passphrase, generate_password, generate_pin, measure_strength,
};
use dern_core::item::{
    self, AttachmentRef, CustomField, CustomFieldKind, CustomSection, ItemPlaintext, ItemType,
    SealItem, UrlBinding, UrlMatchMode,
};
use dern_core::keys::{AccountKeys, DeviceId, DeviceKeys, DeviceKind};
use dern_core::membership::{self, MembershipLog, NewEntry, Role};
use dern_core::passkey::{
    self, DEFAULT_PUB_KEY_CRED_PARAMS, PasskeyAlgorithm, PasskeyCreateRequest, PasskeyCredential,
    PasskeyGetRequest, attach_passkey, create_credential, detach_passkey, export_cxf,
    get_assertion, import_cxf, item_passkeys, validate_rp_and_origin, verify_assertion,
    verify_assertion_response, verify_attestation_object,
};
use dern_core::records::{AuthorRef, MetaRecord};
use dern_core::recovery::{RecoveryKit, SecretKey};
use dern_core::schema;
use dern_core::vault::{VaultKey, VaultRef};
use proptest::prelude::*;

fn config(cases: u32) -> ProptestConfig {
    ProptestConfig {
        cases,
        failure_persistence: None,
        ..ProptestConfig::default()
    }
}

fn vault() -> VaultRef {
    VaultRef::parse("at:space/did:plc:alice/academy.rawkode.dern.vault/team").unwrap()
}

fn url_match_mode() -> impl Strategy<Value = UrlMatchMode> {
    prop_oneof![
        Just(UrlMatchMode::Domain),
        Just(UrlMatchMode::Host),
        Just(UrlMatchMode::Exact),
        Just(UrlMatchMode::StartsWith),
        Just(UrlMatchMode::Never),
    ]
}

fn custom_field_kind() -> impl Strategy<Value = CustomFieldKind> {
    prop_oneof![
        Just(CustomFieldKind::Concealed),
        Just(CustomFieldKind::Text),
        Just(CustomFieldKind::Url),
        Just(CustomFieldKind::Email),
        Just(CustomFieldKind::Totp),
        Just(CustomFieldKind::Date),
        Just(CustomFieldKind::MonthYear),
        Just(CustomFieldKind::Phone),
        Just(CustomFieldKind::Address),
        Just(CustomFieldKind::Reference),
    ]
}

fn plaintext() -> impl Strategy<Value = ItemPlaintext> {
    (
        (
            "[a-z][a-z0-9_-]{0,20}",
            "#[A-Z][A-Za-z0-9]{0,12}",
            prop::collection::btree_map("[a-z]{1,8}", any::<String>(), 0..6),
            prop::option::of(any::<String>()),
            any::<bool>(),
            prop::collection::vec("[a-z0-9_-]{1,12}", 0..4),
            any::<bool>(),
            any::<bool>(),
            any::<u64>(),
            any::<u64>(),
            prop::option::of(any::<u64>()),
        ),
        (
            prop::collection::vec(
                (
                    "https://[a-z]{1,8}\\.example\\.com",
                    url_match_mode(),
                    prop::option::of("[a-z ]{1,12}"),
                )
                    .prop_map(|(url, mode, label)| UrlBinding { url, mode, label }),
                0..3,
            ),
            prop::collection::vec(
                (
                    "[A-Za-z ]{1,12}",
                    prop::collection::vec(
                        ("[a-z ]{1,10}", any::<String>(), custom_field_kind())
                            .prop_map(|(label, value, kind)| CustomField { label, value, kind }),
                        0..3,
                    ),
                )
                    .prop_map(|(title, fields)| CustomSection { title, fields }),
                0..3,
            ),
            prop::collection::vec(
                (
                    "[a-z0-9]{8,16}",
                    "[a-z0-9.]{3,12}",
                    "application/octet-stream",
                    any::<u64>(),
                    any::<[u8; 32]>(),
                    any::<[u8; 32]>(),
                )
                    .prop_map(
                        |(blob_id, filename, mime_type, size_bytes, sha, key)| AttachmentRef {
                            blob_id,
                            filename,
                            mime_type,
                            size_bytes,
                            sha256_ciphertext: Bytes(sha.to_vec()),
                            blob_key: Bytes(key.to_vec()),
                        },
                    ),
                0..2,
            ),
        ),
    )
        .prop_map(
            |(
                (
                    name,
                    kind,
                    fields,
                    notes,
                    flag,
                    tags,
                    favorite,
                    archived,
                    created_at,
                    updated_at,
                    deleted_at,
                ),
                (urls, sections, attachments),
            )| ItemPlaintext {
                name,
                kind: ItemType::parse(&kind).unwrap(),
                fields,
                notes,
                past_passwords: Vec::new(),
                deleted: false,
                needs_rotation: flag,
                tags,
                favorite,
                archived,
                created_at,
                updated_at,
                deleted_at,
                urls,
                sections,
                attachments,
            },
        )
}

proptest! {
    #![proptest_config(config(256))]

    // ── Encodings and parsers ───────────────────────────────────────────

    #[test]
    fn base64_round_trips(bytes in prop::collection::vec(any::<u8>(), 0..512)) {
        prop_assert_eq!(unb64(&b64(&bytes)).unwrap(), bytes);
    }

    #[test]
    fn base64_never_panics(s in ".*") {
        let _ = unb64(&s);
    }

    /// Different field sequences never produce the same transcript, so a
    /// signature over one cannot be replayed as another.
    #[test]
    fn transcripts_are_injective(
        a in prop::collection::vec(("[a-z.]{0,6}", prop::collection::vec(any::<u8>(), 0..12)), 0..5),
        b in prop::collection::vec(("[a-z.]{0,6}", prop::collection::vec(any::<u8>(), 0..12)), 0..5),
    ) {
        let enc = |fields: &[(String, Vec<u8>)]| {
            let mut t = Transcript::new("dern/test");
            for (l, v) in fields {
                t.append(l, v);
            }
            t.as_bytes().to_vec()
        };
        if a != b {
            prop_assert_ne!(enc(&a), enc(&b));
        }
    }

    #[test]
    fn vault_refs_parse_or_fail_cleanly(s in ".*") {
        if let Ok(v) = VaultRef::parse(&s) {
            prop_assert_eq!(VaultRef::parse(v.as_str()).unwrap(), v.clone());
            prop_assert!(
                v.authority().starts_with("did:plc:") || v.authority().starts_with("did:web:")
            );
            prop_assert!(!v.skey().contains(".."));
        }
    }

    #[test]
    fn valid_vault_refs_round_trip(
        did in prop_oneof![
            "did:plc:[a-z0-9]{4,24}",
            "did:web:[a-z0-9]{1,12}\\.[a-z]{2,6}",
            "did:web:[a-z0-9]{1,12}\\.[a-z]{2,6}%3A8443",
        ],
        skey in "[a-z0-9][a-z0-9_-]{0,15}",
    ) {
        let s = format!("at:space/{did}/academy.rawkode.dern.vault/{skey}");
        let v = VaultRef::parse(&s).unwrap();
        prop_assert_eq!(v.as_str(), s.as_str());
        prop_assert_eq!(v.authority(), did.as_str());
        prop_assert_eq!(v.skey(), skey.as_str());
    }

    #[test]
    fn item_types_are_cue_definitions(s in ".*") {
        if let Ok(t) = ItemType::parse(&s) {
            prop_assert!(t.as_str().starts_with('#'));
            prop_assert!(t.as_str()[1..].chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
            prop_assert!(!t.is_internal());
        }
    }

    /// Items come from other writers, so deserialising one checks its type
    /// as strictly as parsing what a user typed.
    #[test]
    fn deserialised_item_types_are_definitions_or_reserved(s in "#?[ -~]{0,24}|dern\\.[a-z]{0,8}|.*") {
        let json = serde_json::to_string(&s).unwrap();
        match serde_json::from_str::<ItemType>(&json) {
            Ok(t) => {
                prop_assert_eq!(t.as_str(), s.as_str());
                prop_assert!(
                    matches!(
                        t.as_str(),
                        ItemType::CONFIG
                            | ItemType::LINK
                            | ItemType::CONTACTS
                            | ItemType::INDEX
                            | ItemType::INVITE
                    ) || ItemType::parse(&s).is_ok()
                );
            }
            Err(_) => prop_assert!(ItemType::parse(&s).is_err()),
        }
    }

    /// No module path can escape the evaluation sandbox.
    #[test]
    fn module_paths_stay_inside_the_sandbox(
        s in prop_oneof![
            "[a-zA-Z0-9_./\\\\:-]{0,40}",
            "cue\\.mod/[a-zA-Z0-9_./-]{0,20}",
        ]
    ) {
        prop_assert!(schema::validate_module_path("cue.mod/module.cue").is_ok());
        prop_assert!(schema::validate_module_path("cue.mod/sum.cue").is_ok());
        if schema::validate_module_path(&s).is_ok() {
            prop_assert!(!s.starts_with('/') && !s.starts_with('\\'));
            prop_assert!(!s.contains('\\') && !s.contains(':'));
            for part in s.split('/') {
                prop_assert!(!part.is_empty());
                prop_assert!(!part.starts_with('.'), "{}", s);
                prop_assert!(!part.ends_with('.') && !part.ends_with(' '), "{}", s);
            }
            if s.split('/').next().is_some_and(|p| p.eq_ignore_ascii_case("cue.mod")) {
                prop_assert!(
                    matches!(s.as_str(), "cue.mod/module.cue" | "cue.mod/sum.cue"),
                    "unexpected cue.mod path: {s}"
                );
            }
            prop_assert!(std::path::Path::new(&s).extension().is_some_and(|e| e == "cue"));
        }
    }

    #[test]
    fn env_policy_is_case_insensitive_and_blocks_nul(
        name in prop_oneof![
            "[oO][pP][eE][nN][sS][sS][lL]_[a-zA-Z0-9_]{1,8}",
            "[lL][dD]_[a-zA-Z0-9_]{1,8}",
            "[dD][eE][rR][nN]_[a-zA-Z0-9_]{1,8}",
            "[pP][aA][tT][hH]",
            "[a-zA-Z0-9_=-]{0,16}",
        ],
        val in "[a-zA-Z0-9_]*\\x00[a-zA-Z0-9_]*",
    ) {
        let lower = name.to_ascii_lowercase();
        prop_assert_eq!(
            dern_core::env_policy::is_forbidden(&name),
            dern_core::env_policy::is_forbidden(&lower)
        );
        prop_assert!(dern_core::env_policy::validate_value("API_KEY", &val).is_err());
    }

    #[test]
    fn recovery_kits_parse_or_fail_cleanly(s in ".*") {
        let _ = RecoveryKit::parse(&s);
    }

    #[test]
    fn secret_keys_parse_or_fail_cleanly(s in ".*") {
        if let Ok(sk) = SecretKey::parse(&s) {
            prop_assert_eq!(SecretKey::parse(&sk.display()).unwrap(), sk);
        }
    }

    #[test]
    fn secret_keys_round_trip_and_detect_single_char_typos(
        raw in any::<[u8; 16]>(),
        pos in 0usize..32,
        delta in 1u8..32,
    ) {
        const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
        let sk = SecretKey::from_bytes(raw);
        let shown = sk.display();
        let noisy = shown.to_lowercase().replace('-', " ");
        prop_assert_eq!(SecretKey::parse(&noisy).unwrap(), sk.clone());

        // Mutating any Crockford symbol in the body to a different canonical
        // symbol must fail the Bech32m checksum.
        let mut chars: Vec<char> = shown.chars().collect();
        let mut body_indices = Vec::with_capacity(32);
        for (i, &c) in chars.iter().enumerate().skip("DERN-A1-".len()) {
            if c != '-' {
                body_indices.push(i);
            }
        }
        let target = body_indices[pos];
        let cur_idx = ALPHABET.iter().position(|&b| char::from(b) == chars[target]).unwrap();
        chars[target] = char::from(ALPHABET[(cur_idx + usize::from(delta)) % 32]);
        let corrupted: String = chars.into_iter().collect();
        prop_assert!(SecretKey::parse(&corrupted).is_err());
    }

    // ── Cryptography ────────────────────────────────────────────────────

    #[test]
    fn symmetric_round_trip_and_tamper(
        pt in prop::collection::vec(any::<u8>(), 0..256),
        aad in prop::collection::vec(any::<u8>(), 0..32),
        flip in any::<prop::sample::Index>(),
    ) {
        let key = SymmetricKey::generate();
        let (nonce, ct) = key.seal(&aad, &pt);
        let opened = key.open("t", &nonce, &aad, ct.as_slice()).unwrap();
        prop_assert_eq!(opened.as_slice(), pt.as_slice());
        let mut bad = ct.as_slice().to_vec();
        let i = flip.index(bad.len());
        bad[i] ^= 1;
        prop_assert!(key.open("t", &nonce, &aad, &bad).is_err());
        let mut wrong_aad = aad.clone();
        wrong_aad.push(0);
        prop_assert!(key.open("t", &nonce, &wrong_aad, ct.as_slice()).is_err());
    }

    #[test]
    fn item_padding_hides_length_within_a_bucket(a in 0usize..64, b in 0usize..64) {
        let seal = |n: usize| {
            let mut pt = ItemPlaintext::new("x", ItemType::parse("#Secret").unwrap());
            pt.fields = BTreeMap::from([("value".to_owned(), "a".repeat(n))]);
            let key = VaultKey::generate();
            let signer = MlDsaKey::from_seed(&[1; 32]);
            let rec = item::seal(
                &SealItem {
                    vault: &vault(),
                    item_id: "i",
                    epoch: 1,
                    key: &key,
                    version: 1,
                    prev: None,
                    created_at: None,
                    author: &AuthorRef { did: "did:plc:alice".into(), device: DeviceId("d".into()) },
                },
                &signer,
                &pt,
            )
            .unwrap();
            rec.ct.as_slice().len()
        };
        // Everything this small lands in the smallest bucket.
        prop_assert_eq!(seal(a), seal(b));
    }
}

proptest! {
    // Post-quantum operations are slow in debug builds; fewer cases.
    #![proptest_config(config(24))]

    #[test]
    fn kem_round_trip(pt in prop::collection::vec(any::<u8>(), 0..256), info in "[a-z/]{0,16}") {
        let k = KemKey::generate();
        let sealed = k.public_key().seal(info.as_bytes(), b"aad", &pt).unwrap();
        let opened = k.open("t", info.as_bytes(), b"aad", &sealed).unwrap();
        prop_assert_eq!(opened.as_slice(), pt.as_slice());
        prop_assert!(k.open("t", b"other", b"aad", &sealed).is_err());
        prop_assert!(KemKey::generate().open("t", info.as_bytes(), b"aad", &sealed).is_err());
    }

    #[test]
    fn signatures_bind_the_message(msg in prop::collection::vec(any::<u8>(), 0..128), seed in any::<[u8; 32]>()) {
        let k = MlDsaKey::from_seed(&seed);
        let signer: &dyn dern_core::crypto::Signer = &k;
        let sig = signer.sign(&msg);
        let vk = k.verifying_key();
        prop_assert!(vk.verify("t", &msg, &sig).is_ok());
        let mut other = msg.clone();
        other.push(1);
        prop_assert!(vk.verify("t", &other, &sig).is_err());
        prop_assert_eq!(MlDsaKey::from_seed(&seed).verifying_key(), vk);
    }

    #[test]
    fn recovery_kits_round_trip_to_the_same_account(_n in 0u8..4) {
        let kit = RecoveryKit::generate();
        let shown = kit.display();
        let noisy = shown.to_lowercase().replace('-', " ");
        let again = RecoveryKit::parse(&noisy).unwrap();
        prop_assert_eq!(
            again.account_keys().root().verifying_key(),
            kit.account_keys().root().verifying_key()
        );
    }

    /// Items round-trip, and any change to the stored record is caught.
    #[test]
    fn items_round_trip_and_detect_tampering(
        pt in plaintext(),
        version in 1u64..1000,
        created_at in prop::option::of(any::<u64>()),
        flip in any::<prop::sample::Index>(),
    ) {
        let key = VaultKey::generate();
        let signer = MlDsaKey::from_seed(&[3; 32]);
        let author = AuthorRef { did: "did:plc:alice".into(), device: DeviceId("d".into()) };
        let rec = item::seal(
            &SealItem {
                vault: &vault(),
                item_id: "item",
                epoch: 2,
                key: &key,
                version,
                prev: (version > 1).then_some([9; 32]),
                created_at,
                author: &author,
            },
            &signer,
            &pt,
        )
        .unwrap();
        item::verify(&rec, &signer.verifying_key()).unwrap();
        prop_assert_eq!(item::open(&rec, &key).unwrap(), pt);

        let mut bad = rec.clone();
        let mut ct = bad.ct.as_slice().to_vec();
        let i = flip.index(ct.len());
        ct[i] ^= 0x80;
        bad.ct = Bytes(ct);
        prop_assert!(item::verify(&bad, &signer.verifying_key()).is_err());
        let mut bumped = rec.clone();
        bumped.version += 1;
        prop_assert!(item::verify(&bumped, &signer.verifying_key()).is_err());
        prop_assert!(item::open(&rec, &VaultKey::generate()).is_err());
    }
}

// ── State machines and logs ─────────────────────────────────────────────

#[derive(Debug, Clone)]
enum Ev {
    Init,
    Begin,
    Paired,
    Failed,
    Revoked,
}

fn event(e: &Ev) -> DeviceEvent {
    let device = DeviceId("d".into());
    match e {
        Ev::Init => DeviceEvent::InitAccount {
            did: "did:plc:a".into(),
            device,
        },
        Ev::Begin => DeviceEvent::BeginPairing,
        Ev::Paired => DeviceEvent::Paired {
            did: "did:plc:a".into(),
            device,
        },
        Ev::Failed => DeviceEvent::PairingFailed,
        Ev::Revoked => DeviceEvent::Revoked,
    }
}

proptest! {
    #![proptest_config(config(512))]

    /// Any event sequence is handled without panicking, and revocation is
    /// final: no event brings a revoked device back.
    #[test]
    fn device_lifecycle_revocation_is_final(
        events in prop::collection::vec(prop_oneof![
            Just(Ev::Init), Just(Ev::Begin), Just(Ev::Paired), Just(Ev::Failed), Just(Ev::Revoked)
        ], 0..20)
    ) {
        let mut state = DeviceState::Fresh;
        let mut revoked = false;
        for e in &events {
            if let Ok((next, _)) = state.clone().handle(event(e)) {
                state = next;
            }
            let is_revoked = matches!(state, DeviceState::Revoked { .. });
            revoked |= is_revoked;
            if revoked {
                prop_assert!(is_revoked, "left the revoked state");
                prop_assert!(state.require_active().is_err());
            }
        }
    }
}

/// One account with one device, verified.
fn account(did: &str, seed: u8) -> (DeviceKeys, VerifiedAccount) {
    let acct = AccountKeys::generate();
    let device = DeviceKeys::import(&[seed; 64]).unwrap();
    let records = AccountRecords {
        root: Some(cert::sign_root(did, &acct, 1)),
        root_rotations: vec![],
        devices: vec![
            cert::certify_device(did, acct.root(), &device.public(), "d", DeviceKind::Full, 1)
                .unwrap(),
        ],
        revocations: vec![],
    };
    let verified = VerifiedAccount::verify(did, &records, None, &BTreeSet::new()).unwrap();
    (device, verified)
}

#[derive(Debug, Clone)]
enum Op {
    Share(usize, Role),
    Remove(usize),
}

proptest! {
    #![proptest_config(config(32))]

    /// A log built by the authority verifies to the same head whatever order
    /// the host returns the entries in, and with forks by a co-owner mixed in.
    #[test]
    fn membership_log_is_order_independent(
        ops in prop::collection::vec(prop_oneof![
            (0usize..2, prop_oneof![Just(Role::Reader), Just(Role::Writer), Just(Role::Owner)]).prop_map(|(i, r)| Op::Share(i, r)),
            (0usize..2).prop_map(Op::Remove),
        ], 0..8),
        shuffle in any::<prop::sample::Index>(),
        junk in any::<bool>(),
        fork in any::<prop::sample::Index>(),
    ) {
        let v = vault();
        let (alice_dev, alice) = account("did:plc:alice", 1);
        let (bob_dev, bob) = account("did:plc:bob", 2);
        let others = ["did:plc:bob", "did:plc:carol"];
        let accounts = BTreeMap::from([("did:plc:alice".to_owned(), alice), ("did:plc:bob".to_owned(), bob)]);
        let author = AuthorRef { did: "did:plc:alice".into(), device: alice_dev.id() };

        let mut members = BTreeMap::from([("did:plc:alice".to_owned(), Role::Owner)]);
        let mut epoch = 1;
        let mut key = VaultKey::generate();
        let mut entries = vec![membership::sign_entry(
            NewEntry { vault: &v, seq: 0, epoch, key: &key, name: "Team", members: members.clone(), expiries: BTreeMap::new(), prev: None, author: &author },
            alice_dev.signer(),
        )];
        for op in &ops {
            let weakened = match op {
                Op::Share(i, r) => members.insert(others[*i].to_owned(), *r).is_some_and(|old| old > *r),
                Op::Remove(i) => members.remove(others[*i]).is_some(),
            };
            if weakened {
                epoch += 1;
                key = VaultKey::generate();
            }
            let prev = entries.last().unwrap();
            let e = membership::sign_entry(
                NewEntry { vault: &v, seq: prev.seq + 1, epoch, key: &key, name: "Team", members: members.clone(), expiries: BTreeMap::new(), prev: Some(prev), author: &author },
                alice_dev.signer(),
            );
            entries.push(e);
        }
        let expected = entries.last().unwrap().digest();

        let mut tagged: Vec<(String, _)> = entries.iter().cloned().map(|e| ("did:plc:alice".to_owned(), e)).collect();
        // Bob forges a rival entry at any position, whether he is an owner
        // now, was one before or never was, and grinds its digest above the
        // honest one. Only the authority writes the log, so it is dropped.
        if junk {
            let parent = &entries[fork.index(entries.len())];
            let honest = entries.get(usize::try_from(parent.seq + 1).unwrap()).map(MetaRecord::digest);
            let mut m = members.clone();
            m.insert("did:plc:bob".into(), Role::Owner);
            let forged = loop {
                let e = membership::sign_entry(
                    NewEntry { vault: &v, seq: parent.seq + 1, epoch: parent.epoch, key: &key, name: "Team", members: m.clone(), expiries: BTreeMap::new(), prev: Some(parent), author: &AuthorRef { did: "did:plc:bob".into(), device: bob_dev.id() } },
                    bob_dev.signer(),
                );
                if honest.is_none_or(|h| e.digest() > h) {
                    break e;
                }
            };
            tagged.push(("did:plc:bob".to_owned(), forged));
        }
        let k = shuffle.index(tagged.len());
        tagged.rotate_left(k);
        tagged.reverse();

        let mut warnings = Vec::new();
        let log = MembershipLog::verify(&v, tagged, &accounts, None, &mut warnings).unwrap();
        prop_assert_eq!(log.head().digest(), expected);
        prop_assert_eq!(log.epoch(), epoch);
        prop_assert_eq!(log.members(), members);
        prop_assert_eq!(junk, !warnings.is_empty());
    }
}

proptest! {
    #![proptest_config(config(16))]

    /// Devices vouch for devices in a random tree, some of them machines,
    /// and the root revokes a random set; the records arrive in any order.
    /// A device counts exactly when every device on its path to the root is
    /// a full, unrevoked device (itself unrevoked too), and every other
    /// certified device is listed as revoked.
    #[test]
    fn a_device_counts_iff_its_vouch_chain_is_unrevoked(
        parents in prop::collection::vec(any::<prop::sample::Index>(), 1..7),
        machines in prop::collection::vec(any::<bool>(), 7),
        revoke in prop::collection::vec(any::<bool>(), 7),
        shuffle in any::<prop::sample::Index>(),
    ) {
        let did = "did:plc:alice";
        let acct = AccountKeys::generate();
        let n = parents.len() + 1;
        let keys: Vec<DeviceKeys> = (0..n).map(|i| DeviceKeys::import(&[u8::try_from(i).unwrap() + 1; 64]).unwrap()).collect();
        let kind = |i: usize| if i > 0 && machines[i] { DeviceKind::Machine } else { DeviceKind::Full };
        // Device 0 is root-certified; device i is vouched for by an earlier one.
        let parent: Vec<Option<usize>> = std::iter::once(None)
            .chain(parents.iter().enumerate().map(|(i, p)| Some(p.index(i + 1))))
            .collect();
        let mut devices: Vec<_> = (0..n)
            .map(|i| match parent[i] {
                None => cert::certify_device(did, acct.root(), &keys[i].public(), "d", kind(i), 1).unwrap(),
                Some(p) => cert::vouch_for_device(did, &keys[p], &keys[i].public(), "d", kind(i), 1).unwrap(),
            })
            .collect();
        devices.rotate_left(shuffle.index(n));
        let revocations = (0..n)
            .filter(|i| revoke[*i])
            .map(|i| cert::revoke_device(did, acct.root(), &keys[i].id(), 2))
            .collect();
        let records = AccountRecords {
            root: Some(cert::sign_root(did, &acct, 1)),
            root_rotations: vec![],
            devices,
            revocations,
        };
        let verified = VerifiedAccount::verify(did, &records, None, &BTreeSet::new()).unwrap();

        for i in 0..n {
            let mut ok = !revoke[i];
            let mut at = i;
            while let Some(p) = parent[at] {
                ok &= !revoke[p] && kind(p) == DeviceKind::Full;
                at = p;
            }
            let id = keys[i].id();
            let certified = verified.devices.contains_key(&id) || verified.revoked_devices.contains_key(&id);
            prop_assert_eq!(verified.devices.contains_key(&id), ok, "device {}", i);
            if !ok && certified {
                prop_assert!(verified.revoked.contains(&id));
            }
            if ok {
                prop_assert_eq!(verified.chain(&records, &id).len(), {
                    let mut d = 0;
                    let mut at = i;
                    while let Some(p) = parent[at] { d += 1; at = p; }
                    d
                });
            }
        }
    }
}

proptest! {
    #![proptest_config(config(64))]

    /// Pairing messages bind sender role and sequence number in AEAD AAD.
    #[test]
    fn pairing_messages_bind_role_and_seq(
        reason in ".*",
        seq in 0u32..100,
        other_seq in 0u32..100,
        joiner_sender in any::<bool>(),
    ) {
        use dern_core::pairing::{PairingPayload, PairingRole, PairingSecret};

        let secret = PairingSecret::generate();
        let role = if joiner_sender { PairingRole::Joiner } else { PairingRole::Sponsor };
        let other_role = if joiner_sender { PairingRole::Sponsor } else { PairingRole::Joiner };
        let msg = secret.seal_message(role, seq, &PairingPayload::Reject { reason: reason.clone() });
        let opened = secret.open_message(role, seq, &msg).unwrap();
        let is_expected = matches!(opened, PairingPayload::Reject { reason: r } if r == reason);
        prop_assert!(is_expected);
        prop_assert!(secret.open_message(other_role, seq, &msg).is_err());
        if other_seq != seq {
            prop_assert!(secret.open_message(role, other_seq, &msg).is_err());
        }
        prop_assert!(PairingSecret::generate().open_message(role, seq, &msg).is_err());
    }
}

proptest! {
    #![proptest_config(config(64))]

    /// `WebAuthn` RP ID / origin validation never panics, enforces PSL suffixes,
    /// requires HTTPS outside localhost, and scopes origins to subdomains.
    #[test]
    fn passkey_rp_and_origin_enforces_psl_and_scope(
        label in "[a-z][a-z0-9-]{0,10}[a-z0-9]",
        sub in "[a-z][a-z0-9]{0,8}",
        tld in prop_oneof![Just("com"), Just("co.uk"), Just("github.io"), Just("pages.dev")],
        arb_rp in ".*",
        arb_origin in ".*",
    ) {
        let _ = validate_rp_and_origin(&arb_rp, &arb_origin);
        let rp = format!("app-{label}.{tld}");
        let exact_https = format!("https://{rp}");
        let sub_https = format!("https://{sub}.{rp}");
        let insecure_http = format!("http://{rp}");
        let sub_rp = format!("{sub}.{rp}");
        prop_assert!(validate_rp_and_origin(&rp, &exact_https).is_ok());
        prop_assert!(validate_rp_and_origin(&rp, &sub_https).is_ok());
        prop_assert!(validate_rp_and_origin(&sub_rp, &exact_https).is_err());
        prop_assert!(validate_rp_and_origin(&rp, &insecure_http).is_err());
        prop_assert!(validate_rp_and_origin(tld, &exact_https).is_err());
        prop_assert!(validate_rp_and_origin(tld, &sub_https).is_err());
    }

    /// Arbitrary input never panics the CXF importer or RP ID validator.
    #[test]
    fn passkey_parsers_never_panic(s in ".*") {
        let _ = import_cxf(&s);
        let _ = passkey::validate_rp_id(&s);
    }

    /// ES256 and EdDSA passkeys round-trip through `WebAuthn` create/get, verification,
    /// #Passkey/#Login item serialization, and FIDO CXF export/import.
    #[test]
    fn passkey_webauthn_item_and_cxf_round_trip(
        use_eddsa in any::<bool>(),
        user_name in "[a-z0-9._-]{1,16}",
        user_handle in prop::collection::vec(any::<u8>(), 1..=64),
        challenge in prop::collection::vec(any::<u8>(), 1..=64),
        now in any::<u64>(),
        flip in any::<prop::sample::Index>(),
    ) {
        let mut req = PasskeyCreateRequest::new(
            "example.com",
            "https://app.example.com",
            Bytes(user_handle),
            user_name,
            Bytes(challenge.clone()),
        );
        req.pub_key_cred_params = if use_eddsa {
            vec![PasskeyAlgorithm::EdDsa.cose_id()]
        } else {
            DEFAULT_PUB_KEY_CRED_PARAMS.to_vec()
        };
        let created = create_credential(&req, now).unwrap();
        let expected_alg = if use_eddsa {
            PasskeyAlgorithm::EdDsa
        } else {
            PasskeyAlgorithm::Es256
        };
        prop_assert_eq!(created.credential.algorithm, expected_alg);
        let att =
            verify_attestation_object(created.attestation_object.as_slice(), "example.com").unwrap();
        prop_assert_eq!(att.credential_id, created.credential_id.clone());
        prop_assert_eq!(att.public_key_cose, created.public_key_cose.clone());

        let mut get_req =
            PasskeyGetRequest::new("example.com", "https://example.com", Bytes(challenge.clone()));
        get_req.allow_credentials = vec![created.credential.credential_id.clone()];
        let assertion = get_assertion(&created.credential, &get_req).unwrap();
        prop_assert!(
            verify_assertion_response(
                created.public_key_cose.as_slice(),
                "example.com",
                "https://example.com",
                &challenge,
                &assertion,
            )
            .is_ok()
        );

        let mut bad_sig = assertion.signature.as_slice().to_vec();
        let idx = flip.index(bad_sig.len());
        bad_sig[idx] ^= 0x01;
        prop_assert!(
            verify_assertion(
                created.public_key_cose.as_slice(),
                "example.com",
                assertion.authenticator_data.as_slice(),
                &assertion.client_data_hash,
                &bad_sig,
            )
            .is_err()
        );

        let standalone = created.credential.to_item_plaintext(None);
        prop_assert!(standalone.has_passkey());
        prop_assert_eq!(
            PasskeyCredential::from_item_plaintext(&standalone).unwrap(),
            created.credential.clone()
        );

        let mut login = ItemPlaintext::new("example", ItemType::parse("#Login").unwrap());
        login.fields.insert("password".into(), "secret".into());
        attach_passkey(&mut login, &created.credential).unwrap();
        prop_assert_eq!(item_passkeys(&login).unwrap(), vec![created.credential.clone()]);
        prop_assert_eq!(
            detach_passkey(&mut login, created.credential.credential_id.as_slice()).unwrap(),
            Some(created.credential.clone())
        );

        let cxf = export_cxf(std::slice::from_ref(&created.credential), now).unwrap();
        prop_assert_eq!(import_cxf(&cxf).unwrap(), vec![created.credential.clone()]);
    }
}

proptest! {
    #![proptest_config(config(64))]

    #[test]
    fn generator_passwords_respect_length_classes_and_ambiguity(
        length in PASSWORD_MIN_LEN..=PASSWORD_MAX_LEN,
        uppercase in any::<bool>(),
        lowercase in any::<bool>(),
        digits in any::<bool>(),
        symbols in any::<bool>(),
        exclude_ambiguous in any::<bool>(),
        custom in prop::option::of("[a-zA-Z0-9!@#]{1,8}"),
    ) {
        let opts = PasswordOptions {
            length,
            uppercase,
            lowercase,
            digits,
            symbols,
            custom_charset: custom.clone(),
            exclude_ambiguous,
        };
        let custom_empty_after_filter = custom.as_deref().is_some_and(|c| {
            !c.is_empty() && exclude_ambiguous && c.chars().all(|ch| "0O1lI".contains(ch))
        });
        let has_any = !custom_empty_after_filter
            && (uppercase || lowercase || digits || symbols || custom.is_some());
        let res = generate_password(&opts);
        if has_any {
            let pw = res.unwrap();
            prop_assert_eq!(pw.chars().count(), length);
            if exclude_ambiguous {
                prop_assert!(!pw.chars().any(|c| "0O1lI".contains(c)));
            }
            if uppercase {
                prop_assert!(pw.chars().any(|c| c.is_ascii_uppercase()));
            }
            if lowercase {
                prop_assert!(pw.chars().any(|c| c.is_ascii_lowercase()));
            }
            if digits {
                prop_assert!(pw.chars().any(|c| c.is_ascii_digit()));
            }
            if symbols {
                let has_sym = pw.chars().any(|c| "!#$%&()*+,-./:;<=>?@[]^_{|}~".contains(c));
                prop_assert!(has_sym);
            }
        } else {
            prop_assert!(res.is_err());
        }
    }

    #[test]
    fn generator_passphrases_pins_tokens_and_strength_invariants(
        words in PASSPHRASE_MIN_WORDS..=PASSPHRASE_MAX_WORDS,
        case_idx in 0usize..4,
        include_number in any::<bool>(),
        include_symbol in any::<bool>(),
        pin_len in PIN_MIN_LEN..=PIN_MAX_LEN,
        avoid_trivial in any::<bool>(),
        token_bytes in API_TOKEN_MIN_BYTES..=API_TOKEN_MAX_BYTES,
        fmt_idx in 0usize..3,
        arbitrary in ".*",
    ) {
        let case = [WordCase::Lower, WordCase::Title, WordCase::Upper, WordCase::RandomWord][case_idx];
        let phrase = generate_passphrase(&PassphraseOptions {
            words,
            separator: "-".into(),
            case,
            include_number,
            include_symbol,
        }).unwrap();
        let parts: Vec<&str> = phrase.split('-').collect();
        prop_assert_eq!(parts.len(), words);
        for part in parts {
            let clean: String = part.chars().filter(char::is_ascii_alphabetic).collect();
            let lower = clean.to_ascii_lowercase();
            prop_assert!(EFF_WORDLIST.binary_search(&lower.as_str()).is_ok());
        }
        if include_number {
            prop_assert!(phrase.chars().any(|c| c.is_ascii_digit()));
        }

        let pin = generate_pin(&PinOptions { length: pin_len, avoid_trivial }).unwrap();
        prop_assert_eq!(pin.len(), pin_len);
        prop_assert!(pin.bytes().all(|b| b.is_ascii_digit()));

        let format = [ApiTokenFormat::Hex, ApiTokenFormat::Base64Url, ApiTokenFormat::UuidV4][fmt_idx];
        let tok = generate_api_token(&ApiTokenOptions {
            format,
            byte_len: token_bytes,
            prefix: None,
        }).unwrap();
        match format {
            ApiTokenFormat::Hex => prop_assert_eq!(tok.len(), token_bytes * 2),
            ApiTokenFormat::Base64Url => {
                prop_assert_eq!(unb64(&tok).unwrap().len(), token_bytes);
            }
            ApiTokenFormat::UuidV4 => prop_assert_eq!(tok.len(), 36),
        }

        let strength = measure_strength(&arbitrary);
        prop_assert!(strength.effective_bits >= 0.0);
        prop_assert!(strength.shannon_bits >= 0.0);
    }

    #[test]
    fn shamir_split_and_combine_round_trips_any_threshold_subset(
        secret in prop::collection::vec(any::<u8>(), 1..128),
        total in 2u8..=8u8,
        offset in 0usize..8usize,
    ) {
        use dern_core::shamir::{combine_shares, split_secret};

        let threshold = 2 + (u8::try_from(offset).unwrap() % (total - 1));
        let shares = split_secret(&secret, threshold, total).unwrap();
        prop_assert_eq!(shares.len(), usize::from(total));

        let k = usize::from(threshold);
        let tail_start = shares.len() - k;
        let head_rec = combine_shares(&shares[..k]).unwrap();
        let tail_rec = combine_shares(&shares[tail_start..]).unwrap();
        prop_assert_eq!(head_rec.as_slice(), secret.as_slice());
        prop_assert_eq!(tail_rec.as_slice(), secret.as_slice());
        prop_assert!(combine_shares(&shares[..k - 1]).is_err());

        let mut dup = shares[..k].to_vec();
        dup[k - 1] = dup[0].clone();
        prop_assert!(combine_shares(&dup).is_err());
    }

    #[test]
    fn workload_subject_glob_handles_wildcards_safely(
        prefix in "[a-z0-9:_-]{1,12}",
        middle in "[a-z0-9:_-]{1,12}",
        suffix in "[a-z0-9:_-]{1,12}",
    ) {
        use dern_core::workload::matches_subject_pattern;

        let subject = format!("{prefix}:{middle}:{suffix}");
        let pattern = format!("{prefix}:*:{suffix}");
        prop_assert!(matches_subject_pattern(&pattern, &subject));
        prop_assert!(matches_subject_pattern(&subject, &subject));
        prop_assert!(!matches_subject_pattern("", &subject));
        prop_assert!(!matches_subject_pattern("*", ""));
    }
}
