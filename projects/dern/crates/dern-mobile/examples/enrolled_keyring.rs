//! Writes an enrolled device into a home directory, for the Android
//! real-core tests: a keyring sealed with the device key `[7; 32]`, for a
//! test account on an in-memory network, which unlocks offline. The
//! session tests need an unlocked client, and setting one up for real
//! needs a PDS.
//!
//! Usage: `enrolled_keyring <home>`. `scripts/android.sh` builds it next to
//! the host library.

use std::path::Path;

use dern_core::engine::Engine;
use dern_core::fsm::StateMachine as _;
use dern_core::ports::memory::MemoryNetwork;
use dern_store::{DeviceKeyProtector, Keyring, OAuthSession, SessionConfig, TursoTrustStore};

const DID: &str = "did:plc:androidsessionaaaaaaaaaa";

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let home = std::env::args()
        .nth(1)
        .expect("usage: enrolled_keyring <home>");
    enrol(Path::new(&home)).await;
}

async fn enrol(home: &Path) {
    std::fs::create_dir_all(home).expect("create the home directory");
    let ring = Keyring::new(home.join("keyring.json"), DeviceKeyProtector::new([7; 32]));
    let mut contents = ring.load().expect("create the keyring");
    let store = TursoTrustStore::open(&home.join("dern.db"), &contents.db_key)
        .await
        .expect("open the trust store");
    let net = MemoryNetwork::new();
    let (engine, _) = Engine::test_account(
        net.client(DID, "android.test"),
        store,
        dern_core::ports::SystemClock,
        "phone",
    )
    .await
    .expect("create the test account");
    let identity = engine.identity().clone();
    drop(engine);
    contents.state = dern_core::device::DeviceState::Fresh
        .handle(dern_core::device::DeviceEvent::InitAccount {
            did: DID.into(),
            device: identity.device.id(),
        })
        .expect("enrol the device")
        .0;
    contents.identity = Some(identity);
    let pds = "https://pds.invalid";
    contents.session = Some(SessionConfig {
        pds: pds.into(),
        identifier: "android.test".into(),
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
    ring.save(&contents).expect("save the keyring");
}
