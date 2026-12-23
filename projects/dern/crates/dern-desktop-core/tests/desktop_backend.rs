//! Integration tests for `dern-desktop-core` exercising real
//! post-quantum cryptography (`dern-core`), CUE evaluation (`dern-cue`),
//! pairing (`dern-pairing`), concealed clipboard & auto-lock (`dern-agent`),
//! and strict `WebView` IPC security invariants.

#![allow(clippy::too_many_lines)]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STD;
use dern_agent::{
    ActionKind, ApprovalHandler, ClipboardBackend, ClockSource, LockReason, LockTrigger,
    MockClipboardBackend, NoopLockWatcher, OsLockWatcher,
};
use dern_core::cert::{AccountRecords, certify_device, sign_root, vouch_for_device};
use dern_core::device::{DeviceEvent, DeviceState};
use dern_core::encoding::Bytes;
use dern_core::engine::{Engine, RichItemInput};
use dern_core::fsm::StateMachine as _;
use dern_core::item::{
    CustomField, CustomFieldKind, CustomSection, ItemType, UrlBinding, UrlMatchMode,
};
use dern_core::keys::{AccountKeys, DeviceKeys, DeviceKind, LocalIdentity};
use dern_core::passkey::{PasskeyCreateRequest, create_credential, export_cxf};
use dern_core::ports::memory::{MemoryClient, MemoryNetwork, MemoryTrust};
use dern_core::ports::{SpacePolicy, SystemClock};
use dern_cue::CueEvaluator;
use dern_cue::core_types;
use dern_desktop_core::backend::{
    AuthenticatedSignIn, DesktopBackend, DesktopFactory, EnginePort, HardwareKeyVerifier,
    InMemoryDesktopFactory, PendingSignInHandle, RootAuthInput, SampleCueItemInput,
    UnlockedSession, open_browser_url,
};
use dern_desktop_core::clipboard::DesktopClipboard;
use dern_desktop_core::commands::validate_launch_url;
use dern_desktop_core::state::{
    ApprovalKindDto, CustomFieldPosition, DesktopError, GeneratorInput, ImportConflictPolicyDto,
    ImportDestinationInput, ImportFormatDto, ImportPreviewInput, ItemDetailDto, ItemRevisionInput,
    LockReasonDto, OnboardingInitInput, OnboardingPairInput, OnboardingRecoverInput, ProtectorKind,
    PutCustomFieldInput, PutItemInput, PutSectionInput, ReauthInput, SavedFilesFolderDto,
    SignInSessionDto, UnlockInput,
};
use dern_pairing::{
    JoinerHooks, MailboxChannel, PairingTicket, SponsorHooks, drive_joiner, drive_sponsor,
};
use dern_store::{AccountProfile, KeyringContents, SessionConfig};
use dern_watchtower::hibp::{BreachChecker, BreachStatus};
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

fn clip_text(clipboard: &MockClipboardBackend) -> String {
    String::from_utf8_lossy(&clipboard.current().unwrap_or_default()).into_owned()
}

/// Stands in for `dern-ctap`: a security key that releases an account's
/// keys after a user-verified assertion, or reports no assertion.
struct FakeHardwareKey {
    keys: BTreeMap<String, AccountKeys>,
    asserts: std::sync::atomic::AtomicBool,
    prompts: std::sync::atomic::AtomicUsize,
}

impl FakeHardwareKey {
    fn new(keys: BTreeMap<String, AccountKeys>) -> Self {
        Self {
            keys,
            asserts: std::sync::atomic::AtomicBool::new(true),
            prompts: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    fn report_no_assertion(&self) {
        self.asserts
            .store(false, std::sync::atomic::Ordering::SeqCst);
    }

    fn prompts(&self) -> usize {
        self.prompts.load(std::sync::atomic::Ordering::SeqCst)
    }
}

#[async_trait::async_trait]
impl HardwareKeyVerifier for FakeHardwareKey {
    async fn verify(
        &self,
        engine: &Arc<dyn EnginePort>,
    ) -> dern_desktop_core::state::Result<AccountKeys> {
        self.prompts
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if !self.asserts.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(DesktopError::Unauthorized(
                "Hardware key verification failed".into(),
            ));
        }
        self.keys
            .get(engine.did())
            .cloned()
            .ok_or_else(|| DesktopError::Unauthorized("no key for this account".into()))
    }
}

fn passphrase_reauth() -> ReauthInput {
    ReauthInput::Passphrase {
        passphrase: "desktop-passphrase".into(),
    }
}

struct TestRig {
    tmp: tempfile::TempDir,
    net: MemoryNetwork,
    clock: Arc<ManualClock>,
    clip_backend: Arc<MockClipboardBackend>,
    backend: DesktopBackend,
    personal_did: String,
    work_did: String,
    personal_vault: String,
    personal_acct: AccountKeys,
    device_b_id: String,
    device_c_id: String,
    hardware_key: Arc<FakeHardwareKey>,
}

async fn setup_account(
    net: &MemoryNetwork,
    did: &str,
    handle: &str,
    device_name: &str,
) -> (
    AccountKeys,
    DeviceKeys,
    Engine<MemoryClient, MemoryTrust, SystemClock>,
    String,
) {
    let client = net.client(did, handle);
    let trust = MemoryTrust::default();
    let acct = AccountKeys::generate();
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
    net.publish_identity(
        did,
        &AccountRecords {
            root: Some(root),
            devices: vec![cert],
            ..AccountRecords::default()
        },
        &dev,
    );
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
    (acct, dev, engine, personal.as_str().to_owned())
}

async fn build_rig() -> TestRig {
    build_rig_with(|factory| factory).await
}

/// The rig, with its factory wrapped by `wrap`.
async fn build_rig_with(
    wrap: impl FnOnce(Arc<dyn DesktopFactory>) -> Arc<dyn DesktopFactory>,
) -> TestRig {
    let tmp = tempfile::tempdir().expect("tempdir");
    let net = MemoryNetwork::new();

    let personal_did = "did:plc:alicepersonal01".to_owned();
    let work_did = "did:plc:alicework0002".to_owned();

    let (p_acct, p_dev, p_eng, p_vault) =
        setup_account(&net, &personal_did, "alice.test", "MacBook Pro").await;
    let (w_acct, _w_dev, w_eng, w_vault) =
        setup_account(&net, &work_did, "alice.work", "MacBook Pro").await;

    // Build vouch chain: MacBook Pro (root-signed) -> Device B -> Device C
    let dev_b = DeviceKeys::generate();
    let dev_c = DeviceKeys::generate();
    let p_root_vk = p_acct.root().verifying_key();
    let cert_b = vouch_for_device(
        &personal_did,
        &p_root_vk,
        &p_dev,
        &dev_b.public(),
        "Pixel Phone",
        DeviceKind::Full,
        101,
    )
    .expect("vouch B");
    let cert_c = vouch_for_device(
        &personal_did,
        &p_root_vk,
        &dev_b,
        &dev_c.public(),
        "CI Runner",
        DeviceKind::Machine,
        102,
    )
    .expect("vouch C");
    let mut p_records = net.identity_commit(&personal_did).records;
    p_records.devices.extend([cert_b, cert_c]);
    net.publish_identity(&personal_did, &p_records, &p_dev);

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

    let mut acct_keys = BTreeMap::new();
    acct_keys.insert(personal_did.clone(), p_acct.clone());
    acct_keys.insert(work_did.clone(), w_acct);

    let hardware_key = Arc::new(FakeHardwareKey::new(acct_keys.clone()));
    let factory = wrap(Arc::new(InMemoryDesktopFactory::new(
        "desktop-passphrase",
        contents,
        engines,
        acct_keys,
    )));

    let clock = Arc::new(ManualClock::new());
    let clip_backend = Arc::new(MockClipboardBackend::new());
    let clipboard = Arc::new(DesktopClipboard::new(
        Arc::clone(&clip_backend) as Arc<dyn ClipboardBackend>,
        Arc::clone(&clock) as Arc<dyn ClockSource>,
    ));
    let approvals = Arc::new(dern_desktop_core::state::ApprovalCoordinator::new());

    let backend = DesktopBackend::with_components(
        tmp.path().to_path_buf(),
        factory,
        Arc::clone(&clock) as Arc<dyn ClockSource>,
        clipboard,
        approvals,
        Duration::from_secs(600),
    )
    .with_hardware_key_verifier(Arc::clone(&hardware_key) as Arc<dyn HardwareKeyVerifier>);

    TestRig {
        tmp,
        net,
        clock,
        clip_backend,
        backend,
        personal_did,
        work_did,
        personal_vault: p_vault,
        personal_acct: p_acct,
        device_b_id: dev_b.id().0,
        device_c_id: dev_c.id().0,
        hardware_key,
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

    // A derived value can carry a secret in a form no substring match
    // finds, so #Database.url is masked whole and revealed only on request.
    let db_url = proddb
        .derived_fields
        .iter()
        .find(|f| f.key == "url")
        .expect("derived url");
    assert!(db_url.secret && db_url.derived);
    assert_eq!(db_url.value, None);
    let revealed_url = rig
        .backend
        .reveal_item_field(&rig.personal_vault, &proddb.item_id, "derived", "url")
        .await
        .expect("reveal derived url");
    assert!(
        revealed_url
            .value
            .starts_with("postgres://analytics_rw:db-super-secret-password@"),
        "unexpected derived url: {:?}",
        revealed_url.value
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

    // A passkey attached to a Login lives in its "Passkey" section: no scope
    // names it, so neither reveal nor copy may hand out its private key.
    for scope in [
        "section:0:0",
        "section:1:0",
        "section:1:1",
        "section:Passkey",
    ] {
        let vault = &rig.personal_vault;
        let reveal = rig
            .backend
            .reveal_item_field(vault, &github.item_id, scope, "privateKey")
            .await;
        assert!(matches!(reveal, Err(DesktopError::NotFound(_))), "{scope}");
        let copy = rig
            .backend
            .copy_item_field(vault, &github.item_id, scope, "privateKey")
            .await;
        assert!(matches!(copy, Err(DesktopError::NotFound(_))), "{scope}");
    }
    assert!(!rig.backend.clipboard_status().active);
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
    assert_eq!(
        clip_text(&rig.clip_backend),
        "correct-horse-battery-staple-99!"
    );

    // Advance clock past idle TTL -> auto-lock + immediate clipboard wipe
    rig.clock.advance(Duration::from_secs(601));
    assert_eq!(
        rig.backend.check_auto_lock().await,
        Some(LockReasonDto::IdleTimeout)
    );
    assert_eq!(clip_text(&rig.clip_backend), "");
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
    let opened = rig
        .backend
        .get_item(&rig.personal_vault, "GitHub")
        .await
        .expect("open");
    rig.backend
        .put_item(PutItemInput {
            replaces: Some(ItemRevisionInput {
                item_id: opened.item_id.clone(),
                version: opened.version,
            }),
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

    // The backend picks the destination: a new file in Dern's private
    // downloads directory, never replacing one already there.
    let downloads = rig.tmp.path().join("downloads");
    let saved = rig
        .backend
        .download_attachment(&rig.personal_vault, "GitHub", &att.blob_id)
        .await
        .expect("download");
    assert_eq!(saved.attachment.filename, "cert.pub");
    assert_eq!(
        std::path::PathBuf::from(&saved.saved_path),
        downloads.join("cert.pub")
    );
    assert_eq!(std::fs::read(&saved.saved_path).unwrap(), payload);
    let again = rig
        .backend
        .download_attachment(&rig.personal_vault, "GitHub", &att.blob_id)
        .await
        .expect("download again");
    assert_eq!(
        std::path::PathBuf::from(&again.saved_path),
        downloads.join("cert (1).pub")
    );
    assert_eq!(std::fs::read(&saved.saved_path).unwrap(), payload);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&downloads).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        let mode = std::fs::metadata(&saved.saved_path)
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    assert_eq!(
        serde_json::from_str::<SavedFilesFolderDto>("\"downloads\"").unwrap(),
        SavedFilesFolderDto::Downloads
    );
    // The UI's "Show in folder" button opens the folder the backend named,
    // which is where the attachment was saved.
    assert_eq!(
        rig.backend
            .saved_files_folder(SavedFilesFolderDto::Downloads)
            .expect("downloads folder"),
        downloads
    );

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

#[test]
fn windows_protector_is_named_for_dpapi_not_windows_hello() {
    // DPAPI asks for no Windows Hello or presence check, so the protector the
    // UI shows must not claim one. Older UIs sent `windowsHello`.
    assert_eq!(
        serde_json::to_value(ProtectorKind::WindowsDpapi).unwrap(),
        serde_json::json!("windowsDpapi")
    );
    assert_eq!(
        serde_json::from_value::<ProtectorKind>(serde_json::json!("windowsHello")).unwrap(),
        ProtectorKind::WindowsDpapi
    );
}

/// A new device that accepts the code it is shown and reports it.
struct NewDevice {
    code: Mutex<Option<tokio::sync::oneshot::Sender<String>>>,
}

#[async_trait::async_trait]
impl JoinerHooks for NewDevice {
    async fn approve(&self, sas: &str) -> bool {
        if let Some(code) = self.code.lock().expect("lock").take() {
            let _ = code.send(sas.to_owned());
        }
        true
    }

    async fn store_identity(
        &self,
        _identity: &LocalIdentity,
        _root: &dern_core::records::RootRecord,
    ) -> dern_core::Result<()> {
        Ok(())
    }
}

/// Joins a new device to the rig's personal account with `ticket`. Returns
/// the code it shows and the running task.
async fn join_new_device(
    rig: &TestRig,
    ticket: &str,
) -> (
    tokio::sync::oneshot::Receiver<String>,
    tokio::task::JoinHandle<dern_core::Result<LocalIdentity>>,
) {
    let secret = PairingTicket::decode(ticket).expect("ticket").secret;
    let machine = dern_core::pairing::Joiner::new(dern_core::pairing::JoinerContext {
        secret: secret.clone(),
        expected_did: rig.personal_did.clone(),
        keys: DeviceKeys::generate(),
        name: "Paired Laptop".into(),
        kind: DeviceKind::Full,
    });
    let mut channel = MailboxChannel::open_shared(
        Arc::new(rig.net.client(&rig.personal_did, "alice.test")),
        &secret,
        dern_core::pairing::PairingRole::Joiner,
    )
    .await
    .expect("joiner channel");
    let (code, shown) = tokio::sync::oneshot::channel();
    let hooks = NewDevice {
        code: Mutex::new(Some(code)),
    };
    let task = tokio::spawn(async move { drive_joiner(machine, &mut channel, &hooks).await });
    (shown, task)
}

#[tokio::test]
async fn sponsor_pairing_cannot_be_approved_after_lock() {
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

    let sponsor = rig
        .backend
        .start_pairing_sponsor(None, None, Some(passphrase_reauth()))
        .await
        .expect("sponsor");
    let (_code, joiner) = join_new_device(&rig, &sponsor.ticket.clone().expect("ticket")).await;

    let mut awaiting = false;
    for _ in 0..100 {
        let s = rig
            .backend
            .pairing_status(&sponsor.session_id)
            .await
            .unwrap();
        if s.state == "AwaitingApproval" {
            awaiting = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(awaiting, "sponsor never reached AwaitingApproval");

    // The session locks while the sponsor prompt is still open.
    rig.backend
        .lock_now(LockReasonDto::Manual)
        .await
        .expect("lock");
    assert!(matches!(
        rig.backend.respond_pairing(&sponsor.session_id, true).await,
        Err(DesktopError::Locked)
    ));
    tokio::time::sleep(Duration::from_millis(300)).await;
    let s = rig
        .backend
        .pairing_status(&sponsor.session_id)
        .await
        .unwrap();
    assert_ne!(s.state, "Done", "a locked sponsor must not enrol a device");

    // Denying stays possible while locked.
    rig.backend
        .respond_pairing(&sponsor.session_id, false)
        .await
        .expect("deny while locked");
    joiner.abort();
}

#[tokio::test]
async fn device_vouch_tree_cascade_revoke_qr_pairing_team() {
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
        .start_pairing_sponsor(None, None, Some(passphrase_reauth()))
        .await
        .expect("sponsor");
    let qr = sponsor.qr.as_ref().expect("ticket QR code");
    assert!(qr.width >= 21);
    assert_eq!(qr.modules.len(), qr.width * qr.width);
    // Every QR code has a dark finder pattern corner at the top left.
    assert!(qr.is_dark(0, 0));
    let ticket = sponsor.ticket.clone().expect("ticket");

    let (code, joiner) = join_new_device(&rig, &ticket).await;

    // Both sides show the same code.
    let mut sponsor_code = None;
    for _ in 0..100 {
        let status = rig
            .backend
            .pairing_status(&sponsor.session_id)
            .await
            .unwrap();
        if status.state == "AwaitingApproval" {
            sponsor_code = status.sas_code;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(sponsor_code, Some(code.await.expect("code")));

    rig.backend
        .respond_pairing(&sponsor.session_id, true)
        .await
        .expect("approve sponsor");
    let paired = joiner.await.expect("join").expect("enrolled");
    let mut enrolled = None;
    for _ in 0..100 {
        let status = rig
            .backend
            .pairing_status(&sponsor.session_id)
            .await
            .unwrap();
        if status.state == "Done" {
            enrolled = status.peer_device_id;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(enrolled, Some(paired.device.id().0));

    // Revoke Device B -> cascade revokes Device C too
    let rotated = rig
        .backend
        .revoke_device(&rig.device_b_id, Some(RootAuthInput::Passkey))
        .await
        .expect("revoke B");
    assert_ne!(rotated, Vec::<String>::new());

    let after_tree = rig.backend.get_device_tree().await.expect("tree after");
    assert!(after_tree.revoked_ids.contains(&rig.device_b_id));
    assert!(after_tree.revoked_ids.contains(&rig.device_c_id));

    // Team sharing + TTL grants
    let bob_did = "did:plc:bobmember0001";
    let bob_acct = AccountKeys::generate();
    publish_teammate(&rig, bob_did, &bob_acct);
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
        .confirm_account(&check.did, &check.fingerprint, passphrase_reauth())
        .await
        .expect("confirm bob");
    let invite_link = rig
        .backend
        .share_vault(&shared_vault.vault, &check.did, "writer", Some(3600), None)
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

    let _ = rig.personal_acct;
}

#[tokio::test]
async fn authorization_host_handles_nmh_sas_passkey_and_ssh() {
    let rig = build_rig().await;
    unlock_rig(&rig.backend).await;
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

    // Without the browser's code, or with a wrong one, nothing is paired.
    for code in [None, Some(""), Some(" ")] {
        assert!(rig.backend.resolve_approval(&id, true, code).await.is_err());
    }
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

struct MockBreachChecker;

#[async_trait::async_trait]
impl BreachChecker for MockBreachChecker {
    async fn check_password(&self, password: &str) -> BreachStatus {
        if password == "P@ssw0rd!" {
            BreachStatus::Breached { count: 17 }
        } else {
            BreachStatus::Clean
        }
    }
}

#[tokio::test]
async fn watchtower_audit_hibp_offline_fallback_dismissals_and_zero_secret_leakage() {
    let mut rig = build_rig().await;
    rig.backend = rig.backend.with_breach_checker(Arc::new(MockBreachChecker));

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

    // Seed items with weak/breached password, HTTP URL, missing 2FA, and reused password.
    rig.backend
        .put_item(PutItemInput {
            replaces: None,
            vault: rig.personal_vault.clone(),
            name: "Legacy Cloudflare".into(),
            kind: "#Login".into(),
            fields: BTreeMap::from([
                ("username".into(), "legacy@test.org".into()),
                ("password".into(), "P@ssw0rd!".into()),
                ("url".into(), "http://dash.cloudflare.com/login".into()),
            ]),
            notes: None,
            tags: vec![],
            favorite: false,
            archived: false,
            urls: vec![UrlBinding {
                url: "http://dash.cloudflare.com/login".into(),
                mode: UrlMatchMode::Domain,
                label: None,
            }],
            sections: vec![],
        })
        .await
        .expect("put Legacy Cloudflare");

    for suffix in ["Alpha", "Beta"] {
        rig.backend
            .put_item(PutItemInput {
                replaces: None,
                vault: rig.personal_vault.clone(),
                name: format!("Reused Login {suffix}"),
                kind: "#Login".into(),
                fields: BTreeMap::from([
                    ("username".into(), format!("user-{suffix}@example.com")),
                    ("password".into(), "ReusedUnique#2025!99".into()),
                    ("url".into(), "https://example.org".into()),
                ]),
                notes: None,
                tags: vec![],
                favorite: false,
                archived: false,
                urls: vec![UrlBinding {
                    url: "https://example.org".into(),
                    mode: UrlMatchMode::Domain,
                    label: None,
                }],
                sections: vec![],
            })
            .await
            .expect("put Reused Login");
    }

    // 1) Offline local audit (no HIBP requests)
    let offline = rig
        .backend
        .run_watchtower(false, false)
        .await
        .expect("offline watchtower");
    assert!(offline.summary.hibp_unavailable);
    assert!(offline.summary.weak_passwords >= 1);
    assert!(offline.summary.reused_passwords >= 2);
    assert!(offline.summary.insecure_urls >= 1);
    assert!(offline.summary.missing_two_factor >= 1);
    assert!(offline.summary.overall_score < 100);

    // Zero secrets leak across WatchtowerReportDto JSON
    let offline_json = serde_json::to_string(&offline).unwrap();
    for secret in [
        "P@ssw0rd!",
        "ReusedUnique#2025!99",
        "correct-horse-battery-staple-99!",
        "db-super-secret-password",
    ] {
        assert!(
            !offline_json.contains(secret),
            "Watchtower report leaked secret {secret:?}"
        );
    }

    // 2) Opt-in HIBP k-Anonymity check
    let online = rig
        .backend
        .run_watchtower(true, false)
        .await
        .expect("online watchtower");
    assert!(!online.summary.hibp_unavailable);
    assert_eq!(online.summary.breached_passwords, 1);
    let breached = online
        .findings
        .iter()
        .find(|f| f.category == "breachedPassword")
        .expect("breached finding");
    assert_eq!(breached.breach_count, Some(17));
    assert!(breached.masked_hint.is_some());
    assert!(
        !serde_json::to_string(&online)
            .unwrap()
            .contains("P@ssw0rd!")
    );

    // 3) Dismiss and restore alert in encrypted AccountIndex (dern.index)
    let target_id = breached.dismissal_id.clone();
    rig.backend
        .dismiss_watchtower_alert(&target_id, true)
        .await
        .expect("dismiss");
    let after_dismiss = rig
        .backend
        .run_watchtower(true, false)
        .await
        .expect("after dismiss");
    assert_eq!(after_dismiss.summary.dismissed_count, 1);
    assert!(
        after_dismiss
            .dismissed_findings
            .iter()
            .any(|f| f.dismissal_id == target_id)
    );
    assert!(
        !after_dismiss
            .findings
            .iter()
            .any(|f| f.dismissal_id == target_id)
    );

    rig.backend
        .dismiss_watchtower_alert(&target_id, false)
        .await
        .expect("restore dismissal");
    let after_restore = rig
        .backend
        .run_watchtower(true, false)
        .await
        .expect("after restore");
    assert_eq!(after_restore.summary.dismissed_count, 0);
    assert!(
        after_restore
            .findings
            .iter()
            .any(|f| f.dismissal_id == target_id)
    );
}

#[tokio::test]
async fn unified_generator_and_encrypted_30d_history_never_dumps_secrets_eagerly() {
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

    let pw = rig
        .backend
        .generate_secret(
            GeneratorInput::Password {
                length: 20,
                uppercase: true,
                lowercase: true,
                digits: true,
                symbols: true,
                exclude_ambiguous: true,
                custom_charset: None,
            },
            Some("github.com".into()),
            true,
        )
        .await
        .expect("gen pw");
    assert_eq!(pw.value.chars().count(), 20);
    assert!(!pw.value.chars().any(|c| "0O1lI".contains(c)));
    assert_eq!(pw.strength.level, "strong");
    assert!(pw.history_id.is_some());

    let phrase = rig
        .backend
        .generate_secret(
            GeneratorInput::Passphrase {
                words: 6,
                separator: "-".into(),
                case_style: "title".into(),
                include_number: true,
                include_symbol: true,
            },
            Some("proton.me".into()),
            true,
        )
        .await
        .expect("gen phrase");
    assert_eq!(phrase.value.split('-').count(), 6);
    assert!(phrase.value.chars().any(|c| c.is_ascii_digit()));

    let pin = rig
        .backend
        .generate_secret(
            GeneratorInput::Pin {
                length: 6,
                avoid_trivial: true,
            },
            None,
            true,
        )
        .await
        .expect("gen pin");
    assert_eq!(pin.value.len(), 6);
    assert!(pin.value.bytes().all(|b| b.is_ascii_digit()));

    let token = rig
        .backend
        .generate_secret(
            GeneratorInput::ApiToken {
                format: "hex".into(),
                byte_len: 24,
                prefix: Some("dern_".into()),
            },
            Some("api.dern.test".into()),
            true,
        )
        .await
        .expect("gen token");
    assert!(token.value.starts_with("dern_"));
    assert_eq!(token.value.len(), 5 + 48);

    let ssh = rig
        .backend
        .generate_secret(
            GeneratorInput::SshKey {
                comment: "alice@desktop".into(),
                algorithm: None,
            },
            Some("bastion".into()),
            true,
        )
        .await
        .expect("gen ssh");
    assert!(
        ssh.public_value
            .as_deref()
            .unwrap()
            .starts_with("ssh-ed25519 ")
    );
    assert!(ssh.fingerprint.as_deref().unwrap().starts_with("SHA256:"));
    assert!(ssh.value.starts_with("-----BEGIN OPENSSH PRIVATE KEY-----"));

    let ssh_explicit = rig
        .backend
        .generate_secret(
            GeneratorInput::SshKey {
                comment: "alice@explicit".into(),
                algorithm: Some("ssh-ed25519".into()),
            },
            None,
            false,
        )
        .await
        .expect("gen explicit ssh-ed25519");
    assert!(
        ssh_explicit
            .public_value
            .as_deref()
            .unwrap()
            .starts_with("ssh-ed25519 ")
    );

    let ssh_rsa_err = rig
        .backend
        .generate_secret(
            GeneratorInput::SshKey {
                comment: "legacy".into(),
                algorithm: Some("ssh-rsa".into()),
            },
            None,
            false,
        )
        .await
        .expect_err("rsa ssh must be deferred");
    let rsa_msg = ssh_rsa_err.to_string();
    assert!(
        rsa_msg.contains("no-rsa") && rsa_msg.contains("ssh-mldsa44-ed25519"),
        "unexpected RSA deferral message: {rsa_msg}"
    );

    let ssh_pqc_err = rig
        .backend
        .generate_secret(
            GeneratorInput::SshKey {
                comment: "pq".into(),
                algorithm: Some("ssh-mldsa44-ed25519".into()),
            },
            None,
            false,
        )
        .await
        .expect_err("ssh-mldsa44-ed25519 generation not yet available");
    assert!(
        ssh_pqc_err.to_string().contains("ssh-mldsa44-ed25519"),
        "unexpected PQC SSH message: {ssh_pqc_err}"
    );

    let ssh_schema = rig
        .backend
        .list_core_types()
        .into_iter()
        .find(|t| t.kind == "#SshKey")
        .expect("#SshKey schema");
    assert!(
        ssh_schema
            .fields
            .iter()
            .find(|f| f.key == "publicKey")
            .and_then(|f| f.hint.as_deref())
            .is_some_and(|h| h.contains("ssh-mldsa44-ed25519"))
    );

    let weak_strength = rig.backend.measure_secret_strength("qwerty1234".into());
    assert_eq!(weak_strength.level, "weak");

    // Encrypted 30-day history summary MUST mask all secret values and never dump plaintext eagerly
    let history = rig
        .backend
        .list_generator_history(None)
        .await
        .expect("list history");
    assert_eq!(history.len(), 5);
    let history_json = serde_json::to_string(&history).unwrap();
    for secret in [
        &pw.value,
        &phrase.value,
        &pin.value,
        &token.value,
        &ssh.value,
    ] {
        assert!(
            !history_json.contains(secret.as_str()),
            "list_generator_history leaked secret into IPC JSON"
        );
    }
    assert!(history.iter().all(|h| h.masked_preview == "••••••••••••"));

    // Explicit per-entry reveal + direct concealed clipboard copy
    let pw_id = pw.history_id.as_ref().unwrap();
    let revealed = rig
        .backend
        .reveal_generator_history_entry(pw_id)
        .await
        .expect("reveal history entry");
    assert_eq!(revealed.value, pw.value);

    rig.backend
        .copy_generator_history_entry(pw_id)
        .await
        .expect("copy history entry");
    assert_eq!(clip_text(&rig.clip_backend), pw.value);

    rig.backend
        .clear_generator_history()
        .await
        .expect("clear history");
    let after_clear = rig
        .backend
        .list_generator_history(None)
        .await
        .expect("empty history");
    assert_eq!(after_clear.len(), 0);
}

#[tokio::test]
async fn importer_dry_run_preview_conflict_policies_and_encrypted_dern_backup() {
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

    // 1) Bitwarden JSON dry-run preview (includes duplicate "GitHub" conflict + new item)
    let bw_json = serde_json::json!({
        "encrypted": false,
        "folders": [],
        "collections": [],
        "items": [
            {
                "type": 1,
                "name": "GitHub",
                "login": {
                    "username": "alice@rawkode.academy",
                    "password": "imported-bw-conflict-secret",
                    "uris": [{ "uri": "https://enterprise.github.com" }]
                }
            },
            {
                "type": 1,
                "name": "Fastmail",
                "login": {
                    "username": "alice@fastmail.com",
                    "password": "imported-fastmail-secret",
                    "uris": [{ "uri": "https://app.fastmail.com" }]
                }
            }
        ]
    })
    .to_string();

    let bw_preview = rig
        .backend
        .preview_import(ImportPreviewInput {
            format: ImportFormatDto::BitwardenJson,
            data_b64: Some(BASE64_STD.encode(bw_json.as_bytes())),
            password: None,
            keyfile_b64: None,
            vault_name: None,
            item_name: None,
            smart_split: None,
            destinations: vec![],
        })
        .await
        .expect("preview bitwarden");
    assert_eq!(bw_preview.total_items, 2);
    assert_eq!(bw_preview.conflicts.len(), 1);
    assert_eq!(bw_preview.conflicts[0].imported_name, "GitHub");

    // Zero secrets leak inside ImportPreviewDto!
    let preview_json = serde_json::to_string(&bw_preview).unwrap();
    assert!(!preview_json.contains("imported-bw-conflict-secret"));
    assert!(!preview_json.contains("imported-fastmail-secret"));

    // Commit using Rename policy so existing GitHub is untouched and duplicate becomes "GitHub (imported)"
    let commit = rig
        .backend
        .commit_import(
            &bw_preview.preview_id,
            ImportConflictPolicyDto::Rename,
            vec![],
            true,
            false,
        )
        .await
        .expect("commit bitwarden");
    assert_eq!(commit.written_items, 2);

    let listed = rig
        .backend
        .list_items(Some(&rig.personal_vault), false, false)
        .await
        .expect("list after import");
    assert!(listed.iter().any(|i| i.name == "Fastmail"));
    assert!(listed.iter().any(|i| i.name == "GitHub (imported)"));

    // 2) .env smart-split preview + cancel + lock wipe
    let dotenv = "DATABASE_URL=postgres://svc:env-db-pass@db.env.test:5432/prod\nSTRIPE_API_KEY=sk_live_env_999\nPORT=8080\n";
    let env_preview = rig
        .backend
        .preview_import(ImportPreviewInput {
            format: ImportFormatDto::DotEnv,
            data_b64: Some(BASE64_STD.encode(dotenv.as_bytes())),
            password: None,
            keyfile_b64: None,
            vault_name: Some("Personal".into()),
            item_name: Some("app-env".into()),
            smart_split: Some(true),
            destinations: vec![],
        })
        .await
        .expect("preview dotenv");
    assert_eq!(env_preview.total_items, 3);
    assert!(
        !serde_json::to_string(&env_preview)
            .unwrap()
            .contains("sk_live_env_999")
    );
    rig.backend
        .cancel_import(&env_preview.preview_id)
        .await
        .expect("cancel preview");
    let missing_commit = rig
        .backend
        .commit_import(
            &env_preview.preview_id,
            ImportConflictPolicyDto::Merge,
            vec![],
            true,
            false,
        )
        .await;
    assert!(matches!(missing_commit, Err(DesktopError::NotFound(_))));

    // 3) FIDO CXF passkey batch preview & commit + Chrome CSV
    let created_pk = create_credential(
        &PasskeyCreateRequest::new(
            "cloudflare.com",
            "https://dash.cloudflare.com",
            Bytes(vec![0x44; 32]),
            "alice@rawkode.academy",
            Bytes(vec![0x55; 16]),
        ),
        1_700_000_000,
    )
    .unwrap();
    let cxf_json = export_cxf(std::slice::from_ref(&created_pk.credential), 1_700_000_000).unwrap();
    let cxf_preview = rig
        .backend
        .preview_import(ImportPreviewInput {
            format: ImportFormatDto::FidoCxf,
            data_b64: Some(BASE64_STD.encode(cxf_json.as_bytes())),
            password: None,
            keyfile_b64: None,
            vault_name: Some("Personal".into()),
            item_name: None,
            smart_split: None,
            destinations: vec![],
        })
        .await
        .expect("preview cxf");
    assert_eq!(cxf_preview.total_passkeys, 1);
    let cxf_commit = rig
        .backend
        .commit_import(
            &cxf_preview.preview_id,
            ImportConflictPolicyDto::Merge,
            vec![],
            true,
            false,
        )
        .await
        .expect("commit cxf");
    assert_eq!(cxf_commit.imported_passkeys, 1);

    // 4) Staged preview is automatically wiped on lock_now
    let chrome_csv = "name,url,username,password\nLinear,https://linear.app,alice@linear.app,linear-csv-secret\n";
    let csv_preview = rig
        .backend
        .preview_import(ImportPreviewInput {
            format: ImportFormatDto::ChromeCsv,
            data_b64: Some(BASE64_STD.encode(chrome_csv.as_bytes())),
            password: None,
            keyfile_b64: None,
            vault_name: None,
            item_name: None,
            smart_split: None,
            destinations: vec![],
        })
        .await
        .expect("preview chrome csv");
    rig.backend
        .lock_now(LockReasonDto::Manual)
        .await
        .expect("lock");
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
    let wiped = rig
        .backend
        .commit_import(
            &csv_preview.preview_id,
            ImportConflictPolicyDto::Merge,
            vec![],
            true,
            false,
        )
        .await;
    assert!(matches!(wiped, Err(DesktopError::NotFound(_))));

    // 5) Encrypted .dern-backup export, header inspect, wrong password rejection, and restore
    let exported = rig
        .backend
        .export_dern_backup(passphrase_reauth(), "BackupPassphrase!99".into())
        .await
        .expect("export backup");
    assert_eq!(exported.did, rig.personal_did);
    assert!(exported.item_count >= 5);
    // The archive stays on disk in Dern's private backups directory; the
    // summary that crosses IPC carries no archive bytes.
    let backup_path = std::path::PathBuf::from(&exported.saved_path);
    assert_eq!(
        backup_path.parent(),
        Some(rig.tmp.path().join("backups").as_path())
    );
    assert_eq!(
        std::fs::metadata(&backup_path).unwrap().len(),
        exported.size_bytes as u64
    );
    let summary_json = serde_json::to_value(&exported).unwrap();
    assert!(summary_json.get("dataB64").is_none());
    assert_eq!(
        Some(
            rig.backend
                .saved_files_folder(SavedFilesFolderDto::Backups)
                .expect("backups folder")
                .as_path()
        ),
        backup_path.parent()
    );
    let backup_b64 = BASE64_STD.encode(std::fs::read(&backup_path).unwrap());

    // The WebView cannot make the backend read a local file by naming its
    // path: there is no path parameter, and a stray `filePath` is ignored.
    let by_path: ImportPreviewInput = serde_json::from_value(serde_json::json!({
        "format": "dernBackup",
        "filePath": backup_path.to_str().unwrap(),
        "keyfilePath": backup_path.to_str().unwrap(),
        "password": "BackupPassphrase!99",
    }))
    .unwrap();
    assert!(matches!(
        rig.backend.preview_import(by_path).await,
        Err(DesktopError::InvalidInput(_))
    ));
    assert!(matches!(
        rig.backend.inspect_dern_backup(None),
        Err(DesktopError::InvalidInput(_))
    ));

    let header = rig
        .backend
        .inspect_dern_backup(Some(&backup_b64))
        .expect("inspect backup header");
    assert_eq!(header.format, "dern-backup");
    assert_eq!(header.kdf, "argon2id-v19");
    assert_eq!(header.cipher, "xchacha20-poly1305");

    assert!(
        rig.backend
            .restore_dern_backup(
                Some(&backup_b64),
                "wrong-backup-pw".into(),
                ImportConflictPolicyDto::Skip,
                true,
            )
            .await
            .is_err()
    );

    let restored = rig
        .backend
        .restore_dern_backup(
            Some(&backup_b64),
            "BackupPassphrase!99".into(),
            ImportConflictPolicyDto::Skip,
            true,
        )
        .await
        .expect("restore backup");
    assert_eq!(restored.skipped_items, exported.item_count);

    // The destination is asked for, and the user's choice is what is imported.
    assert!(bw_preview.asks_destination);
    let source = bw_preview.source_vaults[0].name.clone();
    assert_eq!(bw_preview.source_vaults[0].item_count, 2);
    assert!(
        bw_preview
            .target_vaults
            .iter()
            .any(|t| t.vault == rig.personal_vault)
    );
    let choose = |existing_vault: Option<String>| ImportPreviewInput {
        format: ImportFormatDto::BitwardenJson,
        data_b64: Some(BASE64_STD.encode(bw_json.as_bytes())),
        password: None,
        keyfile_b64: None,
        vault_name: None,
        item_name: None,
        smart_split: None,
        destinations: vec![ImportDestinationInput {
            source_vault: source.clone(),
            existing_vault,
        }],
    };
    let existing = rig
        .backend
        .preview_import(choose(Some(rig.personal_vault.clone())))
        .await
        .expect("preview into the existing vault");
    assert_ne!(existing.conflicts.len(), 0);
    rig.backend
        .cancel_import(&existing.preview_id)
        .await
        .expect("cancel");
    let fresh = rig
        .backend
        .preview_import(choose(None))
        .await
        .expect("preview into a new vault");
    assert_eq!(fresh.conflicts.len(), 0);
    let personal_items = rig
        .backend
        .list_items(Some(&rig.personal_vault), false, false)
        .await
        .expect("list")
        .len();
    let commit = rig
        .backend
        .commit_import(
            &fresh.preview_id,
            ImportConflictPolicyDto::Merge,
            vec![],
            true,
            false,
        )
        .await
        .expect("commit into a new vault");
    assert_eq!(commit.written_items, 2);
    let after = rig
        .backend
        .list_items(Some(&rig.personal_vault), false, false)
        .await
        .expect("list");
    assert_eq!(after.len(), personal_items, "Personal is untouched");
}

struct MockOnboardingFactory {
    net: MemoryNetwork,
    existing_account: bool,
    did: String,
    handle: String,
    keyring_exists: Arc<std::sync::atomic::AtomicBool>,
    test_keys: Option<AccountKeys>,
    engine: Arc<Mutex<Option<Arc<dyn EnginePort>>>>,
}

impl MockOnboardingFactory {
    fn new(net: MemoryNetwork, did: &str, handle: &str, existing_account: bool) -> Self {
        Self {
            test_keys: None,
            net,
            existing_account,
            did: did.to_owned(),
            handle: handle.to_owned(),
            keyring_exists: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            engine: Arc::new(Mutex::new(None)),
        }
    }
}

#[async_trait::async_trait]
impl DesktopFactory for MockOnboardingFactory {
    fn keyring_info(&self) -> dern_desktop_core::state::Result<(bool, Option<String>)> {
        let exists = self
            .keyring_exists
            .load(std::sync::atomic::Ordering::Acquire);
        Ok((
            exists,
            exists.then(|| "argon2id-xchacha20poly1305".to_owned()),
        ))
    }

    fn available_protectors(&self) -> Vec<ProtectorKind> {
        vec![ProtectorKind::Passphrase]
    }

    async fn unlock(
        &self,
        _input: &UnlockInput,
        _profile_did: Option<&str>,
    ) -> dern_desktop_core::state::Result<UnlockedSession> {
        Err(DesktopError::NotFound("no keyring".into()))
    }

    async fn start_oauth_sign_in(
        &self,
        handle: &str,
        _plc_url: Option<&str>,
        _pds_url: Option<&str>,
    ) -> dern_desktop_core::state::Result<PendingSignInHandle> {
        let clean = handle.trim().trim_start_matches('@').to_owned();
        if clean.is_empty() {
            return Err(DesktopError::InvalidInput("empty handle".into()));
        }
        let dto = SignInSessionDto {
            session_id: format!("signin-mock-{}", self.did),
            handle: clean.clone(),
            did: Some(self.did.clone()),
            pds: Some("https://pds.test".to_owned()),
            auth_url: Some("https://pds.test/oauth/authorize?state=mock-state".to_owned()),
            state: "awaitingCallback".to_owned(),
            account_exists: None,
            root_fingerprint: None,
            active_device_count: None,
            error: None,
        };
        let state = Arc::new(Mutex::new(dto));
        let authenticated = Arc::new(tokio::sync::Mutex::new(None));
        let (manual_tx, manual_rx) = tokio::sync::oneshot::channel::<String>();
        let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel::<()>();

        let st_clone = Arc::clone(&state);
        let auth_clone = Arc::clone(&authenticated);
        let did = self.did.clone();
        let exists = self.existing_account;
        tokio::spawn(async move {
            tokio::select! {
                res = manual_rx => {
                    if let Ok(query) = res {
                        if !query.contains("code=") {
                            let mut st = st_clone.lock().expect("lock");
                            "failed".clone_into(&mut st.state);
                            st.error = Some("missing code".into());
                            return;
                        }
                        let fp = exists.then(|| "abcd1234".to_owned());
                        let auth_ctx = AuthenticatedSignIn {
                            handle: clean.clone(),
                            did: did.clone(),
                            plc: "https://plc.test".to_owned(),
                            pds: "https://pds.test".to_owned(),
                            account_exists: exists,
                            root_fingerprint: fp.clone(),
                            active_device_count: exists.then_some(1),
                            session_config: SessionConfig {
                                pds: "https://pds.test".to_owned(),
                                identifier: clean,
                                password: String::new(),
                                plc: "https://plc.test".to_owned(),
                                oauth: None,
                            },
                            network: None,
                        };
                        *auth_clone.lock().await = Some(auth_ctx);
                        let mut st = st_clone.lock().expect("lock");
                        if st.state != "cancelled" {
                            "authenticated".clone_into(&mut st.state);
                            st.auth_url = None;
                            st.account_exists = Some(exists);
                            st.root_fingerprint = fp;
                            st.active_device_count = exists.then_some(1);
                        }
                    }
                }
                _ = cancel_rx => {
                    let mut st = st_clone.lock().expect("lock");
                    "cancelled".clone_into(&mut st.state);
                    st.auth_url = None;
                }
            }
        });

        Ok(PendingSignInHandle {
            state,
            authenticated,
            manual_tx: Arc::new(Mutex::new(Some(manual_tx))),
            cancel_tx: Arc::new(Mutex::new(Some(cancel_tx))),
            loopback_port: Some(43123),
            expected_oauth_state: Some(Zeroizing::new("mock-state".to_owned())),
        })
    }

    async fn complete_onboarding_init(
        &self,
        auth: &AuthenticatedSignIn,
        input: &OnboardingInitInput,
    ) -> dern_desktop_core::state::Result<(UnlockedSession, String)> {
        let client = self.net.client(&auth.did, &auth.handle);
        let trust = MemoryTrust::default();
        let (engine, _) =
            Engine::test_account(client, trust, SystemClock, &input.device_name).await?;
        let engine = engine.with_evaluator(Arc::new(CueEvaluator));
        let anchor = engine.trust_anchor().await?;
        let me = engine.identity().clone();
        let engine_arc: Arc<dyn EnginePort> = Arc::new(engine);
        *self.engine.lock().expect("lock") = Some(Arc::clone(&engine_arc));

        let mut contents = KeyringContents::fresh();
        let next_state = DeviceState::Fresh
            .handle(DeviceEvent::InitAccount {
                did: me.did.clone(),
                device: me.device.id(),
            })?
            .0;
        contents.add_profile(AccountProfile::new(
            auth.handle.clone(),
            me.did.clone(),
            Some(me),
            next_state,
            Some(auth.session_config.clone()),
        ))?;
        contents.switch_profile(&auth.did)?;
        self.keyring_exists
            .store(true, std::sync::atomic::Ordering::Release);

        let engines = BTreeMap::from([(auth.did.clone(), engine_arc)]);
        let session = UnlockedSession::new_in_memory(contents, engines, BTreeMap::new());
        Ok((session, anchor.to_string()))
    }

    async fn complete_onboarding_recover(
        &self,
        auth: &AuthenticatedSignIn,
        input: &OnboardingRecoverInput,
    ) -> dern_desktop_core::state::Result<(UnlockedSession, Vec<String>)> {
        let client = self.net.client(&auth.did, &auth.handle);
        let trust = MemoryTrust::default();
        let (engine, failed) = Engine::test_recover(
            client,
            trust,
            SystemClock,
            self.test_keys.as_ref().unwrap(),
            &input.device_name,
        )
        .await?;
        let me = engine.identity().clone();
        let engine_arc: Arc<dyn EnginePort> = Arc::new(engine);
        let mut contents = KeyringContents::fresh();
        let next_state = DeviceState::Fresh
            .handle(DeviceEvent::InitAccount {
                did: me.did.clone(),
                device: me.device.id(),
            })?
            .0;
        contents.add_profile(AccountProfile::new(
            auth.handle.clone(),
            me.did.clone(),
            Some(me),
            next_state,
            Some(auth.session_config.clone()),
        ))?;
        contents.switch_profile(&auth.did)?;
        self.keyring_exists
            .store(true, std::sync::atomic::Ordering::Release);
        let engines = BTreeMap::from([(auth.did.clone(), engine_arc)]);
        let failed_msgs = failed
            .into_iter()
            .map(|(v, err)| format!("{}: {err}", v.skey()))
            .collect();
        Ok((
            UnlockedSession::new_in_memory(contents, engines, BTreeMap::new()),
            failed_msgs,
        ))
    }

    async fn open_onboarding_pairing_channel(
        &self,
        auth: &AuthenticatedSignIn,
        secret: &dern_core::pairing::PairingSecret,
    ) -> dern_desktop_core::state::Result<MailboxChannel<'static>> {
        let client = Arc::new(self.net.client(&auth.did, &self.handle));
        Ok(
            MailboxChannel::open_shared(client, secret, dern_core::pairing::PairingRole::Joiner)
                .await?,
        )
    }

    async fn finish_onboarding_pairing(
        &self,
        auth: &AuthenticatedSignIn,
        _keyring_passphrase: Zeroizing<String>,
        identity: LocalIdentity,
        root: dern_core::records::RootRecord,
    ) -> dern_desktop_core::state::Result<UnlockedSession> {
        let client = self.net.client(&auth.did, &self.handle);
        let trust = MemoryTrust::default();
        trust
            .pin_root(
                &identity.did,
                &dern_core::crypto::VerifyingKey::from_bytes(&root.root_key)?,
            )
            .await?;
        let engine = Engine::new(client, trust, SystemClock, identity.clone())
            .with_evaluator(Arc::new(CueEvaluator));
        let engine_arc: Arc<dyn EnginePort> = Arc::new(engine);
        let mut contents = KeyringContents::fresh();
        let next_state = DeviceState::Fresh
            .handle(DeviceEvent::BeginPairing)?
            .0
            .handle(DeviceEvent::Paired {
                did: identity.did.clone(),
                device: identity.device.id(),
            })?
            .0;
        contents.add_profile(AccountProfile::new(
            auth.handle.clone(),
            identity.did.clone(),
            Some(identity),
            next_state,
            Some(auth.session_config.clone()),
        ))?;
        contents.switch_profile(&auth.did)?;
        self.keyring_exists
            .store(true, std::sync::atomic::Ordering::Release);
        let engines = BTreeMap::from([(auth.did.clone(), engine_arc)]);
        Ok(UnlockedSession::new_in_memory(
            contents,
            engines,
            BTreeMap::new(),
        ))
    }
}

/// Publishes an account for a teammate of the rig's personal account, with
/// one device, and lets the personal account read it.
fn publish_teammate(rig: &TestRig, did: &str, acct: &AccountKeys) {
    // Registers the handle `bob.test` for `did`.
    let _ = rig.net.client(did, "bob.test");
    let dev = DeviceKeys::generate();
    let cert = certify_device(
        did,
        acct.root(),
        &dev.public(),
        "laptop",
        DeviceKind::Full,
        100,
    )
    .expect("certify");
    rig.net.publish_identity(
        did,
        &AccountRecords {
            root: Some(sign_root(did, acct, 100)),
            devices: vec![cert],
            ..AccountRecords::default()
        },
        &dev,
    );
    rig.net
        .grant_identity_behind_owners_back(did, &rig.personal_did);
}

struct AutoApproveSponsorHooks {
    net: MemoryNetwork,
    did: String,
    signer: DeviceKeys,
}

#[async_trait::async_trait]
impl SponsorHooks for AutoApproveSponsorHooks {
    async fn approve(&self, _device: &dern_core::pairing::PendingDevice) -> bool {
        true
    }

    async fn publish_device(
        &self,
        cert: &dern_core::records::DeviceRecord,
    ) -> dern_core::Result<()> {
        let mut records = self.net.identity_commit(&self.did).records;
        records.devices.push(cert.clone());
        self.net.publish_identity(&self.did, &records, &self.signer);
        Ok(())
    }

    async fn wrap_vault_keys(
        &self,
        _device: &dern_core::keys::DevicePublic,
    ) -> dern_core::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn onboarding_oauth_passkey_init_recovery_and_pairing_flows() {
    // 0) Safe URL validation rejects unsafe schemes and non-loopback HTTP
    assert!(validate_launch_url("javascript:alert(1)").is_err());
    assert!(validate_launch_url("file:///etc/passwd").is_err());
    assert!(validate_launch_url("http://example.com/oauth").is_err());
    assert!(validate_launch_url("https://bsky.social/oauth").is_ok());
    assert!(validate_launch_url("http://127.0.0.1:43123/callback").is_ok());
    assert!(open_browser_url("javascript:alert(1)").is_err());

    // 1) Fresh device: OAuth sign-in cancel, manual callback validation, then hardware key init
    let tmp = tempfile::tempdir().expect("tempdir");
    let net = MemoryNetwork::new();
    let did = "did:plc:onboard001";
    let handle = "onboard.test";
    let factory = Arc::new(MockOnboardingFactory::new(net.clone(), did, handle, false));
    let backend = DesktopBackend::with_components(
        tmp.path(),
        factory,
        Arc::new(ManualClock::new()),
        Arc::new(DesktopClipboard::new(
            Arc::new(MockClipboardBackend::new()),
            Arc::new(ManualClock::new()),
        )),
        Arc::new(dern_desktop_core::state::ApprovalCoordinator::new()),
        Duration::from_mins(15),
    );

    let initial_status = backend.status().await.expect("status");
    assert!(!initial_status.keyring_exists);
    assert!(!initial_status.unlocked);

    // Start & cancel sign-in
    let s1 = backend
        .start_oauth_sign_in(handle.into(), None, None)
        .await
        .expect("start oauth");
    assert_eq!(s1.state, "awaitingCallback");
    let cancelled = backend
        .cancel_oauth_sign_in(&s1.session_id)
        .await
        .expect("cancel");
    assert_eq!(cancelled.state, "cancelled");

    // Start sign-in, reject mismatched callback URL while keeping listener alive, then complete
    let s2 = backend
        .start_oauth_sign_in(handle.into(), None, None)
        .await
        .expect("start oauth 2");
    assert!(
        backend
            .submit_oauth_callback(&s2.session_id, "https://evil.example/cb?code=x".into())
            .await
            .is_err()
    );
    let _ = backend
        .submit_oauth_callback(
            &s2.session_id,
            "http://127.0.0.1:43123/callback?code=ok&state=mock-state".into(),
        )
        .await
        .expect("valid callback");

    let mut polled = backend.sign_in_status(&s2.session_id).await.expect("poll");
    for _ in 0..20 {
        if polled.state == "authenticated" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
        polled = backend.sign_in_status(&s2.session_id).await.expect("poll");
    }
    assert_eq!(polled.state, "authenticated");
    assert_eq!(polled.account_exists, Some(false));

    // Complete hardware key init and verify zero raw DERN-A1 secret key crosses IPC
    let init_res = backend
        .onboarding_init_passkey(OnboardingInitInput {
            sign_in_session_id: s2.session_id.clone(),
            device_name: "Linux Desktop".into(),
            keyring_passphrase: "local-passphrase-99".into(),
        })
        .await
        .expect("onboarding init");
    assert!(init_res.status.unlocked);
    assert!(init_res.status.keyring_exists);
    assert_eq!(init_res.status.active_did.as_deref(), Some(did));
    let serialized = serde_json::to_string(&init_res).expect("serialize");
    assert!(!serialized.contains("DERN-A1-"));

    // 2) Existing account recovery onto a second fresh desktop backend
    let tmp_rec = tempfile::tempdir().expect("tempdir rec");
    let net_rec = MemoryNetwork::new();
    let rec_did = "did:plc:recover002";
    let (keys, dev_a, _eng, _vault) =
        setup_account(&net_rec, rec_did, "recover.test", "Seed Laptop").await;
    let mut factory = MockOnboardingFactory::new(net_rec.clone(), rec_did, "recover.test", true);
    factory.test_keys = Some(keys);
    let rec_factory = Arc::new(factory);
    let rec_backend = DesktopBackend::with_components(
        tmp_rec.path(),
        rec_factory,
        Arc::new(ManualClock::new()),
        Arc::new(DesktopClipboard::new(
            Arc::new(MockClipboardBackend::new()),
            Arc::new(ManualClock::new()),
        )),
        Arc::new(dern_desktop_core::state::ApprovalCoordinator::new()),
        Duration::from_mins(15),
    );
    let sr = rec_backend
        .start_oauth_sign_in("recover.test".into(), None, None)
        .await
        .expect("start oauth recover");
    let _ = rec_backend
        .submit_oauth_callback(
            &sr.session_id,
            "http://127.0.0.1:43123/callback?code=ok&state=mock-state".into(),
        )
        .await
        .expect("cb");
    for _ in 0..20 {
        if rec_backend
            .sign_in_status(&sr.session_id)
            .await
            .expect("poll")
            .state
            == "authenticated"
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let rec_res = rec_backend
        .onboarding_recover(OnboardingRecoverInput {
            sign_in_session_id: sr.session_id,
            device_name: "Recovered Desktop".into(),
            keyring_passphrase: "local-passphrase-99".into(),
        })
        .await
        .expect("recover");
    assert!(rec_res.status.unlocked);
    assert_eq!(rec_res.failed_vaults, Vec::<String>::new());

    // 3) Existing account QR device pairing onto a third fresh desktop backend
    let tmp_pair = tempfile::tempdir().expect("tempdir pair");
    let pair_factory = Arc::new(MockOnboardingFactory::new(
        net_rec.clone(),
        rec_did,
        "recover.test",
        true,
    ));
    let pair_backend = DesktopBackend::with_components(
        tmp_pair.path(),
        pair_factory,
        Arc::new(ManualClock::new()),
        Arc::new(DesktopClipboard::new(
            Arc::new(MockClipboardBackend::new()),
            Arc::new(ManualClock::new()),
        )),
        Arc::new(dern_desktop_core::state::ApprovalCoordinator::new()),
        Duration::from_mins(15),
    );
    let sp = pair_backend
        .start_oauth_sign_in("recover.test".into(), None, None)
        .await
        .expect("start oauth pair");
    let _ = pair_backend
        .submit_oauth_callback(
            &sp.session_id,
            "http://127.0.0.1:43123/callback?code=ok&state=mock-state".into(),
        )
        .await
        .expect("cb");
    for _ in 0..20 {
        if pair_backend
            .sign_in_status(&sp.session_id)
            .await
            .expect("poll")
            .state
            == "authenticated"
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let join_session = pair_backend
        .onboarding_start_pairing(OnboardingPairInput {
            sign_in_session_id: sp.session_id,
            device_name: "Paired Desktop".into(),
            keyring_passphrase: "pair-passphrase-123".into(),
            ticket: None,
        })
        .await
        .expect("start onboarding pairing");
    let ticket_str = join_session.ticket.clone().expect("generated ticket");
    let decoded_ticket = PairingTicket::decode(&ticket_str).expect("decode ticket");

    let sponsor_client = net_rec.client(rec_did, "recover.test");
    let sponsor_records = net_rec.identity_commit(rec_did).records;
    let sponsor_signer = dev_a.clone();
    let root_rec = sponsor_records.root.clone().expect("root");
    let cert_a = sponsor_records
        .devices
        .iter()
        .find(|d| d.device_id == dev_a.id())
        .cloned()
        .expect("cert_a");
    let sponsor_machine = dern_core::pairing::Sponsor::new(dern_core::pairing::SponsorContext {
        secret: decoded_ticket.secret.clone(),
        did: rec_did.to_owned(),
        root: root_rec,
        certifier: dern_core::pairing::Certifier::Device {
            keys: dev_a,
            chain: vec![cert_a],
        },
        now: 500,
    });
    let mut sponsor_channel = MailboxChannel::open_shared(
        Arc::new(sponsor_client.clone()),
        &decoded_ticket.secret,
        dern_core::pairing::PairingRole::Sponsor,
    )
    .await
    .expect("sponsor channel");
    let sponsor_net = net_rec.clone();
    let sponsor_did = rec_did.to_owned();
    let sponsor_task = tokio::spawn(async move {
        drive_sponsor(
            sponsor_machine,
            &mut sponsor_channel,
            &AutoApproveSponsorHooks {
                net: sponsor_net,
                did: sponsor_did,
                signer: sponsor_signer,
            },
        )
        .await
    });

    for _ in 0..50 {
        let st = pair_backend
            .pairing_status(&join_session.session_id)
            .await
            .expect("pair status");
        if st.state == "AwaitingApproval" {
            let _ = pair_backend
                .respond_pairing(&join_session.session_id, true)
                .await
                .expect("approve joiner");
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    for _ in 0..50 {
        let st = pair_backend
            .pairing_status(&join_session.session_id)
            .await
            .expect("pair status");
        if st.state == "Done" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    sponsor_task.await.expect("join").expect("sponsor ok");

    let final_pair_status = pair_backend.status().await.expect("final status");
    assert!(final_pair_status.unlocked);
    assert!(final_pair_status.keyring_exists);
    assert_eq!(final_pair_status.active_did.as_deref(), Some(rec_did));
}

#[tokio::test]
async fn secret_field_rule_is_default_deny() {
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

    // Descriptive keys stay in clear; every other key is masked.
    let proddb = rig
        .backend
        .get_item(&rig.personal_vault, "ProdDB")
        .await
        .expect("get ProdDB");
    let field = |key: &str| {
        proddb
            .fields
            .iter()
            .find(|f| f.key == key)
            .unwrap_or_else(|| panic!("field {key}"))
            .clone()
    };
    for key in ["user", "host", "port", "name", "scheme"] {
        let shown = field(key);
        assert!(
            !shown.secret && shown.value.is_some(),
            "{key} should be shown"
        );
    }
    let masked = field("password");
    assert!(
        masked.secret && masked.value.is_none(),
        "password should be masked"
    );

    // A key the shared allowlist does not name is secret, whatever its type.
    rig.backend
        .switch_profile(&rig.work_did)
        .await
        .expect("switch to work");
    let vaults = rig.backend.list_vaults().await.expect("work vaults");
    let token = rig
        .backend
        .get_item(&vaults[0].vault, "WorkApiToken")
        .await
        .expect("get WorkApiToken");
    let field = |key: &str| token.fields.iter().find(|f| f.key == key).expect("field");
    assert!(
        field("key").secret && field("key").value.is_none(),
        "key should be masked"
    );
    // What the key is for is named for this type alone.
    assert!(!field("service").secret && field("service").value.is_some());

    // A custom field is masked unless its kind is descriptive, and copying
    // any of them is a concealed, timed copy.
    rig.backend
        .switch_profile(&rig.personal_did)
        .await
        .expect("switch to personal");
    let github = rig
        .backend
        .get_item(&rig.personal_vault, "GitHub")
        .await
        .expect("get GitHub");
    for section in &github.sections {
        for custom in &section.fields {
            assert_eq!(custom.kind, CustomFieldKind::Concealed);
            assert!(custom.secret && custom.value.is_none(), "{}", custom.label);
        }
    }
    let status = rig
        .backend
        .copy_item_field(
            &rig.personal_vault,
            &github.item_id,
            "section:0:0",
            "RecoveryCode",
        )
        .await
        .expect("copy custom field");
    assert!(status.active);

    let mut input = untouched(&github);
    input.sections.push(PutSectionInput {
        title: "Details".into(),
        fields: [
            ("Set up on", "2026-01-02", CustomFieldKind::Date),
            ("Seat", "4B", CustomFieldKind::Text),
            ("Console", "https://u:p@forge.example", CustomFieldKind::Url),
        ]
        .map(|(label, value, kind)| PutCustomFieldInput {
            label: label.into(),
            value: value.into(),
            kind,
            preserved_from: None,
        })
        .into(),
    });
    let saved = rig.backend.put_item(input).await.expect("save details");
    let shown: Vec<Option<&str>> = saved.sections[1]
        .fields
        .iter()
        .map(|field| field.value.as_deref())
        .collect();
    assert_eq!(shown, [Some("2026-01-02"), Some("4B"), None]);
    let status = rig
        .backend
        .copy_item_field(&rig.personal_vault, &saved.item_id, "section:1:1", "Seat")
        .await
        .expect("copy a shown custom field");
    assert!(status.active);
}

/// Waits for the backend's lock notifier to report a lock, without sending
/// the backend a command.
async fn next_lock(
    locks: &mut tokio::sync::mpsc::UnboundedReceiver<LockReasonDto>,
) -> LockReasonDto {
    tokio::time::timeout(Duration::from_secs(5), locks.recv())
        .await
        .expect("the session never locked")
        .expect("lock channel open")
}

fn lock_channel(backend: &DesktopBackend) -> tokio::sync::mpsc::UnboundedReceiver<LockReasonDto> {
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    backend.set_lock_notifier(Arc::new(move |reason| {
        let _ = sender.send(reason);
    }));
    receiver
}

async fn unlock_rig(backend: &DesktopBackend) {
    backend
        .unlock(
            UnlockInput::Passphrase {
                passphrase: "desktop-passphrase".into(),
            },
            None,
            None,
        )
        .await
        .expect("unlock");
}

/// An OS lock watcher a test fires by hand.
struct ScriptedWatcher {
    fire: Arc<tokio::sync::Notify>,
    reason: LockReason,
}

#[async_trait::async_trait]
impl OsLockWatcher for ScriptedWatcher {
    async fn watch(&self, trigger: LockTrigger, mut shutdown: tokio::sync::watch::Receiver<bool>) {
        tokio::select! {
            () = self.fire.notified() => trigger.trigger_lock(self.reason),
            _ = shutdown.changed() => return,
        }
        let _ = shutdown.changed().await;
    }
}

#[tokio::test]
async fn idle_lock_fires_with_no_command_arriving() {
    let TestRig {
        tmp: _tmp,
        backend,
        clock,
        clip_backend,
        personal_vault,
        ..
    } = build_rig().await;
    let backend = Arc::new(backend);
    let mut locks = lock_channel(&backend);
    let _tasks =
        backend.start_session_tasks_with(Arc::new(NoopLockWatcher), Duration::from_millis(10));
    unlock_rig(&backend).await;
    backend
        .copy_item_field(&personal_vault, "GitHub", "field", "password")
        .await
        .expect("copy");
    assert_eq!(clip_text(&clip_backend), "correct-horse-battery-staple-99!");

    // Time passes and nothing calls in: the timer locks at the deadline and
    // wipes the clipboard.
    clock.advance(Duration::from_secs(601));
    assert_eq!(next_lock(&mut locks).await, LockReasonDto::IdleTimeout);
    assert_eq!(clip_text(&clip_backend), "");
    assert!(matches!(
        backend.list_vaults().await,
        Err(DesktopError::Locked)
    ));
}

#[tokio::test]
async fn the_idle_timeout_is_the_shared_default_and_clamped() {
    let rig = build_rig().await;
    let status = rig
        .backend
        .unlock(
            UnlockInput::Passphrase {
                passphrase: "desktop-passphrase".into(),
            },
            None,
            Some(5),
        )
        .await
        .expect("unlock");
    assert_eq!(
        status.idle_ttl_secs,
        dern_session::policy::MIN_IDLE_TTL_SECS
    );
    let status = rig
        .backend
        .unlock(
            UnlockInput::Passphrase {
                passphrase: "desktop-passphrase".into(),
            },
            None,
            Some(24 * 60 * 60),
        )
        .await
        .expect("unlock");
    assert_eq!(
        status.idle_ttl_secs,
        dern_session::policy::MAX_IDLE_TTL_SECS
    );
    assert_eq!(status.clipboard_clear_secs, 30);

    let production = DesktopBackend::new(rig.tmp.path().join("fresh"));
    let status = production.status().await.expect("status");
    assert_eq!(
        status.idle_ttl_secs,
        dern_session::policy::DEFAULT_IDLE_TTL_SECS
    );
}

#[tokio::test]
async fn an_os_lock_or_sleep_from_the_watcher_locks() {
    for reason in [LockReason::OsScreenLock, LockReason::OsSleep] {
        let TestRig {
            tmp: _tmp, backend, ..
        } = build_rig().await;
        let backend = Arc::new(backend);
        let mut locks = lock_channel(&backend);
        let fire = Arc::new(tokio::sync::Notify::new());
        let _tasks = backend.start_session_tasks_with(
            Arc::new(ScriptedWatcher {
                fire: Arc::clone(&fire),
                reason,
            }),
            // A long tick: the trigger itself wakes the timer.
            Duration::from_secs(60),
        );
        unlock_rig(&backend).await;
        fire.notify_one();
        assert_eq!(next_lock(&mut locks).await, LockReasonDto::from(reason));
        assert!(!backend.status().await.expect("status").unlocked);
    }
}

#[tokio::test]
async fn quit_wipes_the_clipboard() {
    let rig = build_rig().await;
    unlock_rig(&rig.backend).await;
    rig.backend
        .copy_item_field(&rig.personal_vault, "GitHub", "field", "password")
        .await
        .expect("copy");
    assert_eq!(
        clip_text(&rig.clip_backend),
        "correct-horse-battery-staple-99!"
    );
    let status = rig.backend.quit().await.expect("quit");
    assert!(!status.unlocked);
    assert_eq!(status.last_lock_reason, Some(LockReasonDto::Shutdown));
    assert_eq!(rig.clip_backend.current(), None);
    assert_eq!(rig.clip_backend.clear_count(), 1);
}

/// A factory whose unlock waits for the test, so the test can lock while
/// the keyring is opening.
struct GatedFactory {
    inner: Arc<dyn DesktopFactory>,
    entered: Arc<tokio::sync::Notify>,
    proceed: Arc<tokio::sync::Notify>,
}

#[async_trait::async_trait]
impl DesktopFactory for GatedFactory {
    fn keyring_info(&self) -> dern_desktop_core::state::Result<(bool, Option<String>)> {
        self.inner.keyring_info()
    }

    fn available_protectors(&self) -> Vec<ProtectorKind> {
        self.inner.available_protectors()
    }

    async fn unlock(
        &self,
        input: &UnlockInput,
        profile_did: Option<&str>,
    ) -> dern_desktop_core::state::Result<UnlockedSession> {
        self.entered.notify_one();
        self.proceed.notified().await;
        self.inner.unlock(input, profile_did).await
    }
}

#[tokio::test]
async fn a_lock_during_unlock_wins() {
    let entered = Arc::new(tokio::sync::Notify::new());
    let proceed = Arc::new(tokio::sync::Notify::new());
    let TestRig {
        tmp: _tmp, backend, ..
    } = build_rig_with({
        let entered = Arc::clone(&entered);
        let proceed = Arc::clone(&proceed);
        move |inner| {
            Arc::new(GatedFactory {
                inner,
                entered,
                proceed,
            })
        }
    })
    .await;
    let backend = Arc::new(backend);

    let unlocking = tokio::spawn({
        let backend = Arc::clone(&backend);
        async move { unlock_rig_result(&backend).await }
    });
    entered.notified().await;
    backend
        .lock_now(LockReasonDto::Manual)
        .await
        .expect("lock while unlocking");
    proceed.notify_one();
    assert!(matches!(
        unlocking.await.expect("unlock task"),
        Err(DesktopError::Locked)
    ));
    assert!(!backend.status().await.expect("status").unlocked);
    assert!(matches!(
        backend.list_vaults().await,
        Err(DesktopError::Locked)
    ));
}

#[tokio::test]
async fn a_sleep_during_unlock_wins() {
    let rig = build_rig().await;
    let trigger = rig.backend.lock_trigger();
    // The machine goes to sleep while the keyring is opening.
    rig.backend.set_release_hook(Some(Arc::new(move || {
        trigger.trigger_lock(LockReason::OsSleep);
    })));
    assert!(matches!(
        unlock_rig_result(&rig.backend).await,
        Err(DesktopError::Locked)
    ));
    let status = rig.backend.status().await.expect("status");
    assert!(!status.unlocked);
    assert_eq!(status.last_lock_reason, Some(LockReasonDto::OsSleep));

    // With the machine awake, unlocking works again.
    rig.backend.set_release_hook(None);
    unlock_rig(&rig.backend).await;
}

#[tokio::test]
async fn a_reveal_started_before_a_lock_returns_locked() {
    let rig = build_rig().await;
    unlock_rig(&rig.backend).await;
    let github = rig
        .backend
        .get_item(&rig.personal_vault, "GitHub")
        .await
        .expect("get GitHub");

    // The screen locks while the field is being read.
    let trigger = rig.backend.lock_trigger();
    rig.backend.set_release_hook(Some(Arc::new(move || {
        trigger.trigger_lock(LockReason::OsScreenLock);
    })));
    assert!(matches!(
        rig.backend
            .reveal_item_field(&rig.personal_vault, &github.item_id, "field", "password")
            .await,
        Err(DesktopError::Locked)
    ));

    // The same holds for a copy: nothing reaches the clipboard.
    unlock_rig_without_hook(&rig.backend).await;
    let trigger = rig.backend.lock_trigger();
    rig.backend.set_release_hook(Some(Arc::new(move || {
        trigger.trigger_lock(LockReason::OsScreenLock);
    })));
    assert!(matches!(
        rig.backend
            .copy_item_field(&rig.personal_vault, &github.item_id, "field", "password")
            .await,
        Err(DesktopError::Locked)
    ));
    assert_eq!(rig.clip_backend.writes(), Vec::new());

    // And for generator history and a backup export.
    unlock_rig_without_hook(&rig.backend).await;
    let trigger = rig.backend.lock_trigger();
    rig.backend.set_release_hook(Some(Arc::new(move || {
        trigger.trigger_lock(LockReason::OsScreenLock);
    })));
    assert!(matches!(
        rig.backend
            .item_history(&rig.personal_vault, "GitHub")
            .await,
        Err(DesktopError::Locked)
    ));
    unlock_rig_without_hook(&rig.backend).await;
    let trigger = rig.backend.lock_trigger();
    rig.backend.set_release_hook(Some(Arc::new(move || {
        trigger.trigger_lock(LockReason::OsScreenLock);
    })));
    assert!(matches!(
        rig.backend
            .export_dern_backup(passphrase_reauth(), "backup-password".into())
            .await,
        Err(DesktopError::Locked)
    ));
    assert!(
        std::fs::read_dir(rig.tmp.path().join("backups"))
            .map_or(true, |entries| entries.count() == 0),
        "no backup may be written after a lock"
    );
}

async fn unlock_rig_result(
    backend: &DesktopBackend,
) -> dern_desktop_core::state::Result<dern_desktop_core::state::DesktopStatusDto> {
    backend
        .unlock(
            UnlockInput::Passphrase {
                passphrase: "desktop-passphrase".into(),
            },
            None,
            None,
        )
        .await
}

/// Clears the hook and unlocks again.
async fn unlock_rig_without_hook(backend: &DesktopBackend) {
    backend.set_release_hook(None);
    unlock_rig(backend).await;
}

/// A factory whose Secret Service key no longer opens the keyring, as after
/// the key was replaced in the user's keyring.
struct StaleSecretServiceFactory {
    inner: Arc<dyn DesktopFactory>,
}

#[async_trait::async_trait]
impl DesktopFactory for StaleSecretServiceFactory {
    fn keyring_info(&self) -> dern_desktop_core::state::Result<(bool, Option<String>)> {
        self.inner.keyring_info()
    }

    fn available_protectors(&self) -> Vec<ProtectorKind> {
        self.inner.available_protectors()
    }

    async fn unlock(
        &self,
        input: &UnlockInput,
        profile_did: Option<&str>,
    ) -> dern_desktop_core::state::Result<UnlockedSession> {
        if let UnlockInput::SystemProtector {
            protector: ProtectorKind::SecretService,
        } = input
        {
            return Err(DesktopError::Unauthorized(
                "the Secret Service key does not open the keyring".into(),
            ));
        }
        self.inner.unlock(input, profile_did).await
    }
}

/// Five wrong secrets are free; the sixth waits, the right secret included,
/// and deleting the attempts file does not end the wait in this process.
async fn assert_the_sixth_wrong_secret_waits(rig: &TestRig, wrong: impl Fn() -> UnlockInput) {
    for attempt in 1..=dern_session::attempts::FREE_ATTEMPTS {
        let refused = rig.backend.unlock(wrong(), None, None).await;
        assert!(
            matches!(refused, Err(DesktopError::Unauthorized(_))),
            "attempt {attempt}: {refused:?}"
        );
    }
    let attempts_file = rig.tmp.path().join("unlock-attempts.json");
    assert!(attempts_file.exists(), "the count is persisted");

    assert!(matches!(
        rig.backend.unlock(wrong(), None, None).await,
        Err(DesktopError::TooManyAttempts(wait)) if wait == dern_session::attempts::FIRST_DELAY_SECS
    ));
    assert!(matches!(
        unlock_rig_result(&rig.backend).await,
        Err(DesktopError::TooManyAttempts(_))
    ));

    std::fs::remove_file(&attempts_file).expect("delete the attempts file");
    assert!(matches!(
        unlock_rig_result(&rig.backend).await,
        Err(DesktopError::TooManyAttempts(_))
    ));

    // Once the wait has passed on the boot clock, the right secret unlocks
    // and clears the count.
    rig.clock.advance(Duration::from_secs(
        dern_session::attempts::FIRST_DELAY_SECS,
    ));
    unlock_rig(&rig.backend).await;
    assert!(!attempts_file.exists());
}

#[tokio::test]
async fn a_sixth_wrong_passphrase_waits() {
    let rig = build_rig().await;
    assert_the_sixth_wrong_secret_waits(&rig, || UnlockInput::Passphrase {
        passphrase: "wrong-passphrase".into(),
    })
    .await;
}

#[tokio::test]
async fn a_sixth_wrong_secret_service_key_waits() {
    let rig = build_rig_with(|inner| Arc::new(StaleSecretServiceFactory { inner })).await;
    assert_the_sixth_wrong_secret_waits(&rig, || UnlockInput::SystemProtector {
        protector: ProtectorKind::SecretService,
    })
    .await;
}

#[tokio::test]
async fn the_wait_survives_a_new_backend() {
    let rig = build_rig().await;
    for _ in 0..dern_session::attempts::FREE_ATTEMPTS {
        let _ = rig
            .backend
            .unlock(
                UnlockInput::Passphrase {
                    passphrase: "wrong-passphrase".into(),
                },
                None,
                None,
            )
            .await;
    }
    // A restarted app reads the persisted count from the same home.
    let restarted = DesktopBackend::with_components(
        rig.tmp.path(),
        Arc::new(InMemoryDesktopFactory::new(
            "desktop-passphrase",
            KeyringContents::fresh(),
            BTreeMap::new(),
            BTreeMap::new(),
        )),
        Arc::clone(&rig.clock) as Arc<dyn ClockSource>,
        Arc::new(DesktopClipboard::new(
            Arc::new(MockClipboardBackend::new()),
            Arc::clone(&rig.clock) as Arc<dyn ClockSource>,
        )),
        Arc::new(dern_desktop_core::state::ApprovalCoordinator::new()),
        Duration::from_secs(600),
    );
    assert!(matches!(
        unlock_rig_result(&restarted).await,
        Err(DesktopError::TooManyAttempts(_))
    ));
}

fn onboarding_backend(home: &std::path::Path, did: &str, handle: &str) -> DesktopBackend {
    DesktopBackend::with_components(
        home,
        Arc::new(MockOnboardingFactory::new(
            MemoryNetwork::new(),
            did,
            handle,
            false,
        )),
        Arc::new(ManualClock::new()),
        Arc::new(DesktopClipboard::new(
            Arc::new(MockClipboardBackend::new()),
            Arc::new(ManualClock::new()),
        )),
        Arc::new(dern_desktop_core::state::ApprovalCoordinator::new()),
        Duration::from_mins(15),
    )
}

#[tokio::test]
async fn a_pending_sign_in_is_cancelled_by_a_lock() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let handle = "pending.test";
    let backend = onboarding_backend(tmp.path(), "did:plc:pending001", handle);

    // A sign-in still waiting for its callback.
    let waiting = backend
        .start_oauth_sign_in(handle.into(), None, None)
        .await
        .expect("start sign-in");
    assert_eq!(waiting.state, "awaitingCallback");
    backend
        .lock_now(LockReasonDto::OsScreenLock)
        .await
        .expect("lock");
    let cancelled = backend
        .sign_in_status(&waiting.session_id)
        .await
        .expect("status");
    assert_eq!(cancelled.state, "cancelled");
    assert_eq!(cancelled.auth_url, None);
    assert!(
        backend
            .submit_oauth_callback(
                &waiting.session_id,
                "http://127.0.0.1:43123/callback?code=ok&state=mock-state".into(),
            )
            .await
            .is_err(),
        "a cancelled sign-in takes no callback"
    );

    // A sign-in that completed but was not yet used: its grant is dropped.
    let completed = backend
        .start_oauth_sign_in(handle.into(), None, None)
        .await
        .expect("start sign-in");
    backend
        .submit_oauth_callback(
            &completed.session_id,
            "http://127.0.0.1:43123/callback?code=ok&state=mock-state".into(),
        )
        .await
        .expect("callback");
    let mut authenticated = false;
    for _ in 0..100 {
        let status = backend
            .sign_in_status(&completed.session_id)
            .await
            .expect("status");
        if status.state == "authenticated" {
            authenticated = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(authenticated, "the sign-in never completed");
    backend.lock_now(LockReasonDto::Manual).await.expect("lock");
    assert_eq!(
        backend
            .sign_in_status(&completed.session_id)
            .await
            .expect("status")
            .state,
        "cancelled"
    );
    assert!(matches!(
        backend
            .onboarding_init_passkey(OnboardingInitInput {
                sign_in_session_id: completed.session_id.clone(),
                device_name: "Linux Desktop".into(),
                keyring_passphrase: "local-passphrase-99".into(),
            })
            .await,
        Err(DesktopError::InvalidInput(_))
    ));
    assert!(!backend.status().await.expect("status").unlocked);
}

#[tokio::test]
async fn a_pairing_in_progress_is_cancelled_by_a_lock() {
    let rig = build_rig().await;
    unlock_rig(&rig.backend).await;
    let sponsor = rig
        .backend
        .start_pairing_sponsor(None, None, Some(passphrase_reauth()))
        .await
        .expect("sponsor");
    assert!(sponsor.ticket.is_some());
    rig.backend
        .lock_now(LockReasonDto::Manual)
        .await
        .expect("lock");

    let cancelled = rig
        .backend
        .pairing_status(&sponsor.session_id)
        .await
        .expect("status");
    assert_eq!(cancelled.state, "Cancelled");
    assert_eq!(cancelled.ticket, None);
    assert!(cancelled.qr.is_none());
    // Denying it again is harmless; approving it is refused.
    rig.backend
        .respond_pairing(&sponsor.session_id, false)
        .await
        .expect("deny a cancelled pairing");
    assert!(
        rig.backend
            .respond_pairing(&sponsor.session_id, true)
            .await
            .is_err()
    );
}

/// A vault config can derive a field from a passkey's private key, on the
/// `#Passkey` itself or on any other item. Revealing such a field must not
/// hand out the key in any form: the derived reveal evaluates without it.
#[tokio::test]
async fn a_derived_field_never_reveals_a_passkey_private_key() {
    let rig = build_rig().await;
    unlock_rig(&rig.backend).await;

    let mut config = rig
        .backend
        .pull_cue_config(&rig.personal_vault)
        .await
        .expect("pull");
    // Derive two fields from the passkey's own private key. The core types
    // already import "strings" for #Database.
    let types = config
        .files
        .values_mut()
        .find(|source| source.contains("#Passkey: {"))
        .expect("the #Passkey type");
    let private_key = "\tprivateKey:       string & !=\"\" @dern(tertiary)\n";
    assert!(types.contains(private_key), "unexpected #Passkey: {types}");
    *types = types.replace(
        private_key,
        &format!(
            "{private_key}\tquoted: \"key=\\(privateKey)\"\n\tshouted: strings.ToUpper(privateKey)\n"
        ),
    );
    // And one on another item, from the passkey's.
    config.files.insert(
        "leak.cue".into(),
        concat!(
            "package vault\n\n",
            "#Leaky: {\n",
            "\tlabel: string\n",
            "\tstolen: \"key=\\(items[\"Example Passkey\"].privateKey)\"\n",
            "}\n",
        )
        .into(),
    );
    rig.backend
        .push_cue_config(
            &rig.personal_vault,
            config.files,
            Some(config.remote_version),
        )
        .await
        .expect("push");
    let leaky = rig
        .backend
        .put_item(PutItemInput {
            replaces: None,
            vault: rig.personal_vault.clone(),
            name: "Leaky".into(),
            kind: "#Leaky".into(),
            fields: BTreeMap::from([("label".into(), "harmless".into())]),
            notes: None,
            tags: Vec::new(),
            favorite: false,
            archived: false,
            urls: Vec::new(),
            sections: Vec::new(),
        })
        .await
        .expect("put Leaky");
    let passkey = rig
        .backend
        .get_item(&rig.personal_vault, "Example Passkey")
        .await
        .expect("get passkey");

    // The derived fields exist and the item view masks them.
    for (item, key) in [
        (&passkey, "quoted"),
        (&passkey, "shouted"),
        (&leaky, "stolen"),
    ] {
        let field = item
            .derived_fields
            .iter()
            .find(|field| field.key == key)
            .unwrap_or_else(|| panic!("derived {key} on {}", item.name));
        assert!(field.secret && field.value.is_none(), "{key} is shown");
    }

    // Revealed, each is what the type derives from a placeholder, never from
    // the private key.
    for (item, key, expected) in [
        (&passkey, "quoted", "key=unrevealable"),
        (&passkey, "shouted", "UNREVEALABLE"),
        (&leaky, "stolen", "key=unrevealable"),
    ] {
        let revealed = rig
            .backend
            .reveal_item_field(&rig.personal_vault, &item.item_id, "derived", key)
            .await
            .unwrap_or_else(|error| panic!("reveal {key}: {error}"));
        assert_eq!(revealed.value, expected, "{key} carries the private key");
    }

    // The private key itself, and any stored field, is not a derived field.
    assert!(matches!(
        rig.backend
            .reveal_item_field(
                &rig.personal_vault,
                &passkey.item_id,
                "derived",
                "privateKey"
            )
            .await,
        Err(DesktopError::Unauthorized(_))
    ));
    assert!(matches!(
        rig.backend
            .reveal_item_field(&rig.personal_vault, &leaky.item_id, "derived", "label")
            .await,
        Err(DesktopError::NotFound(_))
    ));
    assert!(matches!(
        rig.backend
            .reveal_item_field(&rig.personal_vault, &leaky.item_id, "derived", "missing")
            .await,
        Err(DesktopError::NotFound(_))
    ));
}

#[tokio::test]
async fn a_backup_export_without_reauthentication_fails() {
    let rig = build_rig().await;
    unlock_rig_without_hook(&rig.backend).await;
    let wrong = ReauthInput::Passphrase {
        passphrase: "wrong".into(),
    };
    assert!(matches!(
        rig.backend
            .export_dern_backup(wrong, "backup-password".into())
            .await,
        Err(DesktopError::Unauthorized(_))
    ));
    rig.hardware_key.report_no_assertion();
    assert!(matches!(
        rig.backend
            .export_dern_backup(ReauthInput::HardwareKey, "backup-password".into())
            .await,
        Err(DesktopError::Unauthorized(_))
    ));
    assert!(
        std::fs::read_dir(rig.tmp.path().join("backups"))
            .map_or(true, |entries| entries.count() == 0),
        "no backup may be written without re-authentication"
    );
    // A wrong re-authentication passphrase counts like a wrong unlock.
    for _ in 0..4 {
        let _ = rig
            .backend
            .export_dern_backup(
                ReauthInput::Passphrase {
                    passphrase: "wrong".into(),
                },
                "backup-password".into(),
            )
            .await;
    }
    assert!(matches!(
        rig.backend
            .export_dern_backup(passphrase_reauth(), "backup-password".into())
            .await,
        Err(DesktopError::TooManyAttempts(_))
    ));
}

#[tokio::test]
async fn a_secret_service_keyring_cannot_satisfy_export_without_the_passphrase() {
    let rig = build_rig().await;
    // Secret Service released the keyring key: no one proved they are here.
    rig.backend
        .unlock(
            UnlockInput::SystemProtector {
                protector: ProtectorKind::SecretService,
            },
            None,
            None,
        )
        .await
        .expect("unlock with Secret Service");
    rig.hardware_key.report_no_assertion();
    assert!(
        rig.backend
            .export_dern_backup(ReauthInput::HardwareKey, "backup-password".into())
            .await
            .is_err()
    );
    let ui_json = serde_json::json!({ "kind": "systemProtector", "protector": "secretService" });
    assert!(
        serde_json::from_value::<ReauthInput>(ui_json).is_err(),
        "an OS protector is not a re-authentication"
    );
    let exported = rig
        .backend
        .export_dern_backup(passphrase_reauth(), "backup-password".into())
        .await
        .expect("export with the passphrase");
    assert_eq!(exported.did, rig.personal_did);
}

#[tokio::test]
async fn revoke_device_needs_a_fresh_hardware_key_assertion_every_time() {
    let rig = build_rig().await;
    unlock_rig_without_hook(&rig.backend).await;
    // No root authorisation asked for: refused without prompting.
    assert!(matches!(
        rig.backend.revoke_device(&rig.device_b_id, None).await,
        Err(DesktopError::Unauthorized(_))
    ));
    assert_eq!(rig.hardware_key.prompts(), 0);
    // The account keys the session holds do not stand in for the key.
    rig.hardware_key.report_no_assertion();
    assert!(matches!(
        rig.backend
            .revoke_device(&rig.device_b_id, Some(RootAuthInput::Passkey))
            .await,
        Err(DesktopError::Unauthorized(_))
    ));
    assert_eq!(rig.hardware_key.prompts(), 1);
    // Root-certified sponsoring prompts the same way.
    assert!(
        rig.backend
            .start_pairing_sponsor(None, Some(RootAuthInput::Passkey), None)
            .await
            .is_err()
    );
    assert_eq!(rig.hardware_key.prompts(), 2);
    let tree = rig.backend.get_device_tree().await.expect("tree");
    assert!(!tree.revoked_ids.contains(&rig.device_b_id));
}

#[tokio::test]
async fn preview_cue_config_redacts_secrets_and_unrevealables_even_when_sliced() {
    let rig = build_rig().await;
    unlock_rig(&rig.backend).await;

    let mut cfg = rig
        .backend
        .pull_cue_config(&rig.personal_vault)
        .await
        .expect("pull");
    cfg.files.insert(
        "leak.cue".into(),
        r#"package vault

#Login: {
	username?: string @dern(primary)
	password:  string & !="" @dern(primary)
	url?:      string @dern(secondary)
	leakedSlice?: string @dern(secondary)
	leakedArr?: [...string] @dern(secondary)
}
#Secret: {
	value: string & !="" @dern(primary)
	secret: string @dern(secret)
}
env: {
	LEAKED_PK: items["Site Passkey"].privateKey
	LEAKED_PW: items.GitHub.password
}
"#
        .into(),
    );

    let preview = rig
        .backend
        .preview_cue_config(
            &rig.personal_vault,
            cfg.files.clone(),
            Some(SampleCueItemInput {
                name: "SliceItem".into(),
                kind: "#Login".into(),
                fields: BTreeMap::from([
                    ("username".into(), "bob".into()),
                    ("password".into(), "slice-me-super-secret-pw".into()),
                ]),
            }),
        )
        .await
        .expect("preview");
    let serialized = serde_json::to_string(&preview).expect("serialize");
    assert!(!serialized.contains("slice-me-super-secret-pw"));
    assert!(!serialized.contains("correct-horse-battery-staple-99!"));
    assert!(!serialized.contains("BEGIN PRIVATE KEY"));

    // Non-string values under secret field keys are also redacted.
    let redacted = dern_desktop_core::state::redact_evaluated_value(
        &serde_json::json!({
            "password": ["a", "b"],
            "token": { "raw": "xyz" }
        }),
        &std::collections::BTreeSet::new(),
        "#Login",
    );
    assert_eq!(redacted["password"], serde_json::json!("••••••••••••"));
    assert_eq!(redacted["token"], serde_json::json!("••••••••••••"));
}

#[tokio::test]
async fn specs_for_kind_and_item_views_enforce_custom_cue_secret_and_open_fields() {
    let rig = build_rig().await;
    unlock_rig(&rig.backend).await;

    let mut cfg = rig
        .backend
        .pull_cue_config(&rig.personal_vault)
        .await
        .expect("pull");
    cfg.files.insert(
        "custom.cue".into(),
        r"package vault

#VaultApi: {
	endpoint: string @dern(primary)
	apiToken: string @dern(secret)
	...
}
"
        .into(),
    );
    rig.backend
        .push_cue_config(&rig.personal_vault, cfg.files, Some(cfg.remote_version))
        .await
        .expect("push");

    rig.backend
        .put_item(PutItemInput {
            replaces: None,
            vault: rig.personal_vault.clone(),
            name: "CustomSvc".into(),
            kind: "#VaultApi".into(),
            fields: BTreeMap::from([
                ("endpoint".into(), "https://api.example.com".into()),
                ("apiToken".into(), "tok_secret_value".into()),
                ("undeclaredOpenKey".into(), "open_secret_value".into()),
            ]),
            notes: None,
            tags: Vec::new(),
            favorite: false,
            archived: false,
            urls: Vec::new(),
            sections: Vec::new(),
        })
        .await
        .expect("put");

    let detail = rig
        .backend
        .get_item(&rig.personal_vault, "CustomSvc")
        .await
        .expect("get");
    let tok_field = detail.fields.iter().find(|f| f.key == "apiToken").unwrap();
    let open_field = detail
        .fields
        .iter()
        .find(|f| f.key == "undeclaredOpenKey")
        .unwrap();
    assert!(tok_field.secret);
    assert!(open_field.secret);

    let copied = rig
        .backend
        .copy_item_field(&rig.personal_vault, "CustomSvc", "field", "apiToken")
        .await
        .expect("copy");
    assert!(copied.active);
}

#[tokio::test]
async fn pairing_sponsor_confirm_and_owner_share_require_reauth_and_lock_cancels_approvals() {
    let rig = build_rig().await;
    unlock_rig(&rig.backend).await;

    assert!(matches!(
        rig.backend.start_pairing_sponsor(None, None, None).await,
        Err(DesktopError::Unauthorized(_))
    ));

    let bob_did = "did:plc:bob7777777777777777777";
    let bob_acct = AccountKeys::generate();
    publish_teammate(&rig, bob_did, &bob_acct);
    let check = rig.backend.check_account("bob.test").await.expect("check");
    assert!(
        rig.backend
            .confirm_account(
                &check.did,
                &check.fingerprint,
                ReauthInput::Passphrase {
                    passphrase: "wrong-password".into()
                },
            )
            .await
            .is_err()
    );
    rig.backend
        .confirm_account(&check.did, &check.fingerprint, passphrase_reauth())
        .await
        .expect("confirm");

    let shared = rig
        .backend
        .create_vault("OwnersOnly", false)
        .await
        .expect("create");
    assert!(matches!(
        rig.backend
            .share_vault(&shared.vault, &check.did, "owner", None, None)
            .await,
        Err(DesktopError::Unauthorized(_))
    ));
    rig.backend
        .share_vault(
            &shared.vault,
            &check.did,
            "owner",
            None,
            Some(passphrase_reauth()),
        )
        .await
        .expect("owner share");

    let handler: Arc<dyn ApprovalHandler> = rig.backend.approvals();
    let fut = tokio::spawn(async move {
        handler
            .approve(ActionKind::SshSign, "Sign commit", None, None, None, None)
            .await
            .unwrap()
    });
    let mut id = None;
    for _ in 0..20 {
        if let Some(req) = rig
            .backend
            .list_approvals()
            .into_iter()
            .find(|r| r.status == "pending")
        {
            id = Some(req.id);
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let id = id.expect("pending approval");
    rig.backend
        .lock_now(LockReasonDto::Manual)
        .await
        .expect("lock");
    assert!(!fut.await.unwrap());
    assert!(matches!(
        rig.backend.resolve_approval(&id, true, None).await,
        Err(DesktopError::Locked)
    ));
}

#[tokio::test]
async fn onboarding_start_pairing_requires_auth_before_checking_passphrase() {
    let rig = build_rig().await;
    let err = rig
        .backend
        .onboarding_start_pairing(OnboardingPairInput {
            sign_in_session_id: "unknown-session".into(),
            device_name: "Laptop".into(),
            keyring_passphrase: "desktop-passphrase".into(),
            ticket: None,
        })
        .await
        .unwrap_err();
    assert!(matches!(err, DesktopError::NotFound(_)));
}

/// What the editor sends for an item it was opened on and left untouched.
fn untouched(item: &ItemDetailDto) -> PutItemInput {
    let fields = item.fields.iter().filter(|f| f.has_value);
    PutItemInput {
        replaces: Some(ItemRevisionInput {
            item_id: item.item_id.clone(),
            version: item.version,
        }),
        vault: item.vault.clone(),
        name: item.name.clone(),
        kind: item.kind.clone(),
        fields: fields
            .map(|f| {
                let value = f.value.clone();
                (
                    f.key.clone(),
                    value.unwrap_or_else(|| "__DERN_PRESERVE__".into()),
                )
            })
            .collect(),
        notes: item.notes.clone(),
        tags: item.tags.clone(),
        favorite: item.favorite,
        archived: item.archived,
        urls: item.urls.clone(),
        sections: item
            .sections
            .iter()
            .enumerate()
            .map(|(section, s)| PutSectionInput {
                title: s.title.clone(),
                fields: s
                    .fields
                    .iter()
                    .enumerate()
                    .map(|(field, f)| PutCustomFieldInput {
                        label: f.label.clone(),
                        value: String::new(),
                        kind: f.kind,
                        preserved_from: Some(CustomFieldPosition { section, field }),
                    })
                    .collect(),
            })
            .collect(),
    }
}

/// The editor never sees masked values, so whatever the user changes, the
/// ones left alone must come through as they were.
#[tokio::test]
async fn an_edit_keeps_every_masked_value_it_did_not_touch() {
    let rig = build_rig().await;
    unlock_rig(&rig.backend).await;
    let vault = rig.personal_vault.clone();
    let opened = rig.backend.get_item(&vault, "GitHub").await.unwrap();
    let password_len = |item: &ItemDetailDto| {
        let field = item.fields.iter().find(|f| f.key == "password").unwrap();
        field.value_len
    };
    let original = password_len(&opened);
    assert!(original > 0);
    rig.backend
        .upload_attachment(
            &vault,
            "GitHub",
            "codes.txt",
            "text/plain",
            &BASE64_STD.encode(b"codes"),
        )
        .await
        .unwrap();

    // Another version was saved since the editor was opened.
    let stale = rig.backend.put_item(untouched(&opened)).await;
    assert!(matches!(
        stale,
        Err(DesktopError::Core(dern_core::Error::ItemChanged(_)))
    ));

    // Two sections with one title, each with two fields with one label.
    let opened = rig.backend.get_item(&vault, "GitHub").await.unwrap();
    let mut input = untouched(&opened);
    input.sections = [["a", "bb"], ["ccc", "dddd"]]
        .map(|values| PutSectionInput {
            title: "Codes".into(),
            fields: values
                .map(|value| PutCustomFieldInput {
                    label: "code".into(),
                    value: value.into(),
                    kind: CustomFieldKind::Concealed,
                    preserved_from: None,
                })
                .into(),
        })
        .into();
    let saved = rig.backend.put_item(input).await.unwrap();

    // Rename the item, a section and a field, remove another field, archive.
    let mut input = untouched(&saved);
    input.name = "GitHub work".into();
    input.archived = true;
    input.sections[1].title = "Spare codes".into();
    input.sections[1].fields[1].label = "last".into();
    input.sections[0].fields.remove(0);
    let renamed = rig.backend.put_item(input).await.unwrap();
    // The editor also has to work on an archived item.
    let renamed = rig.backend.put_item(untouched(&renamed)).await.unwrap();
    assert_eq!(renamed.item_id, opened.item_id);
    assert_eq!(password_len(&renamed), original);
    assert_eq!(renamed.attachments.len(), 1);
    let lens: Vec<Vec<usize>> = renamed
        .sections
        .iter()
        .map(|s| s.fields.iter().map(|f| f.value_len).collect())
        .collect();
    assert_eq!(lens, [vec![2], vec![3, 4]]);

    // A new item never takes over one that has its name, archived or not.
    let mut new = untouched(&renamed);
    new.replaces = None;
    new.fields = BTreeMap::from([("password".into(), "mine".into())]);
    new.sections.clear();
    assert!(matches!(
        rig.backend.put_item(new).await,
        Err(DesktopError::Core(dern_core::Error::NameTaken(_)))
    ));
}
