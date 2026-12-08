//! Integration tests for `dern-desktop`'s pure-Rust backend exercising real
//! post-quantum cryptography (`dern-core`), CUE evaluation (`dern-cue`),
//! pairing (`dern-pairing`), concealed clipboard & auto-lock (`dern-agent`),
//! and strict `WebView` IPC security invariants.

#![allow(clippy::too_many_lines)]

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use base64::Engine as _;
use dern_agent::{
    ActionKind, ApprovalHandler, ClipboardBackend, ClockSource, ConcealedClipboard, LockReason,
};
use dern_core::bundle::TrustAnchor;
use dern_core::cert::{self, certify_device, sign_root, vouch_for_device};
use dern_core::device::{DeviceEvent, DeviceState};
use dern_core::engine::{Engine, RichItemInput};
use dern_core::fsm::StateMachine as _;
use dern_core::item::{
    CustomField, CustomFieldKind, CustomSection, ItemType, UrlBinding, UrlMatchMode,
};
use dern_core::keys::{AccountKeys, DeviceKeys, DeviceKind, LocalIdentity};
use dern_core::passkey::PasskeyCreateRequest;
use dern_core::ports::memory::{MemoryClient, MemoryNetwork, MemoryTrust};
use dern_core::ports::{Directory as _, Publisher as _, SpacePolicy, SystemClock, TrustStore as _};
use dern_core::recovery::{self, RecoveryKit, SecretKey};
use dern_cue::CueEvaluator;
use dern_cue::core_types;
use dern_desktop_lib::backend::{
    DesktopBackend, EnginePort, InMemoryDesktopFactory, RootAuthInput, SampleCueItemInput,
};
use dern_desktop_lib::state::{ApprovalKindDto, LockReasonDto, PutItemInput, UnlockInput};
use dern_store::{AccountProfile, KeyringContents};
use zeroize::Zeroizing;

struct ManualClock {
    mono: Mutex<Duration>,
    wall: Mutex<SystemTime>,
}

impl ManualClock {
    fn new() -> Self {
        Self {
            mono: Mutex::new(Duration::from_secs(100)),
            wall: Mutex::new(SystemTime::now()),
        }
    }

    fn advance(&self, delta: Duration) {
        *self.mono.lock().expect("lock") += delta;
        *self.wall.lock().expect("lock") += delta;
    }
}

impl ClockSource for ManualClock {
    fn now_mono(&self) -> Duration {
        *self.mono.lock().expect("lock")
    }

    fn now_wall(&self) -> SystemTime {
        *self.wall.lock().expect("lock")
    }
}

#[derive(Default)]
struct MockClipboard {
    contents: Mutex<Vec<u8>>,
}

impl MockClipboard {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.contents.lock().expect("lock")).into_owned()
    }
}

impl ClipboardBackend for MockClipboard {
    fn write(&self, data: &[u8], _concealed: bool) -> dern_agent::Result<()> {
        *self.contents.lock().expect("lock") = data.to_vec();
        Ok(())
    }

    fn clear(&self) -> dern_agent::Result<()> {
        self.contents.lock().expect("lock").clear();
        Ok(())
    }

    fn read(&self) -> dern_agent::Result<Option<Zeroizing<Vec<u8>>>> {
        Ok(Some(Zeroizing::new(
            self.contents.lock().expect("lock").clone(),
        )))
    }
}

struct TestRig {
    tmp: tempfile::TempDir,
    net: MemoryNetwork,
    clock: Arc<ManualClock>,
    clip_backend: Arc<MockClipboard>,
    backend: DesktopBackend,
    personal_did: String,
    work_did: String,
    personal_vault: String,
    personal_kit: RecoveryKit,
    personal_acct: AccountKeys,
    device_b_id: String,
    device_c_id: String,
}

async fn setup_account(
    net: &MemoryNetwork,
    did: &str,
    handle: &str,
    device_name: &str,
) -> (
    RecoveryKit,
    AccountKeys,
    SecretKey,
    DeviceKeys,
    Engine<MemoryClient, MemoryTrust, SystemClock>,
    String,
) {
    let client = net.client(did, handle);
    let trust = MemoryTrust::default();
    let kit = RecoveryKit::generate();
    let acct = kit.account_keys();
    let sk = SecretKey::generate();
    let dev = DeviceKeys::generate();
    let root = sign_root(did, &acct, 100);
    let cert = certify_device(
        did,
        acct.root(),
        &dev.public(),
        device_name,
        DeviceKind::Full,
        100,
    )
    .expect("certify");
    client.publish_root(&root).await.expect("publish root");
    client.publish_device(&cert).await.expect("publish device");
    trust
        .pin_root(did, &acct.root().verifying_key())
        .await
        .expect("pin");

    let id = LocalIdentity {
        did: did.to_owned(),
        device: dev.clone(),
        kind: DeviceKind::Full,
        name: device_name.to_owned(),
        account: None,
    };
    let engine = Engine::new(client, trust, SystemClock, id).with_evaluator(Arc::new(CueEvaluator));
    let personal = engine
        .create_vault("Personal", SpacePolicy::Personal, Some("personal"))
        .await
        .expect("personal vault");
    let cfg = core_types::module_with(&["Secret", "Login", "Database", "ApiKey", "Passkey"])
        .expect("core types");
    engine
        .put_config(&personal, cfg, None)
        .await
        .expect("put_config");
    let _rec = recovery::seal_recovery(did, &acct, "master-pw-1", &sk, 100).expect("seal");
    (kit, acct, sk, dev, engine, personal.as_str().to_owned())
}

async fn build_rig() -> TestRig {
    let tmp = tempfile::tempdir().expect("tempdir");
    let net = MemoryNetwork::new();

    let personal_did = "did:plc:alicepersonal01".to_owned();
    let work_did = "did:plc:alicework0002".to_owned();

    let (p_kit, p_acct, p_sk, p_dev, p_eng, p_vault) =
        setup_account(&net, &personal_did, "alice.test", "MacBook Pro").await;
    let (_w_kit, w_acct, w_sk, _w_dev, w_eng, w_vault) =
        setup_account(&net, &work_did, "alice.work", "MacBook Pro").await;

    // Build vouch chain: MacBook Pro (root-signed) -> Device B -> Device C
    let dev_b = DeviceKeys::generate();
    let dev_c = DeviceKeys::generate();
    let cert_b = vouch_for_device(
        &personal_did,
        &p_dev,
        &dev_b.public(),
        "Pixel Phone",
        DeviceKind::Full,
        101,
    )
    .expect("vouch B");
    let cert_c = vouch_for_device(
        &personal_did,
        &dev_b,
        &dev_c.public(),
        "CI Runner",
        DeviceKind::Machine,
        102,
    )
    .expect("vouch C");
    let p_client = net.client(&personal_did, "alice.test");
    p_client.publish_device(&cert_b).await.expect("pub B");
    p_client.publish_device(&cert_c).await.expect("pub C");

    // Seed rich #Login, #Database, and #Passkey items
    let p_vref = dern_core::vault::VaultRef::parse(&p_vault).expect("vref");
    p_eng
        .put_rich_item(
            &p_vref,
            RichItemInput {
                name: "GitHub".into(),
                kind: ItemType::parse("#Login").unwrap(),
                fields: BTreeMap::from([
                    ("username".into(), "alice@rawkode.academy".into()),
                    ("password".into(), "correct-horse-battery-staple-99!".into()),
                    ("url".into(), "https://github.com/login".into()),
                    ("totp".into(), "JBSWY3DPEHPK3PXP".into()),
                ]),
                notes: Some("Primary dev login".into()),
                tags: vec!["dev".into(), "critical".into()],
                favorite: true,
                archived: false,
                urls: vec![UrlBinding {
                    url: "https://github.com/login".into(),
                    mode: UrlMatchMode::Domain,
                    label: Some("Web".into()),
                }],
                sections: vec![CustomSection {
                    title: "Backup".into(),
                    fields: vec![CustomField {
                        label: "RecoveryCode".into(),
                        value: "sec-recovery-token-888".into(),
                        kind: CustomFieldKind::Concealed,
                    }],
                }],
                attachments: vec![],
            },
        )
        .await
        .expect("put GitHub");

    p_eng
        .create_passkey(
            &p_vref,
            &PasskeyCreateRequest {
                rp_id: "github.com".into(),
                rp_name: Some("GitHub".into()),
                origin: "https://github.com".into(),
                user_name: "alice@rawkode.academy".into(),
                user_display_name: Some("Alice".into()),
                user_handle: b"user-1".to_vec().into(),
                challenge: b"challenge-bytes".to_vec().into(),
                pub_key_cred_params: vec![-7],
                exclude_credentials: vec![],
                existing_credential_ids: vec![],
                cross_origin: false,
                user_verified: true,
            },
            None,
            Some("GitHub"),
        )
        .await
        .expect("attach passkey");

    p_eng
        .put_rich_item(
            &p_vref,
            RichItemInput {
                name: "ProdDB".into(),
                kind: ItemType::parse("#Database").unwrap(),
                fields: BTreeMap::from([
                    ("user".into(), "analytics_rw".into()),
                    ("password".into(), "db-super-secret-password".into()),
                    ("host".into(), "db.internal.test".into()),
                    ("port".into(), "5432".into()),
                    ("name".into(), "analytics".into()),
                    ("scheme".into(), "postgres".into()),
                ]),
                notes: None,
                tags: vec!["db".into()],
                favorite: false,
                archived: false,
                urls: vec![],
                sections: vec![],
                attachments: vec![],
            },
        )
        .await
        .expect("put ProdDB");

    p_eng
        .create_passkey(
            &p_vref,
            &PasskeyCreateRequest {
                rp_id: "example.com".into(),
                rp_name: Some("Example".into()),
                origin: "https://example.com".into(),
                user_name: "alice".into(),
                user_display_name: None,
                user_handle: b"u-ex".to_vec().into(),
                challenge: b"c-ex".to_vec().into(),
                pub_key_cred_params: vec![-7],
                exclude_credentials: vec![],
                existing_credential_ids: vec![],
                cross_origin: false,
                user_verified: true,
            },
            Some("Example Passkey"),
            None,
        )
        .await
        .expect("create standalone passkey");

    let w_vref = dern_core::vault::VaultRef::parse(&w_vault).expect("w_vref");
    w_eng
        .put_rich_item(
            &w_vref,
            RichItemInput {
                name: "WorkApiToken".into(),
                kind: ItemType::parse("#ApiKey").unwrap(),
                fields: BTreeMap::from([
                    ("key".into(), "work-api-secret-key-42".into()),
                    ("service".into(), "Cloudflare".into()),
                ]),
                notes: None,
                tags: vec!["work".into()],
                favorite: false,
                archived: false,
                urls: vec![],
                sections: vec![],
                attachments: vec![],
            },
        )
        .await
        .expect("put work item");

    let mut contents = KeyringContents::fresh();
    let (st1, _) = DeviceState::Fresh
        .handle(DeviceEvent::InitAccount {
            did: personal_did.clone(),
            device: p_eng.identity().device.id(),
        })
        .unwrap();
    let (st2, _) = DeviceState::Fresh
        .handle(DeviceEvent::InitAccount {
            did: work_did.clone(),
            device: w_eng.identity().device.id(),
        })
        .unwrap();

    contents
        .add_profile(AccountProfile::new(
            "Personal",
            personal_did.clone(),
            Some(p_eng.identity().clone()),
            st1,
            None,
        ))
        .expect("add p1");
    contents
        .add_profile(AccountProfile::new(
            "Work",
            work_did.clone(),
            Some(w_eng.identity().clone()),
            st2,
            None,
        ))
        .expect("add p2");
    contents.switch_profile(&personal_did).expect("switch p1");

    let mut engines: BTreeMap<String, Arc<dyn EnginePort>> = BTreeMap::new();
    engines.insert(personal_did.clone(), Arc::new(p_eng));
    engines.insert(work_did.clone(), Arc::new(w_eng));

    let mut secret_keys = BTreeMap::new();
    secret_keys.insert(personal_did.clone(), p_sk);
    secret_keys.insert(work_did.clone(), w_sk);

    let mut acct_keys = BTreeMap::new();
    acct_keys.insert(personal_did.clone(), p_acct.clone());
    acct_keys.insert(work_did.clone(), w_acct);

    let factory = Arc::new(InMemoryDesktopFactory::new(
        "desktop-passphrase",
        contents,
        engines,
        secret_keys,
        acct_keys,
    ));

    let clock = Arc::new(ManualClock::new());
    let clip_backend = Arc::new(MockClipboard::default());
    let clipboard = Arc::new(ConcealedClipboard::new(
        Arc::clone(&clip_backend) as Arc<dyn ClipboardBackend>,
        Duration::from_secs(30),
    ));
    let approvals = Arc::new(dern_desktop_lib::state::ApprovalCoordinator::new());

    let backend = DesktopBackend::with_components(
        tmp.path().to_path_buf(),
        factory,
        Arc::clone(&clock) as Arc<dyn ClockSource>,
        clipboard,
        approvals,
        Duration::from_secs(600),
        Duration::from_secs(30),
    );

    TestRig {
        tmp,
        net,
        clock,
        clip_backend,
        backend,
        personal_did,
        work_did,
        personal_vault: p_vault,
        personal_kit: p_kit,
        personal_acct: p_acct,
        device_b_id: dev_b.id().0,
        device_c_id: dev_c.id().0,
    }
}

#[tokio::test]
async fn security_invariant_never_leaks_secrets_across_ipc_dtos() {
    let rig = build_rig().await;

    // Wrong passphrase rejected
    assert!(
        rig.backend
            .unlock(
                UnlockInput::Passphrase {
                    passphrase: "wrong".into()
                },
                None,
                None
            )
            .await
            .is_err()
    );

    let status = rig
        .backend
        .unlock(
            UnlockInput::Passphrase {
                passphrase: "desktop-passphrase".into(),
            },
            None,
            None,
        )
        .await
        .expect("unlock");
    assert!(status.unlocked);

    let vaults = rig.backend.list_vaults().await.expect("vaults");
    let list = rig
        .backend
        .list_items(None, true, true)
        .await
        .expect("list");
    let spot = rig.backend.search_spotlight("", 20).await.expect("spot");
    let github = rig
        .backend
        .get_item(&rig.personal_vault, "GitHub")
        .await
        .expect("get GitHub");
    let proddb = rig
        .backend
        .get_item(&rig.personal_vault, "ProdDB")
        .await
        .expect("get ProdDB");
    let pk_item = rig
        .backend
        .get_item(&rig.personal_vault, "Example Passkey")
        .await
        .expect("get Passkey");
    let hist = rig
        .backend
        .item_history(&rig.personal_vault, "GitHub")
        .await
        .expect("history");
    let cfg = rig
        .backend
        .get_cue_config(&rig.personal_vault)
        .await
        .expect("cfg");
    let preview = rig
        .backend
        .preview_cue_config(&rig.personal_vault, cfg.files.clone(), None)
        .await
        .expect("preview");
    let tree = rig.backend.get_device_tree().await.expect("tree");

    let bundle = serde_json::json!({
        "status": status,
        "vaults": vaults,
        "list": list,
        "spot": spot,
        "github": github,
        "proddb": proddb,
        "pk_item": pk_item,
        "hist": hist,
        "preview": preview,
        "tree": tree,
    });
    let serialized = serde_json::to_string(&bundle).expect("serialize");

    for forbidden in [
        "correct-horse-battery-staple-99!",
        "db-super-secret-password",
        "JBSWY3DPEHPK3PXP",
        "sec-recovery-token-888",
        "work-api-secret-key-42",
        "desktop-passphrase",
        "DERN-A1-",
        "BEGIN EC PRIVATE KEY",
        "BEGIN PRIVATE KEY",
    ] {
        assert!(
            !serialized.contains(forbidden),
            "IPC payload leaked forbidden secret substring: {forbidden}"
        );
    }

    // Derived #Database.url must appear with password masked
    let db_url = proddb
        .derived_fields
        .iter()
        .find(|f| f.key == "url")
        .expect("derived url");
    assert!(
        db_url.value.as_deref().is_some_and(|u| {
            u.starts_with("postgres://analytics_rw:") && !u.contains("db-super-secret-password")
        }),
        "unexpected derived url: {:?}",
        db_url.value
    );

    // Explicit single-field reveal works for #Login.password...
    let rev = rig
        .backend
        .reveal_item_field(&rig.personal_vault, &github.item_id, "field", "password")
        .await
        .expect("reveal");
    assert_eq!(rev.value, "correct-horse-battery-staple-99!");

    // ...and is strictly refused for #Passkey.privateKey
    let pk_err = rig
        .backend
        .reveal_item_field(&rig.personal_vault, &pk_item.item_id, "field", "privateKey")
        .await;
    assert!(pk_err.is_err());
}

#[tokio::test]
async fn multi_account_switch_clipboard_wipe_and_auto_lock() {
    let rig = build_rig().await;
    rig.backend
        .unlock(
            UnlockInput::Passphrase {
                passphrase: "desktop-passphrase".into(),
            },
            None,
            None,
        )
        .await
        .expect("unlock");

    // Spotlight spans BOTH unlocked profiles (Personal + Work)
    let hits = rig
        .backend
        .search_spotlight("workapi", 10)
        .await
        .expect("spot");
    assert!(hits.iter().any(|i| i.name == "WorkApiToken"));

    // Switch profile to Work
    let st = rig
        .backend
        .switch_profile(&rig.work_did)
        .await
        .expect("switch");
    assert_eq!(st.active_did.as_deref(), Some(rig.work_did.as_str()));
    let work_items = rig
        .backend
        .list_items(None, false, false)
        .await
        .expect("list");
    assert!(work_items.iter().any(|i| i.name == "WorkApiToken"));
    assert!(!work_items.iter().any(|i| i.name == "GitHub"));

    // Switch back to Personal and copy concealed secret
    rig.backend
        .switch_profile(&rig.personal_did)
        .await
        .expect("switch");
    let clip_st = rig
        .backend
        .copy_item_field(&rig.personal_vault, "GitHub", "field", "password")
        .await
        .expect("copy");
    assert!(clip_st.active);
    assert_eq!(rig.clip_backend.text(), "correct-horse-battery-staple-99!");

    // Advance clock past idle TTL -> auto-lock + immediate clipboard wipe
    rig.clock.advance(Duration::from_secs(601));
    assert_eq!(
        rig.backend.check_auto_lock().await,
        Some(LockReasonDto::IdleTimeout)
    );
    assert_eq!(rig.clip_backend.text(), "");
    assert!(rig.backend.list_vaults().await.is_err());

    // Unlock again and trigger OS screen lock
    rig.backend
        .unlock(
            UnlockInput::Passphrase {
                passphrase: "desktop-passphrase".into(),
            },
            None,
            None,
        )
        .await
        .expect("re-unlock");
    rig.backend
        .lock_trigger()
        .trigger_lock(LockReason::OsScreenLock);
    assert_eq!(
        rig.backend.check_auto_lock().await,
        Some(LockReasonDto::OsScreenLock)
    );
}

#[tokio::test]
async fn item_history_restore_trash_attachments_and_cue_studio() {
    let rig = build_rig().await;
    rig.backend
        .unlock(
            UnlockInput::Passphrase {
                passphrase: "desktop-passphrase".into(),
            },
            None,
            None,
        )
        .await
        .expect("unlock");

    // Update GitHub to v3, check history diff, restore v1
    rig.backend
        .put_item(PutItemInput {
            vault: rig.personal_vault.clone(),
            name: "GitHub".into(),
            kind: "#Login".into(),
            fields: BTreeMap::from([
                ("username".into(), "alice-v3@rawkode.academy".into()),
                ("password".into(), "new-rotated-pass-v3".into()),
            ]),
            notes: Some("Updated v3".into()),
            tags: vec!["dev".into()],
            favorite: true,
            archived: false,
            urls: vec![],
            sections: vec![],
            keep_attachment_blob_ids: vec![],
        })
        .await
        .expect("put v3");

    let hist = rig
        .backend
        .item_history(&rig.personal_vault, "GitHub")
        .await
        .expect("hist");
    assert!(hist.len() >= 2);
    assert!(
        hist[0]
            .diffs
            .iter()
            .any(|d| d.key == "password" && d.secret)
    );

    let restored = rig
        .backend
        .restore_item_version(&rig.personal_vault, "GitHub", 1)
        .await
        .expect("restore v1");
    let u_field = restored
        .fields
        .iter()
        .find(|f| f.key == "username")
        .unwrap();
    assert_eq!(u_field.value.as_deref(), Some("alice@rawkode.academy"));

    // Encrypted attachment upload + verified download
    let payload = b"top-secret-ssh-cert-bytes";
    let att = rig
        .backend
        .upload_attachment(
            &rig.personal_vault,
            "GitHub",
            "cert.pub",
            "text/plain",
            &base64::engine::general_purpose::STANDARD.encode(payload),
        )
        .await
        .expect("upload");

    let dl_path = rig.tmp.path().join("downloaded-cert.pub");
    rig.backend
        .download_attachment_to_path(&rig.personal_vault, "GitHub", &att.blob_id, &dl_path)
        .await
        .expect("download");
    assert_eq!(std::fs::read(&dl_path).unwrap(), payload);

    // Trash & restore
    rig.backend
        .trash_item(&rig.personal_vault, "GitHub")
        .await
        .expect("trash");
    let active = rig
        .backend
        .list_items(None, false, false)
        .await
        .expect("active");
    assert!(!active.iter().any(|i| i.name == "GitHub"));
    rig.backend
        .restore_trashed_item(&rig.personal_vault, "GitHub")
        .await
        .expect("restore");

    // CUE Schema Studio preview & push
    let mut cfg = rig
        .backend
        .pull_cue_config(&rig.personal_vault)
        .await
        .expect("pull");
    let preview = rig
        .backend
        .preview_cue_config(
            &rig.personal_vault,
            cfg.files.clone(),
            Some(SampleCueItemInput {
                name: "SampleDb".into(),
                kind: "#Database".into(),
                fields: BTreeMap::from([
                    ("user".into(), "demo".into()),
                    ("password".into(), "demo-secret-pw".into()),
                    ("host".into(), "db.example.com".into()),
                    ("name".into(), "app".into()),
                ]),
            }),
        )
        .await
        .expect("preview");
    assert!(preview.valid, "errors: {:?}", preview.errors);
    let sample_val = preview.evaluated_items.get("SampleDb").expect("SampleDb");
    let sample_url = sample_val.get("url").and_then(|v| v.as_str()).unwrap();
    assert!(sample_url.contains("db.example.com") && !sample_url.contains("demo-secret-pw"));

    cfg.files.insert(
        "custom.cue".into(),
        "package vault\n\n#CustomToken: {\n\ttoken: string & !=\"\"\n}\n".into(),
    );
    let pushed = rig
        .backend
        .push_cue_config(&rig.personal_vault, cfg.files, Some(cfg.remote_version))
        .await
        .expect("push");
    assert!(pushed.remote_version > 1);
}

#[tokio::test]
async fn device_vouch_tree_cascade_revoke_qr_pairing_team_and_emergency_kit() {
    let rig = build_rig().await;
    rig.backend
        .unlock(
            UnlockInput::Passphrase {
                passphrase: "desktop-passphrase".into(),
            },
            None,
            None,
        )
        .await
        .expect("unlock");

    // Verify vouch tree cascade prediction
    let tree = rig.backend.get_device_tree().await.expect("tree");
    let node_b = tree
        .nodes
        .iter()
        .find(|n| n.device_id == rig.device_b_id)
        .expect("node B");
    assert!(node_b.cascade_revoke_ids.contains(&rig.device_c_id));

    // QR Pairing Sponsor + Joiner over shared MemoryNetwork mailbox
    let sponsor = rig
        .backend
        .start_pairing_sponsor(None, None)
        .await
        .expect("sponsor");
    assert!(
        sponsor
            .qr_svg
            .as_deref()
            .is_some_and(|s| s.contains("<svg"))
    );
    let ticket = sponsor.ticket.clone().expect("ticket");

    let joiner = rig
        .backend
        .start_pairing_joiner("Paired Laptop".into(), "full", Some(ticket))
        .await
        .expect("joiner");

    // Poll until both reach AwaitingApproval
    let mut sp_sas = None;
    let mut jn_sas = None;
    for _ in 0..100 {
        let s = rig
            .backend
            .pairing_status(&sponsor.session_id)
            .await
            .unwrap();
        let j = rig
            .backend
            .pairing_status(&joiner.session_id)
            .await
            .unwrap();
        if s.state == "AwaitingApproval" && j.state == "AwaitingApproval" {
            sp_sas = s.sas_code;
            jn_sas = j.sas_code;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(sp_sas.is_some());
    assert_eq!(sp_sas, jn_sas);

    rig.backend
        .respond_pairing(&sponsor.session_id, true)
        .await
        .expect("approve sponsor");
    rig.backend
        .respond_pairing(&joiner.session_id, true)
        .await
        .expect("approve joiner");

    let mut enrolled = false;
    for _ in 0..100 {
        let s = rig
            .backend
            .pairing_status(&sponsor.session_id)
            .await
            .unwrap();
        let j = rig
            .backend
            .pairing_status(&joiner.session_id)
            .await
            .unwrap();
        if s.state == "Done" && j.state == "Done" {
            enrolled = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(enrolled, "pairing did not complete");

    // Revoke Device B -> cascade revokes Device C too
    let rotated = rig
        .backend
        .revoke_device(
            &rig.device_b_id,
            Some(RootAuthInput::RecoveryKit {
                kit: rig.personal_kit.display().to_string(),
            }),
        )
        .await
        .expect("revoke B");
    assert_ne!(rotated, Vec::<String>::new());

    let after_tree = rig.backend.get_device_tree().await.expect("tree after");
    assert!(after_tree.revoked_ids.contains(&rig.device_b_id));
    assert!(after_tree.revoked_ids.contains(&rig.device_c_id));

    // Team sharing + TTL grants
    let bob_did = "did:plc:bobmember0001";
    let bob_acct = AccountKeys::generate();
    let bob_client = rig.net.client(bob_did, "bob.test");
    bob_client
        .publish_root(&sign_root(bob_did, &bob_acct, 100))
        .await
        .unwrap();
    let shared_vault = rig
        .backend
        .create_vault("Engineering", false)
        .await
        .expect("create shared");
    let check = rig
        .backend
        .check_account("bob.test")
        .await
        .expect("check bob");
    assert!(!check.confirmed);
    rig.backend
        .confirm_account(&check.did, &check.fingerprint)
        .await
        .expect("confirm bob");
    let invite_link = rig
        .backend
        .share_vault(&shared_vault.vault, &check.did, "writer", Some(3600))
        .await
        .expect("share");
    assert!(invite_link.starts_with("dern://join/"));
    let members = rig
        .backend
        .list_members(&shared_vault.vault)
        .await
        .expect("members");
    assert!(
        members
            .iter()
            .any(|m| m.did == bob_did && m.role == "writer" && m.expires_at.is_some())
    );
    let new_epoch = rig
        .backend
        .unshare_vault(&shared_vault.vault, bob_did)
        .await
        .expect("unshare");
    assert!(new_epoch >= 2);

    // Emergency Kit PDF export (never sends SecretKey over IPC)
    let pdf_path = rig.tmp.path().join("emergency-kit.pdf");
    let kit_summary = rig
        .backend
        .export_emergency_kit_pdf(Some("alice.test".into()), Some(pdf_path.clone()), None)
        .await
        .expect("export pdf");
    let pdf_bytes = std::fs::read(&pdf_path).unwrap();
    assert!(pdf_bytes.starts_with(b"%PDF-1.4"));
    assert_eq!(kit_summary.size_bytes, pdf_bytes.len());
    let verified_acct = cert::VerifiedAccount::verify(
        &rig.personal_did,
        &rig.net
            .client(&rig.personal_did, "alice.test")
            .account_records(&rig.personal_did)
            .await
            .unwrap(),
        None,
        &BTreeSet::default(),
    )
    .unwrap();
    let expected_fp =
        TrustAnchor::for_root(&rig.personal_did, verified_acct.root.as_slice()).fingerprint;
    assert_eq!(kit_summary.root_fingerprint, expected_fp);
    let _ = rig.personal_acct;
}

#[tokio::test]
async fn authorization_host_handles_nmh_sas_passkey_and_ssh() {
    let rig = build_rig().await;
    let approvals = rig.backend.approvals();

    // Enqueue NMH pairing via ApprovalHandler trait
    let handler: Arc<dyn ApprovalHandler> = approvals.clone();
    let fut = tokio::spawn(async move {
        handler
            .approve(
                ActionKind::NmhPairing,
                "Pair Chrome Extension",
                Some("chrome-extension://abcdefghijklmnopabcdefghijklmnop/"),
                None,
                Some("sess-1"),
                Some("654321"),
            )
            .await
            .unwrap()
    });

    // Wait for prompt to enter queue
    let mut prompt_id = None;
    for _ in 0..20 {
        let list = rig.backend.list_approvals();
        if let Some(req) = list.iter().find(|r| r.kind == ApprovalKindDto::NmhPairing) {
            prompt_id = Some(req.id.clone());
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let id = prompt_id.expect("nmh prompt");

    // Wrong 6-digit SAS must fail
    assert!(
        rig.backend
            .resolve_approval(&id, true, Some("000000"))
            .await
            .is_err()
    );

    // Matching 6-digit SAS succeeds and wakes handler
    let resolved = rig
        .backend
        .resolve_approval(&id, true, Some("654321"))
        .await
        .expect("resolve");
    assert_eq!(resolved.status, "approved");
    assert!(fut.await.unwrap());

    // Passkey UV=1 and SSH sign prompts
    let pk_req = rig.backend.enqueue_passkey_prompt(
        true,
        "github.com".into(),
        "https://github.com".into(),
        "alice".into(),
        None,
        None,
    );
    assert!(pk_req.uv_required);
    let ssh_req = rig.backend.enqueue_host_prompt(
        ApprovalKindDto::SshSign,
        "Sign git commit".into(),
        Some("ssh-keygen".into()),
        Some(1234),
        Some("SHA256:test".into()),
        Some("git".into()),
    );
    assert_eq!(ssh_req.ssh_namespace.as_deref(), Some("git"));
    rig.backend
        .resolve_approval(&ssh_req.id, false, None)
        .await
        .expect("deny ssh");
    assert_eq!(
        rig.backend
            .list_approvals()
            .into_iter()
            .find(|r| r.id == ssh_req.id)
            .unwrap()
            .status,
        "denied"
    );
}
