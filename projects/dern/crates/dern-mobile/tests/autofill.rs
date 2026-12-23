//! Target-bound secret release (WP-C5): `autofill_fill`, the hand-picked
//! field release, `pin_app_binding`, `totp_code`, the passkey caller and
//! website icons over a mock transport.
//!
//! The matching cases reproduce the Android `StructureTest` /
//! `LoginFieldsTest` rules and the mobile-API matching rules on the
//! release path: a secret that does not fit its target never leaves
//! without the user's recorded confirmation.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use dern_core::engine::{Engine, RichItemInput};
use dern_core::fsm::StateMachine as _;
use dern_core::item::{CustomField, CustomFieldKind, CustomSection, ItemType, UrlBinding};
use dern_core::keys::LocalIdentity;
use dern_core::ports::SpacePolicy;
use dern_core::ports::memory::MemoryNetwork;
use dern_cue::CueEvaluator;
use dern_mobile::{
    AutofillTarget, CallerInfo, ClipboardOwnership, ClipboardSink, ClipboardSinkError,
    ClipboardSinkRecord, DernClient, IconHttpResponse, IconTransport, OverrideConfirmation,
    PasskeyAssertionParams, Protection, ServiceIdentifier, ServiceIdentifierKind,
};
use dern_store::{DeviceKeyProtector, Keyring, OAuthSession, SessionConfig, TursoTrustStore};
use url::Url;

const DID: &str = "did:plc:autofillaliceaaaaaaaaaaa";
const PASSWORD: &str = "correct-horse-battery-staple";
const CARD_NUMBER: &str = "4111111111111111";
const TOTP_SEED: &str = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";
const CHROME: &str = "f0fd6c5b410f25cb25c3b53346c8972fae30f8ee7411df910480ad6b2d60db83";
const OTHER_CERT: &str = "a78b62a5165b4494b2fead9e76a280d22d937fee6251aece599446b2ea319b04";
const BANK_CERT: &str = "5004779088e7f988d5bc5cc5f8798febf4f8cd084a1b2a46efd4c8ee4aeaf211";
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";

fn key() -> Protection {
    Protection::DeviceKey { key: vec![7; 32] }
}

fn binding(url: &str) -> UrlBinding {
    UrlBinding {
        url: url.into(),
        mode: dern_core::item::UrlMatchMode::Domain,
        label: None,
    }
}

fn login(name: &str, url: Option<&str>, extra: &[(&str, &str)]) -> RichItemInput {
    let mut fields = BTreeMap::from([
        ("username".to_owned(), "alice".to_owned()),
        ("password".to_owned(), PASSWORD.to_owned()),
    ]);
    if let Some(url) = url {
        fields.insert("url".into(), url.into());
    }
    for (k, v) in extra {
        fields.insert((*k).into(), (*v).into());
    }
    RichItemInput {
        fields,
        ..RichItemInput::new(name, ItemType::parse("#Login").unwrap())
    }
}

/// The items the tests fill.
fn items() -> Vec<RichItemInput> {
    let mut github = login(
        "GitHub",
        Some("https://github.com"),
        &[(
            "totp",
            &format!("otpauth://totp/GitHub:alice?secret={TOTP_SEED}"),
        )],
    );
    github.notes = Some("recovery codes: 1234".into());
    github.sections = vec![CustomSection {
        title: "Security".into(),
        fields: vec![CustomField {
            label: "PIN".into(),
            value: "9876".into(),
            kind: CustomFieldKind::Concealed,
        }],
    }];
    vec![
        github,
        login("Example", Some("https://www.example.com"), &[]),
        login("Port", Some("https://app.example.net:8443"), &[]),
        login("Plain", Some("http://example.org"), &[]),
        login("Bank app", Some("androidapp://com.example.bank"), &[]),
        RichItemInput {
            fields: BTreeMap::from([
                ("holder".to_owned(), "Alice Example".to_owned()),
                ("number".to_owned(), CARD_NUMBER.to_owned()),
                ("expiry".to_owned(), "12/30".to_owned()),
                ("cvc".to_owned(), "123".to_owned()),
            ]),
            ..RichItemInput::new("Visa", ItemType::parse("#CreditCard").unwrap())
        },
        RichItemInput {
            fields: BTreeMap::from([
                ("firstName".to_owned(), "Alice".to_owned()),
                ("lastName".to_owned(), "Example".to_owned()),
                ("email".to_owned(), "alice@example.com".to_owned()),
                ("city".to_owned(), "Glasgow".to_owned()),
            ]),
            ..RichItemInput::new("Home", ItemType::parse("#Identity").unwrap())
        },
        RichItemInput {
            urls: vec![binding("https://www.icons.example/login")],
            ..login("Icon", None, &[])
        },
        RichItemInput {
            urls: vec![
                binding("https://192.168.1.1"),
                binding("https://[::ffff:10.0.0.1]"),
                binding("https://printer.local"),
                binding("https://localhost"),
            ],
            ..login("Router", Some("https://intranet.example.com"), &[])
        },
    ]
}

/// Sets up `home` as an enrolled device sealed with [`key`], holding one
/// vault (returned) with the items these tests fill. It unlocks offline.
async fn enrolled(home: &Path) -> String {
    let ring = Keyring::new(home.join("keyring.json"), DeviceKeyProtector::new([7; 32]));
    let mut contents = ring.load().unwrap();
    let store = TursoTrustStore::open(&home.join("dern.db"), &contents.db_key)
        .await
        .unwrap();
    let net = MemoryNetwork::new();
    let (engine, _) = Engine::test_account(
        net.client(DID, "alice.test"),
        store,
        dern_core::ports::SystemClock,
        "phone",
    )
    .await
    .unwrap();
    let engine = engine.with_evaluator(Arc::new(CueEvaluator));
    let vault = engine
        .create_vault("Personal", SpacePolicy::Members, None)
        .await
        .unwrap();
    for item in items() {
        engine.put_rich_item(&vault, item).await.unwrap();
    }
    engine.open_vault(&vault).await.unwrap();
    let identity: LocalIdentity = engine.identity().clone();
    drop(engine);
    contents.state = dern_core::device::DeviceState::Fresh
        .handle(dern_core::device::DeviceEvent::InitAccount {
            did: DID.into(),
            device: identity.device.id(),
        })
        .unwrap()
        .0;
    contents.identity = Some(identity);
    let pds = "https://pds.invalid";
    contents.session = Some(SessionConfig {
        pds: pds.into(),
        identifier: "alice.test".into(),
        password: String::new(),
        plc: "https://plc.invalid".into(),
        oauth: Some(OAuthSession {
            did: DID.into(),
            pds: pds.into(),
            issuer: pds.into(),
            token_endpoint: format!("{pds}/oauth/token"),
            revocation_endpoint: None,
            client_id: "http://localhost".into(),
            dpop_key: "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE".into(),
            refresh_token: "rt-1".into(),
            access_token: None,
            expires_at: None,
        }),
    });
    ring.save(&contents).unwrap();
    vault.to_string()
}

async fn unlocked() -> (tempfile::TempDir, Arc<DernClient>, String) {
    let dir = tempfile::tempdir().unwrap();
    let vault = enrolled(dir.path()).await;
    let client = DernClient::new(dir.path().to_string_lossy().into_owned());
    client.unlock(key()).await.unwrap();
    (dir, client, vault)
}

fn page(domain: &str, scheme: &str) -> AutofillTarget {
    AutofillTarget {
        web_domain: Some(domain.into()),
        web_scheme: Some(scheme.into()),
        app_package: Some("com.android.chrome".into()),
        app_cert_sha256s: vec![CHROME.into()],
        android_build_type: Some("user".into()),
        service_identifiers: vec![],
    }
}

fn app(package: &str, cert: &str) -> AutofillTarget {
    AutofillTarget {
        web_domain: None,
        web_scheme: None,
        app_package: Some(package.into()),
        app_cert_sha256s: vec![cert.into()],
        android_build_type: Some("user".into()),
        service_identifiers: vec![],
    }
}

fn not_filled(result: Result<impl std::fmt::Debug, dern_mobile::DernError>) -> String {
    let error = result.expect_err("a secret was released").to_string();
    assert!(!error.contains(PASSWORD) && !error.contains(CARD_NUMBER));
    error
}

#[tokio::test]
async fn a_login_is_released_only_to_a_page_it_fits() {
    let (_dir, client, vault) = unlocked().await;
    let fill = |item: &str, target: AutofillTarget| {
        client.autofill_fill(vault.clone(), item.into(), target, None)
    };

    let github = fill("GitHub", page("github.com", "https")).await.unwrap();
    assert_eq!(github.username.as_deref(), Some("alice"));
    assert_eq!(github.password.as_deref(), Some(PASSWORD));
    assert_eq!(github.confirmation, None);
    // The one-time code, never the TOTP secret.
    let code = github.totp.clone().expect("a one-time code");
    assert_eq!(code.code.len(), 6);
    assert!(!format!("{github:?}").contains(PASSWORD));
    // A subdomain of the saved site fits.
    fill("GitHub", page("gist.github.com", "https"))
        .await
        .unwrap();

    // Wrong host, a lookalike, an HTTP downgrade, a wrong port.
    for (item, target) in [
        ("GitHub", page("gitlab.com", "https")),
        ("GitHub", page("github.com.evil.example", "https")),
        ("GitHub", page("github.com", "http")),
        ("Port", page("app.example.net", "https")),
        ("Port", page("app.example.net:9443", "https")),
    ] {
        let error = not_filled(fill(item, target.clone()).await);
        assert!(error.contains("not saved for this app or site"), "{error}");
    }
    fill("Port", page("app.example.net:8443", "https"))
        .await
        .unwrap();

    // `www.` is never stripped to widen a match.
    not_filled(fill("Example", page("example.com", "https")).await);
    fill("Example", page("www.example.com", "https"))
        .await
        .unwrap();
    // A saved http site upgrades to its https page, never the reverse.
    fill("Plain", page("example.org", "https")).await.unwrap();

    // The service identifiers of an iOS request are the targets.
    let ios = AutofillTarget {
        web_domain: None,
        web_scheme: None,
        app_package: None,
        app_cert_sha256s: vec![],
        android_build_type: None,
        service_identifiers: vec![ServiceIdentifier {
            identifier: "github.com".into(),
            kind: ServiceIdentifierKind::Domain,
        }],
    };
    fill("GitHub", ios).await.unwrap();
}

#[tokio::test]
async fn a_browser_with_the_wrong_certificate_is_only_an_app() {
    let (_dir, client, vault) = unlocked().await;
    let mut spoof = page("github.com", "https");
    spoof.app_cert_sha256s = vec![OTHER_CERT.into()];
    not_filled(
        client
            .autofill_fill(vault.clone(), "GitHub".into(), spoof.clone(), None)
            .await,
    );
    let mut impostor = page("github.com", "https");
    impostor.app_package = Some("com.evil.browser".into());
    not_filled(
        client
            .autofill_fill(vault.clone(), "GitHub".into(), impostor, None)
            .await,
    );
    // A test-key signature counts only on a userdebug build.
    let mut debug_chrome = page("github.com", "https");
    debug_chrome.app_cert_sha256s =
        vec!["1975b2f17177bc89a5dff31f9e64a6cae281a53dc1d1d59b1d147fe1c82afa00".into()];
    not_filled(
        client
            .autofill_fill(vault.clone(), "GitHub".into(), debug_chrome.clone(), None)
            .await,
    );
    debug_chrome.android_build_type = Some("userdebug".into());
    client
        .autofill_fill(vault, "GitHub".into(), debug_chrome, None)
        .await
        .unwrap();
}

#[tokio::test]
async fn an_override_releases_and_is_recorded() {
    let (_dir, client, vault) = unlocked().await;
    assert_eq!(client.autofill_overrides().await.unwrap(), []);
    let target = page("gitlab.com", "https");
    let fill = client
        .autofill_fill(
            vault.clone(),
            "GitHub".into(),
            target.clone(),
            Some(OverrideConfirmation::ManualFill),
        )
        .await
        .unwrap();
    assert_eq!(fill.password.as_deref(), Some(PASSWORD));
    assert_eq!(fill.confirmation, Some(OverrideConfirmation::ManualFill));
    let records = client.autofill_overrides().await.unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].item, "GitHub");
    assert_eq!(records[0].target, "https://gitlab.com");
    assert_eq!(records[0].confirmation, OverrideConfirmation::ManualFill);

    // A fill that fits needs no confirmation and records nothing, even when
    // one is passed.
    let fits = client
        .autofill_fill(
            vault.clone(),
            "GitHub".into(),
            page("github.com", "https"),
            Some(OverrideConfirmation::ManualFill),
        )
        .await
        .unwrap();
    assert_eq!(fits.confirmation, None);
    assert_eq!(client.autofill_overrides().await.unwrap().len(), 1);

    // An insecure-page confirmation never releases a login elsewhere.
    not_filled(
        client
            .autofill_fill(
                vault,
                "GitHub".into(),
                target,
                Some(OverrideConfirmation::InsecurePage),
            )
            .await,
    );
    client.lock().await;
    assert!(client.autofill_overrides().await.is_err());
}

#[tokio::test]
async fn an_unpinned_app_login_needs_a_confirmation_then_a_pin() {
    let (_dir, client, vault) = unlocked().await;
    let bank = app("com.example.bank", BANK_CERT);
    not_filled(
        client
            .autofill_fill(vault.clone(), "Bank app".into(), bank.clone(), None)
            .await,
    );
    client
        .pin_app_binding(vault.clone(), "Bank app".into(), bank.clone(), false)
        .await
        .unwrap();
    let fill = client
        .autofill_fill(vault.clone(), "Bank app".into(), bank.clone(), None)
        .await
        .unwrap();
    assert_eq!(fill.password.as_deref(), Some(PASSWORD));
    assert_eq!(fill.confirmation, None);
    // Pinned to that certificate only: an app reusing the package is not
    // the bank.
    not_filled(
        client
            .autofill_fill(
                vault.clone(),
                "Bank app".into(),
                app("com.example.bank", OTHER_CERT),
                None,
            )
            .await,
    );
    // Pinning again is a no-op.
    client
        .pin_app_binding(vault, "Bank app".into(), bank, false)
        .await
        .unwrap();
}

#[tokio::test]
async fn an_always_allowed_app_gets_that_login_until_it_is_removed() {
    let (_dir, client, vault) = unlocked().await;
    let chat = app("com.example.chat", BANK_CERT);
    let fill = |item: &str, target: AutofillTarget| {
        client.autofill_fill(vault.clone(), item.into(), target, None)
    };
    not_filled(fill("GitHub", chat.clone()).await);

    client
        .pin_app_binding(vault.clone(), "GitHub".into(), chat.clone(), false)
        .await
        .unwrap();
    let filled = fill("GitHub", chat.clone()).await.unwrap();
    assert_eq!(filled.password.as_deref(), Some(PASSWORD));
    assert_eq!(filled.confirmation, None);
    assert_eq!(client.autofill_overrides().await.unwrap(), []);

    // The website still fits, a lookalike and another app do not, and no
    // other login was opened to the app.
    fill("GitHub", page("github.com", "https")).await.unwrap();
    not_filled(fill("GitHub", app("com.example.chat", OTHER_CERT)).await);
    not_filled(fill("GitHub", app("com.example.other", BANK_CERT)).await);
    not_filled(fill("Example", chat.clone()).await);

    // The rest of the item is kept, and a second yes adds nothing.
    client
        .pin_app_binding(vault.clone(), "GitHub".into(), chat.clone(), false)
        .await
        .unwrap();
    let detail = client.item(vault.clone(), "GitHub".into()).await.unwrap();
    assert_eq!(detail.notes.as_deref(), Some("recovery codes: 1234"));
    assert_eq!(detail.sections.len(), 1);
    let allowed: Vec<_> = detail
        .urls
        .iter()
        .filter(|b| b.url.starts_with("androidapp://"))
        .collect();
    assert_eq!(allowed.len(), 1);
    assert_eq!(allowed[0].label.as_deref(), Some("com.example.chat"));

    // Removing the address, as the item editor does, takes it back.
    let urls = detail
        .urls
        .iter()
        .filter(|b| !b.url.starts_with("androidapp://"))
        .cloned()
        .collect();
    client
        .queue_offline_write(
            vault.clone(),
            Some(detail.item_id.clone()),
            Some(detail.version),
            "save".into(),
            Some(dern_mobile::RichItemInput {
                name: detail.name.clone(),
                kind: detail.kind.clone(),
                fields: detail
                    .fields
                    .iter()
                    .filter(|f| !f.derived)
                    .cloned()
                    .collect(),
                notes: detail.notes.clone(),
                tags: detail.tags.clone(),
                favorite: detail.favorite,
                archived: detail.archived,
                urls,
                sections: detail.sections.clone(),
            }),
        )
        .await
        .unwrap();
    not_filled(fill("GitHub", chat).await);
}

#[tokio::test]
async fn a_browser_a_page_or_an_unverified_app_is_never_always_allowed() {
    let (_dir, client, vault) = unlocked().await;
    let no_certificate = AutofillTarget {
        app_cert_sha256s: vec![],
        ..app("com.example.chat", BANK_CERT)
    };
    for (target, opens_any_website) in [
        // A page in a trusted browser, that browser with no page named, one
        // that is not what it says, and a browser Dern does not know.
        (page("evil.example", "https"), false),
        (
            AutofillTarget {
                web_domain: None,
                ..page("evil.example", "https")
            },
            false,
        ),
        (app("com.android.chrome", OTHER_CERT), false),
        (app("com.example.browser", BANK_CERT), true),
        (no_certificate, false),
        (app("com.example.chat", "not a digest"), false),
    ] {
        client
            .pin_app_binding(
                vault.clone(),
                "GitHub".into(),
                target.clone(),
                opens_any_website,
            )
            .await
            .expect_err(&format!("{target:?} was allowed"));
    }
    // A card names no target, so there is nothing to pin.
    client
        .pin_app_binding(
            vault.clone(),
            "Visa".into(),
            app("com.example.chat", BANK_CERT),
            false,
        )
        .await
        .unwrap_err();
    let detail = client.item(vault, "GitHub".into()).await.unwrap();
    assert!(
        detail
            .urls
            .iter()
            .all(|b| !b.url.starts_with("androidapp://"))
    );
}

#[tokio::test]
async fn cards_and_identities_need_a_target_and_cards_an_https_page() {
    let (_dir, client, vault) = unlocked().await;
    let card = client
        .autofill_fill(
            vault.clone(),
            "Visa".into(),
            page("shop.example", "https"),
            None,
        )
        .await
        .unwrap();
    let details = card.card.expect("card details");
    assert_eq!(details.number.as_deref(), Some(CARD_NUMBER));
    assert_eq!(details.cvc.as_deref(), Some("123"));
    assert!(!format!("{details:?}").contains(CARD_NUMBER));
    assert_eq!(card.password, None);

    let error = not_filled(
        client
            .autofill_fill(
                vault.clone(),
                "Visa".into(),
                page("shop.example", "http"),
                None,
            )
            .await,
    );
    assert!(error.contains("not encrypted"), "{error}");
    not_filled(
        client
            .autofill_fill(
                vault.clone(),
                "Visa".into(),
                page("shop.example", "http"),
                Some(OverrideConfirmation::ManualFill),
            )
            .await,
    );
    let insecure = client
        .autofill_fill(
            vault.clone(),
            "Visa".into(),
            page("shop.example", "http"),
            Some(OverrideConfirmation::InsecurePage),
        )
        .await
        .unwrap();
    assert_eq!(
        insecure.confirmation,
        Some(OverrideConfirmation::InsecurePage)
    );

    let home = client
        .autofill_fill(
            vault.clone(),
            "Home".into(),
            page("shop.example", "https"),
            None,
        )
        .await
        .unwrap()
        .identity
        .expect("identity details");
    assert_eq!(home.full_name.as_deref(), Some("Alice Example"));
    assert_eq!(home.city.as_deref(), Some("Glasgow"));
    // No verified target at all.
    let nobody = AutofillTarget {
        web_domain: None,
        web_scheme: None,
        app_package: None,
        app_cert_sha256s: vec![],
        android_build_type: None,
        service_identifiers: vec![],
    };
    for item in ["Visa", "Home", "GitHub"] {
        not_filled(
            client
                .autofill_fill(vault.clone(), item.into(), nobody.clone(), None)
                .await,
        );
    }
}

#[tokio::test]
async fn hand_picked_fields_are_masked_and_secrets_bound_to_the_target() {
    let (_dir, client, vault) = unlocked().await;
    let fields = client
        .autofill_fields(vault.clone(), "GitHub".into())
        .await
        .unwrap();
    let listing = format!("{fields:?}");
    assert!(!listing.contains(PASSWORD));
    assert!(!listing.contains(TOTP_SEED));
    assert!(!listing.contains("9876"));
    assert!(!listing.contains("recovery codes"));
    let by_id = |id: &str| fields.iter().find(|f| f.id == id).unwrap().clone();
    assert!(by_id("field:password").sensitive);
    assert!(by_id("field:totp").sensitive);
    assert!(by_id("section:0:0").sensitive);
    assert!(by_id("notes").sensitive);
    let username = by_id("field:username");
    assert!(!username.sensitive);
    assert_eq!(username.preview, "alice");

    let other = Some(app("com.example.chat", OTHER_CERT));
    let pick = |field: &str, target: Option<AutofillTarget>, c: Option<OverrideConfirmation>| {
        client.autofill_fill_field(vault.clone(), "GitHub".into(), field.into(), target, c)
    };
    // A non-secret value goes anywhere; a secret only with a confirmation.
    assert_eq!(
        pick("field:username", other.clone(), None).await.unwrap(),
        "alice"
    );
    not_filled(pick("field:password", other.clone(), None).await);
    not_filled(pick("field:password", None, None).await);
    not_filled(
        pick(
            "field:password",
            None,
            Some(OverrideConfirmation::ManualFill),
        )
        .await,
    );
    assert_eq!(
        pick(
            "field:password",
            None,
            Some(OverrideConfirmation::ProcessText)
        )
        .await
        .unwrap(),
        PASSWORD
    );
    assert_eq!(
        pick("section:0:0", other, Some(OverrideConfirmation::ManualFill))
            .await
            .unwrap(),
        "9876"
    );
    // A target the item fits gets the secret without a confirmation.
    assert_eq!(
        pick("field:password", Some(page("github.com", "https")), None)
            .await
            .unwrap(),
        PASSWORD
    );
    // A TOTP field gives its code.
    let code = pick("field:totp", None, Some(OverrideConfirmation::ProcessText))
        .await
        .unwrap();
    assert_eq!(code.len(), 6);
    assert!(code.bytes().all(|b| b.is_ascii_digit()));
    assert_eq!(client.autofill_overrides().await.unwrap().len(), 3);
    assert!(pick("field:missing", None, None).await.is_err());
}

/// The platform clipboard, recording what it was given.
#[derive(Default)]
struct RecordingClipboard {
    writes: Mutex<Vec<(String, bool)>>,
}

impl ClipboardSink for RecordingClipboard {
    fn write(
        &self,
        value: String,
        sensitive: bool,
        _local_only: bool,
        _expires_in_secs: Option<u64>,
    ) -> Result<Option<String>, ClipboardSinkError> {
        self.writes.lock().unwrap().push((value, sensitive));
        Ok(Some("clip".into()))
    }

    fn ownership(
        &self,
        _record: ClipboardSinkRecord,
    ) -> Result<ClipboardOwnership, ClipboardSinkError> {
        Ok(ClipboardOwnership::Unknown)
    }

    fn clear(&self) -> Result<(), ClipboardSinkError> {
        Ok(())
    }
}

#[tokio::test]
async fn a_hand_picked_copy_is_bound_to_the_target_and_copied_by_rust() {
    let (_dir, client, vault) = unlocked().await;
    let clipboard = Arc::new(RecordingClipboard::default());
    client.register_clipboard_sink(clipboard.clone());
    let copy = |field: &str, target: Option<AutofillTarget>, c: Option<OverrideConfirmation>| {
        client.autofill_copy_field(vault.clone(), "GitHub".into(), field.into(), target, c)
    };
    let other = Some(app("com.example.chat", OTHER_CERT));

    // A secret for a target it does not fit, or for no target, is refused
    // without a confirmation, and nothing reaches the clipboard.
    not_filled(copy("field:password", other.clone(), None).await);
    not_filled(copy("field:password", None, None).await);
    assert!(clipboard.writes.lock().unwrap().is_empty());

    // A non-secret value is copied as public, with no countdown.
    let status = copy("field:username", other, None).await.unwrap();
    assert_eq!(status.expires_in_secs, None);
    // A confirmed secret is copied sensitive, on Rust's TTL, and recorded.
    let status = copy(
        "field:password",
        None,
        Some(OverrideConfirmation::ProcessText),
    )
    .await
    .unwrap();
    assert_eq!(
        status.expires_in_secs,
        Some(dern_session::clipboard::SENSITIVE_CLIPBOARD_TTL_SECS)
    );
    assert_eq!(
        *clipboard.writes.lock().unwrap(),
        vec![("alice".to_owned(), false), (PASSWORD.to_owned(), true)]
    );
    assert_eq!(client.autofill_overrides().await.unwrap().len(), 1);

    // A lock that lands while the value is read copies nothing.
    let weak = Arc::downgrade(&client);
    client.set_release_hook(Some(Arc::new(move || {
        let weak = weak.clone();
        Box::pin(async move {
            if let Some(client) = weak.upgrade() {
                client.lock().await;
            }
        })
    })));
    let error = not_filled(copy("field:password", Some(page("github.com", "https")), None).await);
    assert_eq!(error, "Dern is locked");
    client.set_release_hook(None);
    assert_eq!(clipboard.writes.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn totp_code_never_returns_the_secret() {
    let (_dir, client, vault) = unlocked().await;
    let code = client
        .totp_code(vault.clone(), "GitHub".into())
        .await
        .unwrap();
    assert_eq!(code.code.len(), 6);
    assert_eq!(code.period, 30);
    assert!(
        client
            .totp_code(vault.clone(), "Example".into())
            .await
            .is_err()
    );
    client.lock().await;
    assert!(client.totp_code(vault, "GitHub".into()).await.is_err());
}

#[tokio::test]
async fn a_saved_password_updates_a_login_and_keeps_the_rest() {
    let (_dir, client, vault) = unlocked().await;
    let github = page("github.com", "https");
    let before = client
        .autofill_fill(vault.clone(), "GitHub".into(), github.clone(), None)
        .await
        .unwrap();
    client
        .autofill_update_login(
            vault.clone(),
            "GitHub".into(),
            Some("bob".into()),
            "a new password".into(),
            Some("https://elsewhere.example".into()),
        )
        .await
        .unwrap();
    let after = client
        .autofill_fill(vault.clone(), "GitHub".into(), github.clone(), None)
        .await
        .unwrap();
    assert_eq!(after.password.as_deref(), Some("a new password"));
    assert_eq!(after.username.as_deref(), Some("bob"));
    // The one-time code, the address it fits and the hand-pickable fields
    // stay.
    assert!(after.totp.is_some() && before.totp.is_some());
    let labels: Vec<String> = client
        .autofill_fields(vault.clone(), "GitHub".into())
        .await
        .unwrap()
        .into_iter()
        .map(|f| f.label)
        .collect();
    assert!(labels.iter().any(|l| l == "Notes"), "{labels:?}");
    assert!(labels.iter().any(|l| l == "Security · PIN"), "{labels:?}");
    // A blank user name leaves it; an empty password or another type is
    // refused.
    client
        .autofill_update_login(
            vault.clone(),
            "GitHub".into(),
            Some("  ".into()),
            "third".into(),
            None,
        )
        .await
        .unwrap();
    let third = client
        .autofill_fill(vault.clone(), "GitHub".into(), github, None)
        .await
        .unwrap();
    assert_eq!(third.username.as_deref(), Some("bob"));
    assert!(
        client
            .autofill_update_login(vault.clone(), "GitHub".into(), None, String::new(), None)
            .await
            .is_err()
    );
    assert!(
        client
            .autofill_update_login(vault, "Visa".into(), None, "x".into(), None)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn a_fill_started_before_a_lock_is_refused() {
    let (_dir, client, vault) = unlocked().await;
    let weak = Arc::downgrade(&client);
    client.set_release_hook(Some(Arc::new(move || {
        let weak = weak.clone();
        Box::pin(async move {
            if let Some(client) = weak.upgrade() {
                client.lock().await;
            }
        })
    })));
    let error = not_filled(
        client
            .autofill_fill(
                vault.clone(),
                "GitHub".into(),
                page("github.com", "https"),
                None,
            )
            .await,
    );
    assert_eq!(error, "Dern is locked");
    client.unlock(key()).await.unwrap();
    let error = not_filled(client.totp_code(vault.clone(), "GitHub".into()).await);
    assert_eq!(error, "Dern is locked");
    client.unlock(key()).await.unwrap();
    let error = not_filled(
        client
            .autofill_fill_field(
                vault,
                "GitHub".into(),
                "field:password".into(),
                None,
                Some(OverrideConfirmation::ProcessText),
            )
            .await,
    );
    assert_eq!(error, "Dern is locked");
    client.set_release_hook(None);
}

#[tokio::test]
async fn an_untrusted_browser_cannot_state_a_passkey_origin() {
    let (_dir, client, _vault) = unlocked().await;
    let params = PasskeyAssertionParams {
        vault: None,
        rp_id: "example.com".into(),
        origin: "https://example.com".into(),
        challenge_b64: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".into(),
        allow_credentials_b64: vec![],
        client_data_hash_b64: None,
        item_name_or_id: None,
        user_verified: true,
    };
    for (package, cert) in [
        ("com.evil.browser", CHROME),
        ("com.android.chrome", OTHER_CERT),
    ] {
        let error = client
            .assert_passkey_for_caller(
                params.clone(),
                CallerInfo::AndroidBrowser {
                    package: package.into(),
                    cert_sha256s: vec![cert.into()],
                    claimed_origin: "https://example.com".into(),
                    android_build_type: Some("user".into()),
                },
            )
            .await
            .expect_err("an untrusted browser stated an origin");
        assert!(
            error.to_string().contains("not a trusted browser"),
            "{error}"
        );
    }
    // A trusted browser stating another site's origin is refused too.
    let error = client
        .assert_passkey_for_caller(
            params,
            CallerInfo::AndroidBrowser {
                package: "com.android.chrome".into(),
                cert_sha256s: vec![CHROME.into()],
                claimed_origin: "https://evil.example".into(),
                android_build_type: Some("user".into()),
            },
        )
        .await
        .expect_err("a mismatched origin was accepted");
    assert!(!error.to_string().contains("trusted browser"), "{error}");
}

/// Answers icon requests from a script and records them.
#[derive(Default)]
struct MockTransport {
    requests: Mutex<Vec<String>>,
    responses: Mutex<Vec<IconHttpResponse>>,
}

impl MockTransport {
    fn answer(&self, responses: Vec<IconHttpResponse>) {
        *self.responses.lock().unwrap() = responses;
    }

    fn requests(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }
}

#[async_trait]
impl IconTransport for MockTransport {
    async fn get(&self, url: &Url) -> Result<IconHttpResponse, String> {
        self.requests.lock().unwrap().push(url.to_string());
        let mut responses = self.responses.lock().unwrap();
        if responses.is_empty() {
            return Err("no scripted response".into());
        }
        Ok(responses.remove(0))
    }
}

fn png(body: &[u8]) -> IconHttpResponse {
    IconHttpResponse {
        status: 200,
        location: None,
        content_type: Some("image/png".into()),
        body: body.to_vec(),
    }
}

fn redirect(location: &str) -> IconHttpResponse {
    IconHttpResponse {
        status: 302,
        location: Some(location.into()),
        content_type: None,
        body: vec![],
    }
}

const SERVICE: &str = "https://www.google.com/s2/favicons?domain=icons.example&sz=128";

#[tokio::test]
async fn website_icons_are_off_by_default_and_fetch_only_from_the_service() {
    let (dir, client, vault) = unlocked().await;
    let transport = Arc::new(MockTransport::default());
    client.set_icon_transport(transport.clone());
    let icon = |item: &str| client.website_icon(vault.clone(), item.into());

    // Off on a fresh keyring: nothing is fetched.
    assert!(!client.website_icons_enabled().await.unwrap());
    transport.answer(vec![png(PNG)]);
    assert_eq!(icon("Icon").await.unwrap(), None);
    assert_eq!(transport.requests(), Vec::<String>::new());

    client.set_website_icons_enabled(true).await.unwrap();
    assert_eq!(icon("Icon").await.unwrap(), Some(PNG.to_vec()));
    assert_eq!(transport.requests(), [SERVICE]);
    // Cached in memory: no second request.
    assert_eq!(icon("Icon").await.unwrap(), Some(PNG.to_vec()));
    assert_eq!(transport.requests().len(), 1);

    // Private, mapped, local and loopback bindings, and the item's own url
    // field, never cause a request.
    assert_eq!(icon("Router").await.unwrap(), None);
    assert_eq!(icon("GitHub").await.unwrap(), None);
    assert_eq!(transport.requests().len(), 1);

    // A lock drops the cache; the opt-in survives it, sealed.
    client.lock().await;
    assert!(icon("Icon").await.is_err());
    assert!(client.website_icons_enabled().await.is_err());
    client.unlock(key()).await.unwrap();
    assert!(client.website_icons_enabled().await.unwrap());
    transport.answer(vec![png(PNG)]);
    assert_eq!(icon("Icon").await.unwrap(), Some(PNG.to_vec()));
    assert_eq!(transport.requests().len(), 2);

    // A fresh client on the same home reads the sealed opt-in.
    let reopened = DernClient::new(dir.path().to_string_lossy().into_owned());
    reopened.unlock(key()).await.unwrap();
    assert!(reopened.website_icons_enabled().await.unwrap());

    // Turning icons off stops fetching and drops the cache.
    client.set_website_icons_enabled(false).await.unwrap();
    assert_eq!(icon("Icon").await.unwrap(), None);
    assert_eq!(transport.requests().len(), 2);
    client.lock().await;
    assert!(client.set_website_icons_enabled(true).await.is_err());
}

#[tokio::test]
async fn icon_redirects_and_bodies_are_checked() {
    let (_dir, client, vault) = unlocked().await;
    let transport = Arc::new(MockTransport::default());
    client.set_icon_transport(transport.clone());
    client.set_website_icons_enabled(true).await.unwrap();
    let fresh = |transport: &Arc<MockTransport>, responses| {
        client.set_icon_transport(transport.clone());
        transport.requests.lock().unwrap().clear();
        transport.answer(responses);
    };
    let icon = || client.website_icon(vault.clone(), "Icon".into());

    // A redirect to the service's image host is followed.
    fresh(
        &transport,
        vec![redirect("https://t0.gstatic.com/faviconV2?url=x"), png(PNG)],
    );
    assert_eq!(icon().await.unwrap(), Some(PNG.to_vec()));
    assert_eq!(
        transport.requests(),
        [SERVICE, "https://t0.gstatic.com/faviconV2?url=x"]
    );

    // A redirect off the allowlist is not followed.
    fresh(
        &transport,
        vec![redirect("https://icons.example/favicon.ico"), png(PNG)],
    );
    assert_eq!(icon().await.unwrap(), None);
    assert_eq!(transport.requests(), [SERVICE]);

    // At most three redirects.
    fresh(
        &transport,
        vec![
            redirect("https://t0.gstatic.com/a"),
            redirect("https://t1.gstatic.com/b"),
            redirect("https://t2.gstatic.com/c"),
            redirect("https://t3.gstatic.com/d"),
            png(PNG),
        ],
    );
    assert_eq!(icon().await.unwrap(), None);
    assert_eq!(transport.requests().len(), 4);

    // An oversized body is dropped, and so is one that is not an image.
    let mut oversized = PNG.to_vec();
    oversized.resize(256 * 1024 + 1, 0);
    fresh(&transport, vec![png(&oversized)]);
    assert_eq!(icon().await.unwrap(), None);
    fresh(
        &transport,
        vec![IconHttpResponse {
            content_type: Some("image/svg+xml".into()),
            ..png(b"<svg onload=alert(1)/>")
        }],
    );
    assert_eq!(icon().await.unwrap(), None);
}
