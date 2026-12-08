//! Local unlock daemon (`dern-agent`), OS `KeyProtector` adapters, concealed
//! clipboard helper, and E2E-encrypted Native Messaging host (`dern-nmh`).
//!
//! * [`AgentServer`] / [`AgentClient`]: OS-authenticated local IPC daemon and
//!   client with idle TTL, monotonic vs. wall-clock suspend/sleep-jump
//!   detection, OS sleep/screen-lock watchers, and immediate secret zeroization
//!   on lock.
//! * [`protectors`]: Pure-Rust OS keychain (`MacOsKeychainProtector`), Linux
//!   Secret Service / `keyctl` (`LinuxSecretServiceProtector`), Windows DPAPI
//!   (`WindowsDpapiProtector`), FIDO2 `hmac-secret` (`Fido2HmacSecretProtector`),
//!   and multi-account [`AgentKeyringStore`].
//! * [`clipboard`]: [`ConcealedClipboard`] with timed auto-clear and immediate
//!   lock-triggered wipe.
//! * [`nmh`]: Chrome/Firefox 4-byte LE Native Messaging framing (max 1 MiB),
//!   extension-origin validation, and [`NmhChannel`] with ephemeral X-Wing +
//!   `XChaCha20-Poly1305` + 6-digit SAS pairing confirmation.

pub mod client;
pub mod clipboard;
pub mod error;
pub mod ipc;
pub mod nmh;
pub mod protectors;
pub mod protocol;
pub mod server;

pub use client::AgentClient;
pub use clipboard::{
    ClipboardBackend, ConcealedClipboard, DEFAULT_CLIPBOARD_TTL, MockClipboardBackend,
    SystemClipboardBackend,
};
pub use error::{AgentError, AgentErrorCode, Result};
pub use ipc::{
    AGENT_SOCKET_ENV, IpcListener, IpcStream, MAX_IPC_FRAME_BYTES, PeerIdentity, PeerPolicy,
    connect_ipc, default_socket_path, socket_path_for_home,
};
pub use nmh::{
    ExtensionAllowlist, MAX_NMH_FRAME_BYTES, NmhChannel, NmhClientSession, NmhServerSession,
    PendingNmhClientHandshake, read_nmh_frame, read_nmh_frame_sync,
    resolve_caller_origin_from_args, validate_extension_origin, write_nmh_frame,
    write_nmh_frame_sync,
};
pub use protectors::{
    AgentKeyringStore, AnyAgentProtector, CommandOutput, CommandRunner, Fido2Driver,
    Fido2HmacSecretProtector, Fido2TokenCliDriver, InMemoryFido2Driver, LinuxKeyringBackend,
    LinuxSecretServiceProtector, MacOsKeychainProtector, SystemCommandRunner,
    WindowsDpapiProtector,
};
pub use protocol::{
    ActionApproval, ActionKind, AgentRequest, AgentResponse, AgentStatus, EnvResult, ItemDetail,
    ItemSearchResult, LockReason, NmhWireMessage, PairingCodeAction, PasskeyAssertionPayload,
    PasskeyAssertionResult, PasskeyCreatePayload, PasskeyCreatedResult, PendingPairing,
    ProfileInfo, PutItemPayload, SshSignPayload, SshSignResult, TotpResult, UnlockMethod,
    VaultSummary,
};
pub use server::{
    AgentBackend, AgentBackendFactory, AgentConfig, AgentServer, ApprovalHandler, ClockSource,
    DEFAULT_IDLE_TTL, DEFAULT_SLEEP_CHECK_INTERVAL, DefaultApprovalHandler, DefaultOsLockWatcher,
    DernBackendFactory, EngineBackend, EngineBuilder, LockTrigger, ManualClockSource,
    NoopLockWatcher, OsLockWatcher, SystemClockSource, compute_totp_now, parse_logind_line,
};
