//! Comprehensive integration tests for `dern-import`.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::io::Write as _;
use std::sync::Arc;

use aes::Aes256;
use aes::cipher::generic_array::GenericArray;
use aes::cipher::{
    BlockEncrypt, BlockEncryptMut, KeyInit, KeyIvInit, StreamCipher, block_padding::Pkcs7,
};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD as BASE64_STD, URL_SAFE_NO_PAD};
use cbc::Encryptor as CbcEncryptor;
use chacha20::ChaCha20;
use dern_core::encoding::Bytes;
use dern_core::engine::{Engine, PERSONAL_SKEY};
use dern_core::export_auth::{ExportAuthorization, ExportFormat, MAX_EXPORT_REAUTH_AGE_SECS};
use dern_core::item::{CustomFieldKind, ItemType, UrlMatchMode};
use dern_core::nsid;
use dern_core::passkey::{
    PasskeyAlgorithm, PasskeyCreateRequest, PasskeyCredential, PasskeyGetRequest, PasskeyImport,
    create_credential, export_cxf, verify_assertion_response,
};
use dern_core::ports::SystemClock;
use dern_core::ports::memory::{MemoryClient, MemoryNetwork, MemoryTrust};
use dern_core::records::Argon2Params;
use dern_core::totp::totp_at;
use dern_core::vault::VaultRef;
use dern_cue::CueEvaluator;
use dern_cue::core_types;
use dern_import::{
    ApplyOptions, BackupOptions, ConflictReason, DotEnvMode, DuplicatePolicy, ExistingItemSummary,
    ImportError, ImportLimits, ImportSource, KdbxCredentials, PLAINTEXT_CLEANUP_REMINDER,
    PLAINTEXT_EXPORT_WARNING, PlaintextCsvMode, PlaintextExportFormat, ReauthConfirmation,
    WarningCode, apply_import, build_preview, export_backup, export_engine_backup,
    export_plaintext_csv, export_plaintext_csv_authorized, export_plaintext_json,
    export_plaintext_json_authorized, import_1password_csv, import_1pux, import_1pux_with_limits,
    import_apple_passwords_csv, import_backup, import_bitwarden_csv, import_bitwarden_json,
    import_browser_csv, import_chrome_csv, import_cxf_batch, import_dotenv, import_edge_csv,
    import_firefox_csv, import_json_secrets, import_kdbx, import_kdbx_with_limits,
    inspect_backup_header, restore_engine_backup,
};
use flate2::Compression;
use flate2::write::GzEncoder;
use hmac::{Hmac, Mac};
use salsa20::Salsa20;
use sha2::{Digest as _, Sha256, Sha512};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

fn fast_argon2() -> Argon2Params {
    Argon2Params {
        m_cost: Argon2Params::MIN_M_COST,
        t_cost: 1,
        p_cost: 1,
    }
}

async fn make_engine(
    net: &MemoryNetwork,
    did: &str,
) -> Engine<MemoryClient, MemoryTrust, SystemClock> {
    let (engine, _) = Engine::test_account(
        net.client(did, &format!("{did}.test")),
        MemoryTrust::default(),
        SystemClock,
        "workstation",
    )
    .await
    .unwrap();
    engine.with_evaluator(Arc::new(CueEvaluator))
}

fn personal_vault_ref(did: &str) -> VaultRef {
    VaultRef::parse(&format!(
        "at:space/{did}/{}/{PERSONAL_SKEY}",
        nsid::VAULT_SPACE
    ))
    .unwrap()
}

fn sample_p256_raw_and_pkcs8() -> (Vec<u8>, Vec<u8>) {
    let created = create_credential(
        &PasskeyCreateRequest::new(
            "github.com",
            "https://github.com",
            Bytes(vec![0xAB; 32]),
            "alice",
            Bytes(vec![0xCD; 16]),
        ),
        1_700_000_000,
    )
    .unwrap();
    let pkcs8 = created.credential.private_key.as_slice().to_vec();
    (pkcs8.clone(), pkcs8)
}

#[allow(clippy::too_many_lines)] // Comprehensive 1pux ZIP + all 20 CUE core types test fixture.
#[tokio::test]
async fn onepux_zip_all_categories_attachments_passkeys_and_cue_eval() {
    let (_raw, pkcs8_der) = sample_p256_raw_and_pkcs8();
    let pkcs8_b64 = URL_SAFE_NO_PAD.encode(&pkcs8_der);
    let cred_id_b64 = URL_SAFE_NO_PAD.encode([0x11u8; 32]);
    let handle_b64 = URL_SAFE_NO_PAD.encode([0x22u8; 16]);

    let personal_items = vec![
        serde_json::json!({
            "uuid": "item-login",
            "favIndex": 1,
            "createdAt": 1_700_000_000u64,
            "updatedAt": 1_700_000_500u64,
            "state": "active",
            "categoryUuid": "001",
            "overview": {
                "title": "GitHub",
                "url": "https://github.com/login",
                "urls": [
                    { "label": "Primary", "url": "https://github.com/login", "mode": "domain" },
                    { "label": "API", "url": "https://api.github.com", "mode": "host" }
                ],
                "tags": ["dev", "code"]
            },
            "details": {
                "loginFields": [
                    { "value": "alice@example.com", "designation": "username", "id": "username", "name": "username", "fieldType": "T" },
                    { "value": "CorrectHorse123!", "designation": "password", "id": "password", "name": "password", "fieldType": "P" }
                ],
                "notesPlain": "Developer account",
                "passwordHistory": [{ "value": "OldPass99!", "time": 1_690_000_000u64 }],
                "sections": [
                    {
                        "title": "Two-Factor",
                        "fields": [
                            { "title": "One-Time Password", "id": "totp", "value": { "totp": "otpauth://totp/GitHub:alice?secret=JBSWY3DPEHPK3PXP&issuer=GitHub" } },
                            { "title": "Backup Codes", "id": "backup", "guarded": true, "value": { "concealed": "ABCD-EFGH" } },
                            { "title": "Recovery Sheet", "id": "rec_file", "value": { "file": { "documentId": "att2", "fileName": "recovery-codes.txt" } } }
                        ]
                    },
                    {
                        "title": "Passkey",
                        "fields": [
                            {
                                "title": "Passkey",
                                "id": "pk1",
                                "value": {
                                    "passkey": {
                                        "credentialId": cred_id_b64,
                                        "key": pkcs8_b64,
                                        "relyingParty": "github.com",
                                        "rpName": "GitHub",
                                        "userHandle": handle_b64,
                                        "username": "alice",
                                        "userDisplayName": "Alice Example"
                                    }
                                }
                            }
                        ]
                    }
                ]
            }
        }),
        serde_json::json!({
            "uuid": "item-card",
            "categoryUuid": "002",
            "overview": { "title": "Corporate Visa" },
            "details": {
                "sections": [{
                    "title": "Card",
                    "fields": [
                        { "title": "Cardholder Name", "id": "cardholder", "value": { "string": "Alice Example" } },
                        { "title": "Number", "id": "ccnum", "value": { "creditCardNumber": "4111 1111 1111 1111" } },
                        { "title": "Expiry Date", "id": "expiry", "value": { "monthYear": 202_808 } },
                        { "title": "Verification Number", "id": "cvv", "value": { "concealed": "742" } },
                        { "title": "PIN", "id": "pin", "value": { "concealed": "4321" } }
                    ]
                }]
            }
        }),
        serde_json::json!({
            "uuid": "item-note",
            "categoryUuid": "003",
            "overview": { "title": "SSH Instructions" },
            "details": { "notesPlain": "Use hardware security keys." }
        }),
        serde_json::json!({
            "uuid": "item-ident",
            "categoryUuid": "004",
            "overview": { "title": "Alice Identity" },
            "details": {
                "sections": [{
                    "title": "Name",
                    "fields": [
                        { "title": "First Name", "id": "firstname", "value": { "string": "Alice" } },
                        { "title": "Last Name", "id": "lastname", "value": { "string": "Example" } },
                        { "title": "Email", "id": "email", "value": { "email": "alice@example.com" } },
                        { "title": "Phone", "id": "phone", "value": { "phone": "+1-555-0199" } },
                        { "title": "Address", "id": "address", "value": { "address": { "street": "10 Downing St", "city": "London", "state": "LDN", "zip": "SW1A 2AA", "country": "GB" } } }
                    ]
                }]
            }
        }),
        serde_json::json!({
            "uuid": "item-doc",
            "categoryUuid": "006",
            "overview": { "title": "Passport Scan" },
            "details": {
                "notesPlain": "Signed PDF copy",
                "documentAttributes": { "documentId": "doc1", "fileName": "passport.pdf" }
            }
        }),
    ];

    let eng_items = vec![
        serde_json::json!({
            "uuid": "item-db",
            "categoryUuid": "102",
            "overview": { "title": "Prod Postgres" },
            "details": {
                "sections": [{
                    "title": "Connection",
                    "fields": [
                        { "title": "Type", "id": "type", "value": { "menu": "PostgreSQL" } },
                        { "title": "Server", "id": "hostname", "value": { "string": "db.internal" } },
                        { "title": "Port", "id": "port", "value": { "string": "5432" } },
                        { "title": "Database", "id": "database", "value": { "string": "prod" } },
                        { "title": "Username", "id": "username", "value": { "string": "appuser" } },
                        { "title": "Password", "id": "password", "value": { "concealed": "pg-secret" } }
                    ]
                }]
            }
        }),
        serde_json::json!({
            "uuid": "item-api",
            "categoryUuid": "112",
            "overview": { "title": "Stripe Prod" },
            "details": {
                "sections": [{
                    "title": "Credentials",
                    "fields": [
                        { "title": "Credential", "id": "credential", "value": { "concealed": "sk_live_abc123" } },
                        { "title": "Service", "id": "service", "value": { "string": "stripe" } }
                    ]
                }]
            }
        }),
        serde_json::json!({
            "uuid": "item-ssh",
            "categoryUuid": "114",
            "overview": { "title": "Deploy Key" },
            "details": {
                "sections": [{
                    "title": "Key",
                    "fields": [{ "title": "SSH Key", "id": "ssh", "value": { "sshKey": { "privateKey": "-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n-----END OPENSSH PRIVATE KEY-----", "metadata": { "publicKey": "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAA test@dern" } } } }]
                }]
            }
        }),
        serde_json::json!({
            "uuid": "item-bank",
            "categoryUuid": "101",
            "overview": { "title": "Mercury Checking" },
            "details": {
                "sections": [{
                    "title": "Bank",
                    "fields": [
                        { "title": "Bank Name", "id": "bankName", "value": { "string": "Mercury" } },
                        { "title": "Account Type", "id": "accountType", "value": { "menu": "Checking" } },
                        { "title": "Account Number", "id": "accountNo", "value": { "string": "987654321" } }
                    ]
                }]
            }
        }),
        serde_json::json!({
            "uuid": "item-lic",
            "categoryUuid": "100",
            "overview": { "title": "JetBrains" },
            "details": {
                "sections": [{
                    "title": "License",
                    "fields": [
                        { "title": "Product", "id": "productName", "value": { "string": "RustRover" } },
                        { "title": "License Key", "id": "regCode", "value": { "string": "JB-1234-5678" } }
                    ]
                }]
            }
        }),
        serde_json::json!({
            "uuid": "item-srv",
            "categoryUuid": "110",
            "overview": { "title": "Bastion" },
            "details": {
                "sections": [{
                    "title": "Host",
                    "fields": [
                        { "title": "URL", "id": "url", "value": { "string": "bastion.example.com" } },
                        { "title": "Port", "id": "port", "value": { "string": "22" } },
                        { "title": "Username", "id": "username", "value": { "string": "ops" } }
                    ]
                }]
            }
        }),
        serde_json::json!({
            "uuid": "item-wifi",
            "categoryUuid": "109",
            "overview": { "title": "Office WiFi" },
            "details": {
                "sections": [{
                    "title": "WiFi",
                    "fields": [
                        { "title": "Network Name", "id": "networkName", "value": { "string": "DernOffice" } },
                        { "title": "Wireless Password", "id": "wirelessPassword", "value": { "concealed": "wifi-pass-99" } },
                        { "title": "Security", "id": "wirelessSecurity", "value": { "menu": "WPA3" } }
                    ]
                }]
            }
        }),
        serde_json::json!({
            "uuid": "item-mem",
            "categoryUuid": "105",
            "overview": { "title": "ACM" },
            "details": {
                "sections": [{
                    "title": "Membership",
                    "fields": [
                        { "title": "Organization", "id": "orgName", "value": { "string": "ACM" } },
                        { "title": "Membership ID", "id": "membershipNo", "value": { "string": "M-100200" } }
                    ]
                }]
            }
        }),
        serde_json::json!({
            "uuid": "item-secret",
            "categoryUuid": "005",
            "overview": { "title": "Master Token" },
            "details": {
                "loginFields": [
                    { "value": "top-secret-token-value", "designation": "password", "id": "password", "name": "password", "fieldType": "P" }
                ]
            }
        }),
        serde_json::json!({
            "uuid": "item-passport",
            "categoryUuid": "106",
            "overview": { "title": "UK Passport" },
            "details": {
                "sections": [{
                    "title": "Passport",
                    "fields": [
                        { "title": "Number", "id": "number", "value": { "string": "P99887766" } },
                        { "title": "Country", "id": "issuingCountry", "value": { "string": "GBR" } },
                        { "title": "Surname", "id": "surname", "value": { "string": "Example" } },
                        { "title": "Given Names", "id": "givenNames", "value": { "string": "Alice" } },
                        { "title": "Date of Birth", "id": "birthDate", "value": { "string": "1990-05-15" } },
                        { "title": "Expires", "id": "expiryDate", "value": { "string": "2032-05-15" } }
                    ]
                }]
            }
        }),
        serde_json::json!({
            "uuid": "item-dl",
            "categoryUuid": "103",
            "overview": { "title": "Driver Licence" },
            "details": {
                "sections": [{
                    "title": "Licence",
                    "fields": [
                        { "title": "Number", "id": "number", "value": { "string": "DL-445566" } },
                        { "title": "Country", "id": "country", "value": { "string": "GB" } },
                        { "title": "Surname", "id": "surname", "value": { "string": "Example" } },
                        { "title": "Given Names", "id": "givenNames", "value": { "string": "Alice" } },
                        { "title": "Expires", "id": "expiryDate", "value": { "string": "2030-01-01" } }
                    ]
                }]
            }
        }),
        serde_json::json!({
            "uuid": "item-med",
            "categoryUuid": "113",
            "overview": { "title": "Annual Checkup" },
            "details": {
                "sections": [{
                    "title": "Medical",
                    "fields": [
                        { "title": "Patient", "id": "patientName", "value": { "string": "Alice Example" } },
                        { "title": "Blood Type", "id": "bloodType", "value": { "string": "O+" } }
                    ]
                }]
            }
        }),
        serde_json::json!({
            "uuid": "item-wallet",
            "categoryUuid": "115",
            "overview": { "title": "Hardware Wallet" },
            "details": {
                "sections": [{
                    "title": "Wallet",
                    "fields": [
                        { "title": "Wallet Name", "id": "walletName", "value": { "string": "Ledger" } },
                        { "title": "Seed Phrase", "id": "seedPhrase", "value": { "concealed": "word1 word2 word3" } },
                        { "title": "Private Key", "id": "privateKey", "value": { "concealed": "0xdeadbeef" } }
                    ]
                }]
            }
        }),
        serde_json::json!({
            "uuid": "item-standalone-pk",
            "categoryUuid": "116",
            "overview": { "title": "Standalone Passkey" },
            "details": {
                "sections": [{
                    "title": "Passkey",
                    "fields": [{
                        "title": "Passkey",
                        "id": "pk2",
                        "value": {
                            "passkey": {
                                "credentialId": URL_SAFE_NO_PAD.encode([0x19u8; 32]),
                                "key": pkcs8_b64,
                                "relyingParty": "example.org",
                                "rpName": "Example",
                                "userHandle": handle_b64,
                                "username": "alice-standalone"
                            }
                        }
                    }]
                }]
            }
        }),
    ];

    let export_data = serde_json::json!({
        "accounts": [{
            "attrs": { "name": "Alice", "accountName": "Alice" },
            "vaults": [
                { "attrs": { "name": "Personal" }, "items": personal_items },
                { "attrs": { "name": "Engineering" }, "items": eng_items }
            ]
        }]
    });

    let pdf_bytes = b"%PDF-1.4\nsynthetic-passport-scan\n%%EOF";
    let rec_bytes = b"BACKUP-1111-2222\n";

    let mut zip_buf = Vec::new();
    {
        let mut w = ZipWriter::new(std::io::Cursor::new(&mut zip_buf));
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        w.start_file("export.attributes", opts).unwrap();
        w.write_all(br#"{"version":3}"#).unwrap();
        w.start_file("export.data", opts).unwrap();
        w.write_all(serde_json::to_string(&export_data).unwrap().as_bytes())
            .unwrap();
        w.start_file("files/doc1__passport.pdf", opts).unwrap();
        w.write_all(pdf_bytes).unwrap();
        w.start_file("files/att2__recovery-codes.txt", opts)
            .unwrap();
        w.write_all(rec_bytes).unwrap();
        w.finish().unwrap();
    }

    let batch = import_1pux(&zip_buf).unwrap();
    assert_eq!(batch.source, ImportSource::OnePassword1Pux);
    assert_eq!(batch.vaults.len(), 2);
    assert_eq!(batch.total_items(), 19);
    assert_eq!(batch.total_attachments(), 2);
    assert_eq!(batch.total_passkeys(), 2);

    let github = &batch.vaults[0].items[0];
    assert_eq!(github.plaintext.kind.as_str(), "#Login");
    assert!(github.plaintext.favorite);
    assert_eq!(github.plaintext.tags, vec!["dev", "code"]);
    assert_eq!(github.plaintext.urls.len(), 2);
    assert_eq!(github.plaintext.urls[1].mode, UrlMatchMode::Host);
    assert!(github.plaintext.has_totp());
    assert_eq!(github.history.len(), 1);
    assert_eq!(github.attachments.len(), 1);
    assert_eq!(github.attachments[0].filename, "recovery-codes.txt");
    assert_eq!(github.attachments[0].bytes.as_slice(), rec_bytes);

    let doc = &batch.vaults[0].items[4];
    assert_eq!(doc.plaintext.kind.as_str(), "#Document");
    assert_eq!(doc.attachments.len(), 1);
    assert_eq!(doc.attachments[0].filename, "passport.pdf");
    assert_eq!(doc.attachments[0].mime_type, "application/pdf");
    assert_eq!(doc.attachments[0].bytes.as_slice(), pdf_bytes);

    // Apply directly into a real Engine with CUE core types enforced!
    let net = MemoryNetwork::new();
    let engine = make_engine(&net, "did:plc:alice").await;
    let personal = personal_vault_ref("did:plc:alice");
    let all_types = core_types::names();
    let cfg = core_types::module_with(&all_types).unwrap();
    engine
        .put_config(&personal, cfg.clone(), None)
        .await
        .unwrap();

    let report = apply_import(&engine, &batch, &ApplyOptions::default())
        .await
        .unwrap();
    let saved = engine.get_item(&personal, "GitHub").await.unwrap();
    assert_eq!(saved.plaintext.past_passwords[0].value, "OldPass99!");
    assert_eq!(saved.plaintext.past_passwords[0].time, 1_690_000_000);
    assert!(!saved.value.to_string().contains("OldPass99!"));
    assert_eq!(report.written_items, 19);
    assert_eq!(report.uploaded_attachments, 2);
    assert_eq!(report.imported_passkeys, 2);
    assert_eq!(report.created_vaults.len(), 1);
    assert_eq!(report.created_vaults[0].0, "Engineering");

    // Set CUE core types on Engineering vault too and evaluate!
    let eng_vault = report.created_vaults[0].1.clone();
    engine.put_config(&eng_vault, cfg, None).await.unwrap();
    let eval_personal = engine.evaluate(&personal).await.unwrap();
    assert!(eval_personal.items.contains_key("GitHub"));
    assert!(eval_personal.items.contains_key("Corporate Visa"));
    let eval_eng = engine.evaluate(&eng_vault).await.unwrap();
    assert_eq!(
        eval_eng.items["Prod Postgres"]["url"],
        "postgres://appuser:pg-secret@db.internal:5432/prod"
    );

    // Verify downloaded attachment matches original bytes verbatim.
    let doc_item = engine.get_item(&personal, "Passport Scan").await.unwrap();
    assert_eq!(doc_item.plaintext.attachments.len(), 1);
    let (meta, dl_bytes) = engine
        .download_attachment(
            &personal,
            "Passport Scan",
            &doc_item.plaintext.attachments[0].blob_id,
        )
        .await
        .unwrap();
    assert_eq!(meta.filename, "passport.pdf");
    assert_eq!(dl_bytes.as_slice(), pdf_bytes);

    // Verify imported passkey signs a real WebAuthn assertion via Engine!
    let challenge = Bytes(b"login-challenge-from-github-server".to_vec());
    let req = PasskeyGetRequest::new("github.com", "https://github.com", challenge.clone());
    let (entry, assertion) = engine
        .get_passkey_assertion(Some(&personal), &req, Some("GitHub"), true)
        .await
        .unwrap();
    assert!(entry.attached);
    verify_assertion_response(
        entry.credential.public_key_cose.as_slice(),
        "github.com",
        "https://github.com",
        challenge.as_slice(),
        &assertion,
    )
    .unwrap();

    // A separate, empty PDS and keyring must suffice to restore this archive.
    let archive = export_engine_backup(
        &engine,
        "synthetic",
        &BackupOptions {
            account_did: None,
            created_at: 1_700_123_456,
            argon2: fast_argon2(),
        },
    )
    .await
    .unwrap();
    drop(engine);
    drop(net);
    let restored = make_engine(&MemoryNetwork::new(), "did:plc:restored").await;
    let (_, report) =
        restore_engine_backup(&restored, &archive, "synthetic", &ApplyOptions::default())
            .await
            .unwrap();
    assert_eq!(report.written_items, 19);
    assert_eq!(report.uploaded_attachments, 2);
    assert_eq!(report.imported_passkeys, 2);
    let target = personal_vault_ref("did:plc:restored");
    let login = restored.get_item(&target, "GitHub").await.unwrap();
    assert_eq!(
        login.plaintext.past_passwords,
        saved.plaintext.past_passwords
    );
    let doc = restored.get_item(&target, "Passport Scan").await.unwrap();
    let (_, bytes) = restored
        .download_attachment(
            &target,
            "Passport Scan",
            &doc.plaintext.attachments[0].blob_id,
        )
        .await
        .unwrap();
    assert_eq!(bytes.as_slice(), pdf_bytes);
    let (_, signed) = restored
        .get_passkey_assertion(Some(&target), &req, Some("GitHub"), true)
        .await
        .unwrap();
    verify_assertion_response(
        entry.credential.public_key_cose.as_slice(),
        "github.com",
        "https://github.com",
        challenge.as_slice(),
        &signed,
    )
    .unwrap();
}

#[test]
fn onepux_rejects_zip_slip_symlinks_and_zip_bombs() {
    // 1. Zip-slip `../`
    let mut traversal_zip = Vec::new();
    {
        let mut w = ZipWriter::new(std::io::Cursor::new(&mut traversal_zip));
        let opts = SimpleFileOptions::default();
        w.start_file("../../etc/passwd", opts).unwrap();
        w.write_all(b"root:x:0:0").unwrap();
        w.finish().unwrap();
    }
    let err = import_1pux(&traversal_zip).unwrap_err();
    assert!(matches!(err, ImportError::Security { .. }));

    // 2. Absolute path
    let mut abs_zip = Vec::new();
    {
        let mut w = ZipWriter::new(std::io::Cursor::new(&mut abs_zip));
        let opts = SimpleFileOptions::default();
        w.start_file("/etc/shadow", opts).unwrap();
        w.write_all(b"nope").unwrap();
        w.finish().unwrap();
    }
    let err = import_1pux(&abs_zip).unwrap_err();
    assert!(matches!(err, ImportError::Security { .. }));

    // 3. Symlink entry
    let mut symlink_zip = Vec::new();
    {
        let mut w = ZipWriter::new(std::io::Cursor::new(&mut symlink_zip));
        w.add_symlink(
            "files/link.txt",
            "/etc/passwd",
            SimpleFileOptions::default(),
        )
        .unwrap();
        w.finish().unwrap();
    }
    let err = import_1pux(&symlink_zip).unwrap_err();
    assert!(matches!(err, ImportError::Security { .. }));

    // 4. Zip bomb (high-ratio zero-filled deflate payload)
    let mut bomb_zip = Vec::new();
    {
        let mut w = ZipWriter::new(std::io::Cursor::new(&mut bomb_zip));
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        w.start_file("export.data", opts).unwrap();
        w.write_all(br#"{"accounts":[]}"#).unwrap();
        w.start_file("files/bomb.bin", opts).unwrap();
        w.write_all(&vec![0u8; 4 * 1024 * 1024]).unwrap();
        w.finish().unwrap();
    }
    // Check both total-decompressed cap and compression-ratio bomb protection!
    let tight_total = ImportLimits {
        max_total_decompressed_bytes: 512 * 1024,
        ..ImportLimits::default()
    };
    assert!(matches!(
        import_1pux_with_limits(&bomb_zip, &tight_total),
        Err(ImportError::Security { .. })
    ));

    let tight_ratio = ImportLimits {
        max_compression_ratio: 20,
        ratio_threshold_bytes: 256 * 1024,
        ..ImportLimits::default()
    };
    assert!(matches!(
        import_1pux_with_limits(&bomb_zip, &tight_ratio),
        Err(ImportError::Security { .. })
    ));
}

#[test]
fn onepux_multi_account_vault_names_drop_control_characters() {
    let note = |uuid: &str| {
        serde_json::json!({
            "uuid": uuid,
            "categoryUuid": "003",
            "overview": { "title": "Note" },
            "details": { "notesPlain": "hello" }
        })
    };
    let export_data = serde_json::json!({
        "accounts": [
            {
                "attrs": { "name": "\u{1b}[31mEvil\r\nCorp\u{0}", "accountName": "evil" },
                "vaults": [{ "attrs": { "name": "Shared" }, "items": [note("a")] }]
            },
            {
                "attrs": { "name": "\u{7}\u{1b}", "accountName": "Fallback\u{1b}" },
                "vaults": [{ "attrs": { "name": "Team" }, "items": [note("b")] }]
            }
        ]
    });
    let mut zip_buf = Vec::new();
    {
        let mut w = ZipWriter::new(std::io::Cursor::new(&mut zip_buf));
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        w.start_file("export.data", opts).unwrap();
        w.write_all(serde_json::to_string(&export_data).unwrap().as_bytes())
            .unwrap();
        w.finish().unwrap();
    }

    let batch = import_1pux(&zip_buf).unwrap();
    let names: Vec<&str> = batch.vaults.iter().map(|v| v.name.as_str()).collect();
    assert_eq!(names, ["[31mEvilCorp / Shared", "Fallback / Team"]);
    for name in names {
        assert!(!name.chars().any(char::is_control), "{name:?}");
    }
}

#[test]
fn onepassword_csv_import() {
    let op_csv = "\
Title,Url,Username,Password,OTPAuth,Favorite,Archived,Tags,Notes,Vault,Type
AWS Console,https://console.aws.amazon.com,admin,S3cret!,JBSWY3DPEHPK3PXP,true,false,\"cloud;prod\",Root IAM,Cloud,Login
Old Note,,,, ,false,true,legacy,Archived text,Personal,Secure Note
";
    let op_batch = import_1password_csv(op_csv).unwrap();
    assert_eq!(op_batch.source, ImportSource::OnePasswordCsv);
    assert_eq!(op_batch.total_items(), 2);
    assert_eq!(op_batch.vaults[0].name, "Cloud");
    assert!(op_batch.vaults[0].items[0].plaintext.favorite);
    assert!(op_batch.vaults[1].items[0].plaintext.archived);
}

fn sample_bitwarden_json(pkcs8: &[u8]) -> String {
    let bw_json = serde_json::json!({
        "encrypted": false,
        "folders": [{ "id": "f1", "name": "Work" }],
        "collections": [{ "id": "c1", "name": "Platform" }],
        "items": [
            {
                "id": "1",
                "folderId": "f1",
                "collectionIds": ["c1"],
                "type": 1,
                "name": "GitLab",
                "notes": "Self-hosted",
                "favorite": true,
                "creationDate": "2024-01-02T03:04:05Z",
                "revisionDate": "2024-06-01T10:00:00Z",
                "login": {
                    "uris": [
                        { "match": 0, "uri": "https://gitlab.example.com" },
                        { "match": 5, "uri": "https://internal.gitlab.example.com" },
                        { "match": 4, "uri": "^https://.*\\.gitlab\\.example\\.com$" }
                    ],
                    "username": "alice",
                    "password": "bw-password",
                    "totp": "otpauth://totp/GitLab:alice?secret=JBSWY3DPEHPK3PXP",
                    "fido2Credentials": [{
                        "credentialId": URL_SAFE_NO_PAD.encode([0x77u8; 32]),
                        "keyValue": URL_SAFE_NO_PAD.encode(pkcs8),
                        "rpId": "gitlab.example.com",
                        "rpName": "GitLab",
                        "userHandle": URL_SAFE_NO_PAD.encode([0x88u8; 16]),
                        "userName": "alice"
                    }]
                },
                "fields": [
                    { "name": "Token", "value": "glpat-xyz", "type": 1 },
                    { "name": "Env", "value": "prod", "type": 0 }
                ]
            },
            {
                "id": "2",
                "folderId": "f1",
                "type": 3,
                "name": "Company Card",
                "card": {
                    "cardholderName": "Alice Example",
                    "brand": "Mastercard",
                    "number": "5500-0000-0000-0004",
                    "expMonth": "5",
                    "expYear": "2029",
                    "code": "888"
                }
            },
            {
                "id": "3",
                "type": 4,
                "name": "Alice Profile",
                "identity": {
                    "firstName": "Alice",
                    "lastName": "Example",
                    "email": "alice@example.com",
                    "address1": "1 Main St",
                    "city": "Austin",
                    "state": "TX",
                    "postalCode": "78701",
                    "country": "US",
                    "ssn": "123-45-6789"
                }
            },
            {
                "id": "4",
                "type": 5,
                "name": "Bastion SSH",
                "sshKey": {
                    "privateKey": "-----BEGIN OPENSSH PRIVATE KEY-----\nxyz\n-----END OPENSSH PRIVATE KEY-----",
                    "publicKey": "ssh-ed25519 AAAA alice@dern"
                }
            }
        ]
    });
    serde_json::to_string(&bw_json).unwrap()
}

#[test]
fn bitwarden_json_import() {
    let (_raw, pkcs8) = sample_p256_raw_and_pkcs8();
    let bw_batch = import_bitwarden_json(&sample_bitwarden_json(&pkcs8)).unwrap();
    assert_eq!(bw_batch.total_items(), 4);
    assert_eq!(bw_batch.total_passkeys(), 1);
    assert!(
        bw_batch
            .warnings
            .iter()
            .any(|w| w.code == WarningCode::UnsupportedFeature)
    );
    let gitlab = &bw_batch.vaults[0].items[0];
    assert_eq!(gitlab.vault_name, "Platform");
    assert_eq!(gitlab.plaintext.urls.len(), 2);
    assert_eq!(gitlab.plaintext.urls[1].mode, UrlMatchMode::Never);
    assert_eq!(
        gitlab.plaintext.sections[0].fields[0].kind,
        CustomFieldKind::Concealed
    );
    assert!(
        gitlab
            .plaintext
            .sections
            .iter()
            .any(|s| s.title == "Regex URIs")
    );

    assert!(matches!(
        import_bitwarden_json(r#"{"encrypted":true,"items":[]}"#),
        Err(ImportError::Unsupported(_))
    ));
}

#[test]
fn bitwarden_csv_import() {
    let bw_csv = "\
folder,favorite,type,name,notes,fields,reprompt,login_uri,login_username,login_password,login_totp
Finance,1,login,Stripe,Billing,\"Team: Payments\",0,https://dashboard.stripe.com,alice,stripe-pw,JBSWY3DPEHPK3PXP
";
    let bw_csv_batch = import_bitwarden_csv(bw_csv).unwrap();
    assert_eq!(bw_csv_batch.vaults[0].name, "Finance");
    assert!(bw_csv_batch.vaults[0].items[0].plaintext.favorite);
    assert_eq!(
        bw_csv_batch.vaults[0].items[0].plaintext.fields["password"],
        "stripe-pw"
    );
    // The CSV does not say which custom fields Bitwarden hid.
    let team = &bw_csv_batch.vaults[0].items[0].plaintext.sections[0].fields[0];
    assert_eq!(
        (team.label.as_str(), team.kind),
        ("Team", CustomFieldKind::Concealed)
    );
}

#[test]
fn browser_csv_dotenv_json_and_cxf() {
    let apple_csv = "\u{feff}Title,URL,Username,Password,Notes,OTPAuth\n\
        iCloud,https://icloud.com,alice@icloud.com,apple-pw,Main,otpauth://totp/Apple?secret=JBSWY3DPEHPK3PXP\n";
    let apple = import_apple_passwords_csv(apple_csv).unwrap();
    assert_eq!(apple.source, ImportSource::ApplePasswordsCsv);
    assert!(apple.vaults[0].items[0].plaintext.has_totp());

    let auto_apple = import_browser_csv(apple_csv).unwrap();
    assert_eq!(auto_apple.source, ImportSource::ApplePasswordsCsv);

    let chrome_csv = "name,url,username,password,note\nGitHub,https://github.com,alice,gh-pw,Dev\n";
    assert_eq!(import_chrome_csv(chrome_csv).unwrap().total_items(), 1);
    assert_eq!(
        import_edge_csv(
            "title,url,username,password,note\nPortal,https://portal.ms,alice,edge-pw,\n"
        )
        .unwrap()
        .total_items(),
        1
    );

    let ff_csv = "url,username,password,httpRealm,formActionOrigin,guid,timeCreated,timeLastUsed,timePasswordChanged\n\
        https://mozilla.org/login,alice,ff-pw,,https://mozilla.org,{abc},1700000000000,1700000100000,1700000200000\n";
    let ff = import_firefox_csv(ff_csv).unwrap();
    assert_eq!(ff.vaults[0].items[0].plaintext.name, "mozilla.org (alice)");
    assert_eq!(ff.vaults[0].items[0].plaintext.created_at, 1_700_000_000);
    assert_eq!(
        import_browser_csv(ff_csv).unwrap().source,
        ImportSource::FirefoxCsv
    );

    let dotenv = r#"
# App secrets
export DATABASE_URL="postgres://app:s3cret@db.internal:5432/prod"
STRIPE_API_KEY='sk_live_12345'
APP_PORT=8080 # inline comment
MULTILINE="line1\nline2"
bad-key=ignored_from_env_fields
"#;
    let env_single =
        import_dotenv(dotenv, "Backend", "app-env", DotEnvMode::SingleEnvItem).unwrap();
    assert_eq!(env_single.total_items(), 1);
    assert_eq!(
        env_single.vaults[0].items[0].plaintext.fields["MULTILINE"],
        "line1\nline2"
    );
    assert_eq!(
        env_single.vaults[0].items[0].plaintext.fields["APP_PORT"],
        "8080"
    );
    assert_eq!(env_single.warnings.len(), 1);

    let env_split = import_dotenv(dotenv, "Backend", "app-env", DotEnvMode::SmartSplit).unwrap();
    assert_eq!(env_split.total_items(), 3);
    assert_eq!(
        env_split.vaults[0].items[0].plaintext.kind.as_str(),
        "#Database"
    );
    assert_eq!(
        env_split.vaults[0].items[1].plaintext.kind.as_str(),
        "#ApiKey"
    );
    assert_eq!(env_split.vaults[0].items[2].plaintext.kind.as_str(), "#Env");

    let json_sec =
        import_json_secrets(r#"{"API_TOKEN":"tok","RETRIES":3}"#, "Backend", "cfg").unwrap();
    assert_eq!(json_sec.vaults[0].items[0].plaintext.fields["RETRIES"], "3");

    // FIDO CXF batch import
    let c1 = create_credential(
        &PasskeyCreateRequest::new(
            "github.com",
            "https://github.com",
            Bytes(vec![1; 16]),
            "alice",
            Bytes(vec![2; 32]),
        ),
        1_700_000_000,
    )
    .unwrap();
    let mut r2 = PasskeyCreateRequest::new(
        "example.org",
        "https://example.org",
        Bytes(vec![3; 16]),
        "bob",
        Bytes(vec![4; 32]),
    );
    r2.pub_key_cred_params = vec![-8];
    let c2 = create_credential(&r2, 1_700_000_001).unwrap();
    let cxf_json = export_cxf(
        &[c1.credential.clone(), c2.credential.clone()],
        1_700_000_002,
    )
    .unwrap();
    let cxf_batch = import_cxf_batch(&cxf_json, "Passkeys").unwrap();
    assert_eq!(cxf_batch.total_items(), 2);
    assert_eq!(cxf_batch.total_passkeys(), 2);
}

#[allow(clippy::too_many_lines)] // Builds real encrypted synthetic KDBX 3.1 and 4.0 binary test databases.
#[test]
fn kdbx_v3_and_v4_decrypt_keyfiles_attachments_history_and_tamper_rejection() {
    let raw_keyfile = [0x5Au8; 32];
    let v2_xml_key = [0x9Bu8; 32];
    let v2_hash = &Sha256::digest(v2_xml_key)[..4];
    let v2_xml_keyfile = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\
         <KeyFile><Meta><Version>2.0</Version></Meta>\
         <Key><Data Hash=\"{}\">{}</Data></Key></KeyFile>",
        hex_str(v2_hash),
        hex_str(&v2_xml_key),
    );

    // 1. KDBX 3.1 with AES-256-CBC + AES-KDF + Salsa20 inner stream + raw 32-byte keyfile + attachment + history
    let kdbx3 = build_synthetic_kdbx3("hunter2", Some(&raw_keyfile), false);
    let parsed3 = import_kdbx(
        &kdbx3,
        &KdbxCredentials::with_password_and_keyfile("hunter2", &raw_keyfile),
    )
    .unwrap();
    assert_eq!(parsed3.source, ImportSource::KeePassKdbx);
    assert_eq!(parsed3.total_items(), 2);
    let kp_login = parsed3
        .vaults
        .iter()
        .flat_map(|v| &v.items)
        .find(|i| i.plaintext.name == "Keepass Login")
        .unwrap();
    assert_eq!(kp_login.plaintext.fields["password"], "kdbx3-secret&<1>");
    assert_eq!(kp_login.history.len(), 1);
    assert_eq!(kp_login.history[0].fields["password"], "old-kdbx3-pw");
    assert_eq!(kp_login.attachments.len(), 1);
    assert_eq!(
        kp_login.attachments[0].bytes.as_slice(),
        b"kdbx3-attachment"
    );

    // Wrong password / wrong keyfile rejected cleanly.
    assert!(matches!(
        import_kdbx(
            &kdbx3,
            &KdbxCredentials::with_password_and_keyfile("wrong", &raw_keyfile)
        ),
        Err(ImportError::Decrypt(_))
    ));
    assert!(matches!(
        import_kdbx(&kdbx3, &KdbxCredentials::with_password("hunter2")),
        Err(ImportError::Decrypt(_))
    ));

    // 2. KDBX 4.0 with Argon2id + ChaCha20-IETF + ChaCha20 inner stream + XML v2 keyfile + inner header attachment
    let kdbx4_argon2id =
        build_synthetic_kdbx4("kdbx4-pw", Some(&v2_xml_key), Algorithm::Argon2id, false);
    let parsed4 = import_kdbx(
        &kdbx4_argon2id,
        &KdbxCredentials::with_password_and_keyfile("kdbx4-pw", v2_xml_keyfile.as_bytes()),
    )
    .unwrap();
    assert_eq!(parsed4.total_items(), 2);
    let item4 = parsed4
        .vaults
        .iter()
        .flat_map(|v| &v.items)
        .find(|i| i.plaintext.name == "KDBX4 Entry")
        .unwrap();
    assert_eq!(item4.plaintext.fields["password"], "kdbx4-s3cret!");
    assert!(item4.plaintext.has_totp());
    assert_eq!(item4.attachments.len(), 1);
    assert_eq!(item4.attachments[0].bytes.as_slice(), b"kdbx4-inner-blob");
    assert!(item4.plaintext.created_at > 1_600_000_000);

    // 3. KDBX 4.0 with Argon2d + AES-256-CBC + password only
    let db4_aes_cbc = build_synthetic_kdbx4("argon2d-pw", None, Algorithm::Argon2d, true);
    let parsed_d =
        import_kdbx(&db4_aes_cbc, &KdbxCredentials::with_password("argon2d-pw")).unwrap();
    assert_eq!(parsed_d.total_items(), 2);

    // Tampered KDBX4 byte rejected.
    let mut tampered_kdbx4 = kdbx4_argon2id.clone();
    let last = tampered_kdbx4.len() - 5;
    tampered_kdbx4[last] ^= 0xFF;
    assert!(
        import_kdbx(
            &tampered_kdbx4,
            &KdbxCredentials::with_password_and_keyfile("kdbx4-pw", v2_xml_keyfile.as_bytes()),
        )
        .is_err()
    );

    // Tampered XML v2 keyfile Hash rejected.
    let bad_keyfile = v2_xml_keyfile.replace(&hex_str(v2_hash), "00000000");
    assert!(matches!(
        import_kdbx(
            &kdbx4_argon2id,
            &KdbxCredentials::with_password_and_keyfile("kdbx4-pw", bad_keyfile.as_bytes()),
        ),
        Err(ImportError::Malformed { .. })
    ));

    // Malicious / excessive Argon2 memory parameters rejected before hashing.
    let tight_kdf = ImportLimits {
        max_kdf_memory_bytes: 1024 * 1024, // 1 MiB, lower than synthetic 16 MiB KDBX4 header
        ..ImportLimits::default()
    };
    assert!(matches!(
        import_kdbx_with_limits(
            &kdbx4_argon2id,
            &KdbxCredentials::with_password_and_keyfile("kdbx4-pw", v2_xml_keyfile.as_bytes()),
            &tight_kdf,
        ),
        Err(ImportError::Security { .. })
    ));
}

#[allow(clippy::too_many_lines)]
// Comprehensive KDBX v3/v4 cipher, KDF, compression, keyfile, TOTP, and Recycle Bin compatibility matrix.
#[test]
fn kdbx_v3_and_v4_comprehensive_compatibility_matrix() {
    // Verify Twofish-256 test cipher key schedule against Schneier's 256-bit KAT intermediate vector.
    let kat_tf = Twofish256Test::new(&[
        0x01, 0x23, 0x45, 0x67, 0x89, 0xAB, 0xCD, 0xEF, 0xFE, 0xDC, 0xBA, 0x98, 0x76, 0x54, 0x32,
        0x10, 0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xAA, 0xBB, 0xCC, 0xDD,
        0xEE, 0xFF,
    ]);
    assert_eq!(
        kat_tf.sbox_key,
        [
            0xF2, 0xF6, 0x9F, 0xB8, 0x4B, 0xBC, 0x55, 0xB2, 0x61, 0x10, 0x66, 0x45, 0xF7, 0x47,
            0x44, 0x8E,
        ]
    );
    assert_eq!(kat_tf.subkeys[0], 0x5EC7_69BF);
    assert_eq!(kat_tf.subkeys[39], 0xF0D5_4DCD);

    let raw_key = [0x6Bu8; 32];
    let v1_key = [0x7Cu8; 32];
    let v1_xml_keyfile = make_v1_xml_keyfile(&v1_key);
    let v2_key = [0x8Du8; 32];
    let v2_xml_keyfile = make_v2_xml_keyfile(&v2_key);
    let hex_key = [0x9Eu8; 32];
    let hex_keyfile = hex_str(&hex_key);
    let bare_keyfile = b"arbitrary-bare-keyfile-contents-for-sha256-derivation";
    let bare_key_hash: [u8; 32] = Sha256::digest(bare_keyfile).into();

    // 1. KDBX 3.1: password-only, AES-256-CBC, AES-KDF, Gzip, Salsa20 inner stream,
    //    nested groups, Recycle Bin, history, compressed & uncompressed attachments,
    //    custom fields, otpauth:// + TOTP Seed/Settings, and SSH key.
    let kdbx3_pw = build_kdbx3_custom(
        TestOuterCipher::Aes256Cbc,
        true,
        TestInnerCipher::Salsa20,
        16,
        composite_key(Some("pw-only-3"), None),
        |protected_key, inner_kind| build_rich_kdbx_xml(protected_key, inner_kind, true, false),
    );
    let b3_pw = import_kdbx(&kdbx3_pw, &KdbxCredentials::with_password("pw-only-3")).unwrap();
    assert_rich_kdbx_batch(&b3_pw);

    // 2. KDBX 3.1: uncompressed XML (CompressionFlags = 0) + ChaCha20 inner stream + XML v1 keyfile + password.
    let kdbx3_uncompressed = build_kdbx3_custom(
        TestOuterCipher::Aes256Cbc,
        false,
        TestInnerCipher::ChaCha20,
        16,
        composite_key(Some("pw-v1"), Some(&v1_key)),
        |protected_key, inner_kind| build_rich_kdbx_xml(protected_key, inner_kind, true, false),
    );
    let b3_uncomp = import_kdbx(
        &kdbx3_uncompressed,
        &KdbxCredentials::with_password_and_keyfile("pw-v1", v1_xml_keyfile.as_bytes()),
    )
    .unwrap();
    assert_rich_kdbx_batch(&b3_uncomp);

    // 3. KDBX 3.1: Twofish-256-CBC + keyfile-only (64-char ASCII hex keyfile) + Gzip.
    let kdbx3_twofish = build_kdbx3_custom(
        TestOuterCipher::TwofishCbc,
        true,
        TestInnerCipher::Salsa20,
        16,
        composite_key(None, Some(&hex_key)),
        |protected_key, inner_kind| build_rich_kdbx_xml(protected_key, inner_kind, true, false),
    );
    let b3_tf = import_kdbx(
        &kdbx3_twofish,
        &KdbxCredentials::with_keyfile(hex_keyfile.as_bytes()),
    )
    .unwrap();
    assert_rich_kdbx_batch(&b3_tf);

    // 4. KDBX 3.1: ChaCha20 outer cipher + bare keyfile + password + Plain inner stream.
    let kdbx3_chacha = build_kdbx3_custom(
        TestOuterCipher::ChaCha20,
        true,
        TestInnerCipher::Plain,
        16,
        composite_key(Some("pw-bare"), Some(&bare_key_hash)),
        |protected_key, inner_kind| build_rich_kdbx_xml(protected_key, inner_kind, true, false),
    );
    let b3_cc = import_kdbx(
        &kdbx3_chacha,
        &KdbxCredentials::with_password_and_keyfile("pw-bare", bare_keyfile),
    )
    .unwrap();
    assert_rich_kdbx_batch(&b3_cc);

    // 5. KDBX 4.0: Argon2id + ChaCha20 + ChaCha20 inner stream + XML v2 keyfile + Gzip.
    let v4_chacha_id = build_kdbx4_custom(
        TestOuterCipher::ChaCha20,
        true,
        TestKdbx4Kdf::Argon2id,
        1,
        u64::from(Argon2Params::MIN_M_COST) * 1024,
        1,
        composite_key(Some("pw-v2-4"), Some(&v2_key)),
        build_rich_kdbx4_inner_payload(TestInnerCipher::ChaCha20),
    );
    let batch_v4_id = import_kdbx(
        &v4_chacha_id,
        &KdbxCredentials::with_password_and_keyfile("pw-v2-4", v2_xml_keyfile.as_bytes()),
    )
    .unwrap();
    assert_rich_kdbx_batch(&batch_v4_id);

    // 6. KDBX 4.0: Argon2d + AES-256-CBC + password-only + Gzip.
    let v4_aes_d = build_kdbx4_custom(
        TestOuterCipher::Aes256Cbc,
        true,
        TestKdbx4Kdf::Argon2d,
        1,
        u64::from(Argon2Params::MIN_M_COST) * 1024,
        1,
        composite_key(Some("pw-4d"), None),
        build_rich_kdbx4_inner_payload(TestInnerCipher::Salsa20),
    );
    let argon2d_batch = import_kdbx(&v4_aes_d, &KdbxCredentials::with_password("pw-4d")).unwrap();
    assert_rich_kdbx_batch(&argon2d_batch);

    // 7. KDBX 4.0: Twofish-256-CBC + AES-KDF (KDBX4 UUID 7c02bb82...) + uncompressed + raw 32-byte keyfile (keyfile-only).
    let kdbx4_twofish_uncomp = build_kdbx4_custom(
        TestOuterCipher::TwofishCbc,
        false,
        TestKdbx4Kdf::AesKdf4Uuid,
        16,
        0,
        0,
        composite_key(None, Some(&raw_key)),
        build_rich_kdbx4_inner_payload(TestInnerCipher::ChaCha20),
    );
    let b4_tf = import_kdbx(
        &kdbx4_twofish_uncomp,
        &KdbxCredentials::with_keyfile(&raw_key),
    )
    .unwrap();
    assert_rich_kdbx_batch(&b4_tf);

    // 8. KDBX 4.0: Twofish-256-CBC + AES-KDF (legacy UUID c9d9f39a...) + Gzip + XML v1 keyfile (keyfile-only).
    let kdbx4_aes_legacy = build_kdbx4_custom(
        TestOuterCipher::TwofishCbc,
        true,
        TestKdbx4Kdf::AesKdfLegacyUuid,
        16,
        0,
        0,
        composite_key(None, Some(&v1_key)),
        build_rich_kdbx4_inner_payload(TestInnerCipher::Plain),
    );
    let b4_leg = import_kdbx(
        &kdbx4_aes_legacy,
        &KdbxCredentials::with_keyfile(v1_xml_keyfile.as_bytes()),
    )
    .unwrap();
    assert_rich_kdbx_batch(&b4_leg);
}

#[test]
fn kdbx_rejects_header_and_kdf_dos_limits() {
    let valid_kdbx3 = build_kdbx3_custom(
        TestOuterCipher::Aes256Cbc,
        true,
        TestInnerCipher::Salsa20,
        16,
        composite_key(Some("pw"), None),
        |protected_key, inner_kind| build_rich_kdbx_xml(protected_key, inner_kind, true, false),
    );
    let valid_kdbx4 = build_kdbx4_custom(
        TestOuterCipher::ChaCha20,
        true,
        TestKdbx4Kdf::Argon2id,
        1,
        u64::from(Argon2Params::MIN_M_COST) * 1024,
        1,
        composite_key(Some("pw"), None),
        build_rich_kdbx4_inner_payload(TestInnerCipher::ChaCha20),
    );

    // 1. File size exceeding max_total_decompressed_bytes rejected before KDF.
    let tiny_file_limit = ImportLimits {
        max_total_decompressed_bytes: 256,
        ..ImportLimits::default()
    };
    assert!(matches!(
        import_kdbx_with_limits(
            &valid_kdbx4,
            &KdbxCredentials::with_password("pw"),
            &tiny_file_limit
        ),
        Err(ImportError::Security { .. })
    ));
    assert!(matches!(
        import_kdbx_with_limits(
            &valid_kdbx3,
            &KdbxCredentials::with_password("pw"),
            &tiny_file_limit
        ),
        Err(ImportError::Security { .. })
    ));

    // 2. Argon2 memory > max_kdf_memory_bytes (e.g. 4 GiB header) rejected immediately before Argon2 runs.
    let huge_mem_kdbx4 =
        build_kdbx4_header_only_for_dos(TestKdbx4Kdf::Argon2id, 2, 4 * 1024 * 1024 * 1024u64, 1);
    assert!(matches!(
        import_kdbx(&huge_mem_kdbx4, &KdbxCredentials::with_password("pw")),
        Err(ImportError::Security { .. })
    ));

    // 3. Argon2 iterations > max_argon2_iterations rejected before Argon2 runs.
    let huge_iters_kdbx4 =
        build_kdbx4_header_only_for_dos(TestKdbx4Kdf::Argon2d, 1_000_000, 64 * 1024, 1);
    assert!(matches!(
        import_kdbx(&huge_iters_kdbx4, &KdbxCredentials::with_password("pw")),
        Err(ImportError::Security { .. })
    ));

    // 3b. Memory and iterations each at their ceiling but with a combined cost
    // above max_argon2_memory_iteration_product rejected before Argon2 runs.
    let huge_cost_kdbx4 =
        build_kdbx4_header_only_for_dos(TestKdbx4Kdf::Argon2id, 1_000, 1024 * 1024 * 1024u64, 2);
    assert!(matches!(
        import_kdbx(&huge_cost_kdbx4, &KdbxCredentials::with_password("pw")),
        Err(ImportError::Security { .. })
    ));

    // 4. Argon2 parallelism (lanes > 64 or 0) rejected before Argon2 runs.
    let huge_lanes_kdbx4 =
        build_kdbx4_header_only_for_dos(TestKdbx4Kdf::Argon2id, 1, 64 * 1024, 512);
    assert!(matches!(
        import_kdbx(&huge_lanes_kdbx4, &KdbxCredentials::with_password("pw")),
        Err(ImportError::Security { .. })
    ));
    let zero_lanes_kdbx4 = build_kdbx4_header_only_for_dos(TestKdbx4Kdf::Argon2id, 1, 64 * 1024, 0);
    assert!(matches!(
        import_kdbx(&zero_lanes_kdbx4, &KdbxCredentials::with_password("pw")),
        Err(ImportError::Security { .. })
    ));

    // 5. AES-KDF rounds > max_aes_kdf_rounds rejected before AES loop runs (both KDBX3 & KDBX4).
    let huge_rounds_kdbx3 = build_kdbx3_header_only_for_dos(1_000_000_000);
    assert!(matches!(
        import_kdbx(&huge_rounds_kdbx3, &KdbxCredentials::with_password("pw")),
        Err(ImportError::Security { .. })
    ));
    let huge_rounds_kdbx4 =
        build_kdbx4_header_only_for_dos(TestKdbx4Kdf::AesKdf4Uuid, 1_000_000_000, 0, 0);
    assert!(matches!(
        import_kdbx(&huge_rounds_kdbx4, &KdbxCredentials::with_password("pw")),
        Err(ImportError::Security { .. })
    ));
}

#[test]
fn kdbx_rejects_inner_payload_and_attachment_limits() {
    let valid_kdbx4 = build_kdbx4_custom(
        TestOuterCipher::ChaCha20,
        true,
        TestKdbx4Kdf::Argon2id,
        1,
        u64::from(Argon2Params::MIN_M_COST) * 1024,
        1,
        composite_key(Some("pw"), None),
        build_rich_kdbx4_inner_payload(TestInnerCipher::ChaCha20),
    );

    // 6. Inner metadata payload exceeding max_metadata_bytes rejected cleanly.
    let tight_meta = ImportLimits {
        max_metadata_bytes: 128,
        ..ImportLimits::default()
    };
    assert!(matches!(
        import_kdbx_with_limits(
            &valid_kdbx4,
            &KdbxCredentials::with_password("pw"),
            &tight_meta
        ),
        Err(ImportError::Security { .. })
    ));

    // 7. Entry count exceeding max_archive_entries rejected cleanly.
    let tight_entries = ImportLimits {
        max_archive_entries: 2,
        ..ImportLimits::default()
    };
    assert!(matches!(
        import_kdbx_with_limits(
            &valid_kdbx4,
            &KdbxCredentials::with_password("pw"),
            &tight_entries
        ),
        Err(ImportError::Security { .. })
    ));

    // 8. Oversized single attachment skipped with WarningCode::OversizedEntrySkipped.
    let tight_att = ImportLimits {
        max_attachment_bytes: 4,
        ..ImportLimits::default()
    };
    let skipped = import_kdbx_with_limits(
        &valid_kdbx4,
        &KdbxCredentials::with_password("pw"),
        &tight_att,
    )
    .unwrap();
    let portal = skipped
        .vaults
        .iter()
        .flat_map(|v| &v.items)
        .find(|i| i.plaintext.name == "Prod Portal")
        .unwrap();
    assert_eq!(portal.attachments.len(), 0);
    assert!(
        skipped
            .warnings
            .iter()
            .any(|w| w.code == WarningCode::OversizedEntrySkipped)
    );

    // 9. Total payload + attachments exceeding max_total_decompressed_bytes rejected cleanly.
    let huge_att_xml = build_kdbx4_inner_payload_with_attachment(&vec![0xAB; 16 * 1024]);
    let db_big_att = build_kdbx4_custom(
        TestOuterCipher::ChaCha20,
        true,
        TestKdbx4Kdf::Argon2id,
        1,
        u64::from(Argon2Params::MIN_M_COST) * 1024,
        1,
        composite_key(Some("pw"), None),
        huge_att_xml,
    );
    let tight_total = ImportLimits {
        max_total_decompressed_bytes: 4096,
        ..ImportLimits::default()
    };
    assert!(matches!(
        import_kdbx_with_limits(
            &db_big_att,
            &KdbxCredentials::with_password("pw"),
            &tight_total
        ),
        Err(ImportError::Security { .. })
    ));
}

#[test]
fn kdbx_rejects_payloads_that_inflate_past_the_limit() {
    const MIB: usize = 1024 * 1024;
    let limits = ImportLimits {
        max_total_decompressed_bytes: MIB as u64,
        ..ImportLimits::default()
    };
    let password = composite_key(Some("pw"), None);
    let inflated_past_limit = |result: Result<_, ImportError>| {
        matches!(
            result,
            Err(ImportError::Security {
                what: "kdbx decompressed size",
                ..
            })
        )
    };

    // KDBX4: a few KiB of gzip that inflates to 4 MiB of inner payload.
    let mut padded_payload = kdbx4_sample_inner_payload();
    padded_payload.extend(std::iter::repeat_n(b' ', 4 * MIB));
    let kdbx4_bomb = build_kdbx4_custom(
        TestOuterCipher::ChaCha20,
        true,
        TestKdbx4Kdf::Argon2id,
        1,
        u64::from(Argon2Params::MIN_M_COST) * 1024,
        1,
        password,
        padded_payload,
    );
    assert!(kdbx4_bomb.len() < 64 * 1024);
    assert!(inflated_past_limit(import_kdbx_with_limits(
        &kdbx4_bomb,
        &KdbxCredentials::with_password("pw"),
        &limits,
    )));
    // A wrong password is still reported as a wrong password.
    assert!(matches!(
        import_kdbx_with_limits(
            &kdbx4_bomb,
            &KdbxCredentials::with_password("wrong"),
            &limits
        ),
        Err(ImportError::Decrypt(_))
    ));
    // Under the default limits the same file opens.
    assert!(import_kdbx(&kdbx4_bomb, &KdbxCredentials::with_password("pw")).is_ok());

    // KDBX3: an uncompressed payload whose Meta/Binaries entry inflates to
    // 4 MiB, its base64 starting with a character reference.
    let mut binary_gzip = GzEncoder::new(Vec::new(), Compression::default());
    binary_gzip.write_all(&vec![0u8; 4 * MIB]).unwrap();
    let binary_base64 = BASE64_STD.encode(binary_gzip.finish().unwrap());
    let escaped_base64 = format!(
        "&#{};{}",
        u32::from(binary_base64.as_bytes()[0]),
        &binary_base64[1..]
    );
    let root_uuid = BASE64_STD.encode([0xC1u8; 16]);
    for cipher in [TestOuterCipher::Aes256Cbc, TestOuterCipher::TwofishCbc] {
        let kdbx3_bomb = build_kdbx3_custom(
            cipher,
            false,
            TestInnerCipher::Salsa20,
            1,
            password,
            |_, _| {
                format!(
                    r#"<?xml version="1.0" encoding="utf-8"?>
<KeePassFile>
  <Meta>
    <DatabaseName>Bomb</DatabaseName>
    <Binaries>
      <Binary ID="0" Compressed="True">
        {escaped_base64}
      </Binary>
    </Binaries>
  </Meta>
  <Root><Group><UUID>{root_uuid}</UUID><Name>Bomb</Name></Group></Root>
</KeePassFile>"#
                )
            },
        );
        assert!(kdbx3_bomb.len() < 64 * 1024);
        assert!(inflated_past_limit(import_kdbx_with_limits(
            &kdbx3_bomb,
            &KdbxCredentials::with_password("pw"),
            &limits,
        )));
    }
}

#[test]
fn kdbx_rejects_malformed_variant_dictionary() {
    // Malformed VariantDictionary integer lengths rejected cleanly without panic.
    let mut bad_vd = Vec::new();
    bad_vd.extend_from_slice(&0x0100u16.to_le_bytes());
    push_vd_entry(
        &mut bad_vd,
        0x42,
        "$UUID",
        &[
            0x9E, 0x29, 0x8B, 0x19, 0x56, 0xDB, 0x47, 0x73, 0xB2, 0x3D, 0xFC, 0x3E, 0xC6, 0xF0,
            0xA1, 0xE6,
        ],
    );
    push_vd_entry(&mut bad_vd, 0x04, "P", &[1, 2]); // truncated u32 (2 bytes instead of 4)
    bad_vd.push(0x00);
    let mut bad_kdbx4 = Vec::new();
    bad_kdbx4.extend_from_slice(&[0x03, 0xD9, 0xA2, 0x9A, 0x67, 0xFB, 0x4B, 0xB5]);
    bad_kdbx4.extend_from_slice(&0u16.to_le_bytes());
    bad_kdbx4.extend_from_slice(&4u16.to_le_bytes());
    push_kdbx4_tlv(
        &mut bad_kdbx4,
        2,
        &[
            0x31, 0xC1, 0xF2, 0xE6, 0xBF, 0x71, 0x43, 0x50, 0xBE, 0x58, 0x05, 0x21, 0x6A, 0xFC,
            0x5A, 0xFF,
        ],
    );
    push_kdbx4_tlv(&mut bad_kdbx4, 3, &1u32.to_le_bytes());
    push_kdbx4_tlv(&mut bad_kdbx4, 4, &[0x11; 32]);
    push_kdbx4_tlv(&mut bad_kdbx4, 7, &[0x22; 16]);
    push_kdbx4_tlv(&mut bad_kdbx4, 11, &bad_vd);
    push_kdbx4_tlv(&mut bad_kdbx4, 0, b"\r\n\r\n");
    bad_kdbx4.extend_from_slice(&Sha256::digest(&bad_kdbx4));
    bad_kdbx4.extend_from_slice(&[0u8; 32]);
    assert!(matches!(
        import_kdbx(&bad_kdbx4, &KdbxCredentials::with_password("pw")),
        Err(ImportError::Malformed { .. })
    ));
}

async fn seed_github_engine() -> (
    MemoryNetwork,
    Engine<MemoryClient, MemoryTrust, SystemClock>,
    VaultRef,
    dern_import::ImportBatch,
) {
    let net = MemoryNetwork::new();
    let engine = make_engine(&net, "did:plc:alice").await;
    let personal = personal_vault_ref("did:plc:alice");

    engine
        .put_rich_item(
            &personal,
            dern_core::engine::RichItemInput {
                name: "GitHub".into(),
                kind: ItemType::parse("#Login").unwrap(),
                fields: BTreeMap::from([
                    ("username".into(), "alice".into()),
                    ("password".into(), "existing-pw".into()),
                    ("url".into(), "https://github.com".into()),
                ]),
                notes: Some("Existing note".into()),
                tags: vec!["existing".into()],
                favorite: false,
                archived: false,
                urls: Vec::new(),
                sections: Vec::new(),
                attachments: Vec::new(),
            },
        )
        .await
        .unwrap();
    engine
        .upload_attachment(
            &personal,
            "GitHub",
            "existing.txt",
            "text/plain",
            b"hello-att",
        )
        .await
        .unwrap();

    let bw_csv = "\
folder,favorite,type,name,notes,fields,reprompt,login_uri,login_username,login_password,login_totp
Personal,1,login,GitHub,Imported note,\"Org: Rawkode\",0,https://github.com/login,alice,incoming-pw,JBSWY3DPEHPK3PXP
Personal,0,login,NewSite,Fresh,,0,https://new.example.com,bob,new-pw,
";
    let batch = import_bitwarden_csv(bw_csv).unwrap();
    (net, engine, personal, batch)
}

#[tokio::test]
async fn preview_and_duplicate_policies() {
    let (_net, engine, personal, batch) = seed_github_engine().await;
    let view = engine.open_vault(&personal).await.unwrap();
    let existing = ExistingItemSummary::from_vault_view(&view);

    let preview = build_preview(&batch, &existing);
    assert_eq!(preview.total_items, 2);
    assert_eq!(preview.conflicts.len(), 1);
    assert_eq!(preview.conflicts[0].reason, ConflictReason::SameName);
    assert_eq!(preview.security_reminder, PLAINTEXT_CLEANUP_REMINDER);

    apply_import(
        &engine,
        &batch,
        &ApplyOptions {
            duplicate_policy: DuplicatePolicy::Merge,
            ..ApplyOptions::default()
        },
    )
    .await
    .unwrap();
    let merged = engine.get_item(&personal, "GitHub").await.unwrap();
    // The newer export's password wins; the replaced one moves to the history.
    assert_eq!(merged.plaintext.fields["password"], "incoming-pw");
    assert!(
        merged
            .plaintext
            .past_passwords
            .iter()
            .any(|p| p.value == "existing-pw")
    );
    assert!(merged.plaintext.has_totp());
    assert!(merged.plaintext.favorite);
    assert_eq!(merged.plaintext.attachments.len(), 1);

    let skip_report = apply_import(
        &engine,
        &batch,
        &ApplyOptions {
            duplicate_policy: DuplicatePolicy::Skip,
            ..ApplyOptions::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(skip_report.skipped_items, 2);
    assert_eq!(skip_report.written_items, 0);

    apply_import(
        &engine,
        &batch,
        &ApplyOptions {
            duplicate_policy: DuplicatePolicy::CreateConflictCopy,
            ..ApplyOptions::default()
        },
    )
    .await
    .unwrap();
    let copy_item = engine
        .get_item(&personal, "GitHub (imported)")
        .await
        .unwrap();
    assert_eq!(copy_item.plaintext.fields["password"], "incoming-pw");

    let mut overrides = BTreeMap::new();
    overrides.insert(
        ("Personal".to_owned(), "GitHub".to_owned()),
        DuplicatePolicy::Skip,
    );
    let overwrite_batch = import_bitwarden_csv(
        "folder,favorite,type,name,notes,fields,reprompt,login_uri,login_username,login_password,login_totp\n\
         Personal,0,login,GitHub,,,0,https://github.com,alice,should-skip,\n\
         Personal,0,login,NewSite,,,0,https://new.example.com,bob,overwritten-pw,\n",
    )
    .unwrap();
    apply_import(
        &engine,
        &overwrite_batch,
        &ApplyOptions {
            duplicate_policy: DuplicatePolicy::Overwrite,
            per_item_overrides: overrides,
            ..ApplyOptions::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(
        engine
            .get_item(&personal, "GitHub")
            .await
            .unwrap()
            .plaintext
            .fields["password"],
        "incoming-pw"
    );
    assert_eq!(
        engine
            .get_item(&personal, "NewSite")
            .await
            .unwrap()
            .plaintext
            .fields["password"],
        "overwritten-pw"
    );
}

#[tokio::test]
async fn dern_backup_round_trip_tamper_and_reauth_export() {
    let (_net, engine, _personal, batch) = seed_github_engine().await;
    apply_import(
        &engine,
        &batch,
        &ApplyOptions {
            duplicate_policy: DuplicatePolicy::Merge,
            ..ApplyOptions::default()
        },
    )
    .await
    .unwrap();

    let backup_opts = BackupOptions {
        account_did: Some("did:plc:alice".into()),
        created_at: 1_700_123_456,
        argon2: fast_argon2(),
    };
    let backup_bytes = export_engine_backup(&engine, "backup-passphrase", &backup_opts)
        .await
        .unwrap();
    let header = inspect_backup_header(&backup_bytes).unwrap();
    assert_eq!(header.account_did.as_deref(), Some("did:plc:alice"));
    assert_eq!(header.created_at, 1_700_123_456);

    assert!(matches!(
        import_backup(&backup_bytes, "wrong-passphrase"),
        Err(ImportError::Decrypt(_))
    ));

    let mut bad_ct = backup_bytes.clone();
    let idx = bad_ct.len() - 1;
    bad_ct[idx] ^= 0x01;
    assert!(matches!(
        import_backup(&bad_ct, "backup-passphrase"),
        Err(ImportError::Decrypt(_))
    ));

    let bad_hdr = backup_bytes.clone();
    let hdr_len = u32::from_be_bytes(bad_hdr[8..12].try_into().unwrap()) as usize;
    let mut hdr_json: serde_json::Value =
        serde_json::from_slice(&bad_hdr[12..12 + hdr_len]).unwrap();
    hdr_json["accountDid"] = serde_json::json!("did:plc:mallory");
    let new_hdr_bytes = serde_json::to_vec(&hdr_json).unwrap();
    let mut forged = Vec::new();
    forged.extend_from_slice(&bad_hdr[..8]);
    forged.extend_from_slice(&u32::try_from(new_hdr_bytes.len()).unwrap().to_be_bytes());
    forged.extend_from_slice(&new_hdr_bytes);
    forged.extend_from_slice(&bad_hdr[12 + hdr_len..]);
    assert!(matches!(
        import_backup(&forged, "backup-passphrase"),
        Err(ImportError::Decrypt(_))
    ));

    let net2 = MemoryNetwork::new();
    let target_engine = make_engine(&net2, "did:plc:alice2").await;
    let (_hdr, restore_report) = restore_engine_backup(
        &target_engine,
        &backup_bytes,
        "backup-passphrase",
        &ApplyOptions::default(),
    )
    .await
    .unwrap();
    assert_eq!(restore_report.written_items, 2);
    assert_eq!(restore_report.uploaded_attachments, 1);

    let p2 = personal_vault_ref("did:plc:alice2");
    let restored_gh = target_engine.get_item(&p2, "GitHub").await.unwrap();
    assert_eq!(restored_gh.plaintext.fields["password"], "incoming-pw");
    let (_, att_bytes) = target_engine
        .download_attachment(&p2, "GitHub", &restored_gh.plaintext.attachments[0].blob_id)
        .await
        .unwrap();
    assert_eq!(att_bytes.as_slice(), b"hello-att");

    assert!(matches!(
        ReauthConfirmation::confirm(false, true, 1_700_000_000),
        Err(ImportError::ReauthRequired(_))
    ));
    assert!(matches!(
        ReauthConfirmation::confirm(true, false, 1_700_000_000),
        Err(ImportError::ReauthRequired(_))
    ));
    let confirm = ReauthConfirmation::confirm(true, true, 1_700_000_000).unwrap();
    let csv_out = export_plaintext_csv(&batch, &confirm, PlaintextCsvMode::Exact).unwrap();
    assert_eq!(csv_out.format, PlaintextExportFormat::Csv);
    assert_eq!(csv_out.security_warning, PLAINTEXT_EXPORT_WARNING);
    assert!(csv_out.contents.contains("incoming-pw"));

    let json_out = export_plaintext_json(&batch, &confirm).unwrap();
    assert_eq!(json_out.format, PlaintextExportFormat::Json);
    assert!(json_out.contents.contains("new-pw"));
}

#[tokio::test]
async fn dern_authorized_plaintext_export_policy() {
    let (_net, _engine, _personal, batch) = seed_github_engine().await;
    let issued_at = 1_700_000_000u64;
    let csv_auth =
        ExportAuthorization::new(ExportFormat::PlaintextCsv, true, issued_at, issued_at).unwrap();
    let json_auth =
        ExportAuthorization::new(ExportFormat::PlaintextJson, true, issued_at, issued_at).unwrap();
    let auth_csv = export_plaintext_csv_authorized(
        &batch,
        &csv_auth,
        issued_at + MAX_EXPORT_REAUTH_AGE_SECS,
        PlaintextCsvMode::Exact,
    )
    .unwrap();
    assert!(auth_csv.contents.contains("incoming-pw"));
    let auth_json = export_plaintext_json_authorized(&batch, &json_auth, issued_at + 10).unwrap();
    assert!(auth_json.contents.contains("new-pw"));

    assert!(matches!(
        export_plaintext_csv_authorized(&batch, &json_auth, issued_at, PlaintextCsvMode::Exact),
        Err(ImportError::Core(dern_core::Error::NotAuthorized(_)))
    ));
    assert!(matches!(
        export_plaintext_json_authorized(&batch, &csv_auth, issued_at),
        Err(ImportError::Core(dern_core::Error::NotAuthorized(_)))
    ));
    assert!(matches!(
        export_plaintext_csv_authorized(
            &batch,
            &csv_auth,
            issued_at + MAX_EXPORT_REAUTH_AGE_SECS + 1,
            PlaintextCsvMode::Exact,
        ),
        Err(ImportError::Core(dern_core::Error::NotAuthorized(_)))
    ));
}

#[test]
fn backup_round_trip_preserves_standalone_passkeys_and_attachments() {
    let (_raw, pkcs8) = sample_p256_raw_and_pkcs8();
    let cred = PasskeyCredential::from_import(&PasskeyImport {
        rp_id: "example.com".into(),
        rp_name: Some("Example".into()),
        credential_id: Bytes(vec![0x33; 32]),
        user_handle: Bytes(vec![0x44; 16]),
        user_name: "alice".into(),
        user_display_name: None,
        algorithm: Some(PasskeyAlgorithm::Es256),
        private_key: Bytes(pkcs8),
        sign_count: 5,
        created_at: 100,
        updated_at: 200,
        backup_eligible: true,
        backed_up: true,
    })
    .unwrap();
    let cxf = export_cxf(&[cred], 300).unwrap();
    let batch = import_cxf_batch(&cxf, "Passkeys").unwrap();
    let sealed = export_backup(
        &batch,
        "strong-backup-pw",
        &BackupOptions {
            account_did: None,
            created_at: 400,
            argon2: fast_argon2(),
        },
    )
    .unwrap();
    let (_hdr, restored) = import_backup(&sealed, "strong-backup-pw").unwrap();
    assert_eq!(restored.total_passkeys(), 1);
    assert_eq!(
        restored.vaults[0].items[0].passkeys[0].credential_id,
        Bytes(vec![0x33; 32])
    );
}

// ── Synthetic KDBX3 / KDBX4 Builders ───────────────────────────────────────────

fn hex_str(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(s, "{b:02x}");
    }
    s
}

fn salsa20_encrypt_b64(stream: &mut Salsa20, plain: &str) -> String {
    let mut bytes = plain.as_bytes().to_vec();
    stream.apply_keystream(&mut bytes);
    BASE64_STD.encode(bytes)
}

fn chacha20_encrypt_b64(stream: &mut ChaCha20, plain: &str) -> String {
    let mut bytes = plain.as_bytes().to_vec();
    stream.apply_keystream(&mut bytes);
    BASE64_STD.encode(bytes)
}

fn kdbx3_sample_xml(header_hash_b64: &str, protected_key: &[u8; 32]) -> String {
    let s_key: [u8; 32] = Sha256::digest(protected_key).into();
    let s_iv = [0xE8, 0x30, 0x09, 0x4B, 0x97, 0x20, 0x5D, 0x2A];
    let mut inner = Salsa20::new(
        GenericArray::from_slice(&s_key),
        GenericArray::from_slice(&s_iv),
    );
    let pw_enc = salsa20_encrypt_b64(&mut inner, "kdbx3-secret&<1>");
    let old_pw_enc = salsa20_encrypt_b64(&mut inner, "old-kdbx3-pw");

    let mut att_gz = GzEncoder::new(Vec::new(), Compression::default());
    att_gz.write_all(b"kdbx3-attachment").unwrap();
    let att_b64 = BASE64_STD.encode(att_gz.finish().unwrap());

    let root_uuid = BASE64_STD.encode([0xA1u8; 16]);
    let notes_uuid = BASE64_STD.encode([0xA2u8; 16]);
    let e1_uuid = BASE64_STD.encode([0xB1u8; 16]);
    let e2_uuid = BASE64_STD.encode([0xB2u8; 16]);

    format!(
        r#"<?xml version="1.0" encoding="utf-8" standalone="yes"?>
<KeePassFile>
  <Meta>
    <DatabaseName>KeeVault</DatabaseName>
    <HeaderHash>{header_hash_b64}</HeaderHash>
    <Binaries>
      <Binary ID="0" Compressed="True">{att_b64}</Binary>
    </Binaries>
  </Meta>
  <Root>
    <Group>
      <UUID>{root_uuid}</UUID>
      <Name>KeeVault</Name>
      <Entry>
        <UUID>{e1_uuid}</UUID>
        <Tags>import;kdbx</Tags>
        <Times><CreationTime>2024-01-01T00:00:00Z</CreationTime><LastModificationTime>2024-02-01T00:00:00Z</LastModificationTime></Times>
        <String><Key>Title</Key><Value>Keepass Login</Value></String>
        <String><Key>UserName</Key><Value>alice</Value></String>
        <String><Key>Password</Key><Value Protected="True">{pw_enc}</Value></String>
        <String><Key>URL</Key><Value>https://keepass.example.com</Value></String>
        <Binary><Key>secret.txt</Key><Value Ref="0"/></Binary>
        <History>
          <Entry>
            <UUID>{e1_uuid}</UUID>
            <String><Key>Title</Key><Value>Keepass Login</Value></String>
            <String><Key>Password</Key><Value Protected="True">{old_pw_enc}</Value></String>
          </Entry>
        </History>
      </Entry>
      <Group>
        <UUID>{notes_uuid}</UUID>
        <Name>Notes</Name>
        <Entry>
          <UUID>{e2_uuid}</UUID>
          <String><Key>Title</Key><Value>Plain Note</Value></String>
          <String><Key>Notes</Key><Value>Note body</Value></String>
        </Entry>
      </Group>
    </Group>
  </Root>
</KeePassFile>"#
    )
}

fn build_synthetic_kdbx3(password: &str, keyfile: Option<&[u8]>, _unused: bool) -> Vec<u8> {
    let master_seed = [0x11u8; 32];
    let transform_seed = [0x22u8; 32];
    let rounds = 32u64;
    let iv = [0x33u8; 16];
    let protected_key = [0x44u8; 32];
    let stream_start = [0x55u8; 32];

    let mut header = Vec::new();
    header.extend_from_slice(&[0x03, 0xD9, 0xA2, 0x9A, 0x67, 0xFB, 0x4B, 0xB5]);
    header.extend_from_slice(&1u16.to_le_bytes());
    header.extend_from_slice(&3u16.to_le_bytes());
    push_kdbx3_tlv(
        &mut header,
        2,
        &[
            0x31, 0xC1, 0xF2, 0xE6, 0xBF, 0x71, 0x43, 0x50, 0xBE, 0x58, 0x05, 0x21, 0x6A, 0xFC,
            0x5A, 0xFF,
        ],
    );
    push_kdbx3_tlv(&mut header, 3, &1u32.to_le_bytes());
    push_kdbx3_tlv(&mut header, 4, &master_seed);
    push_kdbx3_tlv(&mut header, 5, &transform_seed);
    push_kdbx3_tlv(&mut header, 6, &rounds.to_le_bytes());
    push_kdbx3_tlv(&mut header, 7, &iv);
    push_kdbx3_tlv(&mut header, 8, &protected_key);
    push_kdbx3_tlv(&mut header, 9, &stream_start);
    push_kdbx3_tlv(&mut header, 10, &2u32.to_le_bytes());
    push_kdbx3_tlv(&mut header, 0, b"\r\n\r\n");

    let header_hash_b64 = BASE64_STD.encode(Sha256::digest(&header));
    let xml = kdbx3_sample_xml(&header_hash_b64, &protected_key);

    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
    gz.write_all(xml.as_bytes()).unwrap();
    let compressed_xml = gz.finish().unwrap();

    let mut blocks = Vec::new();
    blocks.extend_from_slice(&stream_start);
    blocks.extend_from_slice(&0u32.to_le_bytes());
    blocks.extend_from_slice(&Sha256::digest(&compressed_xml));
    blocks.extend_from_slice(&u32::try_from(compressed_xml.len()).unwrap().to_le_bytes());
    blocks.extend_from_slice(&compressed_xml);
    blocks.extend_from_slice(&1u32.to_le_bytes());
    blocks.extend_from_slice(&[0u8; 32]);
    blocks.extend_from_slice(&0u32.to_le_bytes());

    let mut comp_parts = Vec::new();
    comp_parts.extend_from_slice(&Sha256::digest(password.as_bytes()));
    if let Some(kf) = keyfile {
        comp_parts.extend_from_slice(kf);
    }
    let mut comp = <[u8; 32]>::from(Sha256::digest(&comp_parts));
    let aes_kdf = Aes256::new_from_slice(&transform_seed).unwrap();
    let (left, right) = comp.split_at_mut(16);
    for _ in 0..rounds {
        aes_kdf.encrypt_block(GenericArray::from_mut_slice(left));
        aes_kdf.encrypt_block(GenericArray::from_mut_slice(right));
    }
    let transformed: [u8; 32] = Sha256::digest(comp).into();
    let mut m_in = Vec::new();
    m_in.extend_from_slice(&master_seed);
    m_in.extend_from_slice(&transformed);
    let master_key: [u8; 32] = Sha256::digest(&m_in).into();

    let pt_len = blocks.len();
    blocks.resize(pt_len + 16, 0);
    let enc_len = CbcEncryptor::<Aes256>::new_from_slices(&master_key, &iv)
        .unwrap()
        .encrypt_padded_mut::<Pkcs7>(&mut blocks, pt_len)
        .unwrap()
        .len();
    blocks.truncate(enc_len);

    let mut out = header;
    out.extend_from_slice(&blocks);
    out
}

fn push_kdbx3_tlv(out: &mut Vec<u8>, id: u8, data: &[u8]) {
    out.push(id);
    out.extend_from_slice(&u16::try_from(data.len()).unwrap().to_le_bytes());
    out.extend_from_slice(data);
}

fn push_kdbx4_tlv(out: &mut Vec<u8>, id: u8, data: &[u8]) {
    out.push(id);
    out.extend_from_slice(&u32::try_from(data.len()).unwrap().to_le_bytes());
    out.extend_from_slice(data);
}

fn kdbx4_sample_inner_payload() -> Vec<u8> {
    let inner_key = [0x61u8; 64];
    let inner_digest: [u8; 64] = Sha512::digest(inner_key).into();
    let mut inner_stream = ChaCha20::new(
        GenericArray::from_slice(&inner_digest[..32]),
        GenericArray::from_slice(&inner_digest[32..44]),
    );
    let pw_enc = chacha20_encrypt_b64(&mut inner_stream, "kdbx4-s3cret!");
    let totp_enc = chacha20_encrypt_b64(
        &mut inner_stream,
        "otpauth://totp/KDBX4?secret=JBSWY3DPEHPK3PXP",
    );
    let time_b64 = BASE64_STD.encode((62_135_596_800i64 + 1_700_000_000i64).to_le_bytes());
    let root_uuid = BASE64_STD.encode([0xC1u8; 16]);
    let e1_uuid = BASE64_STD.encode([0xD1u8; 16]);
    let e2_uuid = BASE64_STD.encode([0xD2u8; 16]);

    let mut inner_payload = Vec::new();
    push_kdbx4_tlv(&mut inner_payload, 0x01, &3u32.to_le_bytes());
    push_kdbx4_tlv(&mut inner_payload, 0x02, &inner_key);
    let mut bin_val = vec![0x00u8];
    bin_val.extend_from_slice(b"kdbx4-inner-blob");
    push_kdbx4_tlv(&mut inner_payload, 0x03, &bin_val);
    push_kdbx4_tlv(&mut inner_payload, 0x00, &[]);

    let xml = format!(
        r#"<?xml version="1.0" encoding="utf-8" standalone="yes"?>
<KeePassFile>
  <Meta><DatabaseName>Kdbx4Vault</DatabaseName></Meta>
  <Root>
    <Group>
      <UUID>{root_uuid}</UUID>
      <Name>Kdbx4Vault</Name>
      <Entry>
        <UUID>{e1_uuid}</UUID>
        <Times><CreationTime>{time_b64}</CreationTime><LastModificationTime>{time_b64}</LastModificationTime></Times>
        <String><Key>Title</Key><Value>KDBX4 Entry</Value></String>
        <String><Key>UserName</Key><Value>alice</Value></String>
        <String><Key>Password</Key><Value Protected="True">{pw_enc}</Value></String>
        <String><Key>otp</Key><Value Protected="True">{totp_enc}</Value></String>
        <String><Key>URL</Key><Value>https://kdbx4.example.com</Value></String>
        <Binary><Key>inner.bin</Key><Value Ref="0"/></Binary>
      </Entry>
      <Entry>
        <UUID>{e2_uuid}</UUID>
        <String><Key>Title</Key><Value>Secret Note</Value></String>
        <String><Key>Notes</Key><Value>Inside KDBX4</Value></String>
      </Entry>
    </Group>
  </Root>
</KeePassFile>"#
    );
    inner_payload.extend_from_slice(xml.as_bytes());
    inner_payload
}

fn build_synthetic_kdbx4(
    password: &str,
    keyfile_32: Option<&[u8]>,
    alg: Algorithm,
    use_aes_cbc: bool,
) -> Vec<u8> {
    let master_seed = [0x21u8; 32];
    let salt = [0x31u8; 32];
    let iv = if use_aes_cbc {
        vec![0x41u8; 16]
    } else {
        vec![0x41u8; 12]
    };
    let cipher_uuid = if use_aes_cbc {
        [
            0x31, 0xC1, 0xF2, 0xE6, 0xBF, 0x71, 0x43, 0x50, 0xBE, 0x58, 0x05, 0x21, 0x6A, 0xFC,
            0x5A, 0xFF,
        ]
    } else {
        [
            0xD6, 0x03, 0x8A, 0x2B, 0x8B, 0x6F, 0x4C, 0xB5, 0xA5, 0x24, 0x33, 0x9A, 0x31, 0xDB,
            0xB5, 0x9A,
        ]
    };
    let kdf_uuid = match alg {
        Algorithm::Argon2d => [
            0xEF, 0x63, 0x6D, 0xDF, 0x8C, 0x29, 0x44, 0x4B, 0x91, 0xF7, 0xA9, 0xA4, 0x03, 0xE3,
            0x0A, 0x0C,
        ],
        _ => [
            0x9E, 0x29, 0x8B, 0x19, 0x56, 0xDB, 0x47, 0x73, 0xB2, 0x3D, 0xFC, 0x3E, 0xC6, 0xF0,
            0xA1, 0xE6,
        ],
    };

    let mem_bytes = u64::from(Argon2Params::MIN_M_COST) * 1024;
    let mut kdf_dict = Vec::new();
    kdf_dict.extend_from_slice(&0x0100u16.to_le_bytes());
    push_vd_entry(&mut kdf_dict, 0x42, "$UUID", &kdf_uuid);
    push_vd_entry(&mut kdf_dict, 0x42, "S", &salt);
    push_vd_entry(&mut kdf_dict, 0x04, "P", &1u32.to_le_bytes());
    push_vd_entry(&mut kdf_dict, 0x05, "M", &mem_bytes.to_le_bytes());
    push_vd_entry(&mut kdf_dict, 0x05, "I", &1u64.to_le_bytes());
    push_vd_entry(&mut kdf_dict, 0x04, "V", &0x13u32.to_le_bytes());
    kdf_dict.push(0x00);

    let mut header = Vec::new();
    header.extend_from_slice(&[0x03, 0xD9, 0xA2, 0x9A, 0x67, 0xFB, 0x4B, 0xB5]);
    header.extend_from_slice(&0u16.to_le_bytes());
    header.extend_from_slice(&4u16.to_le_bytes());
    push_kdbx4_tlv(&mut header, 2, &cipher_uuid);
    push_kdbx4_tlv(&mut header, 3, &1u32.to_le_bytes());
    push_kdbx4_tlv(&mut header, 4, &master_seed);
    push_kdbx4_tlv(&mut header, 7, &iv);
    push_kdbx4_tlv(&mut header, 11, &kdf_dict);
    push_kdbx4_tlv(&mut header, 0, b"\r\n\r\n");

    let mut comp_parts = Vec::new();
    comp_parts.extend_from_slice(&Sha256::digest(password.as_bytes()));
    if let Some(kf) = keyfile_32 {
        comp_parts.extend_from_slice(kf);
    }
    let composite: [u8; 32] = Sha256::digest(&comp_parts).into();

    let params = Params::new(Argon2Params::MIN_M_COST, 1, 1, Some(32)).unwrap();
    let mut transformed = [0u8; 32];
    Argon2::new(alg, Version::V0x13, params)
        .hash_password_into(&composite, &salt, &mut transformed)
        .unwrap();

    let mut key_in = Vec::new();
    key_in.extend_from_slice(&master_seed);
    key_in.extend_from_slice(&transformed);
    let master_key: [u8; 32] = Sha256::digest(&key_in).into();
    key_in.push(0x01);
    let hmac_base: [u8; 64] = Sha512::digest(&key_in).into();

    let header_sha: [u8; 32] = Sha256::digest(&header).into();
    let hdr_hmac_key: [u8; 64] =
        Sha512::digest([u64::MAX.to_le_bytes().as_slice(), &hmac_base].concat()).into();
    let mut hmac = <Hmac<Sha256> as Mac>::new_from_slice(&hdr_hmac_key).unwrap();
    hmac.update(&header);
    let header_hmac = hmac.finalize().into_bytes();

    let inner_payload = kdbx4_sample_inner_payload();
    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
    gz.write_all(&inner_payload).unwrap();
    let mut compressed = gz.finish().unwrap();

    if use_aes_cbc {
        let len = compressed.len();
        compressed.resize(len + 16, 0);
        let enc_len = CbcEncryptor::<Aes256>::new_from_slices(&master_key, &iv)
            .unwrap()
            .encrypt_padded_mut::<Pkcs7>(&mut compressed, len)
            .unwrap()
            .len();
        compressed.truncate(enc_len);
    } else {
        ChaCha20::new_from_slices(&master_key, &iv)
            .unwrap()
            .apply_keystream(&mut compressed);
    }

    let mut block_stream = Vec::new();
    append_kdbx4_hmac_block(&mut block_stream, &hmac_base, 0, &compressed);
    append_kdbx4_hmac_block(&mut block_stream, &hmac_base, 1, &[]);

    let mut out = header;
    out.extend_from_slice(&header_sha);
    out.extend_from_slice(&header_hmac);
    out.extend_from_slice(&block_stream);
    out
}

fn push_vd_entry(out: &mut Vec<u8>, ty: u8, key: &str, val: &[u8]) {
    out.push(ty);
    out.extend_from_slice(&u32::try_from(key.len()).unwrap().to_le_bytes());
    out.extend_from_slice(key.as_bytes());
    out.extend_from_slice(&u32::try_from(val.len()).unwrap().to_le_bytes());
    out.extend_from_slice(val);
}

fn append_kdbx4_hmac_block(out: &mut Vec<u8>, hmac_base: &[u8; 64], idx: u64, ct: &[u8]) {
    let key: [u8; 64] = Sha512::digest([idx.to_le_bytes().as_slice(), hmac_base].concat()).into();
    let len_bytes = u32::try_from(ct.len()).unwrap().to_le_bytes();
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(&key).unwrap();
    mac.update(&idx.to_le_bytes());
    mac.update(&len_bytes);
    mac.update(ct);
    out.extend_from_slice(&mac.finalize().into_bytes());
    out.extend_from_slice(&len_bytes);
    out.extend_from_slice(ct);
}

#[derive(Clone, Copy)]
enum TestOuterCipher {
    Aes256Cbc,
    ChaCha20,
    TwofishCbc,
}

impl TestOuterCipher {
    fn uuid(self) -> [u8; 16] {
        match self {
            Self::Aes256Cbc => [
                0x31, 0xC1, 0xF2, 0xE6, 0xBF, 0x71, 0x43, 0x50, 0xBE, 0x58, 0x05, 0x21, 0x6A, 0xFC,
                0x5A, 0xFF,
            ],
            Self::ChaCha20 => [
                0xD6, 0x03, 0x8A, 0x2B, 0x8B, 0x6F, 0x4C, 0xB5, 0xA5, 0x24, 0x33, 0x9A, 0x31, 0xDB,
                0xB5, 0x9A,
            ],
            Self::TwofishCbc => [
                0xAD, 0x68, 0xF2, 0x9F, 0x57, 0x6F, 0x4B, 0xB9, 0xA3, 0x6A, 0xD4, 0x7A, 0xF9, 0x65,
                0x34, 0x6C,
            ],
        }
    }

    fn iv(self) -> Vec<u8> {
        match self {
            Self::ChaCha20 => vec![0x41u8; 12],
            Self::Aes256Cbc | Self::TwofishCbc => vec![0x41u8; 16],
        }
    }

    fn encrypt(self, key: &[u8; 32], iv: &[u8], plaintext: &[u8]) -> Vec<u8> {
        match self {
            Self::Aes256Cbc => {
                let mut buf = plaintext.to_vec();
                let pt_len = buf.len();
                buf.resize(pt_len + 16, 0);
                let enc_len = CbcEncryptor::<Aes256>::new_from_slices(key, iv)
                    .unwrap()
                    .encrypt_padded_mut::<Pkcs7>(&mut buf, pt_len)
                    .unwrap()
                    .len();
                buf.truncate(enc_len);
                buf
            }
            Self::ChaCha20 => {
                let mut buf = plaintext.to_vec();
                ChaCha20::new_from_slices(key, iv)
                    .unwrap()
                    .apply_keystream(&mut buf);
                buf
            }
            Self::TwofishCbc => Twofish256Test::new(key).cbc_pkcs7_encrypt(iv, plaintext),
        }
    }
}

#[derive(Clone, Copy)]
enum TestInnerCipher {
    Plain,
    Salsa20,
    ChaCha20,
}

impl TestInnerCipher {
    fn id(self) -> u32 {
        match self {
            Self::Plain => 0,
            Self::Salsa20 => 2,
            Self::ChaCha20 => 3,
        }
    }
}

#[derive(Clone, Copy)]
enum TestKdbx4Kdf {
    Argon2d,
    Argon2id,
    AesKdfLegacyUuid,
    AesKdf4Uuid,
}

impl TestKdbx4Kdf {
    fn uuid(self) -> [u8; 16] {
        match self {
            Self::Argon2d => [
                0xEF, 0x63, 0x6D, 0xDF, 0x8C, 0x29, 0x44, 0x4B, 0x91, 0xF7, 0xA9, 0xA4, 0x03, 0xE3,
                0x0A, 0x0C,
            ],
            Self::Argon2id => [
                0x9E, 0x29, 0x8B, 0x19, 0x56, 0xDB, 0x47, 0x73, 0xB2, 0x3D, 0xFC, 0x3E, 0xC6, 0xF0,
                0xA1, 0xE6,
            ],
            Self::AesKdfLegacyUuid => [
                0xC9, 0xD9, 0xF3, 0x9A, 0x62, 0x8A, 0x44, 0x60, 0xBF, 0x74, 0x0D, 0x08, 0xC1, 0x8A,
                0x4F, 0xEA,
            ],
            Self::AesKdf4Uuid => [
                0x7C, 0x02, 0xBB, 0x82, 0x79, 0xA7, 0x4A, 0xC0, 0x92, 0x7D, 0x11, 0x4A, 0x00, 0x64,
                0x82, 0x38,
            ],
        }
    }
}

enum InnerProtectHelper {
    Plain,
    Salsa20(Salsa20),
    ChaCha20(ChaCha20),
}

impl InnerProtectHelper {
    fn new(kind: TestInnerCipher, key: &[u8]) -> Self {
        match kind {
            TestInnerCipher::Plain => Self::Plain,
            TestInnerCipher::Salsa20 => {
                let s_key: [u8; 32] = Sha256::digest(key).into();
                let s_iv = [0xE8, 0x30, 0x09, 0x4B, 0x97, 0x20, 0x5D, 0x2A];
                Self::Salsa20(Salsa20::new(
                    GenericArray::from_slice(&s_key),
                    GenericArray::from_slice(&s_iv),
                ))
            }
            TestInnerCipher::ChaCha20 => {
                let digest: [u8; 64] = Sha512::digest(key).into();
                Self::ChaCha20(ChaCha20::new(
                    GenericArray::from_slice(&digest[..32]),
                    GenericArray::from_slice(&digest[32..44]),
                ))
            }
        }
    }

    fn protect_b64(&mut self, plain: &str) -> String {
        let mut bytes = plain.as_bytes().to_vec();
        match self {
            Self::Plain => {}
            Self::Salsa20(stream) => stream.apply_keystream(&mut bytes),
            Self::ChaCha20(stream) => stream.apply_keystream(&mut bytes),
        }
        BASE64_STD.encode(bytes)
    }
}

fn make_v1_xml_keyfile(key: &[u8; 32]) -> String {
    let b64 = BASE64_STD.encode(key);
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\
         <KeyFile><Meta><Version>1.00</Version></Meta>\
         <Key><Data>\n  {b64}\n</Data></Key></KeyFile>"
    )
}

fn make_v2_xml_keyfile(key: &[u8; 32]) -> String {
    let hash = &Sha256::digest(key)[..4];
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\
         <KeyFile><Meta><Version>2.0</Version></Meta>\
         <Key><Data Hash=\"{}\">{}</Data></Key></KeyFile>",
        hex_str(hash),
        hex_str(key),
    )
}

fn composite_key(password: Option<&str>, keyfile_32: Option<&[u8; 32]>) -> [u8; 32] {
    let mut parts = Vec::new();
    if let Some(pw) = password {
        parts.extend_from_slice(&Sha256::digest(pw.as_bytes()));
    }
    if let Some(kf) = keyfile_32 {
        parts.extend_from_slice(kf);
    }
    Sha256::digest(&parts).into()
}

fn build_rich_kdbx_binaries_xml(include_meta_binaries: bool) -> String {
    if !include_meta_binaries {
        return String::new();
    }
    let mut cert_gz = GzEncoder::new(Vec::new(), Compression::default());
    cert_gz.write_all(b"-----BEGIN CERTIFICATE-----").unwrap();
    let cert_gz_b64 = BASE64_STD.encode(cert_gz.finish().unwrap());
    let raw_att_b64 = BASE64_STD.encode(b"raw-key-blob");
    format!(
        "<Binaries>\
           <Binary ID=\"0\" Compressed=\"True\">{cert_gz_b64}</Binary>\
           <Binary ID=\"1\" Compressed=\"False\">{raw_att_b64}</Binary>\
         </Binaries>"
    )
}

fn build_rich_kdbx_xml(
    protected_key: &[u8],
    inner_kind: TestInnerCipher,
    include_meta_binaries: bool,
    binary_timestamps: bool,
) -> String {
    let mut helper = InnerProtectHelper::new(inner_kind, protected_key);
    let pw_portal = helper.protect_b64("p@ss!root");
    let otp_portal =
        helper.protect_b64("otpauth://totp/Portal?secret=JBSWY3DPEHPK3PXP&period=30&digits=6");
    let tok_portal = helper.protect_b64("tok-999");
    let old_portal = helper.protect_b64("old-portal-pw");
    let pw_keeotp = helper.protect_b64("bob-pw");
    let seed_keeotp = helper.protect_b64("GEZDGNBVGY3TQOJQ");
    let ssh_priv = helper
        .protect_b64("-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n-----END OPENSSH PRIVATE KEY-----");
    let pw_retired = helper.protect_b64("retired-pw");

    let binaries_xml = build_rich_kdbx_binaries_xml(include_meta_binaries);

    let ts = if binary_timestamps {
        BASE64_STD.encode((62_135_596_800i64 + 1_700_000_000i64).to_le_bytes())
    } else {
        "2023-11-14T22:13:20Z".to_owned()
    };

    let root_uuid = BASE64_STD.encode([0x10u8; 16]);
    let eng_uuid = BASE64_STD.encode([0x11u8; 16]);
    let infra_uuid = BASE64_STD.encode([0x12u8; 16]);
    let recycle_uuid = BASE64_STD.encode([0x99u8; 16]);
    let e_portal = BASE64_STD.encode([0x21u8; 16]);
    let e_keeotp = BASE64_STD.encode([0x22u8; 16]);
    let e_ssh = BASE64_STD.encode([0x23u8; 16]);
    let e_retired = BASE64_STD.encode([0x24u8; 16]);

    format!(
        r#"<?xml version="1.0" encoding="utf-8" standalone="yes"?>
<KeePassFile>
  <Meta>
    <DatabaseName>CorporateVault</DatabaseName>
    <RecycleBinEnabled>True</RecycleBinEnabled>
    <RecycleBinUUID>{recycle_uuid}</RecycleBinUUID>
    {binaries_xml}
  </Meta>
  <Root>
    <Group>
      <UUID>{root_uuid}</UUID>
      <Name>CorporateVault</Name>
      <Entry>
        <UUID>{e_portal}</UUID>
        <Tags>prod;portal</Tags>
        <Times><CreationTime>{ts}</CreationTime><LastModificationTime>{ts}</LastModificationTime></Times>
        <String><Key>Title</Key><Value>Prod Portal</Value></String>
        <String><Key>UserName</Key><Value>ops@corp</Value></String>
        <String><Key>Password</Key><Value Protected="True">{pw_portal}</Value></String>
        <String><Key>URL</Key><Value>https://portal.corp.example</Value></String>
        <String><Key>otp</Key><Value Protected="True">{otp_portal}</Value></String>
        <String><Key>API_Token</Key><Value Protected="True">{tok_portal}</Value></String>
        <String><Key>Environment</Key><Value>production</Value></String>
        <Binary><Key>cert.pem</Key><Value Ref="0"/></Binary>
        <Binary><Key>raw.key</Key><Value Ref="1"/></Binary>
        <History>
          <Entry>
            <UUID>{e_portal}</UUID>
            <String><Key>Title</Key><Value>Prod Portal</Value></String>
            <String><Key>Password</Key><Value Protected="True">{old_portal}</Value></String>
          </Entry>
        </History>
      </Entry>
      <Group>
        <UUID>{eng_uuid}</UUID>
        <Name>Engineering</Name>
        <Group>
          <UUID>{infra_uuid}</UUID>
          <Name>Infra</Name>
          <Entry>
            <UUID>{e_keeotp}</UUID>
            <String><Key>Title</Key><Value>KeeOtp Entry</Value></String>
            <String><Key>UserName</Key><Value>bob</Value></String>
            <String><Key>Password</Key><Value Protected="True">{pw_keeotp}</Value></String>
            <String><Key>URL</Key><Value>https://sso.infra.example</Value></String>
            <String><Key>TOTP Seed</Key><Value Protected="True">{seed_keeotp}</Value></String>
            <String><Key>TOTP Settings</Key><Value>60;8;SHA256</Value></String>
            <String><Key>BackupOTP</Key><Value>123456</Value></String>
          </Entry>
          <Entry>
            <UUID>{e_ssh}</UUID>
            <String><Key>Title</Key><Value>Deploy SSH</Value></String>
            <String><Key>SSHPrivateKey</Key><Value Protected="True">{ssh_priv}</Value></String>
          </Entry>
        </Group>
      </Group>
      <Group>
        <UUID>{recycle_uuid}</UUID>
        <Name>Recycle Bin</Name>
        <Entry>
          <UUID>{e_retired}</UUID>
          <String><Key>Title</Key><Value>Old Retired Account</Value></String>
          <String><Key>UserName</Key><Value>old</Value></String>
          <String><Key>Password</Key><Value Protected="True">{pw_retired}</Value></String>
          <String><Key>URL</Key><Value>https://old.example.com</Value></String>
        </Entry>
      </Group>
    </Group>
  </Root>
</KeePassFile>"#
    )
}

fn build_rich_kdbx4_inner_payload(inner_kind: TestInnerCipher) -> Vec<u8> {
    let inner_key = [0x65u8; 64];
    let mut inner_payload = Vec::new();
    push_kdbx4_tlv(&mut inner_payload, 0x01, &inner_kind.id().to_le_bytes());
    push_kdbx4_tlv(&mut inner_payload, 0x02, &inner_key);
    let mut bin0 = vec![0x00u8];
    bin0.extend_from_slice(b"-----BEGIN CERTIFICATE-----");
    push_kdbx4_tlv(&mut inner_payload, 0x03, &bin0);
    let mut bin1 = vec![0x01u8];
    bin1.extend_from_slice(b"raw-key-blob");
    push_kdbx4_tlv(&mut inner_payload, 0x03, &bin1);
    push_kdbx4_tlv(&mut inner_payload, 0x00, &[]);
    let xml = build_rich_kdbx_xml(&inner_key, inner_kind, false, true);
    inner_payload.extend_from_slice(xml.as_bytes());
    inner_payload
}

fn build_kdbx4_inner_payload_with_attachment(att_bytes: &[u8]) -> Vec<u8> {
    let inner_key = [0x66u8; 64];
    let mut helper = InnerProtectHelper::new(TestInnerCipher::ChaCha20, &inner_key);
    let pw = helper.protect_b64("pw");
    let root_uuid = BASE64_STD.encode([0x71u8; 16]);
    let entry_uuid = BASE64_STD.encode([0x72u8; 16]);

    let mut inner_payload = Vec::new();
    push_kdbx4_tlv(&mut inner_payload, 0x01, &3u32.to_le_bytes());
    push_kdbx4_tlv(&mut inner_payload, 0x02, &inner_key);
    let mut bin0 = vec![0x00u8];
    bin0.extend_from_slice(att_bytes);
    push_kdbx4_tlv(&mut inner_payload, 0x03, &bin0);
    push_kdbx4_tlv(&mut inner_payload, 0x00, &[]);

    let xml = format!(
        r#"<?xml version="1.0" encoding="utf-8" standalone="yes"?>
<KeePassFile>
  <Meta><DatabaseName>BigAttVault</DatabaseName></Meta>
  <Root>
    <Group>
      <UUID>{root_uuid}</UUID>
      <Name>BigAttVault</Name>
      <Entry>
        <UUID>{entry_uuid}</UUID>
        <String><Key>Title</Key><Value>Big Attachment</Value></String>
        <String><Key>UserName</Key><Value>alice</Value></String>
        <String><Key>Password</Key><Value Protected="True">{pw}</Value></String>
        <Binary><Key>huge.bin</Key><Value Ref="0"/></Binary>
      </Entry>
    </Group>
  </Root>
</KeePassFile>"#
    );
    inner_payload.extend_from_slice(xml.as_bytes());
    inner_payload
}

fn build_kdbx3_custom(
    cipher: TestOuterCipher,
    compressed: bool,
    inner_cipher: TestInnerCipher,
    rounds: u64,
    composite: [u8; 32],
    make_xml: impl FnOnce(&[u8], TestInnerCipher) -> String,
) -> Vec<u8> {
    let master_seed = [0x12u8; 32];
    let transform_seed = [0x23u8; 32];
    let iv = cipher.iv();
    let protected_key = [0x45u8; 32];
    let stream_start = [0x56u8; 32];
    let comp_flag = u32::from(compressed);

    let mut header = Vec::new();
    header.extend_from_slice(&[0x03, 0xD9, 0xA2, 0x9A, 0x67, 0xFB, 0x4B, 0xB5]);
    header.extend_from_slice(&1u16.to_le_bytes());
    header.extend_from_slice(&3u16.to_le_bytes());
    push_kdbx3_tlv(&mut header, 2, &cipher.uuid());
    push_kdbx3_tlv(&mut header, 3, &comp_flag.to_le_bytes());
    push_kdbx3_tlv(&mut header, 4, &master_seed);
    push_kdbx3_tlv(&mut header, 5, &transform_seed);
    push_kdbx3_tlv(&mut header, 6, &rounds.to_le_bytes());
    push_kdbx3_tlv(&mut header, 7, &iv);
    push_kdbx3_tlv(&mut header, 8, &protected_key);
    push_kdbx3_tlv(&mut header, 9, &stream_start);
    push_kdbx3_tlv(&mut header, 10, &inner_cipher.id().to_le_bytes());
    push_kdbx3_tlv(&mut header, 0, b"\r\n\r\n");

    let xml = make_xml(&protected_key, inner_cipher);
    let block_payload = if compressed {
        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        gz.write_all(xml.as_bytes()).unwrap();
        gz.finish().unwrap()
    } else {
        xml.into_bytes()
    };

    let mut blocks = Vec::new();
    blocks.extend_from_slice(&stream_start);
    blocks.extend_from_slice(&0u32.to_le_bytes());
    blocks.extend_from_slice(&Sha256::digest(&block_payload));
    blocks.extend_from_slice(&u32::try_from(block_payload.len()).unwrap().to_le_bytes());
    blocks.extend_from_slice(&block_payload);
    blocks.extend_from_slice(&1u32.to_le_bytes());
    blocks.extend_from_slice(&[0u8; 32]);
    blocks.extend_from_slice(&0u32.to_le_bytes());

    let transformed = aes_kdf_derive(composite, &transform_seed, rounds);
    let mut m_in = Vec::new();
    m_in.extend_from_slice(&master_seed);
    m_in.extend_from_slice(&transformed);
    let master_key: [u8; 32] = Sha256::digest(&m_in).into();

    let encrypted = cipher.encrypt(&master_key, &iv, &blocks);
    let mut out = header;
    out.extend_from_slice(&encrypted);
    out
}

#[allow(clippy::too_many_arguments)] // Test builder parameterizes cipher, compression, KDF, bounds, and inner payload independently.
fn build_kdbx4_custom(
    cipher: TestOuterCipher,
    compressed: bool,
    kdf: TestKdbx4Kdf,
    rounds_or_iters: u64,
    mem_bytes: u64,
    lanes: u32,
    composite: [u8; 32],
    inner_payload: Vec<u8>,
) -> Vec<u8> {
    let master_seed = [0x24u8; 32];
    let salt = [0x34u8; 32];
    let iv = cipher.iv();
    let comp_flag = u32::from(compressed);

    let mut kdf_dict = Vec::new();
    kdf_dict.extend_from_slice(&0x0100u16.to_le_bytes());
    push_vd_entry(&mut kdf_dict, 0x42, "$UUID", &kdf.uuid());
    match kdf {
        TestKdbx4Kdf::Argon2d | TestKdbx4Kdf::Argon2id => {
            push_vd_entry(&mut kdf_dict, 0x42, "S", &salt);
            push_vd_entry(&mut kdf_dict, 0x04, "P", &lanes.to_le_bytes());
            push_vd_entry(&mut kdf_dict, 0x05, "M", &mem_bytes.to_le_bytes());
            push_vd_entry(&mut kdf_dict, 0x05, "I", &rounds_or_iters.to_le_bytes());
            push_vd_entry(&mut kdf_dict, 0x04, "V", &0x13u32.to_le_bytes());
        }
        TestKdbx4Kdf::AesKdfLegacyUuid | TestKdbx4Kdf::AesKdf4Uuid => {
            push_vd_entry(&mut kdf_dict, 0x42, "S", &salt);
            push_vd_entry(&mut kdf_dict, 0x05, "R", &rounds_or_iters.to_le_bytes());
        }
    }
    kdf_dict.push(0x00);

    let mut header = Vec::new();
    header.extend_from_slice(&[0x03, 0xD9, 0xA2, 0x9A, 0x67, 0xFB, 0x4B, 0xB5]);
    header.extend_from_slice(&0u16.to_le_bytes());
    header.extend_from_slice(&4u16.to_le_bytes());
    push_kdbx4_tlv(&mut header, 2, &cipher.uuid());
    push_kdbx4_tlv(&mut header, 3, &comp_flag.to_le_bytes());
    push_kdbx4_tlv(&mut header, 4, &master_seed);
    push_kdbx4_tlv(&mut header, 7, &iv);
    push_kdbx4_tlv(&mut header, 11, &kdf_dict);
    push_kdbx4_tlv(&mut header, 0, b"\r\n\r\n");

    let transformed = match kdf {
        TestKdbx4Kdf::Argon2d | TestKdbx4Kdf::Argon2id => {
            let alg = if matches!(kdf, TestKdbx4Kdf::Argon2d) {
                Algorithm::Argon2d
            } else {
                Algorithm::Argon2id
            };
            let m_kib = u32::try_from(mem_bytes / 1024).unwrap();
            let t_cost = u32::try_from(rounds_or_iters).unwrap();
            let params = Params::new(m_kib, t_cost, lanes, Some(32)).unwrap();
            let mut out = [0u8; 32];
            Argon2::new(alg, Version::V0x13, params)
                .hash_password_into(&composite, &salt, &mut out)
                .unwrap();
            out
        }
        TestKdbx4Kdf::AesKdfLegacyUuid | TestKdbx4Kdf::AesKdf4Uuid => {
            aes_kdf_derive(composite, &salt, rounds_or_iters)
        }
    };

    let mut key_in = Vec::new();
    key_in.extend_from_slice(&master_seed);
    key_in.extend_from_slice(&transformed);
    let master_key: [u8; 32] = Sha256::digest(&key_in).into();
    key_in.push(0x01);
    let hmac_base: [u8; 64] = Sha512::digest(&key_in).into();

    let header_sha: [u8; 32] = Sha256::digest(&header).into();
    let hdr_hmac_key: [u8; 64] =
        Sha512::digest([u64::MAX.to_le_bytes().as_slice(), &hmac_base].concat()).into();
    let mut hmac = <Hmac<Sha256> as Mac>::new_from_slice(&hdr_hmac_key).unwrap();
    hmac.update(&header);
    let header_hmac = hmac.finalize().into_bytes();

    let payload_to_encrypt = if compressed {
        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        gz.write_all(&inner_payload).unwrap();
        gz.finish().unwrap()
    } else {
        inner_payload
    };

    let encrypted = cipher.encrypt(&master_key, &iv, &payload_to_encrypt);
    let mut block_stream = Vec::new();
    append_kdbx4_hmac_block(&mut block_stream, &hmac_base, 0, &encrypted);
    append_kdbx4_hmac_block(&mut block_stream, &hmac_base, 1, &[]);

    let mut out = header;
    out.extend_from_slice(&header_sha);
    out.extend_from_slice(&header_hmac);
    out.extend_from_slice(&block_stream);
    out
}

fn build_kdbx3_header_only_for_dos(rounds: u64) -> Vec<u8> {
    let mut header = Vec::new();
    header.extend_from_slice(&[0x03, 0xD9, 0xA2, 0x9A, 0x67, 0xFB, 0x4B, 0xB5]);
    header.extend_from_slice(&1u16.to_le_bytes());
    header.extend_from_slice(&3u16.to_le_bytes());
    push_kdbx3_tlv(&mut header, 2, &TestOuterCipher::Aes256Cbc.uuid());
    push_kdbx3_tlv(&mut header, 3, &1u32.to_le_bytes());
    push_kdbx3_tlv(&mut header, 4, &[0x11; 32]);
    push_kdbx3_tlv(&mut header, 5, &[0x22; 32]);
    push_kdbx3_tlv(&mut header, 6, &rounds.to_le_bytes());
    push_kdbx3_tlv(&mut header, 7, &[0x33; 16]);
    push_kdbx3_tlv(&mut header, 8, &[0x44; 32]);
    push_kdbx3_tlv(&mut header, 9, &[0x55; 32]);
    push_kdbx3_tlv(&mut header, 10, &2u32.to_le_bytes());
    push_kdbx3_tlv(&mut header, 0, b"\r\n\r\n");
    header.extend_from_slice(&[0u8; 32]);
    header
}

fn build_kdbx4_header_only_for_dos(
    kdf: TestKdbx4Kdf,
    rounds_or_iters: u64,
    mem_bytes: u64,
    lanes: u32,
) -> Vec<u8> {
    let mut kdf_dict = Vec::new();
    kdf_dict.extend_from_slice(&0x0100u16.to_le_bytes());
    push_vd_entry(&mut kdf_dict, 0x42, "$UUID", &kdf.uuid());
    push_vd_entry(&mut kdf_dict, 0x42, "S", &[0x34; 32]);
    match kdf {
        TestKdbx4Kdf::Argon2d | TestKdbx4Kdf::Argon2id => {
            push_vd_entry(&mut kdf_dict, 0x04, "P", &lanes.to_le_bytes());
            push_vd_entry(&mut kdf_dict, 0x05, "M", &mem_bytes.to_le_bytes());
            push_vd_entry(&mut kdf_dict, 0x05, "I", &rounds_or_iters.to_le_bytes());
            push_vd_entry(&mut kdf_dict, 0x04, "V", &0x13u32.to_le_bytes());
        }
        TestKdbx4Kdf::AesKdfLegacyUuid | TestKdbx4Kdf::AesKdf4Uuid => {
            push_vd_entry(&mut kdf_dict, 0x05, "R", &rounds_or_iters.to_le_bytes());
        }
    }
    kdf_dict.push(0x00);

    let mut header = Vec::new();
    header.extend_from_slice(&[0x03, 0xD9, 0xA2, 0x9A, 0x67, 0xFB, 0x4B, 0xB5]);
    header.extend_from_slice(&0u16.to_le_bytes());
    header.extend_from_slice(&4u16.to_le_bytes());
    push_kdbx4_tlv(&mut header, 2, &TestOuterCipher::Aes256Cbc.uuid());
    push_kdbx4_tlv(&mut header, 3, &1u32.to_le_bytes());
    push_kdbx4_tlv(&mut header, 4, &[0x24; 32]);
    push_kdbx4_tlv(&mut header, 7, &[0x41; 16]);
    push_kdbx4_tlv(&mut header, 11, &kdf_dict);
    push_kdbx4_tlv(&mut header, 0, b"\r\n\r\n");

    let sha: [u8; 32] = Sha256::digest(&header).into();
    header.extend_from_slice(&sha);
    header.extend_from_slice(&[0u8; 32]);
    header
}

fn aes_kdf_derive(mut comp: [u8; 32], seed: &[u8; 32], rounds: u64) -> [u8; 32] {
    let aes_kdf = Aes256::new_from_slice(seed).unwrap();
    let (left, right) = comp.split_at_mut(16);
    for _ in 0..rounds {
        aes_kdf.encrypt_block(GenericArray::from_mut_slice(left));
        aes_kdf.encrypt_block(GenericArray::from_mut_slice(right));
    }
    Sha256::digest(comp).into()
}

fn assert_rich_kdbx_batch(batch: &dern_import::ImportBatch) {
    assert_eq!(batch.source, ImportSource::KeePassKdbx);
    assert_eq!(batch.total_items(), 4);

    let find_item = |name: &str| {
        batch
            .vaults
            .iter()
            .flat_map(|v| &v.items)
            .find(|i| i.plaintext.name == name)
            .unwrap_or_else(|| panic!("missing imported KDBX item {name}"))
    };

    let portal = find_item("Prod Portal");
    assert_eq!(portal.vault_name, "CorporateVault");
    assert_eq!(portal.plaintext.kind.as_str(), "#Login");
    assert_eq!(portal.plaintext.fields["username"], "ops@corp");
    assert_eq!(portal.plaintext.fields["password"], "p@ss!root");
    assert_eq!(portal.plaintext.tags, vec!["prod", "portal"]);
    assert!(portal.plaintext.created_at > 1_600_000_000);
    assert!(portal.plaintext.has_totp());
    let portal_otp = totp_at(&portal.plaintext.fields["totp"], 1_700_000_000).unwrap();
    assert_eq!(portal_otp.code.len(), 6);
    assert_eq!(portal_otp.period, 30);
    assert_eq!(portal.history.len(), 1);
    assert_eq!(portal.history[0].fields["password"], "old-portal-pw");
    assert_eq!(portal.attachments.len(), 2);
    assert!(
        portal
            .attachments
            .iter()
            .any(|a| a.filename == "cert.pem"
                && a.bytes.as_slice() == b"-----BEGIN CERTIFICATE-----")
    );
    assert!(
        portal
            .attachments
            .iter()
            .any(|a| a.filename == "raw.key" && a.bytes.as_slice() == b"raw-key-blob")
    );
    let custom = &portal.plaintext.sections[0].fields;
    assert!(custom.iter().any(|f| {
        f.label == "API_Token" && f.value == "tok-999" && f.kind == CustomFieldKind::Concealed
    }));
    assert!(custom.iter().any(|f| {
        f.label == "Environment" && f.value == "production" && f.kind == CustomFieldKind::Text
    }));

    let keeotp = find_item("KeeOtp Entry");
    assert_eq!(keeotp.vault_name, "Engineering / Infra");
    assert_eq!(keeotp.plaintext.fields["username"], "bob");
    assert_eq!(keeotp.plaintext.fields["password"], "bob-pw");
    assert!(keeotp.plaintext.has_totp());
    let keeotp_code = totp_at(&keeotp.plaintext.fields["totp"], 1_700_000_000).unwrap();
    assert_eq!(keeotp_code.period, 60);
    assert_eq!(keeotp_code.code.len(), 8);
    assert!(
        keeotp
            .plaintext
            .sections
            .iter()
            .flat_map(|s| &s.fields)
            .any(|f| f.label == "BackupOTP" && f.value == "123456")
    );
    assert!(
        !keeotp
            .plaintext
            .sections
            .iter()
            .flat_map(|s| &s.fields)
            .any(|f| f.label == "TOTP Settings")
    );

    let ssh = find_item("Deploy SSH");
    assert_eq!(ssh.vault_name, "Engineering / Infra");
    assert_eq!(ssh.plaintext.kind.as_str(), "#SshKey");
    assert!(ssh.plaintext.fields["privateKey"].contains("BEGIN OPENSSH PRIVATE KEY"));

    let retired = find_item("Old Retired Account");
    assert!(retired.plaintext.is_trashed());
    assert!(
        batch
            .warnings
            .iter()
            .any(|w| w.item_name.as_deref() == Some("Old Retired Account")
                && w.message.contains("Recycle Bin"))
    );
}

// ── Minimal Pure-Rust Twofish-256 CBC Helper for Synthetic KDBX Fixtures ──────

const TF_QORD: [[usize; 5]; 4] = [
    [1, 1, 0, 0, 1],
    [0, 1, 1, 0, 0],
    [0, 0, 0, 1, 1],
    [1, 0, 1, 1, 0],
];

const TF_QBOX: [[[u8; 16]; 4]; 2] = [
    [
        [
            0x8, 0x1, 0x7, 0xD, 0x6, 0xF, 0x3, 0x2, 0x0, 0xB, 0x5, 0x9, 0xE, 0xC, 0xA, 0x4,
        ],
        [
            0xE, 0xC, 0xB, 0x8, 0x1, 0x2, 0x3, 0x5, 0xF, 0x4, 0xA, 0x6, 0x7, 0x0, 0x9, 0xD,
        ],
        [
            0xB, 0xA, 0x5, 0xE, 0x6, 0xD, 0x9, 0x0, 0xC, 0x8, 0xF, 0x3, 0x2, 0x4, 0x7, 0x1,
        ],
        [
            0xD, 0x7, 0xF, 0x4, 0x1, 0x2, 0x6, 0xE, 0x9, 0xB, 0x3, 0x0, 0x8, 0x5, 0xC, 0xA,
        ],
    ],
    [
        [
            0x2, 0x8, 0xB, 0xD, 0xF, 0x7, 0x6, 0xE, 0x3, 0x1, 0x9, 0x4, 0x0, 0xA, 0xC, 0x5,
        ],
        [
            0x1, 0xE, 0x2, 0xB, 0x4, 0xC, 0x3, 0x7, 0x6, 0xD, 0xA, 0x5, 0xF, 0x9, 0x0, 0x8,
        ],
        [
            0x4, 0xC, 0x7, 0x5, 0x1, 0x6, 0x9, 0xA, 0x0, 0xE, 0xD, 0x8, 0x2, 0xB, 0x3, 0xF,
        ],
        [
            0xB, 0x9, 0x5, 0x1, 0xC, 0x3, 0xD, 0xE, 0x6, 0x4, 0x7, 0xF, 0x2, 0x0, 0x8, 0xA,
        ],
    ],
];

const TF_RS: [[u8; 8]; 4] = [
    [0x01, 0xA4, 0x55, 0x87, 0x5A, 0x58, 0xDB, 0x9E],
    [0xA4, 0x56, 0x82, 0xF3, 0x1E, 0xC6, 0x68, 0xE5],
    [0x02, 0xA1, 0xFC, 0xC1, 0x47, 0xAE, 0x3D, 0x19],
    [0xA4, 0x55, 0x87, 0x5A, 0x58, 0xDB, 0x9E, 0x03],
];

fn tf_gf_mult(mut left: u8, mut right: u8, poly: u8) -> u8 {
    let mut acc = 0u8;
    while left > 0 {
        if left & 1 == 1 {
            acc ^= right;
        }
        left >>= 1;
        if right & 0x80 == 0x80 {
            right = (right << 1) ^ poly;
        } else {
            right <<= 1;
        }
    }
    acc
}

fn tf_sbox(idx: usize, val: u8) -> u8 {
    let (a0, b0) = ((val >> 4) & 15, val & 15);
    let a1 = a0 ^ b0;
    let b1 = (a0 ^ ((b0 << 3) | (b0 >> 1)) ^ (a0 << 3)) & 15;
    let (a2, b2) = (
        TF_QBOX[idx][0][usize::from(a1)],
        TF_QBOX[idx][1][usize::from(b1)],
    );
    let a3 = a2 ^ b2;
    let b3 = (a2 ^ ((b2 << 3) | (b2 >> 1)) ^ (a2 << 3)) & 15;
    let (a4, b4) = (
        TF_QBOX[idx][2][usize::from(a3)],
        TF_QBOX[idx][3][usize::from(b3)],
    );
    (b4 << 4) + a4
}

fn tf_mds_col(byte_val: u8, col: usize) -> u32 {
    let x5b = tf_gf_mult(byte_val, 0x5B, 0x69);
    let xef = tf_gf_mult(byte_val, 0xEF, 0x69);
    let vec = match col {
        0 => [byte_val, x5b, xef, xef],
        1 => [xef, xef, x5b, byte_val],
        2 => [x5b, xef, byte_val, xef],
        _ => [x5b, byte_val, xef, x5b],
    };
    u32::from_le_bytes(vec)
}

fn tf_mds_mult(bytes: [u8; 4]) -> u32 {
    bytes
        .iter()
        .enumerate()
        .fold(0u32, |acc, (idx, &b)| acc ^ tf_mds_col(b, idx))
}

fn tf_h(input: u32, key: &[u8; 32], offset: usize) -> u32 {
    let mut y = input.to_le_bytes();
    let idx6 = 4 * (6 + offset);
    y[0] = tf_sbox(1, y[0]) ^ key[idx6];
    y[1] = tf_sbox(0, y[1]) ^ key[idx6 + 1];
    y[2] = tf_sbox(0, y[2]) ^ key[idx6 + 2];
    y[3] = tf_sbox(1, y[3]) ^ key[idx6 + 3];

    let idx4 = 4 * (4 + offset);
    y[0] = tf_sbox(1, y[0]) ^ key[idx4];
    y[1] = tf_sbox(1, y[1]) ^ key[idx4 + 1];
    y[2] = tf_sbox(0, y[2]) ^ key[idx4 + 2];
    y[3] = tf_sbox(0, y[3]) ^ key[idx4 + 3];

    let idx2 = 4 * (2 + offset);
    let idx0 = 4 * offset;
    y[0] = tf_sbox(1, tf_sbox(0, tf_sbox(0, y[0]) ^ key[idx2]) ^ key[idx0]);
    y[1] = tf_sbox(
        0,
        tf_sbox(0, tf_sbox(1, y[1]) ^ key[idx2 + 1]) ^ key[idx0 + 1],
    );
    y[2] = tf_sbox(
        1,
        tf_sbox(1, tf_sbox(0, y[2]) ^ key[idx2 + 2]) ^ key[idx0 + 2],
    );
    y[3] = tf_sbox(
        0,
        tf_sbox(1, tf_sbox(1, y[3]) ^ key[idx2 + 3]) ^ key[idx0 + 3],
    );

    tf_mds_mult(y)
}

struct Twofish256Test {
    sbox_key: [u8; 16],
    subkeys: [u32; 40],
}

impl Twofish256Test {
    fn new(key: &[u8; 32]) -> Self {
        let mut subkeys = [0u32; 40];
        let rho = 0x0101_0101u32;
        for step in 0..20usize {
            let step_u32 = u32::try_from(step).unwrap();
            let half_a = tf_h(rho * (2 * step_u32), key, 0);
            let half_b = tf_h(rho * (2 * step_u32 + 1), key, 1).rotate_left(8);
            let mixed = half_a.wrapping_add(half_b);
            subkeys[2 * step] = mixed;
            subkeys[2 * step + 1] = mixed.wrapping_add(half_b).rotate_left(9);
        }

        let mut sbox_key = [0u8; 16];
        for (chunk_idx, out_chunk) in sbox_key.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let key_chunk = &key[chunk_idx * 8..(chunk_idx + 1) * 8];
            for (row_idx, out_byte) in out_chunk.iter_mut().enumerate() {
                let mut acc = 0u8;
                for (col_idx, &k_byte) in key_chunk.iter().enumerate() {
                    acc ^= tf_gf_mult(k_byte, TF_RS[row_idx][col_idx], 0x4D);
                }
                *out_byte = acc;
            }
        }
        Self { sbox_key, subkeys }
    }

    fn g_func(&self, word: u32) -> u32 {
        let mut result = 0u32;
        for (byte_idx, qord_row) in TF_QORD.iter().enumerate() {
            let raw = u8::try_from((word >> (8 * byte_idx)) & 0xFF).unwrap();
            let mut g = tf_sbox(qord_row[0], raw);
            for (stage, &q_idx) in qord_row.iter().enumerate().skip(1) {
                g ^= self.sbox_key[4 * (stage - 1) + byte_idx];
                g = tf_sbox(q_idx, g);
            }
            result ^= tf_mds_col(g, byte_idx);
        }
        result
    }

    fn encrypt_block(&self, block: [u8; 16]) -> [u8; 16] {
        let mut words = [
            u32::from_le_bytes(block[0..4].try_into().unwrap()) ^ self.subkeys[0],
            u32::from_le_bytes(block[4..8].try_into().unwrap()) ^ self.subkeys[1],
            u32::from_le_bytes(block[8..12].try_into().unwrap()) ^ self.subkeys[2],
            u32::from_le_bytes(block[12..16].try_into().unwrap()) ^ self.subkeys[3],
        ];
        for round in 0..8usize {
            let k_base = 4 * round + 8;
            let t1 = self.g_func(words[1].rotate_left(8));
            let t0 = self.g_func(words[0]).wrapping_add(t1);
            words[2] = (words[2] ^ t0.wrapping_add(self.subkeys[k_base])).rotate_right(1);
            let t2 = t1.wrapping_add(t0).wrapping_add(self.subkeys[k_base + 1]);
            words[3] = words[3].rotate_left(1) ^ t2;

            let t1 = self.g_func(words[3].rotate_left(8));
            let t0 = self.g_func(words[2]).wrapping_add(t1);
            words[0] = (words[0] ^ t0.wrapping_add(self.subkeys[k_base + 2])).rotate_right(1);
            let t2 = t1.wrapping_add(t0).wrapping_add(self.subkeys[k_base + 3]);
            words[1] = words[1].rotate_left(1) ^ t2;
        }
        words[2] ^= self.subkeys[4];
        words[3] ^= self.subkeys[5];
        words[0] ^= self.subkeys[6];
        words[1] ^= self.subkeys[7];

        let mut out = [0u8; 16];
        out[0..4].copy_from_slice(&words[2].to_le_bytes());
        out[4..8].copy_from_slice(&words[3].to_le_bytes());
        out[8..12].copy_from_slice(&words[0].to_le_bytes());
        out[12..16].copy_from_slice(&words[1].to_le_bytes());
        out
    }

    fn cbc_pkcs7_encrypt(&self, iv: &[u8], plaintext: &[u8]) -> Vec<u8> {
        let mut padded = plaintext.to_vec();
        let pad_len = 16 - (padded.len() % 16);
        let pad_byte = u8::try_from(pad_len).unwrap();
        padded.resize(padded.len() + pad_len, pad_byte);

        let mut prev: [u8; 16] = iv.try_into().unwrap();
        let mut out = Vec::with_capacity(padded.len());
        for chunk in padded.as_chunks::<16>().0 {
            let mut block = [0u8; 16];
            for idx in 0..16 {
                block[idx] = chunk[idx] ^ prev[idx];
            }
            let ct = self.encrypt_block(block);
            out.extend_from_slice(&ct);
            prev = ct;
        }
        out
    }
}

#[test]
fn csv_preserves_password_whitespace() {
    let batch =
        import_1password_csv("Title,Password\nService,\"  secret  \"\nOther,\"   \"\n").unwrap();
    let items = &batch.vaults[0].items;
    assert_eq!(items[0].plaintext.fields["password"], "  secret  ");
    assert_eq!(items[1].plaintext.fields["password"], "   ");
}

#[tokio::test]
async fn duplicate_names_require_exact_destinations_and_scoped_exports() {
    use dern_core::ports::SpacePolicy;
    let (_net, engine, personal, batch) = seed_github_engine().await;
    let other = engine
        .create_vault("personal", SpacePolicy::Members, None)
        .await
        .unwrap();
    assert!(matches!(
        apply_import(&engine, &batch, &ApplyOptions::default()).await,
        Err(ImportError::Security { .. })
    ));
    assert!(engine.open_vault(&other).await.unwrap().items().is_empty());
    let opts = ApplyOptions {
        destination: Some(personal.clone()),
        ..ApplyOptions::default()
    };
    let report = apply_import(&engine, &batch, &opts).await.unwrap();
    assert_eq!(report.merged_items, 0);
    assert_eq!(report.written_items, 2);
    assert_eq!(
        engine
            .get_item(&personal, "GitHub (imported)")
            .await
            .unwrap()
            .plaintext
            .fields["password"],
        "incoming-pw"
    );
    let export = dern_import::collect_vault_batch(&engine, &other)
        .await
        .unwrap();
    assert_eq!(export.vaults.len(), 1);
    assert_eq!(export.total_items(), 0);
}

#[tokio::test]
async fn shared_target_requires_consent_and_rejects_membership_changes() {
    use dern_core::membership::Role;
    use dern_core::ports::SpacePolicy;
    let net = MemoryNetwork::new();
    let alice = make_engine(&net, "did:plc:alice").await;
    let bob = make_engine(&net, "did:plc:bob").await;
    // Bob lets Alice read his identity, as confirming her would.
    bob.share_identity_with(&std::collections::BTreeSet::from([
        "did:plc:alice".to_owned()
    ]))
    .await
    .unwrap();
    alice
        .confirm_account(&bob.trust_anchor().await.unwrap())
        .await
        .unwrap();
    let team = alice
        .create_vault("Team", SpacePolicy::Members, None)
        .await
        .unwrap();
    let head = alice.open_vault(&team).await.unwrap().log.head().digest();
    alice
        .share(&team, "did:plc:bob", Role::Reader, None)
        .await
        .unwrap();
    let batch = import_1password_csv("Vault,Title,Password\nTeam,Service,synthetic\n").unwrap();
    let rich = batch.vaults[0].items[0].to_rich_item_input().unwrap();
    assert!(
        alice
            .import_item(&team, rich, head, &batch.vaults[0].items[0].plaintext)
            .await
            .is_err()
    );
    let mut opts = ApplyOptions {
        destination: Some(team.clone()),
        ..Default::default()
    };
    assert!(matches!(
        apply_import(&alice, &batch, &opts).await,
        Err(ImportError::Security { .. })
    ));
    assert!(alice.open_vault(&team).await.unwrap().items().is_empty());
    opts.allow_shared = true;
    assert_eq!(
        apply_import(&alice, &batch, &opts)
            .await
            .unwrap()
            .written_items,
        1
    );
}

#[test]
fn bitwarden_never_uri_is_not_copied_into_the_primary_url() {
    let json = serde_json::json!({
        "encrypted": false,
        "items": [
            {
                "id": "never-first",
                "type": 1,
                "name": "Never First",
                "login": {
                    "uris": [
                        { "match": 5, "uri": "https://intranet.example.com" },
                        { "match": 1, "uri": "https://auth.example.com" }
                    ],
                    "username": "alice",
                    "password": "pw"
                }
            },
            {
                "id": "never-only",
                "type": 1,
                "name": "Never Only",
                "login": {
                    "uris": [{ "match": 5, "uri": "https://intranet.example.com" }],
                    "username": "alice",
                    "password": "pw"
                }
            }
        ]
    });
    let batch = import_bitwarden_json(&json.to_string()).unwrap();
    let items = &batch.vaults[0].items;
    let first = items
        .iter()
        .find(|i| i.plaintext.name == "Never First")
        .unwrap();
    assert_eq!(first.plaintext.fields["url"], "https://auth.example.com");
    let only = items
        .iter()
        .find(|i| i.plaintext.name == "Never Only")
        .unwrap();
    assert!(!only.plaintext.fields.contains_key("url"));
}

#[test]
fn onepux_never_url_is_not_copied_into_the_primary_url() {
    let export_data = serde_json::json!({
        "accounts": [{
            "attrs": { "name": "Alice", "accountName": "Alice" },
            "vaults": [{
                "attrs": { "name": "Personal" },
                "items": [{
                    "uuid": "never-login",
                    "categoryUuid": "001",
                    "overview": {
                        "title": "Intranet",
                        "url": "https://intranet.example.com",
                        "urls": [
                            { "label": "", "url": "https://intranet.example.com", "mode": "never" }
                        ]
                    },
                    "details": {
                        "loginFields": [
                            { "value": "alice", "designation": "username", "id": "username", "name": "username", "fieldType": "T" },
                            { "value": "pw", "designation": "password", "id": "password", "name": "password", "fieldType": "P" }
                        ]
                    }
                }]
            }]
        }]
    });
    let mut zip_buf = Vec::new();
    {
        let mut w = ZipWriter::new(std::io::Cursor::new(&mut zip_buf));
        let opts = SimpleFileOptions::default();
        w.start_file("export.attributes", opts).unwrap();
        w.write_all(br#"{"version":3}"#).unwrap();
        w.start_file("export.data", opts).unwrap();
        w.write_all(export_data.to_string().as_bytes()).unwrap();
        w.finish().unwrap();
    }
    let batch = import_1pux(&zip_buf).unwrap();
    let item = &batch.vaults[0].items[0];
    assert_eq!(item.plaintext.urls[0].mode, UrlMatchMode::Never);
    assert!(!item.plaintext.fields.contains_key("url"));
}

/// A host can hide an item. An export then holds this device's copy, which may
/// be old, and must say so.
#[tokio::test]
async fn an_export_says_when_the_server_hides_an_item() {
    use dern_core::ports::VaultTransport as _;
    let (_net, engine, personal, batch) = seed_github_engine().await;
    apply_import(&engine, &batch, &ApplyOptions::default())
        .await
        .unwrap();
    let whole = dern_import::collect_vault_batch(&engine, &personal)
        .await
        .unwrap();
    assert!(whole.warnings.is_empty(), "{:?}", whole.warnings);

    let view = engine.open_vault(&personal).await.unwrap();
    let (id, versions) = view
        .history
        .iter()
        .find(|(id, _)| {
            view.latest
                .get(*id)
                .is_some_and(|i| i.plaintext.name == "GitHub")
        })
        .unwrap();
    for version in versions {
        engine
            .network()
            .delete_record(
                &personal,
                dern_core::nsid::ITEM,
                &dern_core::records::ItemRecord::rkey_for(id, version.record.version),
            )
            .await
            .unwrap();
    }
    let partial = dern_import::collect_vault_batch(&engine, &personal)
        .await
        .unwrap();
    assert_eq!(partial.total_items(), whole.total_items());
    assert!(
        partial
            .warnings
            .iter()
            .any(|w| w.code == WarningCode::PossiblyIncomplete && w.message.contains(id.as_str())),
        "{:?}",
        partial.warnings
    );
}
