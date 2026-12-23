//! Regression tests for importing a real 1Password export without data loss:
//! unmapped fields, missing files, unusual value shapes, non-web URLs,
//! multi-passkey items, duplicate policies and CUE checks before writing.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Write as _;
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use dern_core::encoding::Bytes;
use dern_core::engine::{Engine, PERSONAL_SKEY, RichItemInput};
use dern_core::item::{
    CustomField, CustomFieldKind, CustomSection, ItemPlaintext, ItemType, UrlMatchMode,
};
use dern_core::nsid;
use dern_core::passkey::{PasskeyCreateRequest, create_credential};
use dern_core::ports::SystemClock;
use dern_core::ports::memory::{MemoryClient, MemoryNetwork, MemoryTrust};
use dern_core::vault::VaultRef;
use dern_cue::CueEvaluator;
use dern_cue::core_types;
use dern_import::{
    ApplyOptions, DotEnvMode, DuplicatePolicy, ImportBatch, ImportError, ImportLimits,
    ImportedItem, WarningCode, apply_import, collect_engine_batch, collect_vault_batch,
    import_1password_csv, import_1pux, import_1pux_with_limits, import_dotenv, plan_import,
};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

type TestEngine = Engine<MemoryClient, MemoryTrust, SystemClock>;

async fn make_engine(net: &MemoryNetwork, did: &str) -> TestEngine {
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

fn onepux(items: &[serde_json::Value]) -> Vec<u8> {
    onepux_with_files(items, &[])
}

fn onepux_with_files(items: &[serde_json::Value], files: &[(&str, &[u8])]) -> Vec<u8> {
    let export = serde_json::json!({
        "accounts": [{
            "attrs": { "uuid": "ACCOUNT1", "name": "Alice" },
            "vaults": [{ "attrs": { "uuid": "VAULT1", "name": "Personal" }, "items": items }]
        }]
    });
    let mut buf = Vec::new();
    {
        let mut w = ZipWriter::new(std::io::Cursor::new(&mut buf));
        let opts = SimpleFileOptions::default();
        w.start_file("export.data", opts).unwrap();
        w.write_all(serde_json::to_string(&export).unwrap().as_bytes())
            .unwrap();
        for (path, contents) in files {
            w.start_file(format!("files/{path}"), opts).unwrap();
            w.write_all(contents).unwrap();
        }
        w.finish().unwrap();
    }
    buf
}

fn passkey_json(seed: u8, user: &str) -> serde_json::Value {
    let created = create_credential(
        &PasskeyCreateRequest::new(
            "example.com",
            "https://example.com",
            Bytes(vec![seed; 32]),
            user,
            Bytes(vec![seed; 16]),
        ),
        1_700_000_000,
    )
    .unwrap();
    serde_json::json!({
        "passkey": {
            "credentialId": URL_SAFE_NO_PAD.encode([seed; 32]),
            "key": URL_SAFE_NO_PAD.encode(created.credential.private_key.as_slice()),
            "relyingParty": "example.com",
            "userHandle": URL_SAFE_NO_PAD.encode([seed; 16]),
            "username": user,
        }
    })
}

fn item<'a>(batch: &'a ImportBatch, name: &str) -> &'a ImportedItem {
    batch
        .vaults
        .iter()
        .flat_map(|v| v.items.iter())
        .find(|i| i.plaintext.name == name)
        .unwrap_or_else(|| panic!("no item {name:?}"))
}

fn custom<'a>(pt: &'a ItemPlaintext, label: &str) -> (&'a str, CustomFieldKind) {
    pt.sections
        .iter()
        .flat_map(|s| s.fields.iter())
        .find(|f| f.label == label)
        .map_or_else(
            || panic!("no custom field {label:?} on {:?}", pt.name),
            |f| (f.value.as_str(), f.kind),
        )
}

#[allow(clippy::too_many_lines)] // One fixture covering every dropped-field case.
#[test]
fn onepux_keeps_every_field_it_cannot_map() {
    let archive = onepux(&[
        serde_json::json!({
            "uuid": "bank",
            "categoryUuid": "001",
            "overview": {
                "title": "Bank",
                "url": "https://bank.example",
                "urls": [
                    { "url": "ssh://git@bank.example:22", "label": "Git" },
                    { "url": "smb://nas/share" },
                    { "url": "localhost:8080" },
                    { "url": "https://bank.example" }
                ]
            },
            "details": {
                "loginFields": [
                    { "value": "alice", "designation": "username", "name": "username", "fieldType": "T" },
                    { "value": "pw-1", "designation": "password", "name": "password", "fieldType": "P" },
                    { "value": "pebble", "name": "memorable word", "fieldType": "P" },
                    { "value": "12345678", "name": "customer number", "fieldType": "T" }
                ],
                "sections": [{
                    "title": "More",
                    "fields": [
                        { "title": "Scan", "id": "scan", "value": { "file": { "documentId": "gone", "fileName": "statement.pdf" } } },
                        { "title": "Deploy Key", "id": "deploy", "value": { "sshKey": { "privateKey": "-----BEGIN OPENSSH PRIVATE KEY-----\nsynthetic\n-----END OPENSSH PRIVATE KEY-----", "metadata": { "publicKey": "ssh-ed25519 AAAA synthetic" } } } },
                        { "title": "Contact", "id": "contact", "value": { "email": { "email_address": "alice@bank.example", "provider": null } } },
                        { "title": "Gender", "id": "gender", "value": { "gender": "female" } },
                        { "title": "Opened", "id": "opened", "value": { "date": "2001-02-03" } },
                        { "title": "", "id": "", "value": { "string": "orphan value" } }
                    ]
                }]
            }
        }),
        serde_json::json!({
            "uuid": "document",
            "categoryUuid": "006",
            "overview": { "title": "Lease" },
            "details": { "documentAttributes": { "documentId": "missing", "fileName": "lease.pdf" } }
        }),
    ]);
    let batch = import_1pux(&archive).unwrap();

    let bank = &item(&batch, "Bank").plaintext;
    assert_eq!(bank.fields["username"], "alice");
    assert_eq!(bank.fields["password"], "pw-1");
    assert_eq!(
        custom(bank, "memorable word"),
        ("pebble", CustomFieldKind::Concealed)
    );
    assert_eq!(
        custom(bank, "customer number"),
        ("12345678", CustomFieldKind::Text)
    );
    assert_eq!(
        custom(bank, "Scan"),
        ("statement.pdf (missing from export)", CustomFieldKind::Text)
    );
    assert!(custom(bank, "privateKey").0.contains("BEGIN OPENSSH"));
    assert_eq!(custom(bank, "privateKey").1, CustomFieldKind::Concealed);
    assert_eq!(custom(bank, "publicKey").0, "ssh-ed25519 AAAA synthetic");
    assert_eq!(
        custom(bank, "Contact"),
        ("alice@bank.example", CustomFieldKind::Email)
    );
    assert_eq!(custom(bank, "Gender"), ("female", CustomFieldKind::Text));
    assert_eq!(
        custom(bank, "Opened"),
        ("2001-02-03", CustomFieldKind::Date)
    );
    assert_eq!(
        custom(bank, "String"),
        ("orphan value", CustomFieldKind::Text)
    );

    // Non-web addresses are kept for reference but never autofilled.
    let by_url = |u: &str| bank.urls.iter().find(|b| b.url == u).unwrap();
    assert_eq!(
        by_url("ssh://git@bank.example:22").mode,
        UrlMatchMode::Never
    );
    assert_eq!(
        by_url("ssh://git@bank.example:22").label.as_deref(),
        Some("Git")
    );
    assert_eq!(by_url("smb://nas/share").mode, UrlMatchMode::Never);
    assert_eq!(by_url("localhost:8080").mode, UrlMatchMode::Never);
    assert_eq!(by_url("https://bank.example").mode, UrlMatchMode::Domain);
    assert_eq!(bank.fields["url"], "https://bank.example");

    let lease = &item(&batch, "Lease").plaintext;
    assert_eq!(
        custom(lease, "Document"),
        ("lease.pdf (missing from export)", CustomFieldKind::Text)
    );
    for (who, file) in [("Bank", "statement.pdf"), ("Lease", "lease.pdf")] {
        assert!(
            batch
                .warnings
                .iter()
                .any(|w| w.vault_name.as_deref() == Some("Personal")
                    && w.item_name.as_deref() == Some(who)
                    && w.message.contains(file)),
            "missing-file warning for {who}"
        );
    }

    // Every item records a stable source identity.
    assert_eq!(
        item(&batch, "Bank").source_id(),
        Some("1pux:ACCOUNT1:VAULT1:bank")
    );
    // Secrets never appear in Debug output.
    assert!(!format!("{batch:?}").contains("pebble"));
}

#[tokio::test]
async fn onepux_imports_every_passkey_and_keeps_the_username() {
    let archive = onepux(&[
        serde_json::json!({
            "uuid": "multi",
            "categoryUuid": "001",
            "overview": { "title": "Example", "url": "https://example.com" },
            "details": {
                "loginFields": [
                    { "value": "alice@login", "designation": "username", "name": "username" }
                ],
                "sections": [{
                    "title": "Passkeys",
                    "fields": [
                        { "title": "Passkey", "id": "pk1", "value": passkey_json(0x31, "alice") },
                        { "title": "Passkey", "id": "pk2", "value": passkey_json(0x32, "alice-2") },
                        { "title": "Passkey", "id": "pk3", "value": passkey_json(0x33, "alice-3") }
                    ]
                }]
            }
        }),
        serde_json::json!({
            "uuid": "with-password",
            "categoryUuid": "001",
            "overview": { "title": "Both", "url": "https://example.com" },
            "details": {
                "loginFields": [
                    { "value": "bob", "designation": "username", "name": "username" },
                    { "value": "pw", "designation": "password", "name": "password" }
                ],
                "sections": [{
                    "title": "Passkeys",
                    "fields": [
                        { "title": "Passkey", "id": "pk4", "value": passkey_json(0x34, "bob") },
                        { "title": "Passkey", "id": "pk5", "value": passkey_json(0x35, "bob-2") }
                    ]
                }]
            }
        }),
        serde_json::json!({
            "uuid": "broken",
            "categoryUuid": "116",
            "overview": { "title": "Unreadable" },
            "details": { "notesPlain": "keep me" }
        }),
    ]);
    let batch = import_1pux(&archive).unwrap();
    assert_eq!(batch.total_passkeys(), 5);

    let first = &item(&batch, "Example").plaintext;
    assert_eq!(first.kind.as_str(), "#Passkey");
    assert_eq!(first.fields["userName"], "alice");
    assert_eq!(custom(first, "username").0, "alice@login");
    for (n, user) in [(2, "alice-2"), (3, "alice-3")] {
        let extra = item(&batch, &format!("Example (passkey {n})"));
        assert_eq!(extra.plaintext.kind.as_str(), "#Passkey");
        assert_eq!(extra.plaintext.fields["userName"], user);
        assert_eq!(
            extra.source_id(),
            Some(format!("1pux:ACCOUNT1:VAULT1:multi#passkey-{n}").as_str())
        );
    }
    assert_eq!(item(&batch, "Both").passkey_count(), 2);
    assert_eq!(item(&batch, "Unreadable").passkey_count(), 0);
    assert_eq!(item(&batch, "Unreadable").plaintext.kind.as_str(), "#Note");

    let net = MemoryNetwork::new();
    let engine = make_engine(&net, "did:plc:alice").await;
    let report = apply_import(&engine, &batch, &ApplyOptions::default())
        .await
        .unwrap();
    assert_eq!(report.imported_passkeys, 5);
    let personal = personal_vault_ref("did:plc:alice");
    let entries = engine.list_passkeys(Some(&personal), false).await.unwrap();
    assert_eq!(entries.len(), 5);

    // Re-importing writes nothing and counts no passkeys.
    let again = apply_import(&engine, &batch, &ApplyOptions::default())
        .await
        .unwrap();
    assert_eq!(again.imported_passkeys, 0);
    assert_eq!(again.written_items, 0);
}

#[test]
fn onepassword_csv_keeps_columns_its_type_has_no_field_for() {
    let batch = import_1password_csv(
        "Title,Url,Username,Password,OTPAuth,Notes,Vault,Type\n\
         Recovery,https://note.example,note-user,,JBSWY3DPEHPK3PXP,Codes,Personal,Secure Note\n\
         Token,ssh://deploy.example,svc,tok-1,otpauth://totp/x?secret=ABC,,Personal,Password\n\
         Odd TOTP,https://odd.example,odd,pw,---,,Personal,Login\n",
    )
    .unwrap();

    let note = &item(&batch, "Recovery").plaintext;
    assert_eq!(note.kind.as_str(), "#Note");
    assert_eq!(custom(note, "username").0, "note-user");
    assert_eq!(
        custom(note, "one-time password"),
        ("JBSWY3DPEHPK3PXP", CustomFieldKind::Totp)
    );
    assert_eq!(note.urls[0].url, "https://note.example");

    let secret = &item(&batch, "Token").plaintext;
    assert_eq!(secret.fields["value"], "tok-1");
    assert_eq!(custom(secret, "username").0, "svc");
    assert_eq!(custom(secret, "one-time password").1, CustomFieldKind::Totp);
    assert_eq!(secret.urls[0].url, "ssh://deploy.example");
    assert_eq!(secret.urls[0].mode, UrlMatchMode::Never);

    let odd = &item(&batch, "Odd TOTP").plaintext;
    assert!(!odd.fields.contains_key("totp"));
    assert_eq!(
        custom(odd, "one-time password"),
        ("---", CustomFieldKind::Totp)
    );

    let ids: Vec<_> = batch
        .vaults
        .iter()
        .flat_map(|v| v.items.iter())
        .map(|i| i.source_id().unwrap().to_owned())
        .collect();
    assert!(ids.iter().all(|id| id.starts_with("1password-csv:")));
    assert!(ids.iter().all(|id| !id.contains("note-user")));
    assert_eq!(
        ids.len(),
        ids.iter().collect::<std::collections::BTreeSet<_>>().len()
    );
}

fn login(name: &str, user: &str, password: &str, url: &str) -> RichItemInput {
    RichItemInput {
        name: name.into(),
        kind: ItemType::parse("#Login").unwrap(),
        fields: BTreeMap::from([
            ("username".into(), user.into()),
            ("password".into(), password.into()),
            ("url".into(), url.into()),
        ]),
        notes: None,
        tags: Vec::new(),
        favorite: false,
        archived: false,
        urls: Vec::new(),
        sections: Vec::new(),
        attachments: Vec::new(),
    }
}

#[tokio::test]
async fn merge_is_cumulative_and_overwrite_never_replaces_an_unrelated_item() {
    let net = MemoryNetwork::new();
    let engine = make_engine(&net, "did:plc:alice").await;
    let personal = personal_vault_ref("did:plc:alice");
    engine
        .put_rich_item(
            &personal,
            login("Work SSO", "alice", "old-pw", "https://sso.example"),
        )
        .await
        .unwrap();

    // Two export rows match the same existing item: one by name, one by URL + username.
    let csv = "Title,Url,Username,Password,Notes,Tags,Vault,Type\n\
               Work SSO,https://sso.example,alice,new-pw,first,a,Personal,Login\n\
               SSO (old),https://sso.example,alice,newer-pw,second,b,Personal,Login\n";
    let batch = import_1password_csv(csv).unwrap();
    let report = apply_import(
        &engine,
        &batch,
        &ApplyOptions {
            duplicate_policy: DuplicatePolicy::Merge,
            ..ApplyOptions::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(report.merged_items, 2);
    assert_eq!(report.written_items, 1);
    let merged = engine.get_item(&personal, "Work SSO").await.unwrap();
    assert_eq!(merged.plaintext.fields["password"], "newer-pw");
    let history: Vec<&str> = merged
        .plaintext
        .past_passwords
        .iter()
        .map(|p| p.value.as_str())
        .collect();
    assert!(history.contains(&"old-pw") && history.contains(&"new-pw"));
    assert_eq!(merged.plaintext.tags, vec!["a", "b"]);
    let notes = merged.plaintext.notes.clone().unwrap();
    assert!(notes.contains("first") && notes.contains("second"));
    assert!(engine.get_item(&personal, "SSO (old)").await.is_err());

    // Overwrite replaces only an exact name match; a URL + username match
    // becomes a conflict copy and leaves the unrelated item alone.
    engine
        .put_rich_item(
            &personal,
            login("Mail", "bob", "mail-pw", "https://mail.example"),
        )
        .await
        .unwrap();
    let batch = import_1password_csv(
        "Title,Url,Username,Password,Vault,Type\n\
         Webmail,https://mail.example,bob,web-pw,Personal,Login\n\
         Mail,https://mail.example,bob,replaced-pw,Personal,Login\n\
         Mail,https://other.example,bob,second-pw,Personal,Login\n",
    )
    .unwrap();
    apply_import(
        &engine,
        &batch,
        &ApplyOptions {
            duplicate_policy: DuplicatePolicy::Overwrite,
            ..ApplyOptions::default()
        },
    )
    .await
    .unwrap();
    let mail = engine.get_item(&personal, "Mail").await.unwrap();
    assert_eq!(mail.plaintext.fields["password"], "replaced-pw");
    let webmail = engine
        .get_item(&personal, "Webmail (imported)")
        .await
        .unwrap();
    assert_eq!(webmail.plaintext.fields["password"], "web-pw");
    let second = engine.get_item(&personal, "Mail (imported)").await.unwrap();
    assert_eq!(second.plaintext.fields["password"], "second-pw");
}

async fn strict_personal_vault(engine: &TestEngine) -> VaultRef {
    let personal = personal_vault_ref("did:plc:alice");
    let cfg = core_types::module_with(&core_types::names()).unwrap();
    engine.put_config(&personal, cfg, None).await.unwrap();
    personal
}

/// Every custom field value on `pt`, by label.
fn kept_values(pt: &ItemPlaintext) -> BTreeMap<String, (String, CustomFieldKind)> {
    pt.sections
        .iter()
        .flat_map(|s| s.fields.iter())
        .map(|f| (f.label.clone(), (f.value.clone(), f.kind)))
        .collect()
}

#[test]
fn onepux_password_items_keep_their_password() {
    let archive = onepux(&[
        serde_json::json!({
            "uuid": "pw", "categoryUuid": "005",
            "overview": { "title": "Wi-Fi guest" },
            "details": { "password": "guest-secret", "loginFields": [] }
        }),
        serde_json::json!({
            "uuid": "pw-url", "categoryUuid": "005",
            "overview": { "title": "Router", "url": "https://router.example" },
            "details": { "password": "router-secret" }
        }),
        serde_json::json!({
            "uuid": "both", "categoryUuid": "001",
            "overview": { "title": "Both" },
            "details": {
                "password": "item-secret",
                "loginFields": [
                    { "designation": "password", "value": "form-secret" }
                ]
            }
        }),
        serde_json::json!({
            "uuid": "future", "categoryUuid": "003",
            "overview": { "title": "Future" },
            "details": {
                "notesPlain": "n",
                "recoveryPhrase": "never seen before",
                "emptyThing": null
            }
        }),
    ]);
    let batch = import_1pux(&archive).unwrap();

    let plain = &item(&batch, "Wi-Fi guest").plaintext;
    assert_eq!(plain.kind.as_str(), "#Secret");
    assert_eq!(plain.fields["value"], "guest-secret");

    let router = &item(&batch, "Router").plaintext;
    assert_eq!(router.kind.as_str(), "#Login");
    assert_eq!(router.fields["password"], "router-secret");

    let both = &item(&batch, "Both").plaintext;
    assert_eq!(both.fields["password"], "form-secret");
    assert_eq!(
        custom(both, "password"),
        ("item-secret", CustomFieldKind::Concealed)
    );

    // Details this importer has never heard of are kept, concealed.
    let future = &item(&batch, "Future").plaintext;
    assert_eq!(
        custom(future, "recoveryPhrase"),
        ("never seen before", CustomFieldKind::Concealed)
    );
    assert!(!kept_values(future).contains_key("emptyThing"));
}

#[tokio::test]
async fn items_a_strict_vault_refuses_become_notes_and_a_rerun_adds_nothing() {
    let net = MemoryNetwork::new();
    let engine = make_engine(&net, "did:plc:alice").await;
    let personal = strict_personal_vault(&engine).await;

    let archive = onepux(&[
        serde_json::json!({
            "uuid": "good", "categoryUuid": "001",
            "overview": { "title": "Good" },
            "details": { "loginFields": [
                { "designation": "username", "value": "alice" },
                { "designation": "password", "value": "pw" }
            ] }
        }),
        serde_json::json!({
            "uuid": "nopass", "categoryUuid": "001",
            "overview": { "title": "Sign in with Google", "url": "https://sso.example",
                "tags": ["work"] },
            "details": {
                "notesPlain": "use the work account",
                "loginFields": [{ "designation": "username", "value": "alice@example.com" }],
                "sections": [{ "title": "Extra", "fields": [
                    { "title": "code", "value": { "totp": "JBSWY3DPEHPK3PXP" } }
                ] }],
                "passwordHistory": [{ "value": "old-pw", "time": 5 }]
            }
        }),
        serde_json::json!({
            "uuid": "card", "categoryUuid": "002",
            "overview": { "title": "Old card" },
            "details": { "sections": [{ "fields": [
                { "id": "ccnum", "title": "number",
                  "value": { "creditCardNumber": "4242424242424242" } }
            ] }] }
        }),
    ]);
    let batch = import_1pux(&archive).unwrap();
    let report = apply_import(&engine, &batch, &ApplyOptions::default())
        .await
        .unwrap();
    assert_eq!(report.written_items, 3);
    let converted: Vec<_> = report
        .warnings
        .iter()
        .filter(|w| w.code == WarningCode::FallbackType)
        .map(|w| w.item_name.as_deref().unwrap())
        .collect();
    assert_eq!(converted, ["Sign in with Google", "Old card"]);
    assert!(
        report
            .warnings
            .iter()
            .all(|w| !w.message.contains("4242") && !w.message.contains("alice@"))
    );

    let good = engine.get_item(&personal, "Good").await.unwrap();
    assert_eq!(good.plaintext.kind.as_str(), "#Login");

    let sso = engine
        .get_item(&personal, "Sign in with Google")
        .await
        .unwrap()
        .plaintext;
    assert_eq!(sso.kind.as_str(), "#Note");
    assert_eq!(sso.fields["text"], "use the work account");
    assert_eq!(sso.tags, ["work"]);
    assert_eq!(sso.urls[0].url, "https://sso.example");
    assert_eq!(sso.past_passwords[0].value, "old-pw");
    let kept = kept_values(&sso);
    assert_eq!(kept["username"].0, "alice@example.com");
    assert_eq!(kept["totp"].1, CustomFieldKind::Totp);

    let card = engine
        .get_item(&personal, "Old card")
        .await
        .unwrap()
        .plaintext;
    assert_eq!(
        custom(&card, "number"),
        ("4242424242424242", CustomFieldKind::Concealed)
    );

    let again = apply_import(&engine, &batch, &ApplyOptions::default())
        .await
        .unwrap();
    assert_eq!(again.written_items, 0);
    assert_eq!(again.unchanged_items, 3);
}

#[tokio::test]
async fn sign_in_with_another_account_needs_no_password() {
    let login = |uuid: &str, title: &str, value: serde_json::Value| {
        serde_json::json!({
            "uuid": uuid, "categoryUuid": "001",
            "overview": { "title": title, "url": "https://app.example" },
            "details": {
                "loginFields": [{ "designation": "username", "value": "alice" }],
                "sections": [{ "fields": [{ "title": "sign in with", "value": value }] }]
            }
        })
    };
    let mut both = login(
        "both",
        "Both",
        serde_json::json!({ "ssoLogin": { "provider": "google" } }),
    );
    both["details"]["password"] = "pw".into();
    let archive = onepux(&[
        login(
            "object",
            "Object",
            serde_json::json!({ "ssoLogin": { "provider": "github", "item": null } }),
        ),
        login("text", "Text", serde_json::json!({ "ssoLogin": "google" })),
        login("plain", "Plain", serde_json::json!({ "string": "Acme ID" })),
        login(
            "linked",
            "Linked",
            serde_json::json!({ "ssoLogin": { "provider": "apple", "item": { "itemUuid": "abc" } } }),
        ),
        both,
        login(
            "odd",
            "Odd",
            serde_json::json!({ "ssoLogin": { "surprise": "hidden-value" } }),
        ),
    ]);
    let batch = import_1pux(&archive).unwrap();
    for (name, provider) in [
        ("Object", "GitHub"),
        ("Text", "Google"),
        ("Plain", "Acme ID"),
        ("Linked", "Apple"),
    ] {
        let pt = &item(&batch, name).plaintext;
        assert_eq!(pt.kind.as_str(), "#SsoLogin", "{name}");
        assert_eq!(pt.fields["provider"], provider);
        assert_eq!(pt.fields["username"], "alice");
        assert!(pt.fields["url"].starts_with("https://app.example"));
    }
    // Only the source identity: the provider is not kept twice.
    assert_eq!(item(&batch, "Object").plaintext.sections.len(), 1);
    assert!(
        kept_values(&item(&batch, "Linked").plaintext)["sign in with"]
            .0
            .contains("abc")
    );

    // One with a password stays a login, and still says how to sign in.
    let both = &item(&batch, "Both").plaintext;
    assert_eq!(both.kind.as_str(), "#Login");
    assert_eq!(custom(both, "sign in with").0, "Google");

    // A shape nobody has described is kept and reported without its value.
    let odd = &item(&batch, "Odd").plaintext;
    assert_eq!(odd.kind.as_str(), "#Login");
    assert!(kept_values(odd)["sign in with"].0.contains("hidden-value"));
    let warned: Vec<_> = batch
        .warnings
        .iter()
        .map(|w| w.item_name.as_deref().unwrap())
        .collect();
    assert_eq!(warned, ["Odd", "Odd"]);
    assert!(batch.warnings[0].message.contains("surprise"));
    assert!(
        batch
            .warnings
            .iter()
            .all(|w| !w.message.contains("hidden-value"))
    );

    // A vault with the core types takes them as they are.
    let net = MemoryNetwork::new();
    let engine = make_engine(&net, "did:plc:alice").await;
    let personal = strict_personal_vault(&engine).await;
    apply_import(&engine, &batch, &ApplyOptions::default())
        .await
        .unwrap();
    let stored = engine.get_item(&personal, "Object").await.unwrap();
    assert_eq!(stored.plaintext.kind.as_str(), "#SsoLogin");
    assert_eq!(stored.plaintext.fields["provider"], "GitHub");
}

/// A login in an export, last changed at `updated`.
fn dated_login(uuid: &str, title: &str, password: &str, updated: u64) -> serde_json::Value {
    serde_json::json!({
        "uuid": uuid, "categoryUuid": "001", "createdAt": 1, "updatedAt": updated,
        "overview": { "title": title },
        "details": {
            "notesPlain": format!("notes of {password}"),
            "loginFields": [
                { "designation": "username", "value": "alice" },
                { "designation": "password", "value": password }
            ],
            "sections": [{ "title": "Extra", "fields": [
                { "title": "hint", "value": { "string": format!("hint of {password}") } }
            ] }]
        }
    })
}

#[tokio::test]
async fn importing_again_updates_what_changed_at_the_source_and_nothing_else() {
    const FUTURE: u64 = 4_000_000_000;
    let net = MemoryNetwork::new();
    let engine = make_engine(&net, "did:plc:alice").await;
    let personal = strict_personal_vault(&engine).await;
    let options = ApplyOptions::default();
    let mut trashed = dated_login("trash", "Trashed", "t", 5);
    trashed["state"] = "trashed".into();
    let first = onepux(&[
        dated_login("same", "Same", "same-1", 5),
        dated_login("edited", "Edited", "edited-1", 5),
        dated_login("newer", "Newer", "newer-1", 5),
        trashed.clone(),
    ]);
    let first = import_1pux(&first).unwrap();
    apply_import(&engine, &first, &options).await.unwrap();

    // Edited in Dern after the import.
    let mut input = import_1pux(&onepux(&[dated_login("x", "Edited", "in-dern", 5)])).unwrap();
    let mut mine = input.vaults[0].items.remove(0);
    let stored = engine
        .get_item(&personal, "Edited")
        .await
        .unwrap()
        .plaintext;
    mine.plaintext.sections.clone_from(&stored.sections);
    engine
        .put_rich_item(&personal, mine.to_rich_item_input().unwrap())
        .await
        .unwrap();

    let second = onepux(&[
        dated_login("same", "Same", "same-1", 5),
        dated_login("edited", "Edited", "edited-1", 5),
        dated_login("newer", "Newer", "newer-2", FUTURE),
        dated_login("added", "Added", "added-1", 5),
        trashed,
    ]);
    let second = import_1pux(&second).unwrap();
    let names = async || {
        let view = engine.open_vault(&personal).await.unwrap();
        view.items()
            .keys()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
    };
    let before = names().await.len();
    let report = apply_import(&engine, &second, &options).await.unwrap();
    assert_eq!(
        (
            report.written_items,
            report.merged_items,
            report.unchanged_items
        ),
        (2, 1, 3)
    );
    assert_eq!(names().await.len(), before + 1, "no copies");

    let get = async |name: &str| engine.get_item(&personal, name).await.unwrap().plaintext;
    assert_eq!(get("Edited").await.fields["password"], "in-dern");
    let newer = get("Newer").await;
    assert_eq!(newer.fields["password"], "newer-2");
    assert_eq!(newer.notes.as_deref(), Some("notes of newer-2"));
    assert_eq!(custom(&newer, "hint").0, "hint of newer-2");
    assert_eq!(kept_values(&newer)["hint"].0, "hint of newer-2");
    assert_eq!(newer.past_passwords[0].value, "newer-1");

    let view = engine.open_vault(&personal).await.unwrap();
    assert_eq!(view.trashed_items().len(), 1, "trash does not grow");

    // Deleted in Dern: an import does not bring it back.
    engine.trash_item(&personal, "Same").await.unwrap();
    let again = apply_import(&engine, &second, &options).await.unwrap();
    assert!(engine.get_item(&personal, "Same").await.is_err());
    assert_eq!(again.unchanged_items + again.merged_items, 5);

    let skip = ApplyOptions {
        duplicate_policy: DuplicatePolicy::Skip,
        ..ApplyOptions::default()
    };
    let skipped = apply_import(&engine, &second, &skip).await.unwrap();
    assert_eq!(skipped.written_items, 0);
}

#[tokio::test]
async fn importing_again_turns_a_login_without_a_password_into_an_sso_login() {
    let net = MemoryNetwork::new();
    let engine = make_engine(&net, "did:plc:alice").await;
    let personal = strict_personal_vault(&engine).await;
    let options = ApplyOptions::default();
    let archive = onepux(&[serde_json::json!({
        "uuid": "sso", "categoryUuid": "001", "updatedAt": 5,
        "overview": { "title": "Neon", "url": "https://neon.example" },
        "details": {
            "loginFields": [{ "designation": "username", "value": "alice" }],
            "sections": [{ "fields": [
                { "title": "sign in with", "value": { "ssoLogin": { "provider": "github" } } }
            ] }]
        }
    })]);
    let batch = import_1pux(&archive).unwrap();

    // What an importer that did not know `#SsoLogin` wrote: a note, as the
    // vault refuses a login without a password.
    let mut old = batch.clone();
    let pt = &mut old.vaults[0].items[0].plaintext;
    pt.kind = ItemType::parse("#Login").unwrap();
    pt.fields.remove("provider");
    pt.tags.push("mine".into());
    pt.sections.insert(
        0,
        CustomSection {
            title: "Details".into(),
            fields: vec![CustomField {
                label: "sign in with".into(),
                value: r#"{"provider":"github"}"#.into(),
                kind: CustomFieldKind::Text,
            }],
        },
    );
    apply_import(&engine, &old, &options).await.unwrap();
    let note = engine.get_item(&personal, "Neon").await.unwrap();
    assert_eq!(note.plaintext.kind.as_str(), "#Note");

    let report = apply_import(&engine, &batch, &options).await.unwrap();
    assert_eq!((report.written_items, report.merged_items), (1, 1));
    let sso = engine.get_item(&personal, "Neon").await.unwrap().plaintext;
    assert_eq!(sso.kind.as_str(), "#SsoLogin");
    assert_eq!(sso.fields["provider"], "GitHub");
    assert_eq!(sso.fields["username"], "alice");
    assert_eq!(sso.tags, ["mine"]);
    assert!(!kept_values(&sso).contains_key("sign in with"));
    assert!(!kept_values(&sso).contains_key("username"));

    let again = apply_import(&engine, &batch, &options).await.unwrap();
    assert_eq!((again.written_items, again.unchanged_items), (0, 1));
}

#[tokio::test]
async fn many_refused_items_do_not_take_good_ones_with_them() {
    let net = MemoryNetwork::new();
    let engine = make_engine(&net, "did:plc:alice").await;
    strict_personal_vault(&engine).await;

    let mut csv = String::from("Title,Url,Username,Password,Vault,Type\n");
    for i in 0..300 {
        let password = if i % 10 == 0 { "" } else { "pw" };
        writeln!(csv, "Site {i:03},,user,{password},Personal,Login").unwrap();
    }
    let batch = import_1password_csv(&csv).unwrap();
    let plan = plan_import(&engine, &batch, &ApplyOptions::default())
        .await
        .unwrap();
    assert_eq!(plan.rejected, []);
    assert_eq!(plan.converted.len(), 30);
    let items = &plan.resolved.vaults[0].items;
    assert_eq!(items.len(), 300);
    let logins = items
        .iter()
        .filter(|i| i.plaintext.kind.as_str() == "#Login")
        .count();
    assert_eq!(logins, 270);
}

#[tokio::test]
async fn cue_rejections_are_reported_before_anything_is_written() {
    let net = MemoryNetwork::new();
    let engine = make_engine(&net, "did:plc:alice").await;
    let personal = personal_vault_ref("did:plc:alice");
    // Developer secrets keep their type or are refused; this vault has no
    // `#Env` type.
    let cfg = core_types::module_with(&["Secret"]).unwrap();
    engine.put_config(&personal, cfg, None).await.unwrap();

    let batch = import_dotenv(
        "TOKEN=pw-1\n",
        "Personal",
        "service",
        DotEnvMode::SingleEnvItem,
    )
    .unwrap();
    let err = apply_import(&engine, &batch, &ApplyOptions::default())
        .await
        .unwrap_err();
    let ImportError::SchemaRejected(rejected) = &err else {
        panic!("expected SchemaRejected, got {err}");
    };
    assert_eq!(rejected.len(), 1);
    assert!(err.to_string().contains("Personal/service"));
    assert!(!err.to_string().contains("pw-1"));
    assert!(
        engine
            .open_vault(&personal)
            .await
            .unwrap()
            .items()
            .is_empty()
    );

    let report = apply_import(
        &engine,
        &batch,
        &ApplyOptions {
            continue_on_item_error: true,
            ..ApplyOptions::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(report.written_items, 0);
    assert_eq!(
        report
            .warnings
            .iter()
            .filter(|w| w.code == WarningCode::MalformedField)
            .count(),
        1
    );
}

fn document(uuid: &str, title: &str, file: &str) -> serde_json::Value {
    serde_json::json!({
        "uuid": uuid,
        "categoryUuid": "006",
        "overview": { "title": title },
        "details": { "documentAttributes": { "documentId": uuid, "fileName": file } }
    })
}

/// A file over the limit is left behind, and said to be, while everything
/// else in the archive is imported. Limits on the whole archive still hold.
#[test]
fn an_oversized_file_does_not_stop_the_rest_of_the_import() {
    let big = vec![7u8; 4096];
    let archive = onepux_with_files(
        &[
            document("video", "Holiday", "holiday.mp4"),
            document("lease", "Lease", "lease.pdf"),
        ],
        &[
            ("video__holiday.mp4", &big),
            ("lease__lease.pdf", b"signed"),
        ],
    );
    let limits = ImportLimits {
        max_attachment_bytes: 1024,
        ..ImportLimits::default()
    };
    let batch = import_1pux_with_limits(&archive, &limits).unwrap();
    assert_eq!(item(&batch, "Lease").attachments.len(), 1);
    assert_eq!(item(&batch, "Holiday").attachments.len(), 0);
    assert_eq!(
        custom(&item(&batch, "Holiday").plaintext, "Document").0,
        "holiday.mp4 (not imported: too large)"
    );
    let skipped: Vec<_> = batch
        .warnings
        .iter()
        .filter(|w| w.code == WarningCode::OversizedEntrySkipped)
        .collect();
    assert_eq!(skipped.len(), 1);
    assert_eq!(skipped[0].item_name.as_deref(), Some("Holiday"));

    // The item data itself is never skipped.
    let tiny_metadata = ImportLimits {
        max_metadata_bytes: 16,
        ..ImportLimits::default()
    };
    assert!(matches!(
        import_1pux_with_limits(&archive, &tiny_metadata),
        Err(ImportError::Security { .. })
    ));
    // Skipped files still count towards the archive's total.
    let tiny_total = ImportLimits {
        max_total_decompressed_bytes: 1200,
        ..limits
    };
    assert!(matches!(
        import_1pux_with_limits(&archive, &tiny_total),
        Err(ImportError::Security { .. })
    ));
}

/// An import names no destination, and a vault someone once shared is gone.
#[tokio::test]
async fn a_deleted_shared_vault_does_not_stop_an_import_or_a_backup() {
    let batch = import_1pux(&onepux(&[document("note", "Lease", "lease.pdf")])).unwrap();
    let net = MemoryNetwork::new();
    let engine = make_engine(&net, "did:plc:alice").await;
    let gone = personal_vault_ref("did:plc:bob");
    engine.trust().remember_vault(&gone).await.unwrap();
    assert!(engine.open_vault(&gone).await.is_err());

    let report = apply_import(&engine, &batch, &ApplyOptions::default())
        .await
        .unwrap();
    assert_eq!(report.written_items, 1);

    // A backup of everything goes ahead too, and says what it lacks.
    let backup = collect_engine_batch(&engine).await.unwrap();
    assert_eq!(backup.total_items(), 1);
    assert!(
        backup
            .warnings
            .iter()
            .any(|w| w.code == WarningCode::PossiblyIncomplete
                && w.vault_name.as_deref() == Some(gone.as_str()))
    );
    assert!(collect_vault_batch(&engine, &gone).await.is_err());

    // Naming the unreadable vault as the destination is still refused.
    let options = ApplyOptions {
        destination: Some(gone),
        allow_shared: true,
        ..ApplyOptions::default()
    };
    assert!(apply_import(&engine, &batch, &options).await.is_err());

    // So is an import while a vault of the account's own cannot be read:
    // it might be the one the items belong in.
    let engine = make_engine(&net, "did:plc:carol").await;
    let own = VaultRef::parse(&format!(
        "at:space/did:plc:carol/{}/team",
        nsid::VAULT_SPACE
    ))
    .unwrap();
    engine.trust().remember_vault(&own).await.unwrap();
    assert!(
        apply_import(&engine, &batch, &ApplyOptions::default())
            .await
            .is_err()
    );
    assert!(collect_engine_batch(&engine).await.is_err());
}
