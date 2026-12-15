//! The enrolled device the integration tests unlock, offline.

// Each test crate uses a different part of this fixture.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use dern_core::engine::{Engine, RichItemInput};
use dern_core::fsm::StateMachine as _;
use dern_core::item::ItemType;
use dern_core::keys::LocalIdentity;
use dern_core::ports::SpacePolicy;
use dern_core::ports::memory::MemoryNetwork;
use dern_cue::CueEvaluator;
use dern_mobile::{Protection, SessionConfiguration, SessionProcess};
use dern_session::ManualClock;
use dern_store::{DeviceKeyProtector, Keyring, OAuthSession, SessionConfig, TursoTrustStore};

pub const DID: &str = "did:plc:sessionaliceaaaaaaaaaaaa";
pub const SECRET: &str = "correct-horse-battery-staple";
pub const START: u64 = ManualClock::START_BOOT;

pub fn key() -> Protection {
    Protection::DeviceKey { key: vec![7; 32] }
}

pub fn wrong_key() -> Protection {
    Protection::DeviceKey { key: vec![8; 32] }
}

pub fn app() -> SessionConfiguration {
    SessionConfiguration {
        policy_default: None,
        process: SessionProcess::App,
    }
}

/// Sets up `home` as an enrolled device sealed with [`key`], holding one
/// vault (returned) with a login whose password is [`SECRET`]. It unlocks
/// offline: nothing here needs a PDS.
pub async fn enrolled(home: &Path) -> String {
    enrolled_with(home, Vec::new()).await
}

/// [`enrolled`], with `items` added to the vault after the login.
pub async fn enrolled_with(home: &Path, items: Vec<RichItemInput>) -> String {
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
    engine
        .put_rich_item(
            &vault,
            RichItemInput {
                fields: BTreeMap::from([
                    ("username".into(), "alice".into()),
                    ("password".into(), SECRET.into()),
                ]),
                ..RichItemInput::new("Bank", ItemType::parse("#Login").unwrap())
            },
        )
        .await
        .unwrap();
    for item in items {
        engine.put_rich_item(&vault, item).await.unwrap();
    }
    // Opening the vault keeps a verified copy in the local store, which the
    // client reads offline.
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
    // A reserved name that never resolves: anything that tries the network
    // fails and falls back to the local copy.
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

pub fn home_of(dir: &tempfile::TempDir) -> String {
    dir.path().to_string_lossy().into_owned()
}

/// The second account [`add_second_account`] adds.
pub const SECOND_DID: &str = "did:plc:sessionbobbbbbbbbbbbbbbb";

/// Adds a second, inactive account profile to the keyring in `home`
/// (sealed with [`key`]), so a client there can switch to it offline.
pub fn add_second_account(home: &Path) {
    let ring = Keyring::new(home.join("keyring.json"), DeviceKeyProtector::new([7; 32]));
    let mut contents = ring.load().unwrap();
    let device = dern_core::keys::DeviceKeys::generate();
    let state = dern_core::device::DeviceState::Fresh
        .handle(dern_core::device::DeviceEvent::InitAccount {
            did: SECOND_DID.into(),
            device: device.id(),
        })
        .unwrap()
        .0;
    let identity = LocalIdentity {
        did: SECOND_DID.into(),
        device,
        kind: dern_core::keys::DeviceKind::Full,
        name: "bob-phone".into(),
        account: None,
    };
    let pds = "https://pds.invalid";
    let session = SessionConfig {
        pds: pds.into(),
        identifier: "bob.test".into(),
        password: String::new(),
        plc: "https://plc.invalid".into(),
        oauth: Some(OAuthSession {
            did: SECOND_DID.into(),
            pds: pds.into(),
            issuer: pds.into(),
            token_endpoint: format!("{pds}/oauth/token"),
            revocation_endpoint: None,
            client_id: "http://localhost".into(),
            dpop_key: "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE".into(),
            refresh_token: "rt-bob".into(),
            access_token: None,
            expires_at: None,
        }),
    };
    contents
        .add_profile(dern_store::AccountProfile::new(
            "Work",
            SECOND_DID,
            Some(identity),
            state,
            Some(session),
        ))
        .unwrap();
    ring.save(&contents).unwrap();
}
