//! Local unlock daemon (`dern-agent`), OS `KeyProtector` adapters, concealed
//! clipboard helper, and E2E-encrypted Native Messaging host (`dern-nmh`).
//!
//! * [`AgentServer`] / [`AgentClient`]: OS-authenticated local IPC daemon and
//!   client with idle TTL, monotonic vs. wall-clock suspend/sleep-jump
//!   detection, OS sleep/screen-lock watchers, and immediate secret zeroization
//!   on lock.
//! * [`protectors`]: macOS Keychain (`MacOsKeychainProtector`), Linux
//!   Secret Service / `keyctl` (`LinuxSecretServiceProtector`), Windows DPAPI
//!   (`WindowsDpapiProtector`), FIDO2 `hmac-secret` (`Fido2HmacSecretProtector`),
//!   and multi-account [`AgentKeyringStore`].
//! * [`clipboard`]: [`ConcealedClipboard`] with timed auto-clear and immediate
//!   lock-triggered wipe.
//! * [`nmh`]: Chrome/Firefox 4-byte LE Native Messaging framing (max 1 MiB),
//!   extension-origin validation, and [`NmhChannel`] with ephemeral X-Wing +
//!   `XChaCha20-Poly1305` + 6-digit SAS pairing confirmation.
//! * [`ssh`]: `openssh-key-v1` parser/signer (`ssh-mldsa44-ed25519`,
//!   `Ed25519`, `ECDSA P-256`) backed by `ssh-key`, `OpenSSH` `SSH_AUTH_SOCK`
//!   agent (`SshAgentServer`), [`SshSignPolicy`] authorization hook, and Git
//!   `gpg.format = ssh` (`SSHSIG`) helpers.
//!
//! The agent opens no TCP listener. Clients reach it only over local,
//! OS-authenticated IPC (its own socket and the `OpenSSH` agent socket), and
//! the browser extension over Native Messaging on standard input and output.

pub mod client;
pub mod clipboard;
pub mod error;
pub mod ipc;
pub mod nmh;
pub mod protectors;
pub mod protocol;
pub mod server;
pub mod ssh;

pub use client::AgentClient;
pub use clipboard::{
    ClipboardBackend, ConcealedClipboard, DEFAULT_CLIPBOARD_TTL, MockClipboardBackend,
    SystemClipboardBackend,
};
pub use error::{AgentError, AgentErrorCode, Result};
pub use ipc::{
    AGENT_SOCKET_ENV, DERN_HOME_ENV, IpcListener, IpcStream, MAX_IPC_FRAME_BYTES, PeerIdentity,
    PeerPolicy, connect_ipc, default_home, default_socket_path, socket_path_for_home,
};
pub use nmh::{
    ExtensionAllowlist, MAX_NMH_FRAME_BYTES, NmhChannel, NmhClientSession, NmhServerSession,
    PendingNmhClientHandshake, read_nmh_frame, read_nmh_frame_sync,
    resolve_caller_origin_from_args, validate_extension_origin, write_nmh_frame,
    write_nmh_frame_sync,
};
pub use protectors::{
    AgentKeyringStore, AnyAgentProtector, BoundKeychain, CommandOutput, CommandRunner, Fido2Driver,
    Fido2HmacSecretProtector, Fido2TokenCliDriver, InMemoryFido2Driver, KeychainStore,
    LinuxKeyringBackend, LinuxSecretServiceProtector, MacOsKeychainProtector, SystemCommandRunner,
    SystemKeychain, WindowsDpapiProtector,
};
pub use protocol::{
    ActionApproval, ActionKind, AgentRequest, AgentResponse, AgentStatus, EnvResult, ForwardedPeer,
    ItemDetail, ItemRevision, ItemSearchResult, LockReason, NmhWireMessage, PairingCodeAction,
    PasskeyAssertionPayload, PasskeyAssertionResult, PasskeyCreatePayload, PasskeyCreatedResult,
    PendingPairing, ProfileInfo, PutItemPayload, SshSignPayload, SshSignResult, TotpResult,
    UnlockMethod, VaultSummary,
};
pub use server::{
    AgentBackend, AgentBackendFactory, AgentConfig, AgentServer, ApprovalHandler, ClockSource,
    DEFAULT_IDLE_TTL, DEFAULT_SLEEP_CHECK_INTERVAL, DefaultApprovalHandler, DefaultOsLockWatcher,
    DernBackendFactory, EngineBackend, EngineBuilder, LockTrigger, ManualClockSource,
    NoopLockWatcher, OsLockWatcher, SystemClockSource, compute_totp_now, parse_logind_line,
};
pub use ssh::{
    AgentClientSshBackend, ApprovalHandlerSshPolicy, DERN_SSH_AUTH_SOCK_ENV, GitSshSignConfig,
    MAX_SSH_AGENT_FRAME_BYTES, SSH_AGENT_ENV, SSH_AGENT_FAILURE, SSH_AGENT_IDENTITIES_ANSWER,
    SSH_AGENT_RSA_SHA2_256, SSH_AGENT_RSA_SHA2_512, SSH_AGENT_SIGN_RESPONSE, SSH_AGENT_SUCCESS,
    SSH_AGENTC_EXTENSION, SSH_AGENTC_REQUEST_IDENTITIES, SSH_AGENTC_SIGN_REQUEST, SshAgentBackend,
    SshAgentHandle, SshAgentServer, SshIdentity, SshKeyAlgorithm, SshKeyEntry, SshPrivateKey,
    SshSigHashAlgorithm, SshSignPolicy, SshSignPolicyRequest, build_sshsig_signed_data,
    create_ssh_sig_armor, default_ssh_socket_path, format_ssh_public_key_line, git_ssh_sign_config,
    git_ssh_sign_config_snippet, handle_ssh_agent_stream, inspect_sshsig_namespace,
    parse_openssh_public_key, read_ssh_agent_frame, resolve_unique_identity,
    sign_git_commit_payload, sign_sshsig_with_key, ssh_agent_request_identities,
    ssh_agent_sign_request, ssh_fingerprint_sha256, ssh_socket_path_for_home,
    write_ssh_agent_frame,
};
