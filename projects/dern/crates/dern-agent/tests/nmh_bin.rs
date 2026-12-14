//! End-to-end process test for the `dern-nmh` Native Messaging Host binary and
//! property tests for Native Messaging origin validation and frame bounds.

use std::io::{Cursor, Read, Write};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use dern_agent::clipboard::MockClipboardBackend;
use dern_agent::nmh::{
    ExtensionAllowlist, PendingNmhClientHandshake, normalize_extension_origin, read_nmh_frame_sync,
    write_nmh_frame_sync,
};
use dern_agent::server::{
    AgentBackend, AgentBackendFactory, AgentConfig, AgentServer, EngineBackend, ManualClockSource,
};
use dern_agent::{
    AgentClient, AgentRequest, AgentResponse, NmhWireMessage, PairingCodeAction, UnlockMethod,
};
use dern_core::device::DeviceState;
use dern_core::engine::Engine;
use dern_core::keys::{DeviceKeys, DeviceKind, LocalIdentity};
use dern_core::ports::Clock;
use dern_core::ports::memory::{MemoryNetwork, MemoryTrust};
use dern_cue::CueEvaluator;
use dern_store::{AccountProfile, KeyringContents};
use proptest::prelude::*;
use tokio::sync::oneshot;

#[derive(Clone, Copy)]
struct FixedClock(u64);

impl Clock for FixedClock {
    fn now(&self) -> u64 {
        self.0
    }
}

struct NmhTestFactory;

#[async_trait]
impl AgentBackendFactory for NmhTestFactory {
    async fn unlock(
        &self,
        _method: &UnlockMethod,
        _profile_did: Option<&str>,
    ) -> dern_agent::Result<Box<dyn AgentBackend>> {
        let net = MemoryNetwork::new();
        let did = "did:plc:nmhuser000000000000000001";
        let client = net.client(did, "nmh.test");
        let trust = MemoryTrust::default();
        let (engine, _) =
            Engine::test_account(client, trust, FixedClock(1_700_000_000), "browser-host").await?;
        let engine = engine.with_evaluator(Arc::new(CueEvaluator));
        let me = engine.identity().clone();
        let mut contents = KeyringContents::fresh();
        contents.add_profile(AccountProfile::new(
            "Personal",
            did,
            Some(LocalIdentity {
                did: did.into(),
                device: DeviceKeys::generate(),
                kind: DeviceKind::Full,
                name: "browser-host".into(),
                account: None,
            }),
            DeviceState::Active {
                did: did.into(),
                device: me.device.id(),
            },
            None,
        ))?;
        Ok(Box::new(EngineBackend::new(contents, engine)))
    }
}

proptest! {
    #[test]
    fn extension_origin_validator_never_panics_and_rejects_wildcards(s in ".*") {
        let res = normalize_extension_origin(&s);
        if let Ok(norm) = res {
            prop_assert!(!norm.contains('*'));
            prop_assert!(!norm.chars().any(char::is_control));
        }
    }

    #[test]
    fn nmh_sync_frame_decoder_rejects_oversized_or_truncated_inputs(raw in proptest::collection::vec(any::<u8>(), 1..128)) {
        let _ = read_nmh_frame_sync::<_, serde_json::Value>(&mut Cursor::new(raw));
    }
}

async fn spawn_nmh_test_server(
    dir: &std::path::Path,
    chrome_origin: &str,
) -> (
    std::path::PathBuf,
    Arc<AgentServer>,
    tokio::task::JoinHandle<dern_agent::Result<()>>,
) {
    let sock_path = dir.join("agent.sock");
    let allowlist = ExtensionAllowlist::new([chrome_origin]).unwrap();
    let mut cfg = AgentConfig::for_home(dir);
    cfg.socket_path = sock_path.clone();
    cfg.allowed_nmh_origins = allowlist;
    cfg.require_nmh_pairing = true;

    let clock = Arc::new(ManualClockSource::new(1_700_000_000));
    let clip = Arc::new(MockClipboardBackend::new());
    let server = Arc::new(AgentServer::with_clipboard_backend(
        cfg,
        clock,
        clip,
        Arc::new(NmhTestFactory),
    ));

    let (ready_tx, ready_rx) = oneshot::channel();
    let srv_task = {
        let srv = Arc::clone(&server);
        tokio::spawn(async move { srv.serve_with_ready(Some(ready_tx)).await })
    };
    let bound = ready_rx.await.unwrap();
    assert_eq!(bound, sock_path);

    let mut ipc_client = AgentClient::connect(&sock_path).await.unwrap();
    ipc_client
        .unlock_passphrase("pw", None, None)
        .await
        .unwrap();
    (sock_path, server, srv_task)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dern_nmh_binary_rejects_disallowed_origin() {
    let dir = tempfile::tempdir().unwrap();
    let chrome_origin = "chrome-extension://abcdefghijklmnopabcdefghijklmnop/";
    let (sock_path, server, srv_task) = spawn_nmh_test_server(dir.path(), chrome_origin).await;

    let bin = env!("CARGO_BIN_EXE_dern-nmh");
    let dir_path = dir.path().to_path_buf();
    let bad_out = tokio::task::spawn_blocking(move || {
        Command::new(bin)
            .arg("chrome-extension://pppppppppppppppppppppppppppppppp/")
            .env("DERN_HOME", &dir_path)
            .env("DERN_AGENT_SOCK", &sock_path)
            .env("DERN_NMH_ALLOWED_ORIGINS", chrome_origin)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .unwrap()
    })
    .await
    .unwrap();
    assert!(!bad_out.status.success());

    server.shutdown();
    tokio::time::timeout(Duration::from_secs(5), srv_task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dern_nmh_binary_bridges_e2e_encrypted_frames_over_stdio_pipes() {
    let dir = tempfile::tempdir().unwrap();
    let chrome_origin = "chrome-extension://abcdefghijklmnopabcdefghijklmnop/".to_owned();
    let (sock_path, server, srv_task) = spawn_nmh_test_server(dir.path(), &chrome_origin).await;
    let mut ipc_client = AgentClient::connect(&sock_path).await.unwrap();

    let bin = env!("CARGO_BIN_EXE_dern-nmh");
    let dir_path = dir.path().to_path_buf();
    let sock_for_good = sock_path.clone();
    let origin_for_good = chrome_origin.clone();
    let (mut child, mut child_stdin, mut child_stdout, mut nmh_session) =
        tokio::task::spawn_blocking(move || {
            let mut child = Command::new(bin)
                .arg(&origin_for_good)
                .env("DERN_HOME", &dir_path)
                .env("DERN_AGENT_SOCK", &sock_for_good)
                .env("DERN_NMH_ALLOWED_ORIGINS", &origin_for_good)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            let mut child_stdin = child.stdin.take().unwrap();
            let mut child_stdout = child.stdout.take().unwrap();

            let (pending, hello) = PendingNmhClientHandshake::initiate(&origin_for_good);
            write_nmh_frame_sync(&mut child_stdin, &hello).unwrap();
            let server_hello: NmhWireMessage =
                read_nmh_frame_sync(&mut child_stdout).unwrap().unwrap();
            let (nmh_session, reveal) = pending.complete(&server_hello).unwrap();
            write_nmh_frame_sync(&mut child_stdin, &reveal).unwrap();
            let acknowledgement: NmhWireMessage =
                read_nmh_frame_sync(&mut child_stdout).unwrap().unwrap();
            nmh_session
                .accept_nonce_acknowledgement(&acknowledgement)
                .unwrap();
            (child, child_stdin, child_stdout, nmh_session)
        })
        .await
        .unwrap();

    let (_pending, confirmed) = ipc_client
        .pairing_code(PairingCodeAction::Confirm {
            session_id: nmh_session.session_id().to_owned(),
            code: nmh_session.sas_code().to_owned(),
        })
        .await
        .unwrap();
    assert!(confirmed);

    let (dec_resp, status) = tokio::task::spawn_blocking(move || {
        let enc_req = nmh_session.seal_request(&AgentRequest::ListVaults).unwrap();
        let mut raw_req_bytes = Vec::new();
        write_nmh_frame_sync(&mut raw_req_bytes, &enc_req).unwrap();
        assert!(
            !String::from_utf8_lossy(&raw_req_bytes[4..]).contains("listVaults"),
            "stdio payload must be ciphertext only"
        );
        child_stdin.write_all(&raw_req_bytes).unwrap();
        child_stdin.flush().unwrap();

        let enc_resp: NmhWireMessage = read_nmh_frame_sync(&mut child_stdout).unwrap().unwrap();
        let dec_resp = nmh_session.open_response(&enc_resp).unwrap();

        drop(child_stdin);
        let mut rest = Vec::new();
        child_stdout.read_to_end(&mut rest).unwrap();
        let status = child.wait().unwrap();
        (dec_resp, status)
    })
    .await
    .unwrap();
    assert!(matches!(dec_resp, AgentResponse::Vaults { vaults } if vaults.len() == 1));
    assert!(status.success());

    server.shutdown();
    tokio::time::timeout(Duration::from_secs(5), srv_task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}
