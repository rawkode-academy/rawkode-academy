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
use base64::engine::general_purpose::{STANDARD as BASE64_STD, URL_SAFE_NO_PAD as BASE64_URL};
use dern_agent::clipboard::{ConcealedClipboard, MockClipboardBackend};
use dern_agent::ipc::{IpcListener, PeerIdentity, PeerPolicy, connect_ipc};
use dern_agent::nmh::{
    ExtensionAllowlist, MAX_NMH_FRAME_BYTES, NmhChannel, NmhClientSession,
    PendingNmhClientHandshake, read_nmh_frame_sync, resolve_caller_origin_from_args,
    validate_extension_origin, write_nmh_frame_sync,
};
use dern_agent::protectors::{
    AgentKeyringStore, BoundKeychain, CommandOutput, CommandRunner, Fido2HmacSecretProtector,
    InMemoryFido2Driver, KeychainStore, LinuxKeyringBackend, LinuxSecretServiceProtector,
    MacOsKeychainProtector, WindowsDpapiProtector,
};
use dern_agent::server::{
    AgentBackend, AgentBackendFactory, AgentConfig, AgentServer, ApprovalHandler, EngineBackend,
    EngineBuilder, LockTrigger, ManualClockSource, NoopLockWatcher, parse_logind_line,
};
use dern_agent::{
    ActionKind, AgentClient, AgentError, AgentRequest, AgentResponse, COMPANION_PROTOCOL_VERSION,
    CompanionBridgeConfig, CompanionBridgeServer, CompanionHealth, LockReason,
    MAX_COMPANION_BODY_BYTES, MAX_SSH_AGENT_FRAME_BYTES, NmhWireMessage, PairingCodeAction,
    PasskeyAssertionPayload, PasskeyCreatePayload, PutItemPayload, SSH_AGENT_FAILURE,
    SSH_AGENTC_EXTENSION, SshAgentServer, SshKeyAlgorithm, SshPrivateKey, SshSigHashAlgorithm,
    SshSignPayload, SshSignPolicy, SshSignPolicyRequest, UnlockMethod, companion_open_response,
    companion_seal_request, companion_server_proof, compute_totp_now, git_ssh_sign_config,
    git_ssh_sign_config_snippet, read_ssh_agent_frame, sign_git_commit_payload,
    ssh_agent_request_identities, ssh_agent_sign_request, ssh_socket_path_for_home,
    write_ssh_agent_frame,
};
use dern_core::crypto::{MlDsaKey, Signer as _};
use dern_core::device::DeviceState;
use dern_core::engine::Engine;
use dern_core::generate::{SshKeyOptions, generate_ssh_ed25519};
use dern_core::item::{ItemPlaintext, ItemType};
use dern_core::keys::{DeviceKeys, DeviceKind, LocalIdentity};
use dern_core::ports::memory::{MemoryClient, MemoryNetwork, MemoryTrust};
use dern_core::ports::{Clock, SpacePolicy};
use dern_cue::{CueEvaluator, core_types};
use dern_store::{AccountProfile, KeyProtector, KeyringContents, PassphraseProtector};
use p256::ecdsa::signature::Verifier as _;
use p256::ecdsa::{Signature, VerifyingKey};
use p256::elliptic_curve::pkcs8::DecodePublicKey as _;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::sync::oneshot;
use zeroize::Zeroize as _;

#[derive(Clone, Copy)]
struct FixedClock(u64);

impl Clock for FixedClock {
    fn now(&self) -> u64 {
        self.0
    }
}

struct PersistedTestAccount {
    did: String,
    handle: String,
    identity: LocalIdentity,
    trust: MemoryTrust,
}

struct PersistedTestState {
    net: MemoryNetwork,
    alice: PersistedTestAccount,
    work: PersistedTestAccount,
}

struct TestBackendFactory {
    zeroized_flag: Arc<AtomicBool>,
    expected_passphrase: String,
    persisted: tokio::sync::Mutex<Option<PersistedTestState>>,
}

impl TestBackendFactory {
    fn new(expected_passphrase: &str) -> (Self, Arc<AtomicBool>) {
        let zeroized_flag = Arc::new(AtomicBool::new(false));
        let factory = Self {
            zeroized_flag: Arc::clone(&zeroized_flag),
            expected_passphrase: expected_passphrase.to_owned(),
            persisted: tokio::sync::Mutex::new(None),
        };
        (factory, zeroized_flag)
    }

    async fn open_or_init_engines(
        &self,
        did_alice: &str,
        did_work: &str,
    ) -> dern_agent::Result<(
        MemoryNetwork,
        Engine<MemoryClient, MemoryTrust, FixedClock>,
        Engine<MemoryClient, MemoryTrust, FixedClock>,
    )> {
        let mut guard = self.persisted.lock().await;
        if let Some(st) = guard.as_ref() {
            return Ok((
                st.net.clone(),
                reopen_test_engine(&st.net, &st.alice),
                reopen_test_engine(&st.net, &st.work),
            ));
        }
        let net = MemoryNetwork::new();
        let alice_trust = MemoryTrust::default();
        let work_trust = MemoryTrust::default();
        let alice_engine =
            init_test_engine(&net, alice_trust.clone(), did_alice, "alice.test", "laptop").await?;
        let work_engine = init_test_engine(
            &net,
            work_trust.clone(),
            did_work,
            "work.test",
            "work-laptop",
        )
        .await?;
        *guard = Some(PersistedTestState {
            net: net.clone(),
            alice: PersistedTestAccount {
                did: did_alice.to_owned(),
                handle: "alice.test".to_owned(),
                identity: alice_engine.identity().clone(),
                trust: alice_trust,
            },
            work: PersistedTestAccount {
                did: did_work.to_owned(),
                handle: "work.test".to_owned(),
                identity: work_engine.identity().clone(),
                trust: work_trust,
            },
        });
        Ok((net, alice_engine, work_engine))
    }
}

async fn init_test_engine(
    net: &MemoryNetwork,
    trust: MemoryTrust,
    did: &str,
    handle: &str,
    device_name: &str,
) -> dern_agent::Result<Engine<MemoryClient, MemoryTrust, FixedClock>> {
    let client = net.client(did, handle);
    let (engine, _kit) =
        Engine::test_account(client, trust, FixedClock(1_700_000_000), device_name).await?;
    let engine = engine.with_evaluator(Arc::new(CueEvaluator));
    let personal = engine.list_vaults().await?[0].clone();
    let selected =
        core_types::module_with(&["Login", "Passkey", "Env", "Secret", "SshKey"]).unwrap();
    engine.put_config(&personal, selected, None).await?;
    Ok(engine)
}

fn reopen_test_engine(
    net: &MemoryNetwork,
    acct: &PersistedTestAccount,
) -> Engine<MemoryClient, MemoryTrust, FixedClock> {
    Engine::new(
        net.client(&acct.did, &acct.handle),
        acct.trust.clone(),
        FixedClock(1_700_000_000),
        acct.identity.clone(),
    )
    .with_evaluator(Arc::new(CueEvaluator))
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

        let did_alice = "did:plc:alice000000000000000001";
        let did_work = "did:plc:alicework0000000000000002";
        let (net, alice_engine, work_engine) =
            self.open_or_init_engines(did_alice, did_work).await?;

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
                    init_test_engine(
                        &net,
                        MemoryTrust::default(),
                        &did,
                        "switched.test",
                        "switched",
                    )
                    .await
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
async fn ipc_ssh_missing_key_and_manual_lock_wipe_memory() {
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
        Err(AgentError::NotFound(_))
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

async fn unlock_with(server: &AgentServer, passphrase: &str) -> AgentResponse {
    server
        .handle_request(
            AgentRequest::Unlock {
                method: UnlockMethod::Passphrase {
                    passphrase: passphrase.into(),
                },
                profile_did: None,
                idle_ttl_secs: None,
            },
            None,
        )
        .await
}

fn is_error(response: &AgentResponse, expected: dern_agent::AgentErrorCode) -> bool {
    matches!(response, AgentResponse::Error { code, .. } if *code == expected)
}

#[tokio::test]
async fn failed_unlock_attempts_back_off() {
    use dern_agent::AgentErrorCode;

    let dir = tempfile::tempdir().unwrap();
    let cfg = AgentConfig::for_home(dir.path());
    let clock = Arc::new(ManualClockSource::new(1_700_000_000));
    let (factory, _flag) = TestBackendFactory::new("pw");
    let server = AgentServer::with_clipboard_backend(
        cfg,
        Arc::clone(&clock) as Arc<_>,
        Arc::new(MockClipboardBackend::new()),
        Arc::new(factory),
    );

    for _ in 0..5 {
        let response = unlock_with(&server, "guess").await;
        assert!(is_error(&response, AgentErrorCode::Unauthorized));
    }
    // The sixth attempt is refused before the passphrase is tried, even
    // when it is right.
    assert!(is_error(
        &unlock_with(&server, "pw").await,
        AgentErrorCode::ActionDenied
    ));

    clock.advance(Duration::from_secs(1));
    assert!(is_error(
        &unlock_with(&server, "guess").await,
        AgentErrorCode::Unauthorized
    ));
    // The pause doubles after each further failure.
    clock.advance(Duration::from_secs(1));
    assert!(is_error(
        &unlock_with(&server, "pw").await,
        AgentErrorCode::ActionDenied
    ));
    clock.advance(Duration::from_secs(1));
    assert!(matches!(
        unlock_with(&server, "pw").await,
        AgentResponse::Status(status) if status.unlocked
    ));

    // A successful unlock clears the count.
    assert!(is_error(
        &unlock_with(&server, "guess").await,
        AgentErrorCode::Unauthorized
    ));
    assert!(matches!(
        unlock_with(&server, "pw").await,
        AgentResponse::Status(status) if status.unlocked
    ));
}

/// Fails every unlock as a network or PDS sign-in failure would.
struct UnreachableBackendFactory;

#[async_trait]
impl AgentBackendFactory for UnreachableBackendFactory {
    async fn unlock(
        &self,
        _method: &UnlockMethod,
        _profile_did: Option<&str>,
    ) -> dern_agent::Result<Box<dyn AgentBackend>> {
        Err(dern_agent::AgentError::Ipc("PDS unreachable".into()))
    }
}

#[tokio::test]
async fn unlock_failures_that_are_not_wrong_credentials_do_not_back_off() {
    use dern_agent::AgentErrorCode;

    let dir = tempfile::tempdir().unwrap();
    let server = AgentServer::with_clipboard_backend(
        AgentConfig::for_home(dir.path()),
        Arc::new(ManualClockSource::new(1_700_000_000)),
        Arc::new(MockClipboardBackend::new()),
        Arc::new(UnreachableBackendFactory),
    );
    for _ in 0..10 {
        assert!(is_error(
            &unlock_with(&server, "pw").await,
            AgentErrorCode::Internal
        ));
    }
}

/// Delegates to [`TestBackendFactory`] but holds each unlock open until the
/// test releases it, so a lock can arrive while the unlock is in flight.
struct GatedBackendFactory {
    inner: TestBackendFactory,
    entered: Arc<tokio::sync::Notify>,
    release: Arc<tokio::sync::Notify>,
}

#[async_trait]
impl AgentBackendFactory for GatedBackendFactory {
    async fn unlock(
        &self,
        method: &UnlockMethod,
        profile_did: Option<&str>,
    ) -> dern_agent::Result<Box<dyn AgentBackend>> {
        self.entered.notify_one();
        self.release.notified().await;
        self.inner.unlock(method, profile_did).await
    }
}

async fn lock_during_unlock_keeps_daemon_locked(lock: impl AsyncFnOnce(&AgentServer)) {
    let dir = tempfile::tempdir().unwrap();
    let cfg = AgentConfig::for_home(dir.path());
    let clock = Arc::new(ManualClockSource::new(1_700_000_000));
    let (inner, zeroized_flag) = TestBackendFactory::new("pw");
    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let factory = GatedBackendFactory {
        inner,
        entered: Arc::clone(&entered),
        release: Arc::clone(&release),
    };
    let server = Arc::new(AgentServer::with_clipboard_backend(
        cfg,
        clock,
        Arc::new(MockClipboardBackend::new()),
        Arc::new(factory),
    ));

    let unlock_task = {
        let server = Arc::clone(&server);
        tokio::spawn(async move {
            server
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
                .await
        })
    };
    entered.notified().await;
    lock(&server).await;
    release.notify_one();

    assert!(matches!(
        unlock_task.await.unwrap(),
        AgentResponse::Error {
            code: dern_agent::AgentErrorCode::Locked,
            ..
        }
    ));
    assert!(zeroized_flag.load(Ordering::SeqCst));
    let AgentResponse::Status(status) = server.handle_request(AgentRequest::Status, None).await
    else {
        panic!("expected status");
    };
    assert!(!status.unlocked);
    assert!(matches!(
        server.handle_request(AgentRequest::ListVaults, None).await,
        AgentResponse::Error {
            code: dern_agent::AgentErrorCode::Locked,
            ..
        }
    ));
}

#[tokio::test]
async fn manual_lock_during_unlock_is_not_lost() {
    lock_during_unlock_keeps_daemon_locked(async |server: &AgentServer| {
        assert!(matches!(
            server.handle_request(AgentRequest::Lock, None).await,
            AgentResponse::Ok
        ));
    })
    .await;
}

#[tokio::test]
async fn os_lock_trigger_during_unlock_is_not_lost() {
    lock_during_unlock_keeps_daemon_locked(async |server: &AgentServer| {
        server.lock_trigger().trigger_lock(LockReason::OsScreenLock);
    })
    .await;
}

#[tokio::test]
async fn sleep_during_unlock_keeps_daemon_locked() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = AgentConfig::for_home(dir.path());
    let idle_ttl = cfg.idle_ttl;
    let clock = Arc::new(ManualClockSource::new(1_700_000_000));
    let (inner, zeroized_flag) = TestBackendFactory::new("pw");
    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let factory = GatedBackendFactory {
        inner,
        entered: Arc::clone(&entered),
        release: Arc::clone(&release),
    };
    // No OS lock watcher, as on macOS or Linux without gdbus.
    let server = Arc::new(AgentServer::with_clipboard_backend(
        cfg,
        Arc::clone(&clock) as Arc<_>,
        Arc::new(MockClipboardBackend::new()),
        Arc::new(factory),
    ));

    let unlock_task = {
        let server = Arc::clone(&server);
        tokio::spawn(async move { unlock_with(&server, "pw").await })
    };
    entered.notified().await;
    // The machine sleeps for longer than the idle TTL while the unlock waits.
    clock.advance_wall_only(idle_ttl + Duration::from_secs(1));
    release.notify_one();

    assert!(matches!(
        unlock_task.await.unwrap(),
        AgentResponse::Error {
            code: dern_agent::AgentErrorCode::Locked,
            ..
        }
    ));
    assert!(zeroized_flag.load(Ordering::SeqCst));
    let AgentResponse::Status(status) = server.handle_request(AgentRequest::Status, None).await
    else {
        panic!("expected status");
    };
    assert!(!status.unlocked);
    assert_eq!(status.last_lock_reason, Some(LockReason::SleepJump));

    // A short pause in the same place does not lock.
    let unlock_task = {
        let server = Arc::clone(&server);
        tokio::spawn(async move { unlock_with(&server, "pw").await })
    };
    entered.notified().await;
    clock.advance_wall_only(Duration::from_secs(5));
    release.notify_one();
    assert!(matches!(
        unlock_task.await.unwrap(),
        AgentResponse::Status(status) if status.unlocked
    ));
}

#[tokio::test]
async fn os_lock_trigger_checked_during_unlock_is_not_lost() {
    lock_during_unlock_keeps_daemon_locked(async |server: &AgentServer| {
        server.lock_trigger().trigger_lock(LockReason::OsSleep);
        // The serve loop consumes the trigger while the unlock is in flight.
        assert_eq!(server.check_auto_lock().await, Some(LockReason::OsSleep));
    })
    .await;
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

type BoundItemKey = (String, String, BoundKeychain);

/// In-memory [`KeychainStore`]: bound items keyed by service, account and
/// keychain; legacy items by service and account. Like the real keychain,
/// adding an item that exists fails. With `missing_entitlement`, the user
/// presence keychain is unavailable, as for an unsigned app.
#[derive(Default)]
struct MemoryKeychain {
    bound: Mutex<BTreeMap<BoundItemKey, Vec<u8>>>,
    legacy: Mutex<BTreeMap<(String, String), Vec<u8>>>,
    missing_entitlement: bool,
}

impl MemoryKeychain {
    fn unsigned() -> Self {
        Self {
            missing_entitlement: true,
            ..Self::default()
        }
    }

    fn check(&self, keychain: BoundKeychain) -> dern_agent::Result<()> {
        if self.missing_entitlement && keychain == BoundKeychain::UserPresence {
            return Err(AgentError::Unsupported("missing entitlement".into()));
        }
        Ok(())
    }

    fn bound_item(&self, service: &str, account: &str, keychain: BoundKeychain) -> Option<Vec<u8>> {
        self.bound
            .lock()
            .unwrap()
            .get(&(service.to_owned(), account.to_owned(), keychain))
            .cloned()
    }
}

impl KeychainStore for MemoryKeychain {
    fn read_bound(
        &self,
        service: &str,
        account: &str,
        keychain: BoundKeychain,
    ) -> dern_agent::Result<Option<zeroize::Zeroizing<Vec<u8>>>> {
        self.check(keychain)?;
        Ok(self
            .bound_item(service, account, keychain)
            .map(zeroize::Zeroizing::new))
    }

    fn add_bound(
        &self,
        service: &str,
        account: &str,
        secret: &[u8],
        keychain: BoundKeychain,
    ) -> dern_agent::Result<()> {
        self.check(keychain)?;
        let mut bound = self.bound.lock().unwrap();
        let key = (service.to_owned(), account.to_owned(), keychain);
        if bound.contains_key(&key) {
            return Err(AgentError::Protector("duplicate item".into()));
        }
        bound.insert(key, secret.to_vec());
        Ok(())
    }

    fn delete_bound(
        &self,
        service: &str,
        account: &str,
        keychain: BoundKeychain,
    ) -> dern_agent::Result<()> {
        self.check(keychain)?;
        self.bound
            .lock()
            .unwrap()
            .remove(&(service.to_owned(), account.to_owned(), keychain));
        Ok(())
    }

    fn read_legacy(
        &self,
        service: &str,
        account: &str,
    ) -> dern_agent::Result<Option<zeroize::Zeroizing<Vec<u8>>>> {
        Ok(self
            .legacy
            .lock()
            .unwrap()
            .get(&(service.to_owned(), account.to_owned()))
            .cloned()
            .map(zeroize::Zeroizing::new))
    }

    fn delete_legacy(&self, service: &str, account: &str) -> dern_agent::Result<()> {
        self.legacy
            .lock()
            .unwrap()
            .remove(&(service.to_owned(), account.to_owned()));
        Ok(())
    }
}

/// Seals `contents` with a key written by an older version through
/// `/usr/bin/security`, and returns that key's hex.
fn seal_with_legacy_keychain_item(
    keychain: &Arc<MemoryKeychain>,
    store: &AgentKeyringStore,
    contents: &dern_store::KeyringContents,
) -> Vec<u8> {
    let scratch = Arc::new(MemoryKeychain::default());
    let sealer = MacOsKeychainProtector::with_store(
        "academy.rawkode.dern",
        "keyring",
        true,
        Arc::clone(&scratch) as Arc<_>,
    )
    .unwrap();
    store.save(&sealer, contents).unwrap();
    let key_hex = scratch.bound.lock().unwrap().pop_first().unwrap().1;
    keychain.legacy.lock().unwrap().insert(
        ("academy.rawkode.dern".to_owned(), "keyring".to_owned()),
        key_hex.clone(),
    );
    key_hex
}

#[test]
fn macos_keychain_moves_a_legacy_security_cli_item_to_a_dern_bound_item() {
    let dir = tempfile::tempdir().unwrap();
    let contents = make_two_profile_contents();
    let store = AgentKeyringStore::new(dir.path().join("mac-keyring.json"));
    let keychain = Arc::new(MemoryKeychain::default());
    let key_hex = seal_with_legacy_keychain_item(&keychain, &store, &contents);

    let protector = MacOsKeychainProtector::with_store(
        "academy.rawkode.dern",
        "keyring",
        true,
        Arc::clone(&keychain) as Arc<_>,
    )
    .unwrap();
    let loaded = store.load(&protector).unwrap();
    assert_eq!(loaded.db_key.expose(), contents.db_key.expose());

    // The key now lives only in the Dern-bound, user-presence item.
    assert!(keychain.legacy.lock().unwrap().is_empty());
    assert_eq!(
        keychain.bound_item(
            "academy.rawkode.dern.bound",
            "keyring",
            BoundKeychain::UserPresence
        ),
        Some(key_hex)
    );
    assert_eq!(keychain.bound.lock().unwrap().len(), 1);
    protector.clear_cached_key();
    assert_eq!(
        store.load(&protector).unwrap().db_key.expose(),
        contents.db_key.expose()
    );
}

/// Whether `error` is the protector refusing to work without user presence.
fn is_user_presence_refusal(error: &impl std::fmt::Display) -> bool {
    let message = error.to_string();
    message.contains("Touch ID") && message.contains("refuses to store or use the keyring key")
}

#[test]
fn macos_keychain_with_user_presence_fails_closed_without_an_entitlement() {
    let dir = tempfile::tempdir().unwrap();
    let contents = make_two_profile_contents();

    // A keyring sealed with the legacy item does not open: its key is never
    // used, or moved to an item without user presence.
    let store = AgentKeyringStore::new(dir.path().join("legacy-keyring.json"));
    let keychain = Arc::new(MemoryKeychain::unsigned());
    let key_hex = seal_with_legacy_keychain_item(&keychain, &store, &contents);
    let protector = MacOsKeychainProtector::with_store(
        "academy.rawkode.dern",
        "keyring",
        true,
        Arc::clone(&keychain) as Arc<_>,
    )
    .unwrap();
    let error = store.load(&protector).err().unwrap();
    assert!(is_user_presence_refusal(&error), "{error}");
    assert!(keychain.bound.lock().unwrap().is_empty());
    assert_eq!(
        keychain
            .legacy
            .lock()
            .unwrap()
            .get(&("academy.rawkode.dern".to_owned(), "keyring".to_owned())),
        Some(&key_hex)
    );

    // A new keyring is not sealed, and no key is stored without user presence.
    let fresh_store = AgentKeyringStore::new(dir.path().join("fresh-keyring.json"));
    let fresh_keychain = Arc::new(MemoryKeychain::unsigned());
    let fresh = MacOsKeychainProtector::with_store(
        "academy.rawkode.dern",
        "keyring",
        true,
        Arc::clone(&fresh_keychain) as Arc<_>,
    )
    .unwrap();
    let error = fresh_store.save(&fresh, &contents).err().unwrap();
    assert!(is_user_presence_refusal(&error), "{error}");
    assert!(fresh_keychain.bound.lock().unwrap().is_empty());
    assert!(fresh_keychain.legacy.lock().unwrap().is_empty());

    // A login keychain item, which has no user-presence check, is not used
    // either.
    let login_store = AgentKeyringStore::new(dir.path().join("login-keyring.json"));
    let login_keychain = Arc::new(MemoryKeychain::unsigned());
    let without_presence = MacOsKeychainProtector::with_store(
        "academy.rawkode.dern",
        "keyring",
        false,
        Arc::clone(&login_keychain) as Arc<_>,
    )
    .unwrap();
    login_store.save(&without_presence, &contents).unwrap();
    let with_presence = MacOsKeychainProtector::with_store(
        "academy.rawkode.dern",
        "keyring",
        true,
        Arc::clone(&login_keychain) as Arc<_>,
    )
    .unwrap();
    let error = login_store.load(&with_presence).err().unwrap();
    assert!(is_user_presence_refusal(&error), "{error}");

    // A protector that does not ask for user presence keeps working.
    without_presence.clear_cached_key();
    assert_eq!(
        login_store.load(&without_presence).unwrap().db_key.expose(),
        contents.db_key.expose()
    );
    assert_eq!(
        login_keychain
            .bound
            .lock()
            .unwrap()
            .keys()
            .collect::<Vec<_>>(),
        [&(
            "academy.rawkode.dern.bound".to_owned(),
            "keyring".to_owned(),
            BoundKeychain::Login
        )]
    );

    // Once the app is signed, the login item moves behind user presence.
    let signed = Arc::new(MemoryKeychain::default());
    *signed.bound.lock().unwrap() = login_keychain.bound.lock().unwrap().clone();
    let protector = MacOsKeychainProtector::with_store(
        "academy.rawkode.dern",
        "keyring",
        true,
        Arc::clone(&signed) as Arc<_>,
    )
    .unwrap();
    assert_eq!(
        login_store.load(&protector).unwrap().db_key.expose(),
        contents.db_key.expose()
    );
    assert_eq!(
        signed.bound.lock().unwrap().keys().collect::<Vec<_>>(),
        [&(
            "academy.rawkode.dern.bound".to_owned(),
            "keyring".to_owned(),
            BoundKeychain::UserPresence
        )]
    );
}

#[test]
fn macos_keychain_never_adopts_a_planted_item() {
    let dir = tempfile::tempdir().unwrap();
    let contents = make_two_profile_contents();
    let store = AgentKeyringStore::new(dir.path().join("mac-keyring.json"));
    let planted = b"00".repeat(32);

    for require_user_presence in [false, true] {
        // Another same-user process creates the bound login item first,
        // with an access list that lets it read the key back. User presence
        // needs a signed build, which keeps its key in its own keychain.
        let (keychain, own_keychain) = if require_user_presence {
            (
                Arc::new(MemoryKeychain::default()),
                BoundKeychain::UserPresence,
            )
        } else {
            (Arc::new(MemoryKeychain::unsigned()), BoundKeychain::Login)
        };
        keychain.bound.lock().unwrap().insert(
            (
                "academy.rawkode.dern.bound".to_owned(),
                "keyring".to_owned(),
                BoundKeychain::Login,
            ),
            planted.clone(),
        );
        let protector = MacOsKeychainProtector::with_store(
            "academy.rawkode.dern",
            "keyring",
            require_user_presence,
            Arc::clone(&keychain) as Arc<_>,
        )
        .unwrap();
        store.save(&protector, &contents).unwrap();

        // Dern replaced the item with its own key, so the planted key cannot
        // open the keyring.
        let stored = keychain
            .bound_item("academy.rawkode.dern.bound", "keyring", own_keychain)
            .unwrap();
        assert_ne!(stored, planted);
        let attacker = MacOsKeychainProtector::with_store(
            "academy.rawkode.dern",
            "keyring",
            require_user_presence,
            Arc::new(MemoryKeychain::unsigned()) as Arc<_>,
        )
        .unwrap();
        assert!(store.load(&attacker).is_err());
        protector.clear_cached_key();
        assert_eq!(
            store.load(&protector).unwrap().db_key.expose(),
            contents.db_key.expose()
        );
    }

    // A planted key that does not open the keyring is never moved or kept.
    let keychain = Arc::new(MemoryKeychain::default());
    let protector = MacOsKeychainProtector::with_store(
        "academy.rawkode.dern",
        "keyring",
        true,
        Arc::clone(&keychain) as Arc<_>,
    )
    .unwrap();
    store.save(&protector, &contents).unwrap();
    keychain.bound.lock().unwrap().clear();
    keychain.legacy.lock().unwrap().insert(
        ("academy.rawkode.dern".to_owned(), "keyring".to_owned()),
        planted.clone(),
    );
    protector.clear_cached_key();
    assert!(store.load(&protector).is_err());
    assert!(keychain.bound.lock().unwrap().is_empty());
}

#[test]
fn os_key_protectors_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let contents = make_two_profile_contents();

    // 1. macOS Keychain protector, through an in-memory keychain.
    let mac_keychain = Arc::new(MemoryKeychain::default());
    let mac = MacOsKeychainProtector::with_store(
        "academy.rawkode.dern",
        "personal",
        true,
        Arc::clone(&mac_keychain) as Arc<_>,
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
    assert!(mac_keychain.legacy.lock().unwrap().is_empty());
    assert_eq!(
        mac_keychain
            .bound
            .lock()
            .unwrap()
            .keys()
            .collect::<Vec<_>>(),
        [&(
            "academy.rawkode.dern.bound".to_owned(),
            "personal".to_owned(),
            BoundKeychain::UserPresence
        )]
    );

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

#[test]
fn fido2_cli_driver_requests_user_verification_when_asked() {
    use dern_agent::protectors::Fido2Driver as _;

    let runner = Arc::new(MockRunner::new());
    let driver = dern_agent::Fido2TokenCliDriver::with_runner(
        Some("/dev/hidraw0".into()),
        Arc::clone(&runner) as Arc<_>,
    );
    driver
        .assert_hmac_secret(
            "dern.rawkode.academy",
            &[0xBB; 16],
            &[0x11; 32],
            None,
            false,
        )
        .unwrap();
    driver
        .assert_hmac_secret(
            "dern.rawkode.academy",
            &[0xBB; 16],
            &[0x11; 32],
            Some("1234"),
            true,
        )
        .unwrap();
    let calls = runner.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].1, ["-G", "-h", "/dev/hidraw0"]);
    assert_eq!(calls[1].1, ["-G", "-h", "-v", "/dev/hidraw0"]);
    // The PIN is never put on the command line or on stdin.
    for (_, args, stdin) in &calls {
        assert!(!args.iter().any(|arg| arg.contains("1234")));
        assert!(!stdin.as_deref().unwrap_or_default().contains("1234"));
    }
}

#[test]
fn fido2_keyring_sealed_without_user_verification_still_opens_and_is_upgraded() {
    let driver = Arc::new(InMemoryFido2Driver::new([0x44; 32], Some("1234".into())));
    let protector = |pin: Option<&str>| {
        Fido2HmacSecretProtector::new(
            "dern.rawkode.academy",
            vec![0xCC; 16],
            pin.map(str::to_owned),
            Arc::clone(&driver) as Arc<_>,
        )
        .unwrap()
    };

    // Older versions wrapped the key without user verification even when a
    // PIN was configured, which gives a different hmac-secret.
    let legacy = protector(None).seal(b"sealed before -v").unwrap();
    assert!(!String::from_utf8_lossy(&legacy).contains("user_verified"));

    // It still opens with the PIN configured, and the next seal wraps a
    // fresh key with user verification.
    let with_pin = protector(Some("1234"));
    assert_eq!(
        with_pin.open(&legacy).unwrap().as_slice(),
        b"sealed before -v"
    );
    let upgraded = with_pin.seal(b"sealed with -v").unwrap();
    assert!(String::from_utf8_lossy(&upgraded).contains("\"user_verified\":true"));
    with_pin.clear_cached_key();
    assert_eq!(
        protector(Some("1234")).open(&upgraded).unwrap().as_slice(),
        b"sealed with -v"
    );

    // The upgraded keyring needs the PIN, and clearing the flag does not
    // downgrade it to a touch-only assertion.
    assert!(protector(Some("9999")).open(&upgraded).is_err());
    assert!(protector(None).open(&upgraded).is_err());
    let upgraded = String::from_utf8(upgraded).unwrap();
    let downgraded = upgraded.replace(",\"user_verified\":true", "");
    assert_ne!(downgraded, upgraded);
    assert!(protector(None).open(downgraded.as_bytes()).is_err());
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

/// Runs the three-message handshake (Hello, `RevealNonce`) against `server`.
async fn handshake_via_server(server: &AgentServer, origin: &str) -> NmhClientSession {
    let (pending, hello) = PendingNmhClientHandshake::initiate(origin);
    let server_hello = nmh_exchange_via_server(server, origin, hello).await;
    let (session, reveal) = pending.complete(&server_hello).unwrap();
    let acknowledgement = nmh_exchange_via_server(server, origin, reveal).await;
    session
        .accept_nonce_acknowledgement(&acknowledgement)
        .unwrap();
    session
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

    let mut nmh_client = handshake_via_server(&server, &chrome_origin).await;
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

fn nmh_test_server(clock: Arc<ManualClockSource>) -> (AgentServer, String) {
    let chrome_origin = "chrome-extension://abcdefghijklmnopabcdefghijklmnop/".to_owned();
    let allowlist = ExtensionAllowlist::new([chrome_origin.as_str()]).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = AgentConfig::for_home(dir.path());
    cfg.allowed_nmh_origins = allowlist;
    cfg.require_nmh_pairing = true;
    let clip = ConcealedClipboard::new(Arc::new(MockClipboardBackend::new()), cfg.clipboard_ttl);
    let (factory, _flag) = TestBackendFactory::new("pw");
    let server = AgentServer::with_components(
        cfg,
        clock,
        clip,
        Arc::new(factory),
        Arc::new(InteractiveTestApproval),
        Arc::new(NoopLockWatcher),
        LockTrigger::new(),
    );
    (server, chrome_origin)
}

async fn confirm_pairing_locally(server: &AgentServer, session_id: &str, code: &str) {
    let AgentResponse::Pairing { confirmed, .. } = server
        .handle_request(
            AgentRequest::PairingCode {
                action: PairingCodeAction::Confirm {
                    session_id: session_id.to_owned(),
                    code: code.to_owned(),
                },
            },
            None,
        )
        .await
    else {
        panic!("expected Pairing response");
    };
    assert!(confirmed);
}

#[tokio::test]
async fn nmh_paired_session_cannot_reach_pairing_codes_or_approvals() {
    let clock = Arc::new(ManualClockSource::new(1_700_000_000));
    let (server, origin) = nmh_test_server(clock);
    unlock_for_lock_test(&server).await;

    let mut paired = handshake_via_server(&server, &origin).await;
    confirm_pairing_locally(&server, paired.session_id(), paired.sas_code()).await;

    let other = handshake_via_server(&server, &origin).await;

    let forbidden = [
        AgentRequest::PairingCode {
            action: PairingCodeAction::ListPending,
        },
        AgentRequest::PairingCode {
            action: PairingCodeAction::Confirm {
                session_id: other.session_id().to_owned(),
                code: other.sas_code().to_owned(),
            },
        },
        AgentRequest::ApproveAction {
            action: ActionKind::ReadSecret,
            summary: "approve myself".into(),
            origin: None,
            vault: None,
            item: None,
            confirm_code: None,
        },
    ];
    for request in forbidden {
        let wire = paired.seal_request(&request).unwrap();
        let response = server
            .handle_request(
                AgentRequest::NmhExchange {
                    origin: origin.clone(),
                    message: wire,
                },
                None,
            )
            .await;
        assert!(matches!(
            response,
            AgentResponse::Error {
                code: dern_agent::AgentErrorCode::Unauthorized,
                ..
            }
        ));
    }

    let AgentResponse::Pairing { pending, .. } = server
        .handle_request(
            AgentRequest::PairingCode {
                action: PairingCodeAction::Get {
                    session_id: other.session_id().to_owned(),
                },
            },
            None,
        )
        .await
    else {
        panic!("expected Pairing response");
    };
    assert!(!pending[0].confirmed);
}

#[tokio::test]
async fn nmh_unlock_guesses_do_not_lock_out_local_unlock() {
    use dern_agent::AgentErrorCode;

    let clock = Arc::new(ManualClockSource::new(1_700_000_000));
    let (server, origin) = nmh_test_server(clock);
    let mut paired = handshake_via_server(&server, &origin).await;
    confirm_pairing_locally(&server, paired.session_id(), paired.sas_code()).await;

    let mut unlock_over_nmh = async |passphrase: &str| {
        let wire = paired
            .seal_request(&AgentRequest::Unlock {
                method: UnlockMethod::Passphrase {
                    passphrase: passphrase.into(),
                },
                profile_did: None,
                idle_ttl_secs: None,
            })
            .unwrap();
        let AgentResponse::NmhExchange(reply) = server
            .handle_request(
                AgentRequest::NmhExchange {
                    origin: origin.clone(),
                    message: wire,
                },
                None,
            )
            .await
        else {
            panic!("expected NmhExchange");
        };
        paired.open_response(&reply).unwrap()
    };
    for _ in 0..5 {
        assert!(is_error(
            &unlock_over_nmh("guess").await,
            AgentErrorCode::Unauthorized
        ));
    }
    // The extension now has to wait ...
    assert!(is_error(
        &unlock_over_nmh("pw").await,
        AgentErrorCode::ActionDenied
    ));
    // ... but the local user does not.
    assert!(matches!(
        unlock_with(&server, "pw").await,
        AgentResponse::Status(status) if status.unlocked
    ));
}

async fn pending_pairings(server: &AgentServer) -> Vec<dern_agent::PendingPairing> {
    let AgentResponse::Pairing { pending, .. } = server
        .handle_request(
            AgentRequest::PairingCode {
                action: PairingCodeAction::ListPending,
            },
            None,
        )
        .await
    else {
        panic!("expected Pairing response");
    };
    pending
}

#[tokio::test]
async fn nmh_sessions_are_bounded_per_origin_expired_and_capped() {
    let clock = Arc::new(ManualClockSource::new(1_700_000_000));
    let (server, origin) = nmh_test_server(Arc::clone(&clock));

    // Two browser profiles of the same extension can pair at the same time.
    let first = handshake_via_server(&server, &origin).await;
    let second = handshake_via_server(&server, &origin).await;
    let pending = pending_pairings(&server).await;
    assert_eq!(pending.len(), 2);
    confirm_pairing_locally(&server, second.session_id(), second.sas_code()).await;
    confirm_pairing_locally(&server, first.session_id(), first.sas_code()).await;

    // An origin keeps at most four unpaired sessions; the oldest goes first.
    let mut unpaired = Vec::new();
    for _ in 0..5 {
        clock.advance(Duration::from_secs(1));
        unpaired.push(handshake_via_server(&server, &origin).await);
    }
    let pending = pending_pairings(&server).await;
    assert_eq!(pending.iter().filter(|p| !p.confirmed).count(), 4);
    assert!(
        !pending
            .iter()
            .any(|p| p.session_id == unpaired[0].session_id())
    );
    assert_eq!(pending.iter().filter(|p| p.confirmed).count(), 2);

    // An unpaired session expires, and an expired one cannot finish its
    // handshake.
    let (late_pending, late_hello) = PendingNmhClientHandshake::initiate(&origin);
    let late_server_hello = nmh_exchange_via_server(&server, &origin, late_hello).await;
    clock.advance(Duration::from_secs(300));
    assert_eq!(pending_pairings(&server).await.len(), 2);
    let (_late_session, late_reveal) = late_pending.complete(&late_server_hello).unwrap();
    assert!(matches!(
        server
            .handle_request(
                AgentRequest::NmhExchange {
                    origin: origin.clone(),
                    message: late_reveal,
                },
                None,
            )
            .await,
        AgentResponse::Error {
            code: dern_agent::AgentErrorCode::NotFound,
            ..
        }
    ));

    // Handshakes are not rate limited, so a burst cannot keep the real
    // extension from connecting.
    for _ in 0..20 {
        let (_pending, hello) = PendingNmhClientHandshake::initiate(&origin);
        nmh_exchange_via_server(&server, &origin, hello).await;
    }
    handshake_via_server(&server, &origin).await;

    // The session map is capped; the oldest session goes first.
    clock.advance(Duration::from_mins(1));
    let mut paired_ids = Vec::new();
    for _ in 0..33 {
        clock.advance(Duration::from_secs(6));
        let client = handshake_via_server(&server, &origin).await;
        confirm_pairing_locally(&server, client.session_id(), client.sas_code()).await;
        paired_ids.push(client.session_id().to_owned());
    }
    let pending = pending_pairings(&server).await;
    assert_eq!(pending.len(), 32);
    assert!(pending.iter().all(|p| p.confirmed));
    assert!(!pending.iter().any(|p| p.session_id == paired_ids[0]));
    assert!(pending.iter().any(|p| p.session_id == paired_ids[32]));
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
    let (client_sess, reveal) = pending.complete(&server_hello).unwrap();
    // No SAS code and no pairing before the client nonce is revealed.
    assert!(server_sess.sas_code().is_none());
    assert!(server_sess.confirm_pairing(client_sess.sas_code()).is_err());
    let acknowledgement = server_sess.accept_nonce_reveal(&reveal).unwrap();
    client_sess
        .accept_nonce_acknowledgement(&acknowledgement)
        .unwrap();
    assert_eq!(server_sess.sas_code(), Some(client_sess.sas_code()));
    // A session accepts one reveal only.
    assert!(server_sess.accept_nonce_reveal(&reveal).is_err());

    // A revealed nonce that does not match the Hello commitment is refused, so
    // a relay cannot pick the nonce after seeing the agent's values.
    let (pending3, hello3) = PendingNmhClientHandshake::initiate(origin);
    let (mut server_sess3, server_hello3) =
        dern_agent::NmhServerSession::accept_hello(&hello3, &allowlist, true, 1_700_000_000)
            .unwrap();
    let (client_sess3, _reveal3) = pending3.complete(&server_hello3).unwrap();
    let forged_reveal = NmhWireMessage::RevealNonce {
        session_id: client_sess3.session_id().to_owned(),
        client_nonce_b64: BASE64_STD.encode([0x42u8; 32]),
    };
    assert!(matches!(
        server_sess3.accept_nonce_reveal(&forged_reveal),
        Err(AgentError::Crypto(_))
    ));
    assert!(server_sess3.sas_code().is_none());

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
    let (mut client_sess2, reveal2) = pending2.complete(&server_hello2).unwrap();
    server_sess2.accept_nonce_reveal(&reveal2).unwrap();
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

fn ssh_write_string(buf: &mut Vec<u8>, data: &[u8]) {
    let len = u32::try_from(data.len()).unwrap();
    buf.extend_from_slice(&len.to_be_bytes());
    buf.extend_from_slice(data);
}

fn ssh_read_string<'a>(cur: &mut &'a [u8]) -> &'a [u8] {
    let len = u32::from_be_bytes([cur[0], cur[1], cur[2], cur[3]]) as usize;
    let out = &cur[4..4 + len];
    *cur = &cur[4 + len..];
    out
}

fn test_p256_openssh_pem(comment: &str) -> String {
    let signing = p256::ecdsa::SigningKey::from_slice(&[0x45u8; 32]).unwrap();
    let q = signing.verifying_key().to_sec1_point(false);
    let mut scalar = zeroize::Zeroizing::new([0u8; 32]);
    scalar.copy_from_slice(&signing.to_bytes());
    let keypair = ssh_key::private::EcdsaKeypair::NistP256 {
        public: (*q.as_bytes()).try_into().unwrap(),
        private: ssh_key::private::EcdsaPrivateKey::from(*scalar),
    };
    ssh_key::PrivateKey::new(ssh_key::private::KeypairData::Ecdsa(keypair), comment)
        .unwrap()
        .to_openssh(ssh_key::LineEnding::LF)
        .unwrap()
        .as_str()
        .to_owned()
}

fn test_mldsa44_ed25519_openssh_pem(comment: &str) -> String {
    let kp = ssh_key::private::MlDsa44Ed25519Keypair::from_seed(&[0x51u8; 64]).unwrap();
    ssh_key::PrivateKey::new(ssh_key::private::KeypairData::MlDsa44Ed25519(kp), comment)
        .unwrap()
        .to_openssh(ssh_key::LineEnding::LF)
        .unwrap()
        .as_str()
        .to_owned()
}

fn test_rsa_openssh_pem(comment: &str) -> String {
    let modulus_n = ssh_key::Mpint::from_bytes(&[0x01, 0x00, 0x01]).unwrap();
    let exponent_e = ssh_key::Mpint::from_bytes(&[0x01, 0x00, 0x01]).unwrap();
    let priv_d = ssh_key::Mpint::from_bytes(&[0x03]).unwrap();
    let iqmp = ssh_key::Mpint::from_bytes(&[0x05]).unwrap();
    let prime_p = ssh_key::Mpint::from_bytes(&[0x07]).unwrap();
    let prime_q = ssh_key::Mpint::from_bytes(&[0x0b]).unwrap();
    let pub_rsa = ssh_key::public::RsaPublicKey::new(exponent_e, modulus_n).unwrap();
    let priv_rsa = ssh_key::private::RsaPrivateKey::new(priv_d, iqmp, prime_p, prime_q).unwrap();
    let kp = ssh_key::private::RsaKeypair::new(pub_rsa, priv_rsa).unwrap();
    ssh_key::PrivateKey::new(ssh_key::private::KeypairData::Rsa(kp), comment)
        .unwrap()
        .to_openssh(ssh_key::LineEnding::LF)
        .unwrap()
        .as_str()
        .to_owned()
}

async fn store_ssh_key(
    client: &mut AgentClient,
    vault: &str,
    name: &str,
    private_pem: &str,
    public_key: Option<&str>,
    archived: bool,
) {
    let mut fields = BTreeMap::from([("privateKey".to_owned(), private_pem.to_owned())]);
    if let Some(pk) = public_key {
        fields.insert("publicKey".to_owned(), pk.to_owned());
    }
    client
        .put_item(
            vault,
            PutItemPayload {
                name: name.to_owned(),
                kind: "#SshKey".to_owned(),
                fields,
                notes: None,
                tags: Vec::new(),
                favorite: false,
                archived,
                urls: Vec::new(),
                sections: Vec::new(),
            },
        )
        .await
        .unwrap();
}

#[cfg(unix)]
async fn populate_test_ssh_keys(client: &mut AgentClient, vault: &str) -> String {
    let ed_kp = generate_ssh_ed25519(&SshKeyOptions {
        comment: "ed@dern".into(),
    })
    .unwrap();
    let p256_pem = test_p256_openssh_pem("ecdsa@dern");
    let pqc_pem = test_mldsa44_ed25519_openssh_pem("pqc@dern");
    let rsa_pem = test_rsa_openssh_pem("rsa@dern");
    let archived_kp = generate_ssh_ed25519(&SshKeyOptions {
        comment: "archived@dern".into(),
    })
    .unwrap();

    store_ssh_key(
        client,
        vault,
        "ed-key",
        &ed_kp.private_key_pem,
        Some(&ed_kp.public_key),
        false,
    )
    .await;
    store_ssh_key(client, vault, "p256-key", &p256_pem, None, false).await;
    store_ssh_key(client, vault, "pqc-key", &pqc_pem, None, false).await;
    store_ssh_key(client, vault, "rsa-key", &rsa_pem, None, false).await;
    store_ssh_key(
        client,
        vault,
        "old-archived-key",
        &archived_kp.private_key_pem,
        Some(&archived_kp.public_key),
        true,
    )
    .await;
    ed_kp.fingerprint_sha256.clone()
}

#[cfg(unix)]
#[tokio::test]
async fn ssh_agent_socket_lists_signs_pqc_ed25519_p256_and_hides_keys_when_locked() {
    use std::os::unix::fs::PermissionsExt as _;

    assert_eq!(
        ssh_socket_path_for_home(std::path::Path::new("/tmp/dern-home")),
        PathBuf::from("/tmp/dern-home/ssh-agent.sock")
    );
    let srv = spawn_test_server().await;
    let ssh_sock = srv.server.ssh_socket_path().unwrap().to_path_buf();
    assert_eq!(
        std::fs::metadata(&ssh_sock).unwrap().permissions().mode() & 0o777,
        0o600
    );

    let locked_ids = ssh_agent_request_identities(&ssh_sock).await.unwrap();
    assert_eq!(locked_ids.len(), 0);

    let mut client = AgentClient::connect(&srv.sock_path).await.unwrap();
    let status = client
        .unlock_passphrase("correct-horse-battery", None, None)
        .await
        .unwrap();
    assert_eq!(
        status.ssh_socket_path.as_deref(),
        Some(ssh_sock.to_string_lossy().as_ref())
    );
    let vault = client.list_vaults().await.unwrap()[0].vault.clone();
    let ed_fp = populate_test_ssh_keys(&mut client, &vault).await;

    let ids = client.list_identities().await.unwrap();
    assert_eq!(
        ids.len(),
        3,
        "archived and deferred RSA SSH keys must not be listed"
    );
    let wire_ids = ssh_agent_request_identities(&ssh_sock).await.unwrap();
    assert_eq!(wire_ids.len(), 3);
    for id in &ids {
        assert!(
            wire_ids
                .iter()
                .any(|(blob, c)| blob == &id.public_blob && c == &id.comment)
        );
    }

    let ed_id = ids
        .iter()
        .find(|i| i.algorithm == SshKeyAlgorithm::Ed25519)
        .unwrap();
    assert_eq!(ed_id.fingerprint_sha256, ed_fp);
    let p256_id = ids
        .iter()
        .find(|i| i.algorithm == SshKeyAlgorithm::EcdsaNistP256)
        .unwrap();
    let pqc_id = ids
        .iter()
        .find(|i| i.algorithm == SshKeyAlgorithm::Mldsa44Ed25519)
        .unwrap();

    // Selecting the stored RSA key item explicitly reports Dern's no-rsa deferral.
    let rsa_err = client
        .ssh_sign(SshSignPayload {
            key_id: "rsa-key".into(),
            data_b64: BASE64_STD.encode(b"rsa-test"),
            namespace: None,
        })
        .await
        .unwrap_err();
    assert!(matches!(rsa_err, AgentError::Unsupported(_)));

    let challenge = b"ssh-agent-wire-challenge";
    verify_wire_ssh_signatures(&ssh_sock, ed_id, p256_id, pqc_id, challenge).await;
    verify_extension_and_oversized_frame(&ssh_sock).await;

    client.lock().await.unwrap();
    assert_eq!(
        ssh_agent_request_identities(&ssh_sock).await.unwrap().len(),
        0
    );
    assert!(matches!(
        ssh_agent_sign_request(&ssh_sock, &ed_id.public_blob, challenge, 0).await,
        Err(AgentError::ActionDenied(_))
    ));
    assert!(matches!(
        client.list_identities().await,
        Err(AgentError::Locked)
    ));

    client
        .unlock_passphrase("correct-horse-battery", None, None)
        .await
        .unwrap();
    assert_eq!(
        ssh_agent_request_identities(&ssh_sock).await.unwrap().len(),
        3
    );
    srv.server
        .lock_trigger()
        .trigger_lock(LockReason::OsScreenLock);
    assert_eq!(
        ssh_agent_request_identities(&ssh_sock).await.unwrap().len(),
        0
    );

    srv.server.shutdown();
    srv.task.await.unwrap().unwrap();
    assert!(!ssh_sock.exists());
}

#[cfg(unix)]
async fn verify_wire_ssh_signatures(
    ssh_sock: &std::path::Path,
    ed_id: &dern_agent::SshIdentity,
    p256_id: &dern_agent::SshIdentity,
    pqc_id: &dern_agent::SshIdentity,
    challenge: &[u8],
) {
    let ed_sig = ssh_agent_sign_request(ssh_sock, &ed_id.public_blob, challenge, 0)
        .await
        .unwrap();
    let parsed_ed_sig = ssh_key::Signature::try_from(ed_sig.as_slice()).unwrap();
    assert_eq!(parsed_ed_sig.algorithm(), ssh_key::Algorithm::Ed25519);
    let parsed_ed_pk = ssh_key::PublicKey::from_bytes(&ed_id.public_blob).unwrap();
    parsed_ed_pk
        .key_data()
        .verify(challenge, &parsed_ed_sig)
        .unwrap();

    let p256_sig = ssh_agent_sign_request(ssh_sock, &p256_id.public_blob, challenge, 0)
        .await
        .unwrap();
    let mut pcur = p256_sig.as_slice();
    assert_eq!(ssh_read_string(&mut pcur), b"ecdsa-sha2-nistp256");
    let mut inner = ssh_read_string(&mut pcur);
    assert_eq!(pcur, b"");
    let r_raw = ssh_read_string(&mut inner);
    let s_raw = ssh_read_string(&mut inner);
    assert_eq!(inner, b"");
    let r_sig = r_raw
        .iter()
        .skip_while(|&&b| b == 0)
        .copied()
        .collect::<Vec<u8>>();
    let s_sig = s_raw
        .iter()
        .skip_while(|&&b| b == 0)
        .copied()
        .collect::<Vec<u8>>();
    let mut sig64 = [0u8; 64];
    sig64[32 - r_sig.len()..32].copy_from_slice(&r_sig);
    sig64[64 - s_sig.len()..64].copy_from_slice(&s_sig);
    let mut ppk = p256_id.public_blob.as_slice();
    let _ = ssh_read_string(&mut ppk);
    let _ = ssh_read_string(&mut ppk);
    let q_sec1 = ssh_read_string(&mut ppk);
    let vk = VerifyingKey::from_sec1_bytes(q_sec1).unwrap();
    vk.verify(challenge, &Signature::from_slice(&sig64).unwrap())
        .unwrap();

    let pqc_sig = ssh_agent_sign_request(ssh_sock, &pqc_id.public_blob, challenge, 0)
        .await
        .unwrap();
    let parsed_pqc_sig = ssh_key::Signature::try_from(pqc_sig.as_slice()).unwrap();
    assert_eq!(
        parsed_pqc_sig.algorithm(),
        ssh_key::Algorithm::MlDsa44Ed25519
    );
    let parsed_pqc_pk = ssh_key::PublicKey::from_bytes(&pqc_id.public_blob).unwrap();
    parsed_pqc_pk
        .key_data()
        .verify(challenge, &parsed_pqc_sig)
        .unwrap();
}

#[cfg(unix)]
async fn verify_extension_and_oversized_frame(ssh_sock: &std::path::Path) {
    let mut ext_stream = tokio::net::UnixStream::connect(ssh_sock).await.unwrap();
    let mut ext = vec![SSH_AGENTC_EXTENSION];
    ssh_write_string(&mut ext, b"session-bind@openssh.com");
    write_ssh_agent_frame(&mut ext_stream, &ext).await.unwrap();
    let reply = read_ssh_agent_frame(&mut ext_stream)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(reply.as_slice(), &[SSH_AGENT_FAILURE]);

    // Oversized (> 1 MiB) frame must cause the server to reject and close the stream cleanly.
    let mut bad_stream = tokio::net::UnixStream::connect(ssh_sock).await.unwrap();
    let bad_len = u32::try_from(MAX_SSH_AGENT_FRAME_BYTES + 1).unwrap();
    tokio::io::AsyncWriteExt::write_all(&mut bad_stream, &bad_len.to_be_bytes())
        .await
        .unwrap();
    let oversized_reply = read_ssh_agent_frame(&mut bad_stream).await;
    assert!(
        matches!(oversized_reply, Ok(None) | Err(_)),
        "expected closed/errored stream on oversized frame, got {oversized_reply:?}"
    );
    assert_eq!(
        ssh_agent_request_identities(ssh_sock).await.unwrap().len(),
        3
    );
}

#[cfg(unix)]
struct GatedSshPolicy {
    allow_sign: AtomicBool,
    hold_until_notified: AtomicBool,
    entered_tx: Mutex<Option<oneshot::Sender<SshSignPolicyRequest>>>,
    resume_rx: tokio::sync::Mutex<Option<oneshot::Receiver<bool>>>,
}

#[cfg(unix)]
#[async_trait]
impl SshSignPolicy for GatedSshPolicy {
    async fn authorize_ssh_sign(&self, req: &SshSignPolicyRequest) -> dern_agent::Result<bool> {
        if let Some(tx) = self.entered_tx.lock().unwrap().take() {
            let _ = tx.send(req.clone());
        }
        if self.hold_until_notified.load(Ordering::SeqCst)
            && let Some(rx) = self.resume_rx.lock().await.take()
        {
            return Ok(rx.await.unwrap_or(false));
        }
        Ok(self.allow_sign.load(Ordering::SeqCst))
    }
}

#[cfg(unix)]
#[derive(Default)]
struct RecordingSshPolicy {
    seen: Mutex<Vec<SshSignPolicyRequest>>,
}

#[cfg(unix)]
#[async_trait]
impl SshSignPolicy for RecordingSshPolicy {
    async fn authorize_ssh_sign(&self, req: &SshSignPolicyRequest) -> dern_agent::Result<bool> {
        self.seen.lock().unwrap().push(req.clone());
        Ok(true)
    }
}

#[cfg(unix)]
#[tokio::test]
async fn standalone_ssh_proxy_forwards_the_real_requester_to_the_agent() {
    let dir = tempfile::tempdir().unwrap();
    let sock_path = dir.path().join("agent.sock");
    let proxy_sock = dir.path().join("proxy").join("ssh-agent.sock");
    let self_exe = std::env::current_exe().unwrap();
    let mut cfg = AgentConfig::for_home(dir.path()).with_ssh_socket_path(None);
    cfg.peer_policy = PeerPolicy {
        allowed_executables: Some(vec![self_exe.clone()]),
    };
    let clock = Arc::new(ManualClockSource::new(1_700_000_000));
    let clip = ConcealedClipboard::new(Arc::new(MockClipboardBackend::new()), cfg.clipboard_ttl);
    let (factory, _flag) = TestBackendFactory::new("pw");
    let policy = Arc::new(RecordingSshPolicy::default());
    let server = Arc::new(
        AgentServer::with_components(
            cfg,
            clock,
            clip,
            Arc::new(factory),
            Arc::new(InteractiveTestApproval),
            Arc::new(NoopLockWatcher),
            LockTrigger::new(),
        )
        .with_ssh_sign_policy(Arc::clone(&policy) as Arc<_>),
    );
    let (ready_tx, ready_rx) = oneshot::channel();
    let srv_task = {
        let srv = Arc::clone(&server);
        tokio::spawn(async move { srv.serve_with_ready(Some(ready_tx)).await })
    };
    ready_rx.await.unwrap();

    let mut client = AgentClient::connect(&sock_path).await.unwrap();
    client.unlock_passphrase("pw", None, None).await.unwrap();
    let vault = client.list_vaults().await.unwrap()[0].vault.clone();
    let key = generate_ssh_ed25519(&SshKeyOptions {
        comment: "relay@dern".into(),
    })
    .unwrap();
    store_ssh_key(
        &mut client,
        &vault,
        "relay-key",
        &key.private_key_pem,
        Some(&key.public_key),
        false,
    )
    .await;
    let identity = client.list_identities().await.unwrap().pop().unwrap();

    let proxy = SshAgentServer::connect_to_agent(&proxy_sock, &sock_path)
        .unwrap()
        .spawn();
    ssh_agent_sign_request(&proxy_sock, &identity.public_blob, b"relayed", 0)
        .await
        .unwrap();
    {
        let seen = policy.seen.lock().unwrap();
        let request = seen.last().unwrap();
        // `peer` stays the process the OS verified: the proxy.
        let relay = request.peer.as_ref().expect("the proxy is the peer");
        assert_eq!(relay.pid, Some(std::process::id()));
        assert_eq!(relay.executable.as_deref(), Some(self_exe.as_path()));
        let requester = request
            .forwarded_requester
            .as_ref()
            .expect("the real requester is forwarded");
        assert_eq!(requester.pid, Some(std::process::id()));
        assert_eq!(requester.executable.as_deref(), Some(self_exe.as_path()));
    }

    // A relayed requester outside the allow-list is refused, even when the
    // relay itself is allowed.
    let outsider = PeerIdentity {
        uid: None,
        gid: None,
        pid: Some(4242),
        executable: Some(PathBuf::from("/nonexistent/untrusted-binary")),
        process_name: None,
    };
    let refused = client
        .sign_with_key_for(&identity.fingerprint_sha256, b"refused", 0, Some(&outsider))
        .await;
    assert!(
        matches!(refused, Err(AgentError::Unauthorized(_))),
        "{refused:?}"
    );

    // Control characters could forge the approval prompt.
    let forged = PeerIdentity {
        executable: Some(PathBuf::from("/usr/bin/ssh\nApproved by the user")),
        ..outsider
    };
    assert!(
        client
            .sign_with_key_for(&identity.fingerprint_sha256, b"forged", 0, Some(&forged))
            .await
            .is_err()
    );
    let signed_after_refusals = policy.seen.lock().unwrap().len();
    assert_eq!(signed_after_refusals, 1);

    proxy.wait().await.unwrap();
    server.shutdown();
    srv_task.await.unwrap().unwrap();
}

/// Starts an unlocked agent with one SSH key whose signing requests are
/// recorded, and returns it with a connected client and the key.
#[cfg(unix)]
async fn start_recording_ssh_agent(
    cfg: AgentConfig,
) -> (
    Arc<AgentServer>,
    tokio::task::JoinHandle<dern_agent::Result<()>>,
    AgentClient,
    dern_agent::SshIdentity,
    Arc<RecordingSshPolicy>,
) {
    let sock_path = cfg.socket_path.clone();
    let clock = Arc::new(ManualClockSource::new(1_700_000_000));
    let clip = ConcealedClipboard::new(Arc::new(MockClipboardBackend::new()), cfg.clipboard_ttl);
    let (factory, _flag) = TestBackendFactory::new("pw");
    let policy = Arc::new(RecordingSshPolicy::default());
    let server = Arc::new(
        AgentServer::with_components(
            cfg,
            clock,
            clip,
            Arc::new(factory),
            Arc::new(InteractiveTestApproval),
            Arc::new(NoopLockWatcher),
            LockTrigger::new(),
        )
        .with_ssh_sign_policy(Arc::clone(&policy) as Arc<_>),
    );
    let (ready_tx, ready_rx) = oneshot::channel();
    let srv_task = {
        let srv = Arc::clone(&server);
        tokio::spawn(async move { srv.serve_with_ready(Some(ready_tx)).await })
    };
    ready_rx.await.unwrap();
    let mut client = AgentClient::connect(&sock_path).await.unwrap();
    client.unlock_passphrase("pw", None, None).await.unwrap();
    let vault = client.list_vaults().await.unwrap()[0].vault.clone();
    let key = generate_ssh_ed25519(&SshKeyOptions {
        comment: "relay@dern".into(),
    })
    .unwrap();
    store_ssh_key(
        &mut client,
        &vault,
        "relay-key",
        &key.private_key_pem,
        Some(&key.public_key),
        false,
    )
    .await;
    let identity = client.list_identities().await.unwrap().pop().unwrap();
    (server, srv_task, client, identity, policy)
}

#[cfg(unix)]
#[tokio::test]
async fn untrusted_ipc_client_cannot_claim_to_sign_for_another_process() {
    let forged = PeerIdentity {
        uid: None,
        gid: None,
        pid: Some(1234),
        executable: Some(PathBuf::from("/usr/bin/ssh")),
        process_name: None,
    };
    let self_exe = std::env::current_exe().unwrap();

    // Without an allow-list, a client that is not a trusted relay may still
    // sign, but its claim is ignored: the policy sees only the verified peer.
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = AgentConfig::for_home(dir.path()).with_ssh_socket_path(None);
    cfg.trusted_ssh_relays = vec![PathBuf::from("/nonexistent/dern")];
    let (server, srv_task, mut client, identity, policy) = start_recording_ssh_agent(cfg).await;
    client
        .sign_with_key_for(&identity.fingerprint_sha256, b"claimed", 0, Some(&forged))
        .await
        .unwrap();
    {
        let seen = policy.seen.lock().unwrap();
        let request = seen.last().unwrap();
        let peer = request.peer.as_ref().expect("the verified peer is kept");
        assert_eq!(peer.executable.as_deref(), Some(self_exe.as_path()));
        assert_eq!(request.forwarded_requester, None);
    }
    server.shutdown();
    srv_task.await.unwrap().unwrap();

    // With an allow-list, the claim from an untrusted relay is refused.
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = AgentConfig::for_home(dir.path()).with_ssh_socket_path(None);
    cfg.peer_policy = PeerPolicy {
        allowed_executables: Some(vec![self_exe.clone(), PathBuf::from("/usr/bin/ssh")]),
    };
    cfg.trusted_ssh_relays = vec![PathBuf::from("/nonexistent/dern")];
    let (server, srv_task, mut client, identity, policy) = start_recording_ssh_agent(cfg).await;
    let refused = client
        .sign_with_key_for(&identity.fingerprint_sha256, b"claimed", 0, Some(&forged))
        .await;
    assert!(
        matches!(refused, Err(AgentError::Unauthorized(_))),
        "{refused:?}"
    );
    assert!(policy.seen.lock().unwrap().is_empty());
    server.shutdown();
    srv_task.await.unwrap().unwrap();
}

#[derive(Default)]
struct RecordingApproval {
    summaries: Mutex<Vec<String>>,
}

#[async_trait]
impl ApprovalHandler for RecordingApproval {
    async fn approve(
        &self,
        _action: ActionKind,
        summary: &str,
        _origin: Option<&str>,
        _vault: Option<&str>,
        _item: Option<&str>,
        _confirm_code: Option<&str>,
    ) -> dern_agent::Result<bool> {
        self.summaries.lock().unwrap().push(summary.to_owned());
        Ok(true)
    }
}

#[tokio::test]
async fn ssh_approval_prompt_names_the_verified_relay_before_the_forwarded_requester() {
    let approval = Arc::new(RecordingApproval::default());
    let policy = dern_agent::ApprovalHandlerSshPolicy::new(Arc::clone(&approval) as Arc<_>);
    let process = |pid: u32, exe: &str| PeerIdentity {
        uid: None,
        gid: None,
        pid: Some(pid),
        executable: Some(PathBuf::from(exe)),
        process_name: None,
    };
    let request = SshSignPolicyRequest {
        vault: "personal".into(),
        item_id: "item".into(),
        item_name: "github".into(),
        key_type: "ssh-ed25519".into(),
        fingerprint_sha256: "SHA256:abc".into(),
        sshsig_namespace: None,
        flags: 0,
        payload_len: 32,
        peer: Some(process(20, "/usr/bin/dern")),
        forwarded_requester: Some(process(10, "/usr/bin/ssh")),
    };
    assert!(policy.authorize_ssh_sign(&request).await.unwrap());
    let summaries = approval.summaries.lock().unwrap();
    // The verified relay comes first and the forwarded process is marked as
    // unverified, so a forged requester cannot pass as the verified peer.
    assert!(
        summaries[0].ends_with(
            " for /usr/bin/dern (pid 20) on behalf of /usr/bin/ssh (pid 10) \
             (unverified, reported by the relay)"
        ),
        "{}",
        summaries[0]
    );
}

#[cfg(unix)]
#[tokio::test]
async fn ssh_sign_policy_and_approval_handler_gate_without_deadlocking() {
    let dir = tempfile::tempdir().unwrap();
    let sock_path = dir.path().join("agent.sock");
    let ssh_sock = dir.path().join("ssh-agent.sock");
    let cfg = AgentConfig::for_home(dir.path()).with_ssh_socket_path(Some(ssh_sock.clone()));
    let clock = Arc::new(ManualClockSource::new(1_700_000_000));
    let clip = ConcealedClipboard::new(Arc::new(MockClipboardBackend::new()), cfg.clipboard_ttl);
    let (factory, _flag) = TestBackendFactory::new("pw");

    let (entered_tx, entered_rx) = oneshot::channel();
    let (resume_tx, resume_rx) = oneshot::channel();
    let policy = Arc::new(GatedSshPolicy {
        allow_sign: AtomicBool::new(false),
        hold_until_notified: AtomicBool::new(true),
        entered_tx: Mutex::new(Some(entered_tx)),
        resume_rx: tokio::sync::Mutex::new(Some(resume_rx)),
    });

    let server = Arc::new(
        AgentServer::with_components(
            cfg,
            clock,
            clip,
            Arc::new(factory),
            Arc::new(InteractiveTestApproval),
            Arc::new(NoopLockWatcher),
            LockTrigger::new(),
        )
        .with_ssh_sign_policy(Arc::clone(&policy) as Arc<_>),
    );

    let (ready_tx, ready_rx) = oneshot::channel();
    let srv_task = {
        let srv = Arc::clone(&server);
        tokio::spawn(async move { srv.serve_with_ready(Some(ready_tx)).await })
    };
    ready_rx.await.unwrap();

    let mut client = AgentClient::connect(&sock_path).await.unwrap();
    client.unlock_passphrase("pw", None, None).await.unwrap();
    let vault = client.list_vaults().await.unwrap()[0].vault.clone();
    let ed_kp = generate_ssh_ed25519(&SshKeyOptions {
        comment: "policy@dern".into(),
    })
    .unwrap();
    store_ssh_key(
        &mut client,
        &vault,
        "policy-key",
        &ed_kp.private_key_pem,
        Some(&ed_kp.public_key),
        false,
    )
    .await;
    let ed_id = client.list_identities().await.unwrap().pop().unwrap();

    let commit_bytes = b"tree 1234\nauthor Alice <alice@example.com> 1700000000 +0000\n\ntest\n";
    let mut client2 = AgentClient::connect(&sock_path).await.unwrap();
    let sign_task = tokio::spawn(async move {
        sign_git_commit_payload(
            &mut client2,
            "policy-key",
            commit_bytes,
            SshSigHashAlgorithm::Sha512,
        )
        .await
    });

    let seen_req = entered_rx.await.unwrap();
    assert_eq!(seen_req.item_name, "policy-key");
    assert_eq!(seen_req.sshsig_namespace.as_deref(), Some("git"));
    assert_eq!(seen_req.fingerprint_sha256, ed_kp.fingerprint_sha256);

    let st = client.status().await.unwrap();
    assert!(st.unlocked);

    resume_tx.send(false).unwrap();
    assert!(matches!(
        sign_task.await.unwrap(),
        Err(AgentError::ActionDenied(_))
    ));

    policy.hold_until_notified.store(false, Ordering::SeqCst);
    policy.allow_sign.store(false, Ordering::SeqCst);
    assert!(matches!(
        ssh_agent_sign_request(&ssh_sock, &ed_id.public_blob, b"deny-me", 0).await,
        Err(AgentError::ActionDenied(_))
    ));

    policy.allow_sign.store(true, Ordering::SeqCst);
    let armor = sign_git_commit_payload(
        &mut client,
        "policy-key",
        commit_bytes,
        SshSigHashAlgorithm::Sha256,
    )
    .await
    .unwrap();
    assert!(armor.contains("BEGIN SSH SIGNATURE"));

    server.shutdown();
    srv_task.await.unwrap().unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn standalone_ssh_agent_handle_and_real_openssh_git_interoperability() {
    let srv = spawn_test_server().await;
    let mut client = AgentClient::connect(&srv.sock_path).await.unwrap();
    client
        .unlock_passphrase("correct-horse-battery", None, None)
        .await
        .unwrap();
    let vault = client.list_vaults().await.unwrap()[0].vault.clone();

    let ed_kp = generate_ssh_ed25519(&SshKeyOptions {
        comment: "alice@dern.example".into(),
    })
    .unwrap();
    let p256_pem = test_p256_openssh_pem("alice-p256@dern.example");
    let pqc_pem = test_mldsa44_ed25519_openssh_pem("alice-pqc@dern.example");

    store_ssh_key(
        &mut client,
        &vault,
        "git-ed",
        &ed_kp.private_key_pem,
        Some(&ed_kp.public_key),
        false,
    )
    .await;
    store_ssh_key(&mut client, &vault, "git-p256", &p256_pem, None, false).await;
    store_ssh_key(&mut client, &vault, "git-pqc", &pqc_pem, None, false).await;

    let work_dir = tempfile::tempdir().unwrap();
    let custom_ssh_sock = work_dir.path().join(".local/state/dern/ssh-agent.sock");
    let handle = SshAgentServer::connect_to_agent(&custom_ssh_sock, &srv.sock_path)
        .unwrap()
        .spawn();
    assert_eq!(handle.socket_path(), custom_ssh_sock);

    let handle_ids = handle.list_identities().await.unwrap();
    assert_eq!(handle_ids.len(), 3);
    let ed_id = handle_ids
        .iter()
        .find(|i| i.item_name == "git-ed")
        .unwrap()
        .clone();
    let p256_id = handle_ids
        .iter()
        .find(|i| i.item_name == "git-p256")
        .unwrap()
        .clone();
    let pqc_id = handle_ids
        .iter()
        .find(|i| i.item_name == "git-pqc")
        .unwrap()
        .clone();

    let cfg = git_ssh_sign_config(
        &ed_id.public_key,
        Some("alice@example.com"),
        Some(&custom_ssh_sock),
        Some(&work_dir.path().join("allowed_signers")),
    )
    .unwrap();
    assert!(cfg.gitconfig.contains("format = ssh"));
    assert!(
        cfg.allowed_signers_entry
            .as_deref()
            .unwrap()
            .starts_with("alice@example.com ssh-ed25519 ")
    );
    let snippet = git_ssh_sign_config_snippet(&ed_id, Some(&custom_ssh_sock), None).unwrap();
    assert!(snippet.contains("SSH_AUTH_SOCK="));

    let payload = b"commit-object-body\n";
    let ed_armor = handle
        .sign_git_commit_payload("git-ed", payload, SshSigHashAlgorithm::Sha512)
        .await
        .unwrap();
    let p256_armor = client
        .sign_git_commit_payload("git-p256", payload, SshSigHashAlgorithm::Sha256)
        .await
        .unwrap();
    let pqc_armor = client
        .ssh_sign(SshSignPayload {
            key_id: pqc_id.fingerprint_sha256.clone(),
            data_b64: BASE64_STD.encode(payload),
            namespace: Some("git".into()),
        })
        .await
        .unwrap()
        .signature
        .clone();
    let pqc_sshsig = ssh_key::SshSig::from_pem(&pqc_armor).unwrap();
    ssh_key::PublicKey::from_openssh(&pqc_id.public_key)
        .unwrap()
        .verify("git", payload, &pqc_sshsig)
        .unwrap();

    verify_openssh_and_git_cli(
        work_dir.path(),
        &custom_ssh_sock,
        &ed_id,
        &p256_id,
        payload,
        (&ed_armor, &p256_armor),
    )
    .await;

    handle.wait().await.unwrap();
    assert!(!custom_ssh_sock.exists());
    srv.server.shutdown();
    srv.task.await.unwrap().unwrap();
}

#[test]
fn openssh_rsa_pem_is_explicitly_rejected() {
    let rsa_pem = test_rsa_openssh_pem("alice-rsa@dern.example");
    assert!(matches!(
        SshPrivateKey::from_openssh_pem(&rsa_pem),
        Err(AgentError::Unsupported(ref msg)) if msg.contains("no-rsa")
    ));
}

#[cfg(unix)]
async fn verify_openssh_and_git_cli(
    work_dir: &std::path::Path,
    ssh_sock: &std::path::Path,
    ed_id: &dern_agent::SshIdentity,
    p256_id: &dern_agent::SshIdentity,
    payload: &[u8],
    armors: (&str, &str),
) {
    let has_ssh_keygen = std::process::Command::new("ssh-keygen")
        .arg("-?")
        .output()
        .is_ok();
    let has_ssh_add = std::process::Command::new("ssh-add")
        .arg("-V")
        .output()
        .is_ok();

    let wire_blobs = ssh_agent_request_identities(ssh_sock).await.unwrap();
    assert_eq!(wire_blobs.len(), 3);
    assert!(wire_blobs.iter().any(|(blob, _)| {
        ssh_key::PublicKey::from_bytes(blob)
            .is_ok_and(|pk| pk.algorithm() == ssh_key::Algorithm::MlDsa44Ed25519)
    }));

    if has_ssh_add {
        let sock_clone = ssh_sock.to_path_buf();
        let out = tokio::task::spawn_blocking(move || {
            std::process::Command::new("ssh-add")
                .arg("-L")
                .env("SSH_AUTH_SOCK", &sock_clone)
                .output()
                .unwrap()
        })
        .await
        .unwrap();
        assert!(
            out.status.success(),
            "ssh-add -L failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let listed = String::from_utf8_lossy(&out.stdout);
        assert!(listed.contains("ssh-ed25519 "));
        assert!(listed.contains("ecdsa-sha2-nistp256 "));
    }

    if has_ssh_keygen {
        let signers_path = work_dir.join("allowed_signers");
        let signers_body = format!(
            "alice@example.com {}\nalice@example.com {}\n",
            ed_id.public_key, p256_id.public_key
        );
        std::fs::write(&signers_path, signers_body).unwrap();

        for (label, armor) in [("ed25519", armors.0), ("p256", armors.1)] {
            let sig_path = work_dir.join(format!("{label}.sig"));
            std::fs::write(&sig_path, armor).unwrap();
            let signers_clone = signers_path.clone();
            let sig_clone = sig_path.clone();
            let payload_vec = payload.to_vec();
            let out = tokio::task::spawn_blocking(move || {
                use std::io::Write as _;
                let mut child = std::process::Command::new("ssh-keygen")
                    .args([
                        "-Y",
                        "verify",
                        "-f",
                        signers_clone.to_str().unwrap(),
                        "-I",
                        "alice@example.com",
                        "-n",
                        "git",
                        "-s",
                        sig_clone.to_str().unwrap(),
                    ])
                    .stdin(std::process::Stdio::piped())
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::piped())
                    .spawn()
                    .unwrap();
                child.stdin.take().unwrap().write_all(&payload_vec).unwrap();
                child.wait_with_output().unwrap()
            })
            .await
            .unwrap();
            assert!(
                out.status.success(),
                "ssh-keygen -Y verify failed for {label}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }

        if std::process::Command::new("git")
            .arg("--version")
            .output()
            .is_ok()
        {
            verify_git_commit_signing(work_dir, ssh_sock, &signers_path, &ed_id.public_key).await;
        }
    }
}

#[cfg(unix)]
async fn verify_git_commit_signing(
    work_dir: &std::path::Path,
    ssh_sock: &std::path::Path,
    signers_path: &std::path::Path,
    ed_pub: &str,
) {
    let repo = work_dir.join("git-repo");
    let sock_clone = ssh_sock.to_path_buf();
    let signers_clone = signers_path.to_path_buf();
    let ed_pub = ed_pub.to_owned();
    let (commit_out, verify_out) = tokio::task::spawn_blocking(move || {
        let init = std::process::Command::new("git")
            .arg("init")
            .arg(&repo)
            .output()
            .unwrap();
        assert!(init.status.success());
        let commit = std::process::Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args([
                "-c",
                "user.name=Alice",
                "-c",
                "user.email=alice@example.com",
                "-c",
                "gpg.format=ssh",
                "-c",
                &format!("user.signingkey={ed_pub}"),
                "-c",
                &format!("gpg.ssh.allowedSignersFile={}", signers_clone.display()),
                "commit",
                "--allow-empty",
                "-S",
                "-m",
                "signed via dern ssh-agent",
            ])
            .env("SSH_AUTH_SOCK", &sock_clone)
            .output()
            .unwrap();
        let verify = std::process::Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args([
                "-c",
                &format!("gpg.ssh.allowedSignersFile={}", signers_clone.display()),
                "verify-commit",
                "HEAD",
            ])
            .output()
            .unwrap();
        (commit, verify)
    })
    .await
    .unwrap();
    assert!(
        commit_out.status.success(),
        "git commit -S failed: {}",
        String::from_utf8_lossy(&commit_out.stderr)
    );
    assert!(
        verify_out.status.success(),
        "git verify-commit failed: {}",
        String::from_utf8_lossy(&verify_out.stderr)
    );
}

#[cfg(unix)]
#[test]
fn openssh_keygen_native_ed25519_p256_round_trip_and_rsa_rejection() {
    use std::io::Write as _;

    if std::process::Command::new("ssh-keygen")
        .arg("-?")
        .output()
        .is_err()
    {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let payload = b"openssh-native-key-roundtrip\n";
    let specs: &[(&str, &[&str], SshKeyAlgorithm)] = &[
        ("id_ed25519", &["-t", "ed25519"], SshKeyAlgorithm::Ed25519),
        (
            "id_ecdsa",
            &["-t", "ecdsa", "-b", "256"],
            SshKeyAlgorithm::EcdsaNistP256,
        ),
    ];

    for (name, args, expected_alg) in specs {
        let key_path = dir.path().join(name);
        let comment = format!("{name}@dern.test");
        let keygen_out = std::process::Command::new("ssh-keygen")
            .args(*args)
            .args(["-N", "", "-C", &comment, "-f"])
            .arg(&key_path)
            .output()
            .unwrap();
        assert!(
            keygen_out.status.success(),
            "ssh-keygen failed for {name}: {}",
            String::from_utf8_lossy(&keygen_out.stderr)
        );

        let pem = zeroize::Zeroizing::new(std::fs::read_to_string(&key_path).unwrap());
        let parsed = SshPrivateKey::from_openssh_pem(&pem).unwrap();
        assert_eq!(parsed.algorithm(), *expected_alg);
        assert_eq!(parsed.comment(), comment);

        let pub_path = dir.path().join(format!("{name}.pub"));
        let fp_out = std::process::Command::new("ssh-keygen")
            .args(["-lf"])
            .arg(&pub_path)
            .output()
            .unwrap();
        assert!(fp_out.status.success());
        let fp_text = String::from_utf8_lossy(&fp_out.stdout);
        let expected_fp = fp_text.split_whitespace().nth(1).unwrap();
        assert_eq!(parsed.fingerprint_sha256(), expected_fp);

        let armor =
            dern_agent::sign_sshsig_with_key(&parsed, "git", SshSigHashAlgorithm::Sha512, payload)
                .unwrap();
        let pub_line = parsed.public_key_line(None).unwrap();
        let signers_path = dir.path().join(format!("{name}.allowed_signers"));
        std::fs::write(&signers_path, format!("alice@example.com {pub_line}\n")).unwrap();
        let sig_path = dir.path().join(format!("{name}.sig"));
        std::fs::write(&sig_path, &armor).unwrap();

        let mut child = std::process::Command::new("ssh-keygen")
            .args([
                "-Y",
                "verify",
                "-f",
                signers_path.to_str().unwrap(),
                "-I",
                "alice@example.com",
                "-n",
                "git",
                "-s",
                sig_path.to_str().unwrap(),
            ])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(payload).unwrap();
        let verify = child.wait_with_output().unwrap();
        assert!(
            verify.status.success(),
            "ssh-keygen -Y verify failed for {name}: {}",
            String::from_utf8_lossy(&verify.stderr)
        );
    }

    verify_rsa_keygen_rejection(dir.path());
}

#[cfg(unix)]
fn verify_rsa_keygen_rejection(dir: &std::path::Path) {
    let rsa_path = dir.join("id_rsa");
    let rsa_out = std::process::Command::new("ssh-keygen")
        .args([
            "-t",
            "rsa",
            "-b",
            "2048",
            "-N",
            "",
            "-C",
            "rsa@dern.test",
            "-f",
        ])
        .arg(&rsa_path)
        .output()
        .unwrap();
    assert!(rsa_out.status.success());
    let rsa_pem = zeroize::Zeroizing::new(std::fs::read_to_string(&rsa_path).unwrap());
    assert!(matches!(
        SshPrivateKey::from_openssh_pem(&rsa_pem),
        Err(AgentError::Unsupported(ref msg)) if msg.contains("no-rsa")
    ));
}

#[test]
fn compute_totp_now_delegates_to_core_totp_rfc6238_vectors() {
    let sha1_uri =
        "otpauth://totp/Acme:alice?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&digits=8&algorithm=SHA1";
    let sha256_uri = "otpauth://totp/Acme:alice?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZA&digits=8&algorithm=SHA256";
    let sha512_uri = "otpauth://totp/Acme:alice?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNA&digits=8&algorithm=SHA512";

    assert_eq!(compute_totp_now(sha1_uri, 59).unwrap().code, "94287082");
    assert_eq!(compute_totp_now(sha256_uri, 59).unwrap().code, "46119246");
    assert_eq!(compute_totp_now(sha512_uri, 59).unwrap().code, "90693936");
    assert_eq!(
        compute_totp_now("JBSWY3DPEHPK3PXP", 59).unwrap().code,
        "996554"
    );
    assert!(compute_totp_now("otpauth://hotp/x?secret=JBSWY3DPEHPK3PXP", 59).is_err());
}

async fn raw_http_request(
    addr: std::net::SocketAddr,
    raw_req: &[u8],
) -> (u16, BTreeMap<String, String>, Vec<u8>) {
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    stream.write_all(raw_req).await.unwrap();
    stream.flush().await.unwrap();
    let mut resp = Vec::new();
    stream.read_to_end(&mut resp).await.unwrap();
    let header_end = resp.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = std::str::from_utf8(&resp[..header_end]).unwrap();
    let mut lines = head.split("\r\n");
    let status_line = lines.next().unwrap();
    let status_code: u16 = status_line
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let mut headers = BTreeMap::new();
    for line in lines {
        let (k, v) = line.split_once(':').unwrap();
        headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
    }
    (status_code, headers, resp[header_end + 4..].to_vec())
}

#[tokio::test]
async fn companion_bridge_enforces_cors_dns_rebinding_bearer_and_body_limit() {
    let srv = spawn_test_server().await;
    let bridge = CompanionBridgeServer::connect_to_agent(
        CompanionBridgeConfig::new().with_allowed_origins(["http://localhost:8080"]),
        &srv.sock_path,
    )
    .await
    .unwrap()
    .spawn();
    let addr = bridge.addr();
    let token = bridge.bearer_token().to_owned();
    assert_eq!(token.len(), 43);
    assert!(!format!("{bridge:?}").contains(&token));

    for bad_origin in [
        "https://evil.example",
        "http://localhost:9999",
        "*",
        "null",
        "http://localhost.evil.com:8080",
    ] {
        let req = format!(
            "GET /v1/health HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nOrigin: {bad_origin}\r\n\r\n",
            addr.port()
        );
        let (code, hdrs, _) = raw_http_request(addr, req.as_bytes()).await;
        assert_eq!(code, 403, "expected 403 for origin {bad_origin}");
        assert!(!hdrs.contains_key("access-control-allow-origin"));
    }

    let rebind_req = "GET /v1/health HTTP/1.1\r\nHost: evil.example:8080\r\n\r\n";
    let (rebind_code, _, _) = raw_http_request(addr, rebind_req.as_bytes()).await;
    assert_eq!(rebind_code, 403);

    let preflight = format!(
        "OPTIONS /v1/rpc HTTP/1.1\r\nHost: localhost:{}\r\nOrigin: http://localhost:8080\r\nAccess-Control-Request-Method: POST\r\nAccess-Control-Request-Headers: authorization,content-type\r\n\r\n",
        addr.port()
    );
    let (pf_code, pf_hdrs, pf_body) = raw_http_request(addr, preflight.as_bytes()).await;
    assert_eq!(pf_code, 204);
    assert_eq!(pf_body, b"");
    assert_eq!(
        pf_hdrs
            .get("access-control-allow-origin")
            .map(String::as_str),
        Some("http://localhost:8080")
    );
    assert_eq!(
        pf_hdrs.get("cache-control").map(String::as_str),
        Some("no-store")
    );
    assert_eq!(
        pf_hdrs.get("x-content-type-options").map(String::as_str),
        Some("nosniff")
    );

    let rpc_status_body = serde_json::to_vec(&AgentRequest::Status).unwrap();
    let unauth_req = format!(
        "POST /v1/rpc HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nOrigin: http://localhost:8080\r\nContent-Type: application/json\r\nAuthorization: Bearer wrong-token\r\nContent-Length: {}\r\n\r\n{}",
        addr.port(),
        rpc_status_body.len(),
        std::str::from_utf8(&rpc_status_body).unwrap()
    );
    let (u_code, u_hdrs, _) = raw_http_request(addr, unauth_req.as_bytes()).await;
    assert_eq!(u_code, 401);
    assert_eq!(
        u_hdrs.get("www-authenticate").map(String::as_str),
        Some("Bearer")
    );

    let huge_req = format!(
        "POST /v1/rpc HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nOrigin: http://localhost:8080\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
        addr.port(),
        MAX_COMPANION_BODY_BYTES + 1
    );
    let (big_code, _, _) = raw_http_request(addr, huge_req.as_bytes()).await;
    assert_eq!(big_code, 413);

    bridge.wait().await.unwrap();
    srv.server.shutdown();
    srv.task.await.unwrap().unwrap();
}

/// Unlocks through `POST /v1/rpc`, checking that only a body sealed to this
/// companion is accepted and that its reply is sealed to the request.
async fn unlock_over_sealed_companion_rpc(
    addr: std::net::SocketAddr,
    token: &str,
    unlock_json: &[u8],
) {
    let rpc_http = |body: &str| {
        format!(
            "POST /v1/rpc HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nOrigin: http://localhost:8080\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\n\r\n{body}",
            addr.port(),
            body.len(),
        )
    };

    // An unsealed body is refused even with the right bearer token, so a
    // passphrase never has to cross the port in the clear.
    let (plain_code, _, _) = raw_http_request(
        addr,
        rpc_http(std::str::from_utf8(unlock_json).unwrap()).as_bytes(),
    )
    .await;
    assert_eq!(plain_code, 400);

    // A body sealed for another listener does not open here.
    let (_, wrong_listener_body) =
        companion_seal_request(token, "[::1]:4100".parse().unwrap(), unlock_json);
    let (wrong_listener_code, _, _) =
        raw_http_request(addr, rpc_http(&wrong_listener_body).as_bytes()).await;
    assert_eq!(wrong_listener_code, 400);

    let (unlock_nonce, unlock_body) = companion_seal_request(token, addr, unlock_json);
    assert!(!unlock_body.contains("correct-horse-battery"));
    let (ok_code, ok_hdrs, ok_body) =
        raw_http_request(addr, rpc_http(&unlock_body).as_bytes()).await;
    assert_eq!(ok_code, 200);
    assert_eq!(
        ok_hdrs.get("cache-control").map(String::as_str),
        Some("no-store")
    );
    // The reply is sealed to this request and opens only with the token.
    assert!(serde_json::from_slice::<AgentResponse>(&ok_body).is_err());
    assert!(companion_open_response("other-token", addr, &unlock_nonce, &ok_body).is_err());
    assert!(companion_open_response(token, addr, &[0u8; 24], &ok_body).is_err());
    let unlock_plain = companion_open_response(token, addr, &unlock_nonce, &ok_body).unwrap();
    let unlock_resp: AgentResponse = serde_json::from_slice(&unlock_plain).unwrap();
    assert!(matches!(unlock_resp, AgentResponse::Status(s) if s.unlocked));
}

#[tokio::test]
async fn companion_bridge_forwards_rpc_and_supports_direct_loopback_mode() {
    let srv = spawn_test_server().await;
    let bridge = CompanionBridgeServer::connect_to_agent(
        CompanionBridgeConfig::new().with_allowed_origins(["http://localhost:8080"]),
        &srv.sock_path,
    )
    .await
    .unwrap()
    .spawn();
    let addr = bridge.addr();
    let token = bridge.bearer_token().to_owned();

    let health_req = format!(
        "GET /v1/health HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nOrigin: http://localhost:8080\r\n\r\n",
        addr.port()
    );
    let (h_code, h_hdrs, h_body) = raw_http_request(addr, health_req.as_bytes()).await;
    assert_eq!(h_code, 200);
    assert_eq!(
        h_hdrs
            .get("access-control-allow-origin")
            .map(String::as_str),
        Some("http://localhost:8080")
    );
    let health: CompanionHealth = serde_json::from_slice(&h_body).unwrap();
    assert!(health.ok);
    assert_eq!(health.protocol, COMPANION_PROTOCOL_VERSION);
    assert_eq!(health.state, "locked");
    assert_eq!(health.proof, None);

    // The server proves it holds the token before a client sends it.
    let nonce = [0x5au8; 32];
    let proof_req = format!(
        "GET /v1/health?nonce={} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nOrigin: http://localhost:8080\r\n\r\n",
        BASE64_URL.encode(nonce),
        addr.port()
    );
    let (p_code, _, p_body) = raw_http_request(addr, proof_req.as_bytes()).await;
    assert_eq!(p_code, 200);
    let proved: CompanionHealth = serde_json::from_slice(&p_body).unwrap();
    assert_eq!(
        proved.proof,
        Some(companion_server_proof(&token, addr, &nonce))
    );
    assert_ne!(
        proved.proof,
        Some(companion_server_proof("other-token", addr, &nonce))
    );

    let bad_nonce_req = format!(
        "GET /v1/health?nonce=short HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nOrigin: http://localhost:8080\r\n\r\n",
        addr.port()
    );
    let (bad_code, _, _) = raw_http_request(addr, bad_nonce_req.as_bytes()).await;
    assert_eq!(bad_code, 400);

    let unlock_json = serde_json::to_vec(&AgentRequest::Unlock {
        method: UnlockMethod::Passphrase {
            passphrase: "correct-horse-battery".into(),
        },
        profile_did: None,
        idle_ttl_secs: None,
    })
    .unwrap();
    unlock_over_sealed_companion_rpc(addr, &token, &unlock_json).await;

    let (_, _, h_body2) = raw_http_request(addr, health_req.as_bytes()).await;
    let health2: CompanionHealth = serde_json::from_slice(&h_body2).unwrap();
    assert_eq!(health2.state, "unlocked");
    bridge.wait().await.unwrap();

    let direct_bridge =
        CompanionBridgeServer::bind(CompanionBridgeConfig::new(), Arc::clone(&srv.server))
            .await
            .unwrap()
            .spawn();
    let d_addr = direct_bridge.addr();
    for origin in [
        "http://localhost:3000",
        "http://127.0.0.1:4200",
        "http://[::1]:5173",
    ] {
        let req = format!(
            "GET /v1/health HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nOrigin: {origin}\r\n\r\n",
            d_addr.port()
        );
        let (code, hdrs, _) = raw_http_request(d_addr, req.as_bytes()).await;
        assert_eq!(code, 200);
        assert_eq!(
            hdrs.get("access-control-allow-origin").map(String::as_str),
            Some(origin)
        );
    }

    direct_bridge.wait().await.unwrap();
    srv.server.shutdown();
    srv.task.await.unwrap().unwrap();
}

/// A writer, or the host, makes Alice's own "Prod" fail to open on a device
/// with no copy of it. Resolving "Prod" by name through the agent must fail
/// rather than settle on Bob's vault of the same name and export its env.
#[tokio::test]
async fn agent_name_lookup_does_not_pass_over_a_vault_that_fails_to_open() {
    let net = MemoryNetwork::new();
    let alice_trust = MemoryTrust::default();
    let (alice, _) = Engine::test_account(
        net.client("did:plc:alice", "alice.test"),
        alice_trust.clone(),
        FixedClock(1_700_000_000),
        "laptop",
    )
    .await
    .unwrap();
    let (bob, _) = Engine::test_account(
        net.client("did:plc:bob", "bob.test"),
        MemoryTrust::default(),
        FixedClock(1_700_000_000),
        "laptop",
    )
    .await
    .unwrap();
    alice
        .confirm_account(&bob.trust_anchor().await.unwrap())
        .await
        .unwrap();
    bob.confirm_account(&alice.trust_anchor().await.unwrap())
        .await
        .unwrap();
    let prod = alice
        .create_vault("Prod", SpacePolicy::Personal, None)
        .await
        .unwrap();
    let bobs = bob
        .create_vault("Prod", SpacePolicy::Members, None)
        .await
        .unwrap();
    bob.share(
        &bobs,
        "did:plc:alice",
        dern_core::membership::Role::Writer,
        None,
    )
    .await
    .unwrap();
    alice.join_vault(&bobs, None).await.unwrap();
    net.tamper(&prod, "did:plc:alice", |records| {
        records.retain(|(collection, _), _| collection != dern_core::nsid::META);
    });
    alice_trust.purge_vault_data(&prod).await.unwrap();
    let alice = Engine::new(
        net.client("did:plc:alice", "alice.test"),
        alice_trust,
        FixedClock(1_700_000_000),
        alice.identity().clone(),
    );

    let me = alice.identity().clone();
    let mut contents = KeyringContents::fresh();
    contents
        .add_profile(AccountProfile::new(
            "Personal",
            "did:plc:alice",
            Some(me.clone()),
            DeviceState::Active {
                did: "did:plc:alice".into(),
                device: me.device.id(),
            },
            None,
        ))
        .unwrap();
    let backend = EngineBackend::new(contents, alice);

    let error = backend.resolve_vault("Prod").await.unwrap_err();
    assert!(error.to_string().contains(prod.as_str()), "{error}");
    assert_ne!(error.code(), dern_agent::AgentErrorCode::NotFound);
    assert!(backend.env_for_vault("Prod").await.is_err());
    assert!(
        backend
            .list_vaults()
            .await
            .unwrap()
            .iter()
            .all(|v| v.vault != prod.as_str()),
        "the listing still leaves out what it cannot open"
    );
    assert_eq!(
        backend.resolve_vault(bobs.as_str()).await.unwrap().vault,
        bobs.as_str()
    );
}
