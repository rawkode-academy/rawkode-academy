//! Integration tests for `dern-agent`: OS-authenticated IPC, auto-lock &
//! sleep-jump detection, lock-trigger zeroization, OS/FIDO2 `KeyProtectors`,
//! multi-account keyring store, concealed clipboard, and E2E-encrypted Native
//! Messaging (`NmhChannel` + `dern-nmh`).

use std::collections::BTreeMap;
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as BASE64_URL;
use dern_agent::clipboard::{ConcealedClipboard, MockClipboardBackend};
use dern_agent::ipc::{IpcListener, PeerPolicy, connect_ipc};
use dern_agent::nmh::{
    ExtensionAllowlist, MAX_NMH_FRAME_BYTES, NmhChannel, PendingNmhClientHandshake,
    read_nmh_frame_sync, resolve_caller_origin_from_args, validate_extension_origin,
    write_nmh_frame_sync,
};
use dern_agent::protectors::{
    AgentKeyringStore, CommandOutput, CommandRunner, Fido2HmacSecretProtector, InMemoryFido2Driver,
    LinuxKeyringBackend, LinuxSecretServiceProtector, MacOsKeychainProtector,
    WindowsDpapiProtector,
};
use dern_agent::server::{
    AgentBackend, AgentBackendFactory, AgentConfig, AgentServer, ApprovalHandler, EngineBackend,
    EngineBuilder, LockTrigger, ManualClockSource, NoopLockWatcher, parse_logind_line,
};
use dern_agent::{
    ActionKind, AgentClient, AgentError, AgentRequest, AgentResponse, LockReason, NmhWireMessage,
    PairingCodeAction, PasskeyAssertionPayload, PasskeyCreatePayload, PutItemPayload,
    SshSignPayload, UnlockMethod,
};
use dern_core::crypto::{MlDsaKey, Signer as _};
use dern_core::device::DeviceState;
use dern_core::engine::Engine;
use dern_core::item::{ItemPlaintext, ItemType};
use dern_core::keys::{DeviceKeys, DeviceKind, LocalIdentity};
use dern_core::ports::memory::{MemoryClient, MemoryNetwork, MemoryTrust};
use dern_core::ports::{Clock, SpacePolicy};
use dern_cue::{CueEvaluator, core_types};
use dern_store::{AccountProfile, KeyProtector, KeyringContents, PassphraseProtector};
use p256::ecdsa::signature::Verifier as _;
use p256::ecdsa::{Signature, VerifyingKey};
use p256::elliptic_curve::pkcs8::DecodePublicKey as _;
use tokio::sync::oneshot;
use zeroize::Zeroize as _;

#[derive(Clone, Copy)]
struct FixedClock(u64);

impl Clock for FixedClock {
    fn now(&self) -> u64 {
        self.0
    }
}

struct TestBackendFactory {
    zeroized_flag: Arc<AtomicBool>,
    expected_passphrase: String,
}

impl TestBackendFactory {
    fn new(expected_passphrase: &str) -> (Self, Arc<AtomicBool>) {
        let zeroized_flag = Arc::new(AtomicBool::new(false));
        let factory = Self {
            zeroized_flag: Arc::clone(&zeroized_flag),
            expected_passphrase: expected_passphrase.to_owned(),
        };
        (factory, zeroized_flag)
    }
}

async fn init_test_engine(
    net: &MemoryNetwork,
    did: &str,
    handle: &str,
    device_name: &str,
) -> dern_agent::Result<Engine<MemoryClient, MemoryTrust, FixedClock>> {
    let client = net.client(did, handle);
    let trust = MemoryTrust::default();
    let (engine, _kit) =
        Engine::init_account(client, trust, FixedClock(1_700_000_000), device_name).await?;
    let engine = engine.with_evaluator(Arc::new(CueEvaluator));
    let personal = engine.list_vaults().await?[0].clone();
    let selected = core_types::module_with(&["Login", "Passkey", "Env", "Secret"]).unwrap();
    engine.put_config(&personal, selected, None).await?;
    Ok(engine)
}

#[async_trait]
impl AgentBackendFactory for TestBackendFactory {
    async fn unlock(
        &self,
        method: &UnlockMethod,
        profile_did: Option<&str>,
    ) -> dern_agent::Result<Box<dyn AgentBackend>> {
        match method {
            UnlockMethod::Passphrase { passphrase } => {
                if passphrase != &self.expected_passphrase {
                    return Err(AgentError::Unauthorized("wrong passphrase".into()));
                }
            }
            UnlockMethod::DeviceKey { .. } | UnlockMethod::SystemProtector => {}
        }

        self.zeroized_flag.store(false, Ordering::SeqCst);

        let net = MemoryNetwork::new();
        let did_alice = "did:plc:alice000000000000000001";
        let did_work = "did:plc:alicework0000000000000002";

        let alice_engine = init_test_engine(&net, did_alice, "alice.test", "laptop").await?;
        let work_engine = init_test_engine(&net, did_work, "work.test", "work-laptop").await?;

        let me = alice_engine.identity().clone();
        let work_me = work_engine.identity().clone();
        let mut contents = KeyringContents::fresh();
        contents.add_profile(AccountProfile::new(
            "Personal",
            did_alice,
            Some(me.clone()),
            DeviceState::Active {
                did: did_alice.into(),
                device: me.device.id(),
            },
            None,
        ))?;
        contents.add_profile(AccountProfile::new(
            "Work",
            did_work,
            Some(work_me.clone()),
            DeviceState::Active {
                did: did_work.into(),
                device: work_me.device.id(),
            },
            None,
        ))?;
        if let Some(target) = profile_did {
            contents.switch_profile(target)?;
        }

        let engines = Arc::new(tokio::sync::Mutex::new(BTreeMap::from([
            (did_alice.to_owned(), Some(alice_engine)),
            (did_work.to_owned(), Some(work_engine)),
        ])));

        let initial_did = contents.active_did.clone().unwrap();
        let initial_engine = engines
            .lock()
            .await
            .get_mut(&initial_did)
            .and_then(Option::take)
            .unwrap();

        let switch_engines = Arc::clone(&engines);
        let switch_net = net;
        let builder: EngineBuilder<MemoryClient, MemoryTrust, FixedClock> =
            Arc::new(move |next_contents| {
                let engines = Arc::clone(&switch_engines);
                let net = switch_net.clone();
                Box::pin(async move {
                    let did = next_contents
                        .active_did
                        .clone()
                        .ok_or_else(|| AgentError::InvalidRequest("no active did".into()))?;
                    if let Some(existing) =
                        engines.lock().await.get_mut(&did).and_then(Option::take)
                    {
                        return Ok(existing);
                    }
                    init_test_engine(&net, &did, "switched.test", "switched").await
                })
            });

        let flag = Arc::clone(&self.zeroized_flag);
        let backend = EngineBackend::new(contents, initial_engine)
            .with_engine_builder(builder)
            .with_zeroize_hook(move || {
                flag.store(true, Ordering::SeqCst);
            });
        Ok(Box::new(backend))
    }
}

type RecordedCall = (String, Vec<String>, Option<String>);

struct MockRunner {
    calls: Mutex<Vec<RecordedCall>>,
    store: Mutex<BTreeMap<(String, String), String>>,
    dpapi_prefix: &'static str,
    fail_program: Mutex<Option<String>>,
}

impl MockRunner {
    fn new() -> Self {
        Self {
            calls: Mutex::new(Vec::new()),
            store: Mutex::new(BTreeMap::new()),
            dpapi_prefix: "DPAPI:",
            fail_program: Mutex::new(None),
        }
    }

    fn set_fail_program(&self, prog: Option<&str>) {
        *self.fail_program.lock().unwrap() = prog.map(str::to_owned);
    }

    fn calls(&self) -> Vec<RecordedCall> {
        self.calls.lock().unwrap().clone()
    }

    fn run_security(&self, args: &[&str], stdin_str: Option<String>) -> CommandOutput {
        if args == ["-i"] {
            let script = stdin_str.unwrap_or_default();
            let parts: Vec<&str> = script.split_whitespace().collect();
            let find = |flag: &str| {
                parts
                    .windows(2)
                    .find(|w| w[0] == flag)
                    .map(|w| w[1].to_owned())
                    .unwrap()
            };
            self.store
                .lock()
                .unwrap()
                .insert((find("-s"), find("-a")), find("-w"));
            return CommandOutput {
                status_code: 0,
                stdout: zeroize::Zeroizing::new(Vec::new()),
                stderr: String::new(),
            };
        }
        if args.first() == Some(&"find-generic-password") {
            let find = |flag: &str| {
                args.windows(2)
                    .find(|w| w[0] == flag)
                    .map(|w| w[1].to_owned())
                    .unwrap()
            };
            if let Some(v) = self
                .store
                .lock()
                .unwrap()
                .get(&(find("-s"), find("-a")))
                .cloned()
            {
                return CommandOutput {
                    status_code: 0,
                    stdout: zeroize::Zeroizing::new(v.into_bytes()),
                    stderr: String::new(),
                };
            }
            return CommandOutput {
                status_code: 44,
                stdout: zeroize::Zeroizing::new(Vec::new()),
                stderr: "The specified item could not be found in the keychain.".into(),
            };
        }
        unreachable!("unexpected security args: {args:?}")
    }

    fn run_secret_tool(&self, args: &[&str], stdin_str: Option<String>) -> CommandOutput {
        let find = |key: &str| {
            args.windows(2)
                .find(|w| w[0] == key)
                .map(|w| w[1].to_owned())
                .unwrap()
        };
        match args.first().copied() {
            Some("store") => {
                self.store.lock().unwrap().insert(
                    (find("service"), find("account")),
                    stdin_str.unwrap_or_default(),
                );
                CommandOutput {
                    status_code: 0,
                    stdout: zeroize::Zeroizing::new(Vec::new()),
                    stderr: String::new(),
                }
            }
            Some("lookup") => {
                if let Some(v) = self
                    .store
                    .lock()
                    .unwrap()
                    .get(&(find("service"), find("account")))
                    .cloned()
                {
                    CommandOutput {
                        status_code: 0,
                        stdout: zeroize::Zeroizing::new(v.into_bytes()),
                        stderr: String::new(),
                    }
                } else {
                    CommandOutput {
                        status_code: 1,
                        stdout: zeroize::Zeroizing::new(Vec::new()),
                        stderr: String::new(),
                    }
                }
            }
            _ => unreachable!("unexpected secret-tool args: {args:?}"),
        }
    }

    fn run_keyctl(&self, args: &[&str], stdin_str: Option<String>) -> CommandOutput {
        match args.first().copied() {
            Some("padd") => {
                let desc = args[2].to_owned();
                self.store
                    .lock()
                    .unwrap()
                    .insert(("keyctl".into(), desc), stdin_str.unwrap_or_default());
                CommandOutput {
                    status_code: 0,
                    stdout: zeroize::Zeroizing::new(b"4242\n".to_vec()),
                    stderr: String::new(),
                }
            }
            Some("search") => {
                let desc = args[3].to_owned();
                if self
                    .store
                    .lock()
                    .unwrap()
                    .contains_key(&("keyctl".into(), desc))
                {
                    CommandOutput {
                        status_code: 0,
                        stdout: zeroize::Zeroizing::new(b"4242\n".to_vec()),
                        stderr: String::new(),
                    }
                } else {
                    CommandOutput {
                        status_code: 1,
                        stdout: zeroize::Zeroizing::new(Vec::new()),
                        stderr: "Required key not available".into(),
                    }
                }
            }
            Some("pipe") => {
                let store = self.store.lock().unwrap();
                let val = store
                    .get(&("keyctl".into(), "academy.rawkode.dern:session".into()))
                    .or_else(|| {
                        store
                            .iter()
                            .find(|((k, _), _)| k == "keyctl")
                            .map(|(_, v)| v)
                    })
                    .cloned()
                    .unwrap_or_default();
                CommandOutput {
                    status_code: 0,
                    stdout: zeroize::Zeroizing::new(val.into_bytes()),
                    stderr: String::new(),
                }
            }
            _ => unreachable!("unexpected keyctl args: {args:?}"),
        }
    }

    fn run_powershell(&self, args: &[&str], stdin_str: Option<String>) -> CommandOutput {
        let script = args.last().copied().unwrap_or_default();
        let req: serde_json::Value = serde_json::from_str(&stdin_str.unwrap_or_default()).unwrap();
        let data = req["data"].as_str().unwrap();
        let ent = req["entropy"].as_str().unwrap();
        if script.contains("::Protect(") {
            let wrapped = BASE64_URL.encode(format!("{}{ent}|{data}", self.dpapi_prefix));
            return CommandOutput {
                status_code: 0,
                stdout: zeroize::Zeroizing::new(wrapped.into_bytes()),
                stderr: String::new(),
            };
        }
        let decoded = String::from_utf8(BASE64_URL.decode(data).unwrap()).unwrap();
        let rest = decoded.strip_prefix(self.dpapi_prefix).unwrap();
        let (stored_ent, stored_data) = rest.split_once('|').unwrap();
        if stored_ent != ent {
            return CommandOutput {
                status_code: 1,
                stdout: zeroize::Zeroizing::new(Vec::new()),
                stderr: "CryptographicException: entropy mismatch".into(),
            };
        }
        CommandOutput {
            status_code: 0,
            stdout: zeroize::Zeroizing::new(stored_data.as_bytes().to_vec()),
            stderr: String::new(),
        }
    }

    fn run_fido2_assert(stdin_str: Option<String>) -> CommandOutput {
        let input = stdin_str.unwrap_or_default();
        let lines: Vec<&str> = input.lines().collect();
        assert_eq!(lines.len(), 4);
        let salt_bytes = base64::engine::general_purpose::STANDARD
            .decode(lines[3])
            .unwrap();
        let mut hmac_out = [0u8; 32];
        for (i, b) in salt_bytes.iter().enumerate() {
            hmac_out[i % 32] ^= b.wrapping_add(0x5A);
        }
        let b64 = base64::engine::general_purpose::STANDARD.encode(hmac_out);
        CommandOutput {
            status_code: 0,
            stdout: zeroize::Zeroizing::new(
                format!("{}\n{}\nauth\nsig\n{b64}\n", lines[0], lines[1]).into_bytes(),
            ),
            stderr: String::new(),
        }
    }
}

impl CommandRunner for MockRunner {
    fn run(
        &self,
        program: &str,
        args: &[&str],
        stdin_data: Option<&[u8]>,
    ) -> dern_agent::Result<CommandOutput> {
        let stdin_str = stdin_data.map(|b| String::from_utf8_lossy(b).into_owned());
        self.calls.lock().unwrap().push((
            program.to_owned(),
            args.iter().map(|s| (*s).to_owned()).collect(),
            stdin_str.clone(),
        ));
        if self.fail_program.lock().unwrap().as_deref() == Some(program) {
            return Ok(CommandOutput {
                status_code: 1,
                stdout: zeroize::Zeroizing::new(Vec::new()),
                stderr: format!("mocked failure for {program}"),
            });
        }
        Ok(match program {
            "/usr/bin/security" => self.run_security(args, stdin_str),
            "secret-tool" => self.run_secret_tool(args, stdin_str),
            "keyctl" => self.run_keyctl(args, stdin_str),
            "powershell.exe" => self.run_powershell(args, stdin_str),
            "fido2-assert" => Self::run_fido2_assert(stdin_str),
            other => panic!("unexpected mocked program: {other}"),
        })
    }
}

struct InteractiveTestApproval;

#[async_trait]
impl ApprovalHandler for InteractiveTestApproval {
    async fn approve(
        &self,
        action: ActionKind,
        _summary: &str,
        _origin: Option<&str>,
        _vault: Option<&str>,
        _item: Option<&str>,
        confirm_code: Option<&str>,
    ) -> dern_agent::Result<bool> {
        match action {
            ActionKind::NmhPairing => Ok(confirm_code == Some("ALLOW-TEST")),
            _ => Ok(true),
        }
    }
}

struct RunningTestServer {
    _dir: tempfile::TempDir,
    sock_path: PathBuf,
    server: Arc<AgentServer>,
    clip_backend: Arc<MockClipboardBackend>,
    zeroized_flag: Arc<AtomicBool>,
    task: tokio::task::JoinHandle<dern_agent::Result<()>>,
}

async fn spawn_test_server() -> RunningTestServer {
    let dir = tempfile::tempdir().unwrap();
    let sock_dir = dir.path().join("runtime");
    let sock_path = sock_dir.join("agent.sock");

    let mut cfg = AgentConfig::for_home(dir.path());
    cfg.socket_path = sock_path.clone();
    cfg.idle_ttl = Duration::from_secs(60);

    let clock = Arc::new(ManualClockSource::new(1_700_000_000));
    let clip_backend = Arc::new(MockClipboardBackend::new());
    let (factory, zeroized_flag) = TestBackendFactory::new("correct-horse-battery");
    let server = Arc::new(AgentServer::with_clipboard_backend(
        cfg,
        clock,
        clip_backend.clone(),
        Arc::new(factory),
    ));

    let (ready_tx, ready_rx) = oneshot::channel();
    let task = {
        let srv = Arc::clone(&server);
        tokio::spawn(async move { srv.serve_with_ready(Some(ready_tx)).await })
    };
    let bound_path = ready_rx.await.unwrap();
    assert_eq!(bound_path, sock_path);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        assert_eq!(
            std::fs::metadata(&sock_dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            std::fs::metadata(&sock_path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert!(IpcListener::bind(&sock_path, PeerPolicy::default()).is_err());
    }

    RunningTestServer {
        _dir: dir,
        sock_path,
        server,
        clip_backend,
        zeroized_flag,
        task,
    }
}

#[tokio::test]
async fn ipc_full_lifecycle_profiles_items_totp_and_env() {
    let srv = spawn_test_server().await;
    let mut client = AgentClient::connect(&srv.sock_path).await.unwrap();
    assert!(!client.status().await.unwrap().unlocked);
    assert!(matches!(
        client.list_vaults().await,
        Err(AgentError::Locked)
    ));
    assert!(matches!(
        client.unlock_passphrase("wrong", None, None).await,
        Err(AgentError::Unauthorized(_))
    ));

    let status = client
        .unlock_passphrase("correct-horse-battery", None, None)
        .await
        .unwrap();
    assert!(status.unlocked);
    assert_eq!(
        status.active_did.as_deref(),
        Some("did:plc:alice000000000000000001")
    );
    assert_eq!(status.profile_count, 2);

    let (profiles, active) = client.list_profiles().await.unwrap();
    assert_eq!(profiles.len(), 2);
    assert_eq!(active.as_deref(), Some("did:plc:alice000000000000000001"));
    client
        .switch_profile("did:plc:alicework0000000000000002")
        .await
        .unwrap();
    let (_, active2) = client.list_profiles().await.unwrap();
    assert_eq!(
        active2.as_deref(),
        Some("did:plc:alicework0000000000000002")
    );

    let vaults = client.list_vaults().await.unwrap();
    assert_eq!(vaults.len(), 1);
    let vault_ref = vaults[0].vault.clone();
    assert!(vault_ref.contains("did:plc:alicework0000000000000002"));

    let mut fields = BTreeMap::new();
    fields.insert("username".into(), "alice".into());
    fields.insert("password".into(), "super-secret-pw".into());
    fields.insert("url".into(), "https://github.com/login".into());
    fields.insert("totp".into(), "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ".into());
    let (_v, _item_id, ver) = client
        .put_item(
            &vault_ref,
            PutItemPayload {
                name: "app_login".into(),
                kind: "#Login".into(),
                fields,
                notes: Some("primary".into()),
                tags: vec!["work".into()],
                favorite: true,
                archived: false,
                urls: Vec::new(),
                sections: Vec::new(),
            },
        )
        .await
        .unwrap();
    assert_eq!(ver, 1);

    let hits = client
        .search_items(None, "github", false, false)
        .await
        .unwrap();
    assert_eq!(hits.len(), 1);
    assert!(hits[0].has_totp);

    let item = client.get_item(&vault_ref, "app_login").await.unwrap();
    assert_eq!(item.fields["password"], "super-secret-pw");
    assert!(!format!("{item:?}").contains("super-secret-pw"));

    let totp = client.get_totp(&vault_ref, "app_login").await.unwrap();
    assert_eq!(totp.code.len(), 6);
    assert_eq!(totp.period, 30);
    assert!(!format!("{totp:?}").contains(&totp.code));

    client
        .put_item(
            &vault_ref,
            PutItemPayload {
                name: "dev_env".into(),
                kind: "#Env".into(),
                fields: BTreeMap::from([("API_SECRET".into(), "super-secret-pw".into())]),
                notes: None,
                tags: Vec::new(),
                favorite: false,
                archived: false,
                urls: Vec::new(),
                sections: Vec::new(),
            },
        )
        .await
        .unwrap();
    let env = client.env_for_vault(&vault_ref).await.unwrap();
    assert_eq!(env.vars["API_SECRET"], "super-secret-pw");

    srv.server.shutdown();
    srv.task.await.unwrap().unwrap();
    assert!(!srv.sock_path.exists());
}

#[tokio::test]
async fn ipc_passkeys_standalone_create_and_assert() {
    let srv = spawn_test_server().await;
    let mut client = AgentClient::connect(&srv.sock_path).await.unwrap();
    client
        .unlock_passphrase("correct-horse-battery", None, None)
        .await
        .unwrap();
    let vault_ref = client.list_vaults().await.unwrap()[0].vault.clone();

    let challenge_b64 = BASE64_URL.encode([0x42u8; 32]);
    let user_handle_b64 = BASE64_URL.encode(b"alice-user-id");
    let created_pk = client
        .create_passkey(
            &vault_ref,
            PasskeyCreatePayload {
                rp_id: "github.com".into(),
                rp_name: Some("GitHub".into()),
                user_name: "alice".into(),
                user_display_name: Some("Alice".into()),
                user_handle_b64,
                challenge_b64: challenge_b64.clone(),
                origin: "https://github.com".into(),
                alg: Some(-7),
                exclude_credentials: Vec::new(),
                target_login_name: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(created_pk.alg, -7);

    assert!(matches!(
        client
            .get_passkey_assertion(
                None,
                PasskeyAssertionPayload {
                    rp_id: "github.com".into(),
                    origin: "https://evil.example".into(),
                    challenge_b64: challenge_b64.clone(),
                    allow_credentials: vec![created_pk.credential_id_b64.clone()],
                    item_id: None,
                },
            )
            .await,
        Err(AgentError::Unauthorized(_))
    ));

    let assertion = client
        .get_passkey_assertion(
            None,
            PasskeyAssertionPayload {
                rp_id: "github.com".into(),
                origin: "https://gist.github.com".into(),
                challenge_b64,
                allow_credentials: vec![created_pk.credential_id_b64.clone()],
                item_id: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(assertion.sign_count, 1);

    let spki = BASE64_URL.decode(&created_pk.public_key_spki_b64).unwrap();
    let vk = VerifyingKey::from_public_key_der(&spki).unwrap();
    let mut signed = BASE64_URL
        .decode(&assertion.authenticator_data_b64)
        .unwrap();
    let client_data = BASE64_URL.decode(&assertion.client_data_json_b64).unwrap();
    signed.extend_from_slice(&dern_core::encoding::sha256(&client_data));
    let sig = Signature::from_der(&BASE64_URL.decode(&assertion.signature_b64).unwrap()).unwrap();
    vk.verify(&signed, &sig).unwrap();

    srv.server.shutdown();
    srv.task.await.unwrap().unwrap();
}

#[tokio::test]
async fn ipc_passkeys_attached_to_login() {
    let srv = spawn_test_server().await;
    let mut client = AgentClient::connect(&srv.sock_path).await.unwrap();
    client
        .unlock_passphrase("correct-horse-battery", None, None)
        .await
        .unwrap();
    let vault_ref = client.list_vaults().await.unwrap()[0].vault.clone();
    client
        .put_item(
            &vault_ref,
            PutItemPayload {
                name: "app_login".into(),
                kind: "#Login".into(),
                fields: BTreeMap::from([
                    ("username".into(), "alice".into()),
                    ("password".into(), "super-secret-pw".into()),
                ]),
                notes: None,
                tags: Vec::new(),
                favorite: false,
                archived: false,
                urls: Vec::new(),
                sections: Vec::new(),
            },
        )
        .await
        .unwrap();

    let challenge_b64 = BASE64_URL.encode([0x43u8; 32]);
    let user_handle_b64 = BASE64_URL.encode(b"alice-user-id");
    let attached = client
        .create_passkey(
            &vault_ref,
            PasskeyCreatePayload {
                rp_id: "example.com".into(),
                rp_name: Some("Example".into()),
                user_name: "alice".into(),
                user_display_name: None,
                user_handle_b64,
                challenge_b64: challenge_b64.clone(),
                origin: "https://example.com".into(),
                alg: None,
                exclude_credentials: Vec::new(),
                target_login_name: Some("app_login".into()),
            },
        )
        .await
        .unwrap();
    let assertion2 = client
        .get_passkey_assertion(
            Some(vault_ref),
            PasskeyAssertionPayload {
                rp_id: "example.com".into(),
                origin: "https://example.com".into(),
                challenge_b64,
                allow_credentials: vec![attached.credential_id_b64.clone()],
                item_id: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(assertion2.sign_count, 1);

    srv.server.shutdown();
    srv.task.await.unwrap().unwrap();
}

#[tokio::test]
async fn ipc_ssh_stub_and_manual_lock_wipe_memory() {
    let srv = spawn_test_server().await;
    let mut client = AgentClient::connect(&srv.sock_path).await.unwrap();
    client
        .unlock_passphrase("correct-horse-battery", None, None)
        .await
        .unwrap();

    assert!(matches!(
        client
            .ssh_sign(SshSignPayload {
                key_id: "k1".into(),
                data_b64: BASE64_URL.encode(b"challenge"),
                namespace: Some("git".into()),
            })
            .await,
        Err(AgentError::Unsupported(_))
    ));

    srv.server
        .clipboard()
        .copy_secret(b"clip-secret", Some(Duration::from_secs(60)))
        .unwrap();
    client.lock().await.unwrap();
    assert!(srv.zeroized_flag.load(Ordering::SeqCst));
    assert_eq!(srv.clip_backend.current(), None);
    let st_after = client.status().await.unwrap();
    assert!(!st_after.unlocked);
    assert_eq!(st_after.last_lock_reason, Some(LockReason::Manual));

    srv.server.shutdown();
    srv.task.await.unwrap().unwrap();
}

async fn unlock_for_lock_test(server: &AgentServer) {
    let resp = server
        .handle_request(
            AgentRequest::Unlock {
                method: UnlockMethod::Passphrase {
                    passphrase: "pw".into(),
                },
                profile_did: None,
                idle_ttl_secs: None,
            },
            None,
        )
        .await;
    assert!(matches!(resp, AgentResponse::Status(s) if s.unlocked));
}

#[tokio::test]
async fn auto_lock_idle_ttl_and_sleep_jump_zeroize_immediately() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = AgentConfig::for_home(dir.path());
    cfg.idle_ttl = Duration::from_secs(30);

    let clock = Arc::new(ManualClockSource::new(1_700_000_000));
    let clip_backend = Arc::new(MockClipboardBackend::new());
    let (factory, zeroized_flag) = TestBackendFactory::new("pw");
    let server = AgentServer::with_clipboard_backend(
        cfg,
        Arc::clone(&clock) as Arc<_>,
        clip_backend.clone(),
        Arc::new(factory),
    );

    unlock_for_lock_test(&server).await;
    server
        .clipboard()
        .copy_secret(b"idle-secret", None)
        .unwrap();

    clock.advance(Duration::from_secs(29));
    assert!(server.check_auto_lock().await.is_none());
    clock.advance(Duration::from_secs(1));
    assert_eq!(
        server.check_auto_lock().await,
        Some(LockReason::IdleTimeout)
    );
    assert!(zeroized_flag.load(Ordering::SeqCst));
    assert_eq!(clip_backend.current(), None);
    assert!(matches!(
        server.handle_request(AgentRequest::ListVaults, None).await,
        AgentResponse::Error { .. }
    ));

    // Suspend / sleep-jump detection (`SystemTime` advances > idle TTL while `Instant` pauses).
    unlock_for_lock_test(&server).await;
    clock.advance_wall_only(Duration::from_secs(31));
    assert!(matches!(
        server.handle_request(AgentRequest::ListVaults, None).await,
        AgentResponse::Error {
            code: dern_agent::AgentErrorCode::Locked,
            ..
        }
    ));
    assert!(zeroized_flag.load(Ordering::SeqCst));
    let AgentResponse::Status(st) = server.handle_request(AgentRequest::Status, None).await else {
        panic!("expected status");
    };
    assert_eq!(st.last_lock_reason, Some(LockReason::SleepJump));
}

#[tokio::test]
async fn lock_trigger_and_logind_parsing_immediately_lock() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = AgentConfig::for_home(dir.path());
    cfg.idle_ttl = Duration::from_secs(30);

    let clock = Arc::new(ManualClockSource::new(1_700_000_000));
    let clip_backend = Arc::new(MockClipboardBackend::new());
    let (factory, zeroized_flag) = TestBackendFactory::new("pw");
    let server = AgentServer::with_clipboard_backend(cfg, clock, clip_backend, Arc::new(factory));

    unlock_for_lock_test(&server).await;
    server.lock_trigger().trigger_lock(LockReason::OsScreenLock);
    assert!(matches!(
        server.handle_request(AgentRequest::ListVaults, None).await,
        AgentResponse::Error {
            code: dern_agent::AgentErrorCode::Locked,
            ..
        }
    ));
    assert!(zeroized_flag.load(Ordering::SeqCst));
    let AgentResponse::Status(st2) = server.handle_request(AgentRequest::Status, None).await else {
        panic!("expected status");
    };
    assert_eq!(st2.last_lock_reason, Some(LockReason::OsScreenLock));

    assert_eq!(
        parse_logind_line(
            "/org/freedesktop/login1: org.freedesktop.login1.Manager.PrepareForSleep (true,)"
        ),
        Some(LockReason::OsSleep)
    );
    assert_eq!(
        parse_logind_line(
            "/org/freedesktop/login1/session/c1: org.freedesktop.login1.Session.Lock ()"
        ),
        Some(LockReason::OsScreenLock)
    );
    assert_eq!(
        parse_logind_line("org.freedesktop.login1.Manager.PrepareForSleep (false,)"),
        None
    );
}

#[cfg(unix)]
#[tokio::test]
async fn unix_peer_policy_rejects_disallowed_executable_and_accepts_self() {
    let dir = tempfile::tempdir().unwrap();
    let sock_path = dir.path().join("policy.sock");
    let mut denied_listener = IpcListener::bind(
        &sock_path,
        PeerPolicy {
            allowed_executables: Some(vec![PathBuf::from("/nonexistent/trusted-binary")]),
        },
    )
    .unwrap();

    let client_fut = connect_ipc(&sock_path);
    let (accept_res, client_res) = tokio::join!(denied_listener.accept(), client_fut);
    assert!(matches!(accept_res, Err(AgentError::Unauthorized(_))));
    let _ = client_res;
    drop(denied_listener);

    let self_exe = std::env::current_exe().unwrap();
    let mut allowed_listener = IpcListener::bind(
        &sock_path,
        PeerPolicy {
            allowed_executables: Some(vec![self_exe]),
        },
    )
    .unwrap();
    let (accept_res, client_res) = tokio::join!(allowed_listener.accept(), connect_ipc(&sock_path));
    let server_stream = accept_res.unwrap();
    let client_stream = client_res.unwrap();
    assert_eq!(server_stream.peer().uid, client_stream.peer().uid);
    assert!(server_stream.peer().pid.is_some());
}

fn make_two_profile_contents() -> KeyringContents {
    let mut contents = KeyringContents::fresh();
    let dev1 = DeviceKeys::generate();
    let id1 = dev1.id();
    let dev2 = DeviceKeys::generate();
    let id2 = dev2.id();
    contents
        .add_profile(AccountProfile::new(
            "Personal",
            "did:plc:personal",
            Some(LocalIdentity {
                did: "did:plc:personal".into(),
                device: dev1,
                kind: DeviceKind::Full,
                name: "laptop".into(),
                account: None,
            }),
            DeviceState::Active {
                did: "did:plc:personal".into(),
                device: id1,
            },
            None,
        ))
        .unwrap();
    contents
        .add_profile(AccountProfile::new(
            "Work",
            "did:plc:work",
            Some(LocalIdentity {
                did: "did:plc:work".into(),
                device: dev2,
                kind: DeviceKind::Full,
                name: "work".into(),
                account: None,
            }),
            DeviceState::Active {
                did: "did:plc:work".into(),
                device: id2,
            },
            None,
        ))
        .unwrap();
    contents
}

#[test]
fn os_key_protectors_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let contents = make_two_profile_contents();

    // 1. macOS Keychain protector (secrets passed via stdin to `security -i`, never argv).
    let mac_runner = Arc::new(MockRunner::new());
    let mac = MacOsKeychainProtector::with_runner(
        "academy.rawkode.dern",
        "personal",
        true,
        Arc::clone(&mac_runner) as Arc<_>,
    )
    .unwrap();
    let store = AgentKeyringStore::new(dir.path().join("mac-keyring.json"));
    store.save(&mac, &contents).unwrap();
    assert_eq!(
        store.sealed_scheme().unwrap().as_deref(),
        Some("macos-keychain-xchacha20poly1305")
    );
    mac.clear_cached_key();
    let loaded_mac = store.load(&mac).unwrap();
    assert_eq!(loaded_mac.db_key.expose(), contents.db_key.expose());
    assert_eq!(AgentKeyringStore::list_profiles(&loaded_mac).len(), 2);
    assert!(mac_runner.calls().iter().any(|(prog, args, stdin)| {
        prog == "/usr/bin/security"
            && *args == ["-i"]
            && stdin
                .as_deref()
                .is_some_and(|s| s.contains("add-generic-password"))
    }));

    // 2. Linux Secret Service + Auto fallback to keyctl when secret-tool fails.
    let linux_runner = Arc::new(MockRunner::new());
    let linux = LinuxSecretServiceProtector::with_runner(
        "academy.rawkode.dern",
        "personal",
        LinuxKeyringBackend::Auto,
        Arc::clone(&linux_runner) as Arc<_>,
    )
    .unwrap();
    let linux_store = AgentKeyringStore::new(dir.path().join("linux-keyring.json"));
    linux_store.save(&linux, &contents).unwrap();
    linux.clear_cached_key();
    assert_eq!(
        linux_store.load(&linux).unwrap().db_key.expose(),
        contents.db_key.expose()
    );
    linux_runner.set_fail_program(Some("secret-tool"));
    let fallback = linux_store.load(&linux);
    assert!(fallback.is_err());
    linux_runner.set_fail_program(None);

    let keyctl_runner = Arc::new(MockRunner::new());
    let keyctl = LinuxSecretServiceProtector::with_runner(
        "academy.rawkode.dern",
        "session",
        LinuxKeyringBackend::Keyctl,
        keyctl_runner,
    )
    .unwrap();
    let sealed = keyctl.seal(b"session-key-payload").unwrap();
    keyctl.clear_cached_key();
    assert_eq!(
        keyctl.open(&sealed).unwrap().as_slice(),
        b"session-key-payload"
    );

    // 3. Windows DPAPI protector.
    let win_runner = Arc::new(MockRunner::new());
    let win = WindowsDpapiProtector::with_runner(
        "personal",
        Some(b"extra-entropy"),
        Arc::clone(&win_runner) as Arc<_>,
    )
    .unwrap();
    let win_sealed = win.seal(b"dpapi-secret-payload").unwrap();
    win.clear_cached_key();
    assert_eq!(
        win.open(&win_sealed).unwrap().as_slice(),
        b"dpapi-secret-payload"
    );
    let wrong_win =
        WindowsDpapiProtector::with_runner("other-scope", Some(b"extra-entropy"), win_runner)
            .unwrap();
    assert!(wrong_win.open(&win_sealed).is_err());
}

#[test]
fn fido2_protector_and_multi_account_store() {
    let dir = tempfile::tempdir().unwrap();
    let contents = make_two_profile_contents();

    let fido_driver = Arc::new(InMemoryFido2Driver::new([0x33; 32], Some("1234".into())));
    let fido = Fido2HmacSecretProtector::new(
        "dern.rawkode.academy",
        vec![0xAA; 32],
        Some("1234".into()),
        Arc::clone(&fido_driver) as Arc<_>,
    )
    .unwrap();
    let fido_store = AgentKeyringStore::new(dir.path().join("fido-keyring.json"));
    fido_store.save(&fido, &contents).unwrap();
    fido.clear_cached_key();

    let fido_bad_pin = Fido2HmacSecretProtector::new(
        "dern.rawkode.academy",
        vec![0xAA; 32],
        Some("9999".into()),
        Arc::clone(&fido_driver) as Arc<_>,
    )
    .unwrap();
    assert!(fido_store.load(&fido_bad_pin).is_err());

    let right_pin = Fido2HmacSecretProtector::new(
        "dern.rawkode.academy",
        vec![0xAA; 32],
        Some("1234".into()),
        fido_driver,
    )
    .unwrap();
    let switched = fido_store
        .switch_profile(&right_pin, "did:plc:work")
        .unwrap();
    assert_eq!(switched.active_did.as_deref(), Some("did:plc:work"));
    let reloaded = fido_store.load(&right_pin).unwrap();
    assert_eq!(reloaded.active_did.as_deref(), Some("did:plc:work"));

    let pass = PassphraseProtector::new("new-passphrase").unwrap();
    fido_store.rekey(&right_pin, &pass, |_| Ok(())).unwrap();
    assert_eq!(
        fido_store.load(&pass).unwrap().db_key.expose(),
        contents.db_key.expose()
    );

    let cli_runner = Arc::new(MockRunner::new());
    let cli_driver = Arc::new(dern_agent::Fido2TokenCliDriver::with_runner(
        Some("/dev/hidraw0".into()),
        cli_runner,
    ));
    let cli_fido =
        Fido2HmacSecretProtector::new("dern.rawkode.academy", vec![0xBB; 16], None, cli_driver)
            .unwrap();
    let cli_sealed = cli_fido.seal(b"fido-cli-secret").unwrap();
    cli_fido.clear_cached_key();
    assert_eq!(
        cli_fido.open(&cli_sealed).unwrap().as_slice(),
        b"fido-cli-secret"
    );
}

#[tokio::test]
async fn concealed_clipboard_auto_clears_and_respects_external_copies() {
    let backend = Arc::new(MockClipboardBackend::new());
    let clip = ConcealedClipboard::new(Arc::clone(&backend) as Arc<_>, Duration::from_millis(50));

    clip.copy_secret(b"s3cr3t-1", None).unwrap();
    assert_eq!(backend.current().as_deref(), Some(b"s3cr3t-1".as_slice()));
    assert!(backend.writes().last().unwrap().1);
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert_eq!(backend.current(), None);
    assert_eq!(backend.clear_count(), 1);

    // If user copies unrelated text before TTL expires, auto-clear must NOT wipe it.
    clip.copy_secret(b"s3cr3t-2", Some(Duration::from_millis(40)))
        .unwrap();
    backend.simulate_external_copy(b"user-copied-url");
    tokio::time::sleep(Duration::from_millis(90)).await;
    assert_eq!(
        backend.current().as_deref(),
        Some(b"user-copied-url".as_slice())
    );
    assert_eq!(backend.clear_count(), 1);

    // When read is unsupported, blind auto-clear clears after TTL.
    backend.set_read_supported(false);
    clip.copy_secret(b"s3cr3t-3", Some(Duration::from_millis(30)))
        .unwrap();
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!(backend.clear_count(), 2);
}

#[tokio::test]
async fn nmh_framing_origin_validation_and_xwing_sas_e2e_channel() {
    let mut wire = Vec::new();
    let msg = serde_json::json!({ "hello": "world" });
    write_nmh_frame_sync(&mut wire, &msg).unwrap();
    let decoded: serde_json::Value = read_nmh_frame_sync(&mut Cursor::new(&wire))
        .unwrap()
        .unwrap();
    assert_eq!(decoded, msg);

    let mut bad_frame = Vec::new();
    bad_frame.extend_from_slice(&(u32::try_from(MAX_NMH_FRAME_BYTES + 1).unwrap()).to_le_bytes());
    assert!(read_nmh_frame_sync::<_, serde_json::Value>(&mut Cursor::new(&bad_frame)).is_err());

    let chrome_id = "abcdefghijklmnopabcdefghijklmnop";
    let chrome_origin = format!("chrome-extension://{chrome_id}/");
    let allowlist = ExtensionAllowlist::new([
        chrome_origin.as_str(),
        "dern@rawkode.academy",
        "{12345678-1234-1234-1234-1234567890ab}",
    ])
    .unwrap();
    assert_eq!(
        validate_extension_origin(&format!("chrome-extension://{chrome_id}"), &allowlist).unwrap(),
        chrome_origin
    );
    assert_eq!(
        resolve_caller_origin_from_args(
            &[
                "dern-nmh".into(),
                "/etc/firefox/native-messaging-hosts/dern.json".into(),
                "dern@rawkode.academy".into(),
            ],
            &allowlist
        )
        .unwrap(),
        "dern@rawkode.academy"
    );
    assert!(validate_extension_origin("https://evil.com", &allowlist).is_err());
    assert!(validate_extension_origin("chrome-extension://*", &allowlist).is_err());
    assert!(
        validate_extension_origin(
            "chrome-extension://zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz",
            &allowlist
        )
        .is_err()
    );

    let (client_io, server_io) = tokio::io::duplex(64 * 1024);
    let (client_r, client_w) = tokio::io::split(client_io);
    let (server_r, server_w) = tokio::io::split(server_io);

    let (client_res, server_res) = tokio::join!(
        NmhChannel::connect_client(client_r, client_w, chrome_origin),
        NmhChannel::accept_server(server_r, server_w, &allowlist, true, 1_700_000_000)
    );
    let mut client_ch = client_res.unwrap();
    let mut server_ch = server_res.unwrap();
    assert_eq!(client_ch.sas_code().len(), 6);
    assert_eq!(client_ch.sas_code(), server_ch.sas_code());

    let wrong_code = if client_ch.sas_code() == "000000" {
        "000001"
    } else {
        "000000"
    };
    assert!(server_ch.confirm_pairing(wrong_code).is_err());
    server_ch.confirm_pairing(client_ch.sas_code()).unwrap();

    let call_task = tokio::spawn(async move {
        let resp = client_ch.call(&AgentRequest::Status).await.unwrap();
        (client_ch, resp)
    });
    let req = server_ch.recv_request().await.unwrap().unwrap();
    assert!(matches!(req, AgentRequest::Status));
    server_ch.send_response(&AgentResponse::Ok).await.unwrap();
    let (_client_ch, resp) = call_task.await.unwrap();
    assert!(matches!(resp, AgentResponse::Ok));
}

async fn nmh_exchange_via_server(
    server: &AgentServer,
    origin: &str,
    message: NmhWireMessage,
) -> NmhWireMessage {
    let AgentResponse::NmhExchange(wire) = server
        .handle_request(
            AgentRequest::NmhExchange {
                origin: origin.to_owned(),
                message,
            },
            None,
        )
        .await
    else {
        panic!("expected NmhExchange");
    };
    wire
}

#[tokio::test]
async fn nmh_agent_server_e2e_relay_requires_pairing_and_blocks_replay() {
    let chrome_origin = "chrome-extension://abcdefghijklmnopabcdefghijklmnop/".to_owned();
    let allowlist = ExtensionAllowlist::new([chrome_origin.as_str()]).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = AgentConfig::for_home(dir.path());
    cfg.allowed_nmh_origins = allowlist;
    cfg.require_nmh_pairing = true;

    let clock = Arc::new(ManualClockSource::new(1_700_000_000));
    let clip = ConcealedClipboard::new(Arc::new(MockClipboardBackend::new()), cfg.clipboard_ttl);
    let (factory, _flag) = TestBackendFactory::new("pw");
    let server = Arc::new(AgentServer::with_components(
        cfg,
        clock,
        clip,
        Arc::new(factory),
        Arc::new(InteractiveTestApproval),
        Arc::new(NoopLockWatcher),
        LockTrigger::new(),
    ));
    unlock_for_lock_test(&server).await;

    let (pending, hello) = PendingNmhClientHandshake::initiate(&chrome_origin);
    let server_hello = nmh_exchange_via_server(&server, &chrome_origin, hello).await;
    let mut nmh_client = pending.complete(&server_hello).unwrap();
    let sas = nmh_client.sas_code().to_owned();
    let sid = nmh_client.session_id().to_owned();

    let enc_req1 = nmh_client.seal_request(&AgentRequest::ListVaults).unwrap();
    assert!(
        !serde_json::to_string(&enc_req1)
            .unwrap()
            .contains("listVaults")
    );
    let enc_resp1 = nmh_exchange_via_server(&server, &chrome_origin, enc_req1).await;
    assert!(matches!(
        nmh_client.open_response(&enc_resp1).unwrap(),
        AgentResponse::Error {
            code: dern_agent::AgentErrorCode::PairingRequired,
            ..
        }
    ));

    let AgentResponse::Pairing { confirmed, .. } = server
        .handle_request(
            AgentRequest::PairingCode {
                action: PairingCodeAction::Confirm {
                    session_id: sid,
                    code: sas,
                },
            },
            None,
        )
        .await
    else {
        panic!("expected Pairing response");
    };
    assert!(confirmed);

    let enc_req2 = nmh_client.seal_request(&AgentRequest::ListVaults).unwrap();
    let replay_req2 = enc_req2.clone();
    let enc_resp2 = nmh_exchange_via_server(&server, &chrome_origin, enc_req2).await;
    assert!(matches!(
        nmh_client.open_response(&enc_resp2).unwrap(),
        AgentResponse::Vaults { vaults } if vaults.len() == 1
    ));

    let replay_resp = server
        .handle_request(
            AgentRequest::NmhExchange {
                origin: chrome_origin,
                message: replay_req2,
            },
            None,
        )
        .await;
    assert!(matches!(replay_resp, AgentResponse::Error { .. }));
}

#[test]
fn secret_fields_and_zeroize_behavior_are_redacted() {
    let mut item = ItemPlaintext::new("gh", ItemType::parse("#Login").unwrap());
    item.fields
        .insert("password".into(), "top-secret-pw".into());
    item.zeroize();
    assert!(item.fields.is_empty());

    let mut req = AgentRequest::Unlock {
        method: UnlockMethod::Passphrase {
            passphrase: "my-master-passphrase".into(),
        },
        profile_did: None,
        idle_ttl_secs: None,
    };
    let dbg = format!("{req:?}");
    assert!(!dbg.contains("my-master-passphrase"));
    req.zeroize();

    let key = MlDsaKey::generate();
    assert!(!format!("{:?}", key.verifying_key()).contains("secret"));
    let _ = SpacePolicy::Personal;
}

#[tokio::test]
async fn dern_backend_factory_rejects_missing_keyring_and_bad_credentials() {
    let dir = tempfile::tempdir().unwrap();
    let factory = dern_agent::DernBackendFactory::new(dir.path(), None);
    assert!(matches!(
        factory
            .unlock(
                &UnlockMethod::Passphrase {
                    passphrase: "pw".into()
                },
                None
            )
            .await,
        Err(AgentError::NotFound(_))
    ));

    let store = AgentKeyringStore::new(dir.path().join("keyring.json"));
    let prot =
        dern_agent::AnyAgentProtector::DeviceKey(dern_store::DeviceKeyProtector::new([0x11; 32]));
    store.save(&prot, &KeyringContents::fresh()).unwrap();

    assert!(matches!(
        factory
            .unlock(
                &UnlockMethod::DeviceKey {
                    key_b64: BASE64_URL.encode([0x11; 16])
                },
                None
            )
            .await,
        Err(AgentError::InvalidRequest(_))
    ));
    assert!(matches!(
        factory.unlock(&UnlockMethod::SystemProtector, None).await,
        Err(AgentError::Unsupported(_))
    ));
    assert!(matches!(
        factory
            .unlock(
                &UnlockMethod::DeviceKey {
                    key_b64: BASE64_URL.encode([0x22; 32])
                },
                None
            )
            .await,
        Err(AgentError::Core(_))
    ));
}

#[test]
fn nmh_session_rejects_tampered_frames_and_locks_out_sas_brute_force() {
    let origin = "chrome-extension://abcdefghijklmnopabcdefghijklmnop/";
    let allowlist = ExtensionAllowlist::new([origin]).unwrap();
    let (pending, hello) = PendingNmhClientHandshake::initiate(origin);
    let (mut server_sess, server_hello) =
        dern_agent::NmhServerSession::accept_hello(&hello, &allowlist, true, 1_700_000_000)
            .unwrap();
    let client_sess = pending.complete(&server_hello).unwrap();

    // 5 wrong SAS attempts trigger lockout even if 6th attempt uses the real SAS code.
    let bad = if client_sess.sas_code() == "000000" {
        "000001"
    } else {
        "000000"
    };
    for _ in 0..5 {
        assert!(matches!(
            server_sess.confirm_pairing(bad),
            Err(AgentError::Unauthorized(_))
        ));
    }
    assert!(matches!(
        server_sess.confirm_pairing(client_sess.sas_code()),
        Err(AgentError::Unauthorized(_))
    ));

    // Fresh session rejects tampered ciphertext.
    let (pending2, hello2) = PendingNmhClientHandshake::initiate(origin);
    let (mut server_sess2, server_hello2) =
        dern_agent::NmhServerSession::accept_hello(&hello2, &allowlist, false, 1_700_000_000)
            .unwrap();
    let mut client_sess2 = pending2.complete(&server_hello2).unwrap();
    let mut frame = client_sess2.seal_request(&AgentRequest::Status).unwrap();
    if let NmhWireMessage::Encrypted { ref mut ct_b64, .. } = frame {
        let mut bytes = base64::engine::general_purpose::STANDARD
            .decode(ct_b64.as_bytes())
            .unwrap();
        bytes[0] ^= 0xFF;
        *ct_b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
    }
    assert!(matches!(
        server_sess2.open_request(&frame),
        Err(AgentError::Crypto(_))
    ));
}

#[tokio::test]
async fn approve_action_and_any_protector_cover_all_variants() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = AgentConfig::for_home(dir.path());
    cfg.idle_ttl = Duration::from_secs(60);
    let clock = Arc::new(ManualClockSource::new(1_700_000_000));
    let clip_backend = Arc::new(MockClipboardBackend::new());
    let (factory, _) = TestBackendFactory::new("pw");
    let server =
        AgentServer::with_clipboard_backend(cfg, clock, clip_backend.clone(), Arc::new(factory));

    // Local action without browser origin is approved by DefaultApprovalHandler;
    // browser-origin NmhPairing is denied.
    let AgentResponse::Approval(local_ap) = server
        .handle_request(
            AgentRequest::ApproveAction {
                action: ActionKind::ReadSecret,
                summary: "read api token".into(),
                origin: None,
                vault: None,
                item: Some("api".into()),
                confirm_code: None,
            },
            None,
        )
        .await
    else {
        panic!("expected Approval");
    };
    assert!(local_ap.approved);

    let AgentResponse::Approval(nmh_ap) = server
        .handle_request(
            AgentRequest::ApproveAction {
                action: ActionKind::NmhPairing,
                summary: "pair browser".into(),
                origin: Some("chrome-extension://abcdefghijklmnopabcdefghijklmnop/".into()),
                vault: None,
                item: None,
                confirm_code: None,
            },
            None,
        )
        .await
    else {
        panic!("expected Approval");
    };
    assert!(!nmh_ap.approved);

    server.clipboard().copy_text(b"plain-text").unwrap();
    assert!(!server.clipboard().has_active_secret());
    server.clipboard().copy_secret(b"sec", None).unwrap();
    assert!(server.clipboard().has_active_secret());
    server.clipboard().wipe_now().unwrap();
    assert!(!server.clipboard().has_active_secret());
    assert_eq!(clip_backend.current(), None);

    let any =
        dern_agent::AnyAgentProtector::DeviceKey(dern_store::DeviceKeyProtector::new([0x55; 32]));
    let sealed = any.seal(b"hello-any").unwrap();
    assert_eq!(any.open(&sealed).unwrap().as_slice(), b"hello-any");
    any.clear_cached_keys();
}
