//! `dern-agent` daemon server, idle TTL & sleep-jump auto-lock, OS
//! screen-lock/sleep watchers, and zeroizing memory lifecycle.

use std::collections::BTreeMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD as BASE64_STD, URL_SAFE_NO_PAD as BASE64_URL};
use dern_atproto::oauth::{GrantSink, OAuthGrant};
use dern_atproto::{AtprotoNetwork, PlcResolver, Session, Xrpc, is_loopback_http};
use dern_core::encoding::Bytes;
use dern_core::engine::{Engine, RichItemInput, UnopenedVaults};
use dern_core::env_policy::{is_dern_var, validate_env};
use dern_core::item::{CustomFieldKind, ItemType};
use dern_core::passkey::{
    DEFAULT_PUB_KEY_CRED_PARAMS, PasskeyCreateRequest, PasskeyGetRequest, attach_passkey,
    create_credential, get_assertion, item_passkeys, replace_passkey, validate_rp_and_origin,
};
use dern_core::ports::{Clock, Network, SystemClock, TrustStore};
use dern_core::vault::VaultRef;
use dern_core::view::VaultView;
use dern_cue::CueEvaluator;
use dern_store::{
    DeviceKeyProtector, KeyProtector, KeyringContents, OAuthSession, PassphraseProtector,
    SessionConfig, TursoTrustStore,
};
use tokio::io::AsyncBufReadExt as _;
use tokio::sync::{Mutex, oneshot, watch};
use zeroize::{Zeroize, Zeroizing};

use crate::clipboard::{ClipboardBackend, ConcealedClipboard, DEFAULT_CLIPBOARD_TTL};
use crate::error::{AgentError, AgentErrorCode, Result};
use crate::ipc::{IpcListener, IpcStream, PeerIdentity, PeerPolicy, socket_path_for_home};
use crate::nmh::{ExtensionAllowlist, NmhServerSession, validate_extension_origin};
use crate::protectors::{AgentKeyringStore, AnyAgentProtector};
use crate::protocol::{
    ActionApproval, ActionKind, AgentRequest, AgentResponse, AgentStatus, EnvResult, ItemDetail,
    ItemSearchResult, LockReason, NmhWireMessage, PairingCodeAction, PasskeyAssertionPayload,
    PasskeyAssertionResult, PasskeyCreatePayload, PasskeyCreatedResult, PendingPairing,
    ProfileInfo, PutItemPayload, SshSignResult, TotpResult, UnlockMethod, VaultSummary,
};
use crate::ssh::{
    ApprovalHandlerSshPolicy, SSH_AGENT_RSA_SHA2_256, SSH_AGENT_RSA_SHA2_512, SshAgentBackend,
    SshAgentServer, SshIdentity, SshKeyAlgorithm, SshKeyEntry, SshPrivateKey, SshSigHashAlgorithm,
    SshSignPolicy, SshSignPolicyRequest, build_sshsig_signed_data, create_ssh_sig_armor,
    inspect_sshsig_namespace, parse_ssh_key_entry, resolve_unique_identity,
    ssh_socket_path_for_home,
};

/// Default idle auto-lock TTL (15 minutes).
pub const DEFAULT_IDLE_TTL: Duration = Duration::from_mins(15);

/// Default interval between idle / sleep-jump checks.
pub const DEFAULT_SLEEP_CHECK_INTERVAL: Duration = Duration::from_secs(1);

/// Unlock attempts allowed without a pause. Each attempt counts until one
/// succeeds; from this attempt on, the next one must wait.
const FREE_UNLOCK_ATTEMPTS: u32 = 5;

/// Longest pause enforced between failed unlock attempts.
const MAX_UNLOCK_BACKOFF: Duration = Duration::from_mins(5);

/// Seconds an unpaired Native Messaging session waits for SAS confirmation
/// before the daemon drops it.
const UNPAIRED_NMH_SESSION_TTL_SECS: u64 = 300;

/// Most Native Messaging sessions, paired or not, the daemon keeps at once.
const MAX_NMH_SESSIONS: usize = 32;

/// Most unpaired Native Messaging sessions one origin keeps at once, so two
/// browser profiles of the same extension can pair at the same time.
const MAX_UNPAIRED_NMH_SESSIONS_PER_ORIGIN: usize = 4;

/// Drops unpaired sessions that have waited longer than
/// [`UNPAIRED_NMH_SESSION_TTL_SECS`] for confirmation.
fn expire_unpaired_nmh_sessions(sessions: &mut BTreeMap<String, NmhServerSession>, now_secs: u64) {
    sessions.retain(|_, session| {
        session.is_paired()
            || now_secs.saturating_sub(session.created_at()) < UNPAIRED_NMH_SESSION_TTL_SECS
    });
}

/// Removes the oldest session that `evictable` picks, if there is one.
fn evict_oldest_nmh_session(
    sessions: &mut BTreeMap<String, NmhServerSession>,
    evictable: impl Fn(&NmhServerSession) -> bool,
) -> bool {
    let oldest = sessions
        .values()
        .filter(|existing| evictable(existing))
        .min_by_key(|existing| (existing.is_paired(), existing.created_at()))
        .map(|existing| existing.session_id().to_owned());
    oldest.is_some_and(|session_id| sessions.remove(&session_id).is_some())
}

/// Stores a new session. An origin keeps at most
/// [`MAX_UNPAIRED_NMH_SESSIONS_PER_ORIGIN`] unpaired sessions, and when the map
/// is full the oldest session goes, unpaired first. Handshakes are not rate
/// limited: the keys and SAS code are bound to the whole handshake transcript,
/// so extra handshakes give a relay nothing, and a limit shared by every caller
/// would let one caller keep the real extension from connecting.
fn admit_nmh_session(
    sessions: &mut BTreeMap<String, NmhServerSession>,
    session: NmhServerSession,
    now_secs: u64,
) {
    expire_unpaired_nmh_sessions(sessions, now_secs);
    let same_origin_unpaired = |existing: &NmhServerSession| {
        !existing.is_paired() && existing.origin() == session.origin()
    };
    while sessions
        .values()
        .filter(|existing| same_origin_unpaired(existing))
        .count()
        >= MAX_UNPAIRED_NMH_SESSIONS_PER_ORIGIN
    {
        if !evict_oldest_nmh_session(sessions, same_origin_unpaired) {
            break;
        }
    }
    while sessions.len() >= MAX_NMH_SESSIONS {
        if !evict_oldest_nmh_session(sessions, |_| true) {
            break;
        }
    }
    sessions.insert(session.session_id().to_owned(), session);
}

/// Pause before the next unlock attempt after `attempts` unsuccessful ones:
/// one second at [`FREE_UNLOCK_ATTEMPTS`], doubling up to [`MAX_UNLOCK_BACKOFF`].
fn unlock_backoff(attempts: u32) -> Option<Duration> {
    let over = attempts.checked_sub(FREE_UNLOCK_ATTEMPTS)?;
    let seconds = 1u64.checked_shl(over).unwrap_or(u64::MAX);
    Some(Duration::from_secs(seconds).min(MAX_UNLOCK_BACKOFF))
}

/// Monotonic + wall-clock source for idle TTL and suspend/sleep-jump detection.
pub trait ClockSource: Send + Sync {
    /// Monotonic elapsed duration since an arbitrary fixed origin (pauses when
    /// the host suspends on platforms whose monotonic clock halts in sleep).
    fn now_mono(&self) -> Duration;
    /// Wall-clock timestamp (`SystemTime`), which continues advancing across
    /// suspend/sleep.
    fn now_wall(&self) -> SystemTime;
    /// Current Unix timestamp in seconds.
    fn unix_secs(&self) -> u64 {
        self.now_wall()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs())
    }
}

/// Default [`ClockSource`] backed by `std::time::Instant` and `SystemTime`.
#[derive(Debug)]
pub struct SystemClockSource {
    origin: Instant,
}

impl Default for SystemClockSource {
    fn default() -> Self {
        Self {
            origin: Instant::now(),
        }
    }
}

impl ClockSource for SystemClockSource {
    fn now_mono(&self) -> Duration {
        self.origin.elapsed()
    }

    fn now_wall(&self) -> SystemTime {
        SystemTime::now()
    }
}

/// Deterministic clock source for unit tests (allows advancing monotonic and
/// wall clocks independently to simulate idle timeouts and sleep jumps).
#[derive(Debug)]
pub struct ManualClockSource {
    inner: std::sync::Mutex<(Duration, SystemTime)>,
}

impl ManualClockSource {
    /// Creates a manual clock starting at `UNIX_EPOCH + secs`.
    #[must_use]
    pub fn new(start_unix_secs: u64) -> Self {
        Self {
            inner: std::sync::Mutex::new((
                Duration::ZERO,
                UNIX_EPOCH + Duration::from_secs(start_unix_secs),
            )),
        }
    }

    /// Advances both monotonic and wall clocks by `delta` (normal elapsed time).
    pub fn advance(&self, delta: Duration) {
        let mut g = self.inner.lock().expect("lock");
        g.0 = g.0.saturating_add(delta);
        g.1 += delta;
    }

    /// Advances ONLY the wall clock by `delta` (simulates OS suspend/sleep
    /// where `Instant` pauses while `SystemTime` moves forward).
    pub fn advance_wall_only(&self, delta: Duration) {
        let mut g = self.inner.lock().expect("lock");
        g.1 += delta;
    }

    /// Advances ONLY the monotonic clock by `delta`.
    pub fn advance_mono_only(&self, delta: Duration) {
        let mut g = self.inner.lock().expect("lock");
        g.0 = g.0.saturating_add(delta);
    }
}

impl ClockSource for ManualClockSource {
    fn now_mono(&self) -> Duration {
        self.inner.lock().expect("lock").0
    }

    fn now_wall(&self) -> SystemTime {
        self.inner.lock().expect("lock").1
    }
}

/// Testable trigger handle for forcing immediate lock on OS sleep/screen-lock
/// notifications or manual triggers.
#[derive(Clone)]
pub struct LockTrigger {
    tx: watch::Sender<(u64, Option<LockReason>)>,
    // Keep one receiver alive so `tx.send(...)` always updates the watch slot
    // even before `AgentServer::serve` subscribes (for example in unit tests).
    _keepalive: watch::Receiver<(u64, Option<LockReason>)>,
}

impl Default for LockTrigger {
    fn default() -> Self {
        Self::new()
    }
}

impl LockTrigger {
    /// Creates a new [`LockTrigger`].
    #[must_use]
    pub fn new() -> Self {
        let (tx, rx) = watch::channel((0u64, None));
        Self { tx, _keepalive: rx }
    }

    /// Fires a lock event with `reason`, waking the daemon loop immediately.
    pub fn trigger_lock(&self, reason: LockReason) {
        let cur = self.tx.borrow().0;
        let _ = self.tx.send((cur.saturating_add(1), Some(reason)));
    }

    /// Subscribes to lock trigger notifications.
    #[must_use]
    pub fn subscribe(&self) -> watch::Receiver<(u64, Option<LockReason>)> {
        self.tx.subscribe()
    }
}

/// Watches OS sleep/suspend and screen-lock signals and fires [`LockTrigger`].
#[async_trait]
pub trait OsLockWatcher: Send + Sync {
    /// Runs until `shutdown` becomes `true`.
    async fn watch(&self, trigger: LockTrigger, shutdown: watch::Receiver<bool>);
}

/// No-op OS watcher for headless tests.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopLockWatcher;

#[async_trait]
impl OsLockWatcher for NoopLockWatcher {
    async fn watch(&self, _trigger: LockTrigger, mut shutdown: watch::Receiver<bool>) {
        while !*shutdown.borrow() {
            if shutdown.changed().await.is_err() {
                break;
            }
        }
    }
}

/// Parses a `gdbus monitor` / `dbus-monitor` output line from `org.freedesktop.login1`
/// or desktop screensaver interfaces into a [`LockReason`].
#[must_use]
pub fn parse_logind_line(line: &str) -> Option<LockReason> {
    if line.contains("PrepareForSleep") && line.contains("true") {
        return Some(LockReason::OsSleep);
    }
    if line.contains("org.freedesktop.login1.Session.Lock")
        || (line.contains("LockedHint") && line.contains("true"))
        || (line.contains("ActiveChanged") && line.contains("true"))
        || line.contains("member=Lock")
    {
        return Some(LockReason::OsScreenLock);
    }
    None
}

/// Platform OS sleep/screen-lock watcher (`logind` via `gdbus` on Linux,
/// `NSWorkspace` / `ioreg` polling on macOS, `WTS` `PowerShell` events on Windows)
/// implemented without C library dependencies.
#[derive(Debug, Default, Clone, Copy)]
pub struct DefaultOsLockWatcher;

#[cfg(target_os = "linux")]
async fn watch_linux_logind(trigger: LockTrigger, mut shutdown: watch::Receiver<bool>) {
    let mut cmd = tokio::process::Command::new("gdbus");
    cmd.args(["monitor", "--system", "--dest", "org.freedesktop.login1"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    for (k, _) in std::env::vars_os() {
        if is_dern_var(&k.to_string_lossy()) {
            cmd.env_remove(&k);
        }
    }
    let Ok(mut child) = cmd.spawn() else {
        NoopLockWatcher.watch(trigger, shutdown).await;
        return;
    };
    let Some(stdout) = child.stdout.take() else {
        NoopLockWatcher.watch(trigger, shutdown).await;
        return;
    };
    let mut lines = tokio::io::BufReader::new(stdout).lines();
    loop {
        tokio::select! {
            res = lines.next_line() => {
                match res {
                    Ok(Some(line)) => {
                        if let Some(reason) = parse_logind_line(&line) {
                            trigger.trigger_lock(reason);
                        }
                    }
                    Ok(None) | Err(_) => break,
                }
            }
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    break;
                }
            }
        }
    }
    let _ = child.kill().await;
}

#[cfg(target_os = "macos")]
async fn watch_macos_screen_lock(trigger: LockTrigger, mut shutdown: watch::Receiver<bool>) {
    let mut was_locked = false;
    loop {
        tokio::select! {
            () = tokio::time::sleep(Duration::from_secs(2)) => {
                let mut cmd = tokio::process::Command::new("ioreg");
                cmd.args(["-n", "Root", "-d1", "-k", "CGSSessionScreenIsLocked"]);
                for (k, _) in std::env::vars_os() {
                    if is_dern_var(&k.to_string_lossy()) {
                        cmd.env_remove(&k);
                    }
                }
                if let Ok(out) = cmd.output().await
                    && out.status.success()
                {
                    let txt = String::from_utf8_lossy(&out.stdout);
                    let locked = txt.contains("\"CGSSessionScreenIsLocked\" = Yes");
                    if locked && !was_locked {
                        trigger.trigger_lock(LockReason::OsScreenLock);
                    }
                    was_locked = locked;
                }
            }
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    break;
                }
            }
        }
    }
}

#[cfg(windows)]
async fn watch_windows_wts(trigger: LockTrigger, mut shutdown: watch::Receiver<bool>) {
    let script = "\
        Add-Type -AssemblyName System.Windows.Forms; \
        Register-ObjectEvent -InputObject ([Microsoft.Win32.SystemEvents]) -EventName SessionSwitch -Action { \
            if ($EventArgs.Reason -eq 'SessionLock') { Write-Output 'LOCK' } \
        } | Out-Null; \
        Register-ObjectEvent -InputObject ([Microsoft.Win32.SystemEvents]) -EventName PowerModeChanged -Action { \
            if ($EventArgs.Mode -eq 'Suspend') { Write-Output 'SLEEP' } \
        } | Out-Null; \
        while ($true) { [System.Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 500 }";
    let mut cmd = tokio::process::Command::new("powershell.exe");
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", script])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    for (k, _) in std::env::vars_os() {
        if is_dern_var(&k.to_string_lossy()) {
            cmd.env_remove(&k);
        }
    }
    let Ok(mut child) = cmd.spawn() else {
        NoopLockWatcher.watch(trigger, shutdown).await;
        return;
    };
    let Some(stdout) = child.stdout.take() else {
        NoopLockWatcher.watch(trigger, shutdown).await;
        return;
    };
    let mut lines = tokio::io::BufReader::new(stdout).lines();
    loop {
        tokio::select! {
            res = lines.next_line() => {
                match res {
                    Ok(Some(line)) => match line.trim() {
                        "LOCK" => trigger.trigger_lock(LockReason::OsScreenLock),
                        "SLEEP" => trigger.trigger_lock(LockReason::OsSleep),
                        _ => {}
                    },
                    Ok(None) | Err(_) => break,
                }
            }
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    break;
                }
            }
        }
    }
    let _ = child.kill().await;
}

#[async_trait]
impl OsLockWatcher for DefaultOsLockWatcher {
    async fn watch(&self, trigger: LockTrigger, shutdown: watch::Receiver<bool>) {
        #[cfg(target_os = "linux")]
        watch_linux_logind(trigger, shutdown).await;
        #[cfg(target_os = "macos")]
        watch_macos_screen_lock(trigger, shutdown).await;
        #[cfg(windows)]
        watch_windows_wts(trigger, shutdown).await;
        #[cfg(all(not(target_os = "linux"), not(target_os = "macos"), not(windows)))]
        NoopLockWatcher.watch(trigger, shutdown).await;
    }
}

/// Interactive or policy-based approval hook for sensitive operations.
#[async_trait]
pub trait ApprovalHandler: Send + Sync {
    /// Decides whether the requested operation should proceed.
    async fn approve(
        &self,
        action: ActionKind,
        summary: &str,
        origin: Option<&str>,
        vault: Option<&str>,
        item: Option<&str>,
        confirm_code: Option<&str>,
    ) -> Result<bool>;
}

/// Default approval handler that approves local authenticated IPC operations
/// and requires explicit IPC SAS confirmation for Native Messaging pairing.
#[derive(Debug, Clone, Copy)]
pub struct DefaultApprovalHandler {
    /// When `true`, local interactive approval calls without a browser origin
    /// are approved.
    pub allow_local_auto_approve: bool,
}

impl Default for DefaultApprovalHandler {
    fn default() -> Self {
        Self {
            allow_local_auto_approve: true,
        }
    }
}

#[async_trait]
impl ApprovalHandler for DefaultApprovalHandler {
    async fn approve(
        &self,
        action: ActionKind,
        _summary: &str,
        origin: Option<&str>,
        _vault: Option<&str>,
        _item: Option<&str>,
        _confirm_code: Option<&str>,
    ) -> Result<bool> {
        match action {
            ActionKind::NmhPairing => Ok(false),
            _ => Ok(self.allow_local_auto_approve && origin.is_none()),
        }
    }
}

/// Unlocked backend session held in daemon memory while unlocked.
#[async_trait]
pub trait AgentBackend: Send + Sync {
    /// Active account DID.
    fn active_did(&self) -> Option<String>;
    /// Active account label.
    fn active_label(&self) -> Option<String>;
    /// Number of profiles in the unlocked keyring.
    fn profile_count(&self) -> usize;
    /// Lists multi-account profiles in the unlocked keyring.
    async fn list_profiles(&self) -> Result<(Vec<ProfileInfo>, Option<String>)>;
    /// Switches the active profile to `did`.
    async fn switch_profile(&mut self, did: &str) -> Result<()>;
    /// Lists vaults visible to the active account.
    async fn list_vaults(&self) -> Result<Vec<VaultSummary>>;
    /// Resolves a vault name or `at:space/...` reference to one vault. A
    /// vault that fails to open and may carry the name is an error, not a
    /// vault to pass over.
    async fn resolve_vault(&self, vault: &str) -> Result<VaultSummary> {
        let _ = vault;
        Err(AgentError::Unsupported("resolving a vault by name".into()))
    }
    /// Searches the encrypted local item index.
    async fn search_items(
        &self,
        vault: Option<&str>,
        query: &str,
        include_archived: bool,
        include_trashed: bool,
    ) -> Result<Vec<ItemSearchResult>>;
    /// Reads and evaluates an item.
    async fn get_item(&self, vault: &str, name_or_id: &str) -> Result<ItemDetail>;
    /// Creates or updates an item in `vault`.
    async fn put_item(&self, vault: &str, item: PutItemPayload) -> Result<(String, String, u64)>;
    /// Computes the live RFC 6238 TOTP code for an item.
    async fn get_totp(&self, vault: &str, name_or_id: &str) -> Result<TotpResult>;
    /// Evaluates and validates a vault's environment variables.
    async fn env_for_vault(&self, vault: &str) -> Result<EnvResult>;
    /// Creates a `WebAuthn` passkey in `vault`.
    async fn create_passkey(
        &self,
        vault: &str,
        req: PasskeyCreatePayload,
    ) -> Result<PasskeyCreatedResult>;
    /// Finds and signs a `WebAuthn` passkey assertion.
    async fn get_passkey_assertion(
        &self,
        vault: Option<&str>,
        req: PasskeyAssertionPayload,
    ) -> Result<PasskeyAssertionResult>;
    /// Lists decrypted active `#SshKey` entries in the unlocked profile's vaults.
    async fn list_ssh_key_entries(&self) -> Result<Vec<SshKeyEntry>> {
        let hits = self.search_items(None, "", false, false).await?;
        let mut out = Vec::new();
        for hit in hits {
            if hit.kind != "#SshKey" || hit.archived || hit.trashed {
                continue;
            }
            if let Ok(detail) = self.get_item(&hit.vault, &hit.item_id).await
                && let Some(priv_pem) = detail.fields.get("privateKey")
            {
                out.push(SshKeyEntry {
                    vault: detail.vault.clone(),
                    item_id: detail.item_id.clone(),
                    item_name: detail.name.clone(),
                    private_key_pem: Zeroizing::new(priv_pem.clone()),
                    public_key_field: detail.fields.get("publicKey").cloned(),
                });
            }
        }
        Ok(out)
    }
    /// Immediately clears and zeroizes all unlocked keys, `KeyringContents`,
    /// `Engine` views, and caches.
    fn zeroize_and_clear(&mut self);
}

/// Factory unlocking an [`AgentBackend`] from [`UnlockMethod`].
#[async_trait]
pub trait AgentBackendFactory: Send + Sync {
    /// Opens and authenticates the keyring / trust store / engine for
    /// `method` (optionally switching to `profile_did`).
    async fn unlock(
        &self,
        method: &UnlockMethod,
        profile_did: Option<&str>,
    ) -> Result<Box<dyn AgentBackend>>;
}

struct ZeroizingKeyringContents(KeyringContents);

impl Drop for ZeroizingKeyringContents {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

/// Async callback rebuilding an [`Engine`] when [`AgentBackend::switch_profile`]
/// switches to a different account profile.
pub type EngineBuilder<N, T, C> = Arc<
    dyn Fn(KeyringContents) -> Pin<Box<dyn Future<Output = Result<Engine<N, T, C>>> + Send>>
        + Send
        + Sync,
>;

/// Generic unlocked backend backed by any [`dern_core::engine::Engine`] plus
/// [`KeyringContents`] and an in-memory [`VaultView`] cache.
pub struct EngineBackend<N, T, C> {
    contents: ZeroizingKeyringContents,
    engine: Option<Engine<N, T, C>>,
    view_cache: BTreeMap<VaultRef, VaultView>,
    keyring_store: Option<AgentKeyringStore>,
    protector: Option<Arc<dyn KeyProtector>>,
    engine_builder: Option<EngineBuilder<N, T, C>>,
    on_zeroize: Option<Box<dyn Fn() + Send + Sync>>,
}

impl<N: Network, T: TrustStore, C: Clock> EngineBackend<N, T, C> {
    /// Constructs an [`EngineBackend`] from an already-initialized [`Engine`]
    /// and [`KeyringContents`].
    #[must_use]
    pub fn new(contents: KeyringContents, engine: Engine<N, T, C>) -> Self {
        Self {
            contents: ZeroizingKeyringContents(contents),
            engine: Some(engine),
            view_cache: BTreeMap::new(),
            keyring_store: None,
            protector: None,
            engine_builder: None,
            on_zeroize: None,
        }
    }

    /// Attaches a keyring store and protector so `switch_profile` persists
    /// `active_did` atomically.
    #[must_use]
    pub fn with_keyring_store(
        mut self,
        store: AgentKeyringStore,
        protector: Arc<dyn KeyProtector>,
    ) -> Self {
        self.keyring_store = Some(store);
        self.protector = Some(protector);
        self
    }

    /// Attaches a builder callback so [`AgentBackend::switch_profile`]
    /// rebuilds `self.engine` with the newly activated profile's identity,
    /// trust store, and PDS session.
    #[must_use]
    pub fn with_engine_builder(mut self, builder: EngineBuilder<N, T, C>) -> Self {
        self.engine_builder = Some(builder);
        self
    }

    /// Registers a callback invoked when [`Self::zeroize_and_clear`] runs.
    #[must_use]
    pub fn with_zeroize_hook(mut self, hook: impl Fn() + Send + Sync + 'static) -> Self {
        self.on_zeroize = Some(Box::new(hook));
        self
    }

    fn engine(&self) -> Result<&Engine<N, T, C>> {
        self.engine.as_ref().ok_or(AgentError::Locked)
    }

    async fn resolve_vault_ref(&self, arg: &str) -> Result<VaultRef> {
        if arg.starts_with("at:space/") {
            return Ok(VaultRef::parse(arg)?);
        }
        let engine = self.engine()?;
        let mut exact = Vec::new();
        let mut folded = Vec::new();
        let mut unopened = UnopenedVaults::default();
        for vault in engine.list_vaults().await? {
            match engine.read_vault(&vault).await {
                Ok(view) => {
                    if view.name == arg {
                        exact.push(vault.clone());
                    }
                    if view.name.eq_ignore_ascii_case(arg) {
                        folded.push(vault);
                    }
                }
                // A vault that fails to open is not absent: passing over it
                // would let whoever broke it hand its name to another vault.
                Err(e) => {
                    engine
                        .note_unopened_vault(&mut unopened, &vault, e, |view| {
                            view.name.eq_ignore_ascii_case(arg)
                        })
                        .await?;
                }
            }
        }
        let mut found = if exact.is_empty() { folded } else { exact };
        if let Some((vault, error)) =
            unopened.blocking(&engine.identity().did, &found.iter().collect::<Vec<_>>())
        {
            // Not `NotFound`: callers may treat that as an absent secret.
            return Err(AgentError::Protocol(format!(
                "vault {vault} could not be opened ({error}), so a search by name \
                 cannot rule it out; pass its at:space/... reference instead"
            )));
        }
        match found.len() {
            0 => Err(AgentError::NotFound(format!("vault {arg:?}"))),
            1 => Ok(found.remove(0)),
            _ => Err(AgentError::InvalidRequest(format!(
                "multiple vaults share name {arg:?}; pass at:space/... reference"
            ))),
        }
    }
}

#[async_trait]
impl<N, T, C> AgentBackend for EngineBackend<N, T, C>
where
    N: Network + 'static,
    T: TrustStore + 'static,
    C: Clock + 'static,
{
    fn active_did(&self) -> Option<String> {
        self.contents.0.active_did.clone()
    }

    fn active_label(&self) -> Option<String> {
        self.contents.0.active_profile().map(|p| p.label.clone())
    }

    fn profile_count(&self) -> usize {
        self.contents.0.profiles().len()
    }

    async fn list_profiles(&self) -> Result<(Vec<ProfileInfo>, Option<String>)> {
        let profiles = AgentKeyringStore::list_profiles(&self.contents.0);
        let active = self.contents.0.active_did.clone();
        Ok((profiles, active))
    }

    async fn switch_profile(&mut self, did: &str) -> Result<()> {
        let mut candidate = ZeroizingKeyringContents(self.contents.0.clone());
        candidate.0.switch_profile(did)?;
        candidate.0.sync_active_profile();

        let rebuilt_engine = if let Some(builder) = &self.engine_builder {
            Some(builder(candidate.0.clone()).await?)
        } else {
            None
        };

        if let (Some(store), Some(prot)) = (&self.keyring_store, &self.protector) {
            let updated = store.switch_profile(prot.as_ref(), did)?;
            self.contents.0.zeroize();
            self.contents.0 = updated;
        } else {
            self.contents.0.zeroize();
            self.contents.0 = candidate.0.clone();
        }
        self.view_cache.clear();
        if let Some(new_engine) = rebuilt_engine {
            self.engine = Some(new_engine);
        }
        Ok(())
    }

    async fn list_vaults(&self) -> Result<Vec<VaultSummary>> {
        let engine = self.engine()?;
        let my_did = &engine.identity().did;
        let vaults = engine.list_vaults().await?;
        let mut out = Vec::new();
        for v in vaults {
            if let Ok(view) = engine.read_vault(&v).await {
                out.push(vault_summary(&v, &view, my_did));
            }
        }
        Ok(out)
    }

    async fn resolve_vault(&self, vault: &str) -> Result<VaultSummary> {
        let engine = self.engine()?;
        let vault = self.resolve_vault_ref(vault).await?;
        let view = engine.read_vault(&vault).await?;
        Ok(vault_summary(&vault, &view, &engine.identity().did))
    }

    async fn search_items(
        &self,
        vault: Option<&str>,
        query: &str,
        include_archived: bool,
        include_trashed: bool,
    ) -> Result<Vec<ItemSearchResult>> {
        let engine = self.engine()?;
        let vault_ref = match vault {
            Some(v) => Some(self.resolve_vault_ref(v).await?),
            None => None,
        };
        let hits = engine
            .search_items(vault_ref.as_ref(), query, include_archived, include_trashed)
            .await?;
        Ok(hits.iter().map(ItemSearchResult::from).collect())
    }

    async fn get_item(&self, vault: &str, name_or_id: &str) -> Result<ItemDetail> {
        let engine = self.engine()?;
        let vref = self.resolve_vault_ref(vault).await?;
        let view = engine.read_vault(&vref).await?;
        let target_name = if let Some(by_id) = view.latest.get(name_or_id) {
            by_id.plaintext.name.clone()
        } else {
            name_or_id.to_owned()
        };
        let resolved = engine.read_item(&vref, &target_name).await?;
        let resolved_view = engine.read_vault(&resolved.vault).await?;
        let item_id = resolved_view
            .item(&resolved.plaintext.name)
            .map_or_else(|_| name_or_id.to_owned(), |i| i.record.item_id.clone());
        Ok(ItemDetail {
            vault: resolved.vault.as_str().to_owned(),
            item_id,
            name: resolved.plaintext.name.clone(),
            kind: resolved.plaintext.kind.as_str().to_owned(),
            version: resolved.version,
            fields: resolved.plaintext.fields.clone(),
            evaluated: resolved.value,
            notes: resolved.plaintext.notes.clone(),
            tags: resolved.plaintext.tags.clone(),
            favorite: resolved.plaintext.favorite,
            archived: resolved.plaintext.archived,
            needs_rotation: resolved.plaintext.needs_rotation,
            urls: resolved.plaintext.urls.clone(),
            sections: resolved.plaintext.sections.clone(),
        })
    }

    async fn put_item(&self, vault: &str, item: PutItemPayload) -> Result<(String, String, u64)> {
        let engine = self.engine()?;
        let vref = self.resolve_vault_ref(vault).await?;
        let kind = ItemType::parse(&item.kind)?;
        let input = RichItemInput {
            name: item.name.clone(),
            kind,
            fields: item.fields.clone(),
            notes: item.notes.clone(),
            tags: item.tags.clone(),
            favorite: item.favorite,
            archived: item.archived,
            urls: item.urls.clone(),
            sections: item.sections.clone(),
            attachments: Vec::new(),
        };
        let rec = engine.put_rich_item(&vref, input).await?;
        Ok((rec.vault, rec.item_id, rec.version))
    }

    async fn get_totp(&self, vault: &str, name_or_id: &str) -> Result<TotpResult> {
        let detail = self.get_item(vault, name_or_id).await?;
        let raw_totp = detail
            .fields
            .get("totp")
            .filter(|s| !s.trim().is_empty())
            .cloned()
            .or_else(|| {
                detail.sections.iter().find_map(|sec| {
                    sec.fields
                        .iter()
                        .find(|f| f.kind == CustomFieldKind::Totp && !f.value.trim().is_empty())
                        .map(|f| f.value.clone())
                })
            })
            .ok_or_else(|| AgentError::NotFound(format!("TOTP secret on {name_or_id}")))?;
        let totp_secret = Zeroizing::new(raw_totp);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        compute_totp_now(&totp_secret, now)
    }

    async fn env_for_vault(&self, vault: &str) -> Result<EnvResult> {
        let engine = self.engine()?;
        let vref = self.resolve_vault_ref(vault).await?;
        let (evaluated, _warnings) = engine.evaluate_with_warnings(&vref).await?;
        let vars = match evaluated.env {
            Some(env) => {
                validate_env(&env)?;
                env
            }
            None => engine.env(&vref).await?,
        };
        Ok(EnvResult {
            vault: vref.as_str().to_owned(),
            vars,
        })
    }

    async fn create_passkey(
        &self,
        vault: &str,
        req: PasskeyCreatePayload,
    ) -> Result<PasskeyCreatedResult> {
        validate_rp_and_origin(&req.rp_id, &req.origin)
            .map_err(|e| AgentError::Unauthorized(e.to_string()))?;
        let engine = self.engine()?;
        let vref = self.resolve_vault_ref(vault).await?;
        let view = engine.read_vault(&vref).await?;

        let challenge = Bytes(decode_b64_any(&req.challenge_b64, "passkey challenge")?);
        let user_handle = Bytes(decode_b64_any(&req.user_handle_b64, "userHandle")?);
        let exclude_credentials = req
            .exclude_credentials
            .iter()
            .map(|c| Ok(Bytes(decode_b64_any(c, "excludeCredential")?)))
            .collect::<Result<Vec<_>>>()?;

        let mut existing_credential_ids = Vec::new();
        for item in view.items().into_values() {
            if let Ok(pks) = item_passkeys(&item.plaintext) {
                for pk in pks {
                    if pk.rp_id.eq_ignore_ascii_case(&req.rp_id) {
                        existing_credential_ids.push(pk.credential_id.clone());
                    }
                }
            }
        }

        let mut core_req = PasskeyCreateRequest::new(
            req.rp_id.clone(),
            req.origin.clone(),
            user_handle,
            req.user_name.clone(),
            challenge,
        );
        core_req.rp_name = req.rp_name.clone();
        core_req.user_display_name = req.user_display_name.clone();
        core_req.pub_key_cred_params = match req.alg {
            Some(alg) => vec![alg],
            None => DEFAULT_PUB_KEY_CRED_PARAMS.to_vec(),
        };
        core_req.exclude_credentials = exclude_credentials;
        core_req.existing_credential_ids = existing_credential_ids;

        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let created = create_credential(&core_req, now)?;

        let rec = if let Some(login_name) = &req.target_login_name {
            let existing = view.item(login_name)?;
            let mut next_pt = existing.plaintext.clone();
            attach_passkey(&mut next_pt, &created.credential)?;
            let input = RichItemInput {
                name: next_pt.name.clone(),
                kind: next_pt.kind.clone(),
                fields: next_pt.fields.clone(),
                notes: next_pt.notes.clone(),
                tags: next_pt.tags.clone(),
                favorite: next_pt.favorite,
                archived: next_pt.archived,
                urls: next_pt.urls.clone(),
                sections: next_pt.sections.clone(),
                attachments: next_pt.attachments.clone(),
            };
            engine.put_rich_item(&vref, input).await?
        } else {
            let pt = created.credential.to_item_plaintext(None);
            let input = RichItemInput {
                name: pt.name.clone(),
                kind: pt.kind.clone(),
                fields: pt.fields.clone(),
                notes: pt.notes.clone(),
                tags: pt.tags.clone(),
                favorite: pt.favorite,
                archived: pt.archived,
                urls: pt.urls.clone(),
                sections: pt.sections.clone(),
                attachments: pt.attachments.clone(),
            };
            engine.put_rich_item(&vref, input).await?
        };

        Ok(PasskeyCreatedResult {
            vault: vref.as_str().to_owned(),
            item_id: rec.item_id,
            credential_id_b64: BASE64_URL.encode(created.credential_id.as_slice()),
            rp_id: created.credential.rp_id.clone(),
            attestation_object_b64: BASE64_URL.encode(created.attestation_object.as_slice()),
            client_data_json_b64: BASE64_URL.encode(created.client_data_json.as_bytes()),
            authenticator_data_b64: BASE64_URL.encode(created.authenticator_data.as_slice()),
            public_key_spki_b64: BASE64_URL.encode(created.public_key_spki.as_slice()),
            alg: created.algorithm,
        })
    }

    async fn get_passkey_assertion(
        &self,
        vault: Option<&str>,
        req: PasskeyAssertionPayload,
    ) -> Result<PasskeyAssertionResult> {
        validate_rp_and_origin(&req.rp_id, &req.origin)
            .map_err(|e| AgentError::Unauthorized(e.to_string()))?;
        let engine = self.engine()?;
        let challenge = Bytes(decode_b64_any(&req.challenge_b64, "passkey challenge")?);
        let allow_credentials = req
            .allow_credentials
            .iter()
            .map(|c| Ok(Bytes(decode_b64_any(c, "allowCredential")?)))
            .collect::<Result<Vec<_>>>()?;

        let mut core_req = PasskeyGetRequest::new(req.rp_id.clone(), req.origin.clone(), challenge);
        core_req.allow_credentials = allow_credentials.clone();

        let target_vaults = match vault {
            Some(v) => vec![self.resolve_vault_ref(v).await?],
            None => engine.list_vaults().await?,
        };

        for vref in target_vaults {
            let Ok(view) = engine.read_vault(&vref).await else {
                continue;
            };
            for item in view.items().into_values() {
                if let Some(filter) = req.item_id.as_deref()
                    && item.record.item_id != filter
                    && item.plaintext.name != filter
                {
                    continue;
                }
                let Ok(pks) = item_passkeys(&item.plaintext) else {
                    continue;
                };
                for mut cred in pks {
                    if !cred.matches_rp_and_allow_list(&req.rp_id, &allow_credentials) {
                        continue;
                    }
                    let next_count = cred.sign_count.saturating_add(1);
                    cred.sign_count = next_count;
                    let assertion = get_assertion(&cred, &core_req)?;

                    // Persist incremented signCount best-effort when writable.
                    let mut updated_pt = item.plaintext.clone();
                    if replace_passkey(&mut updated_pt, &cred).is_ok() {
                        let input = RichItemInput {
                            name: updated_pt.name.clone(),
                            kind: updated_pt.kind.clone(),
                            fields: updated_pt.fields.clone(),
                            notes: updated_pt.notes.clone(),
                            tags: updated_pt.tags.clone(),
                            favorite: updated_pt.favorite,
                            archived: updated_pt.archived,
                            urls: updated_pt.urls.clone(),
                            sections: updated_pt.sections.clone(),
                            attachments: updated_pt.attachments.clone(),
                        };
                        let _ = engine.put_rich_item(&vref, input).await;
                    }

                    return Ok(PasskeyAssertionResult {
                        vault: vref.as_str().to_owned(),
                        item_id: item.record.item_id.clone(),
                        credential_id_b64: BASE64_URL.encode(assertion.credential_id.as_slice()),
                        user_handle_b64: BASE64_URL.encode(assertion.user_handle.as_slice()),
                        authenticator_data_b64: BASE64_URL
                            .encode(assertion.authenticator_data.as_slice()),
                        client_data_json_b64: BASE64_URL
                            .encode(assertion.client_data_json.as_bytes()),
                        signature_b64: BASE64_URL.encode(assertion.signature.as_slice()),
                        sign_count: next_count,
                    });
                }
            }
        }
        Err(AgentError::NotFound(format!(
            "no passkey credential found for RP {}",
            req.rp_id
        )))
    }

    async fn list_ssh_key_entries(&self) -> Result<Vec<SshKeyEntry>> {
        let engine = self.engine()?;
        let mut entries = Vec::new();
        for vref in engine.list_vaults().await? {
            let Ok(view) = engine.read_vault(&vref).await else {
                continue;
            };
            for item in view.items().into_values() {
                if item.plaintext.kind.as_str() != "#SshKey" {
                    continue;
                }
                if let Some(priv_pem) = item.plaintext.fields.get("privateKey") {
                    entries.push(SshKeyEntry {
                        vault: vref.as_str().to_owned(),
                        item_id: item.record.item_id.clone(),
                        item_name: item.plaintext.name.clone(),
                        private_key_pem: Zeroizing::new(priv_pem.clone()),
                        public_key_field: item.plaintext.fields.get("publicKey").cloned(),
                    });
                }
            }
        }
        Ok(entries)
    }

    fn zeroize_and_clear(&mut self) {
        self.contents.0.zeroize();
        for view in self.view_cache.values_mut() {
            for item in view.latest.values_mut() {
                item.plaintext.zeroize();
            }
            for vers in view.history.values_mut() {
                for item in vers.iter_mut() {
                    item.plaintext.zeroize();
                }
            }
            for conflicts in view.conflicts.values_mut() {
                for item in conflicts.iter_mut() {
                    item.plaintext.zeroize();
                }
            }
        }
        self.view_cache.clear();
        self.engine = None;
        self.protector = None;
        self.engine_builder = None;
        if let Some(hook) = &self.on_zeroize {
            hook();
        }
    }
}

fn vault_summary(vault: &VaultRef, view: &VaultView, my_did: &str) -> VaultSummary {
    VaultSummary {
        vault: vault.as_str().to_owned(),
        name: view.name.clone(),
        epoch: view.epoch(),
        role: view
            .log
            .members()
            .get(my_did)
            .map(|r| r.as_str().to_owned()),
        item_count: view.items().len(),
    }
}

fn decode_b64_any(s: &str, what: &'static str) -> Result<Vec<u8>> {
    BASE64_URL
        .decode(s.as_bytes())
        .or_else(|_| BASE64_STD.decode(s.as_bytes()))
        .map_err(|e| AgentError::InvalidRequest(format!("invalid base64 for {what}: {e}")))
}

/// Computes an RFC 6238 TOTP code from an `otpauth://totp/...` URI or base32
/// secret at `now_secs`, delegating to [`dern_core::totp::totp_at`].
pub fn compute_totp_now(totp: &str, now_secs: u64) -> Result<TotpResult> {
    let mut generated = dern_core::totp::totp_at(totp, now_secs)?;
    Ok(TotpResult {
        code: std::mem::take(&mut generated.code),
        period: generated.period,
        remaining: generated.remaining,
    })
}

/// Production [`AgentBackendFactory`] wired to `dern-store` (`Keyring`,
/// `TursoTrustStore`), `dern-atproto` (`AtprotoNetwork`), and `dern-cue`.
pub struct DernBackendFactory {
    home: PathBuf,
    system_protector: Option<Arc<AnyAgentProtector>>,
}

impl DernBackendFactory {
    /// Creates a factory targeting Dern's state directory `home`.
    #[must_use]
    pub fn new(home: impl Into<PathBuf>, system_protector: Option<Arc<AnyAgentProtector>>) -> Self {
        Self {
            home: home.into(),
            system_protector,
        }
    }

    fn keyring_path(&self) -> PathBuf {
        self.home.join("keyring.json")
    }

    fn db_path(&self) -> PathBuf {
        self.home.join("dern.db")
    }
}

fn to_oauth_grant(o: &OAuthSession) -> OAuthGrant {
    OAuthGrant {
        did: o.did.clone(),
        pds: o.pds.clone(),
        issuer: o.issuer.clone(),
        token_endpoint: o.token_endpoint.clone(),
        revocation_endpoint: o.revocation_endpoint.clone(),
        client_id: o.client_id.clone(),
        dpop_key: o.dpop_key.clone(),
        refresh_token: o.refresh_token.clone(),
        access_token: o.access_token.clone(),
        expires_at: o.expires_at,
    }
}

fn from_oauth_grant(g: &OAuthGrant) -> OAuthSession {
    OAuthSession {
        did: g.did.clone(),
        pds: g.pds.clone(),
        issuer: g.issuer.clone(),
        token_endpoint: g.token_endpoint.clone(),
        revocation_endpoint: g.revocation_endpoint.clone(),
        client_id: g.client_id.clone(),
        dpop_key: g.dpop_key.clone(),
        refresh_token: g.refresh_token.clone(),
        access_token: g.access_token.clone(),
        expires_at: g.expires_at,
    }
}

fn devnet_env_enabled() -> bool {
    std::env::var_os("DERN_DEVNET").is_some_and(|v| !v.is_empty())
}

fn allow_insecure_xrpc(pds: Option<&str>) -> bool {
    devnet_env_enabled() || pds.is_some_and(is_loopback_http)
}

fn allow_insecure_plc(plc: &str) -> bool {
    devnet_env_enabled() || is_loopback_http(plc)
}

async fn build_network(
    session_cfg: &SessionConfig,
    store: AgentKeyringStore,
    protector: Arc<dyn KeyProtector>,
) -> Result<AtprotoNetwork> {
    let insecure_xrpc = allow_insecure_xrpc(Some(&session_cfg.pds));
    let insecure_plc = allow_insecure_plc(&session_cfg.plc);
    let xrpc = Xrpc::new().with_insecure_local(insecure_xrpc);
    let resolver = Arc::new(
        PlcResolver::new(&session_cfg.plc)
            .with_insecure_plc(insecure_plc)
            .with_insecure_local(insecure_xrpc),
    );
    let session = if let Some(oauth) = &session_cfg.oauth {
        let grant_sink: GrantSink = Arc::new(move |grant: OAuthGrant| {
            let store = store.clone();
            let protector = Arc::clone(&protector);
            Box::pin(async move {
                let join = tokio::task::spawn_blocking(move || -> dern_core::Result<()> {
                    store
                        .update(protector.as_ref(), |contents| {
                            if let Some(profile) = contents.profiles.get_mut(&grant.did)
                                && let Some(s) = profile.session.as_mut()
                            {
                                s.oauth = Some(from_oauth_grant(&grant));
                                contents.sync_active_profile();
                                return Ok(());
                            }
                            if let Some(stored) =
                                contents.session.as_mut().and_then(|s| s.oauth.as_mut())
                                && stored.did == grant.did
                            {
                                *stored = from_oauth_grant(&grant);
                            }
                            Ok(())
                        })
                        .map_err(|e| dern_core::Error::port("keyring", e))
                })
                .await;
                match join {
                    Ok(res) => res,
                    Err(e) => Err(dern_core::Error::port(
                        "keyring",
                        format!("persisting OAuth grant failed: {e}"),
                    )),
                }
            })
        });
        Session::oauth(xrpc, to_oauth_grant(oauth), Some(grant_sink))
            .map_err(|e| AgentError::Protocol(format!("resuming OAuth session: {e}")))?
    } else {
        Session::login(
            xrpc,
            &session_cfg.pds,
            &session_cfg.identifier,
            &session_cfg.password,
        )
        .await
        .map_err(|e| AgentError::Protocol(format!("signing in to {}: {e}", session_cfg.pds)))?
    };
    Ok(AtprotoNetwork::new(session, resolver))
}

async fn build_engine_from_contents(
    contents: &KeyringContents,
    db_path: &Path,
    store: AgentKeyringStore,
    protector: Arc<dyn KeyProtector>,
) -> Result<Engine<AtprotoNetwork, TursoTrustStore, SystemClock>> {
    contents.state.require_active()?;
    let identity = contents
        .identity
        .clone()
        .ok_or_else(|| AgentError::InvalidRequest("keyring has no active identity".into()))?;
    let session_cfg = contents
        .session
        .clone()
        .ok_or_else(|| AgentError::InvalidRequest("keyring has no PDS session".into()))?;
    let net = build_network(&session_cfg, store, protector).await?;
    let trust = TursoTrustStore::open(db_path, &contents.db_key).await?;
    Ok(Engine::new(net, trust, SystemClock, identity).with_evaluator(Arc::new(CueEvaluator)))
}

#[async_trait]
impl AgentBackendFactory for DernBackendFactory {
    async fn unlock(
        &self,
        method: &UnlockMethod,
        profile_did: Option<&str>,
    ) -> Result<Box<dyn AgentBackend>> {
        let store = AgentKeyringStore::new(self.keyring_path());
        if store.sealed_scheme()?.is_none() {
            return Err(AgentError::NotFound(format!(
                "no keyring found at {}",
                store.path().display()
            )));
        }

        let (protector, sys_opt): (Arc<dyn KeyProtector>, Option<Arc<AnyAgentProtector>>) =
            match method {
                UnlockMethod::Passphrase { passphrase } => {
                    let p = PassphraseProtector::new(passphrase.clone())?;
                    (Arc::new(p), None)
                }
                UnlockMethod::DeviceKey { key_b64 } => {
                    let raw = Zeroizing::new(decode_b64_any(key_b64, "device key")?);
                    if raw.len() != 32 {
                        return Err(AgentError::InvalidRequest(format!(
                            "device key must be 32 bytes, got {}",
                            raw.len()
                        )));
                    }
                    let mut arr = Zeroizing::new([0u8; 32]);
                    arr.copy_from_slice(&raw);
                    (Arc::new(DeviceKeyProtector::new(*arr)), None)
                }
                UnlockMethod::SystemProtector => {
                    let sys = self.system_protector.clone().ok_or_else(|| {
                        AgentError::Unsupported(
                            "no system/hardware KeyProtector configured for this daemon".into(),
                        )
                    })?;
                    let dyn_p: Arc<dyn KeyProtector> = sys.clone();
                    (dyn_p, Some(sys))
                }
            };

        let store_clone = store.clone();
        let prot_clone = Arc::clone(&protector);
        let target_did = profile_did.map(str::to_owned);
        let mut contents = tokio::task::spawn_blocking(move || -> Result<KeyringContents> {
            let mut contents = store_clone.load(prot_clone.as_ref())?;
            if let Some(did) = target_did {
                contents.switch_profile(&did)?;
            }
            contents.sync_active_profile();
            Ok(contents)
        })
        .await
        .map_err(|e| AgentError::Protocol(format!("unlock worker failed: {e}")))??;

        let db_path = self.db_path();
        let engine =
            build_engine_from_contents(&contents, &db_path, store.clone(), Arc::clone(&protector))
                .await?;
        contents.sync_active_profile();

        let builder_db = db_path;
        let builder_store = store.clone();
        let builder_prot = Arc::clone(&protector);
        let builder: EngineBuilder<AtprotoNetwork, TursoTrustStore, SystemClock> =
            Arc::new(move |next_contents| {
                let db_path = builder_db.clone();
                let store = builder_store.clone();
                let prot = Arc::clone(&builder_prot);
                Box::pin(async move {
                    build_engine_from_contents(&next_contents, &db_path, store, prot).await
                })
            });

        let mut backend = EngineBackend::new(contents, engine)
            .with_keyring_store(store, protector)
            .with_engine_builder(builder);
        if let Some(sys) = sys_opt {
            backend = backend.with_zeroize_hook(move || sys.clear_cached_keys());
        }
        Ok(Box::new(backend))
    }
}

/// Configuration for [`AgentServer`].
#[derive(Debug, Clone)]
pub struct AgentConfig {
    /// Dern home directory (`~/.dern` or `--home`).
    pub home: PathBuf,
    /// Bound IPC socket path (Unix) or Named Pipe address (Windows).
    pub socket_path: PathBuf,
    /// Optional `OpenSSH` `SSH_AUTH_SOCK` Unix socket path served alongside
    /// local IPC (Unix only).
    pub ssh_socket_path: Option<PathBuf>,
    /// Idle auto-lock timeout.
    pub idle_ttl: Duration,
    /// Periodic check interval for idle TTL and suspend/sleep-jump detection.
    pub sleep_check_interval: Duration,
    /// Default auto-clear TTL for concealed clipboard copies.
    pub clipboard_ttl: Duration,
    /// Allowlist of verified browser extension origins for Native Messaging.
    pub allowed_nmh_origins: ExtensionAllowlist,
    /// Optional peer executable allowlist on local IPC.
    pub peer_policy: PeerPolicy,
    /// Executables trusted to sign SSH requests on behalf of another process
    /// (the standalone SSH agent proxy). Defaults to the agent's own
    /// executable, which is also what `dern ssh-agent` runs.
    pub trusted_ssh_relays: Vec<PathBuf>,
    /// Whether Native Messaging sessions require 6-digit SAS pairing confirmation.
    pub require_nmh_pairing: bool,
}

impl AgentConfig {
    /// Creates a default [`AgentConfig`] rooted at `home`.
    #[must_use]
    pub fn for_home(home: impl Into<PathBuf>) -> Self {
        let home = home.into();
        let socket_path = socket_path_for_home(&home);
        #[cfg(unix)]
        let ssh_socket_path = Some(ssh_socket_path_for_home(&home));
        #[cfg(not(unix))]
        let ssh_socket_path = None;
        Self {
            home,
            socket_path,
            ssh_socket_path,
            idle_ttl: DEFAULT_IDLE_TTL,
            sleep_check_interval: DEFAULT_SLEEP_CHECK_INTERVAL,
            clipboard_ttl: DEFAULT_CLIPBOARD_TTL,
            allowed_nmh_origins: ExtensionAllowlist::from_env_and_defaults(),
            peer_policy: PeerPolicy::default(),
            trusted_ssh_relays: std::env::current_exe().ok().into_iter().collect(),
            require_nmh_pairing: true,
        }
    }

    /// Overrides the `OpenSSH` `SSH_AUTH_SOCK` path (`None` disables the
    /// standalone SSH agent listener on [`AgentServer`]).
    #[must_use]
    pub fn with_ssh_socket_path(mut self, path: Option<PathBuf>) -> Self {
        self.ssh_socket_path = path;
        self
    }
}

struct UnlockedRuntime {
    backend: Box<dyn AgentBackend>,
    idle_ttl: Duration,
    last_activity_mono: Duration,
    last_activity_wall: SystemTime,
    last_tick_mono: Duration,
    last_tick_wall: SystemTime,
}

/// Who sent an unlock request, for counting failed attempts.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum UnlockCaller {
    /// Direct local IPC (the CLI or the desktop app).
    LocalIpc,
    /// A paired Native Messaging session of this (allowlisted) origin.
    NativeMessaging(String),
}

/// Failed unlock attempts from one kind of caller.
#[derive(Debug, Default)]
struct UnlockBackoff {
    /// Attempts that are running or were refused for wrong credentials since
    /// the last success.
    attempts: u32,
    /// Monotonic time before which a new attempt is refused.
    retry_after: Option<Duration>,
}

#[derive(Default)]
struct DaemonState {
    unlocked: Option<UnlockedRuntime>,
    last_lock_reason: Option<LockReason>,
    last_trigger_seq: u64,
    /// Counts every lock, including one that finds the daemon already locked,
    /// so an unlock in flight can tell that a lock arrived while it waited.
    lock_generation: u64,
    /// Failed unlock attempts and pauses, kept apart for each kind of caller
    /// so a paired extension that guesses cannot lock out the local user.
    unlock_backoffs: BTreeMap<UnlockCaller, UnlockBackoff>,
    nmh_sessions: BTreeMap<String, NmhServerSession>,
    shutdown: bool,
}

/// Local unlock daemon managing unlocked keyring/engine state, auto-lock,
/// sleep-jump detection, OS lock watchers, concealed clipboard, `OpenSSH`
/// agent (`SSH_AUTH_SOCK`), and E2E Native Messaging sessions.
pub struct AgentServer {
    config: AgentConfig,
    clock: Arc<dyn ClockSource>,
    clipboard: Arc<ConcealedClipboard>,
    factory: Arc<dyn AgentBackendFactory>,
    approval: Arc<dyn ApprovalHandler>,
    ssh_sign_policy: Arc<dyn SshSignPolicy>,
    lock_trigger: LockTrigger,
    watcher: Arc<dyn OsLockWatcher>,
    state: Arc<Mutex<DaemonState>>,
    shutdown_tx: watch::Sender<bool>,
}

impl AgentServer {
    /// Creates a new [`AgentServer`] wired to [`DernBackendFactory`],
    /// [`SystemClockSource`], system clipboard, and [`DefaultOsLockWatcher`].
    #[must_use]
    pub fn new(config: AgentConfig, system_protector: Option<Arc<AnyAgentProtector>>) -> Self {
        let factory = Arc::new(DernBackendFactory::new(&config.home, system_protector));
        let clipboard = ConcealedClipboard::system(config.clipboard_ttl);
        Self::with_components(
            config,
            Arc::new(SystemClockSource::default()),
            clipboard,
            factory,
            Arc::new(DefaultApprovalHandler::default()),
            Arc::new(DefaultOsLockWatcher),
            LockTrigger::new(),
        )
    }

    /// Creates an [`AgentServer`] with injectable clock, clipboard, backend
    /// factory, approval handler, OS watcher, and lock trigger (for testing).
    #[must_use]
    pub fn with_components(
        config: AgentConfig,
        clock: Arc<dyn ClockSource>,
        clipboard: ConcealedClipboard,
        factory: Arc<dyn AgentBackendFactory>,
        approval: Arc<dyn ApprovalHandler>,
        watcher: Arc<dyn OsLockWatcher>,
        lock_trigger: LockTrigger,
    ) -> Self {
        let (shutdown_tx, _rx) = watch::channel(false);
        let ssh_sign_policy: Arc<dyn SshSignPolicy> =
            Arc::new(ApprovalHandlerSshPolicy::new(Arc::clone(&approval)));
        Self {
            config,
            clock,
            clipboard: Arc::new(clipboard),
            factory,
            approval,
            ssh_sign_policy,
            lock_trigger,
            watcher,
            state: Arc::new(Mutex::new(DaemonState::default())),
            shutdown_tx,
        }
    }

    /// Creates an [`AgentServer`] with a custom [`ClipboardBackend`].
    #[must_use]
    pub fn with_clipboard_backend(
        config: AgentConfig,
        clock: Arc<dyn ClockSource>,
        clipboard_backend: Arc<dyn ClipboardBackend>,
        factory: Arc<dyn AgentBackendFactory>,
    ) -> Self {
        let clipboard = ConcealedClipboard::new(clipboard_backend, config.clipboard_ttl);
        Self::with_components(
            config,
            clock,
            clipboard,
            factory,
            Arc::new(DefaultApprovalHandler::default()),
            Arc::new(NoopLockWatcher),
            LockTrigger::new(),
        )
    }

    /// Attaches a custom [`SshSignPolicy`] gating every SSH sign request
    /// (replacing the default [`ApprovalHandlerSshPolicy`] bridge).
    #[must_use]
    pub fn with_ssh_sign_policy(mut self, policy: Arc<dyn SshSignPolicy>) -> Self {
        self.ssh_sign_policy = policy;
        self
    }

    /// Returns the daemon's [`LockTrigger`] handle.
    #[must_use]
    pub fn lock_trigger(&self) -> LockTrigger {
        self.lock_trigger.clone()
    }

    /// Returns the daemon's [`ConcealedClipboard`].
    #[must_use]
    pub fn clipboard(&self) -> &ConcealedClipboard {
        &self.clipboard
    }

    /// Returns the configured socket path.
    #[must_use]
    pub fn socket_path(&self) -> &Path {
        &self.config.socket_path
    }

    /// Returns the configured `OpenSSH` `SSH_AUTH_SOCK` path, if enabled.
    #[must_use]
    pub fn ssh_socket_path(&self) -> Option<&Path> {
        self.config.ssh_socket_path.as_deref()
    }

    /// Returns an [`SshAgentBackend`] backed directly by this daemon's unlocked state.
    #[must_use]
    pub fn ssh_backend(&self) -> Arc<dyn SshAgentBackend> {
        Arc::new(AgentServerSshBackend(self.clone_handles()))
    }

    /// Lists unlocked active `#SshKey` identities directly from the daemon.
    pub async fn list_identities(&self) -> Result<Vec<SshIdentity>> {
        self.clone_handles().list_ssh_identities().await
    }

    /// Signs `data` with the unlocked `#SshKey` matching `key_id` directly on the daemon.
    pub async fn sign_with_key(&self, key_id: &str, data: &[u8], flags: u32) -> Result<Vec<u8>> {
        self.clone_handles()
            .sign_ssh_raw_by_selector(key_id, data, flags, SshRequester::default())
            .await
    }

    /// Signals the daemon server loop to lock and shut down gracefully.
    pub fn shutdown(&self) {
        let _ = self.shutdown_tx.send(true);
    }

    /// Immediately locks the daemon, zeroizing all unlocked keyring/engine
    /// memory and wiping any concealed clipboard secret.
    pub async fn lock_now(&self, reason: LockReason) {
        let mut guard = self.state.lock().await;
        Self::lock_state(&mut guard, &self.clipboard, reason);
    }

    /// Runs an idle + sleep-jump + lock-trigger check on demand.
    pub async fn check_auto_lock(&self) -> Option<LockReason> {
        let mut guard = self.state.lock().await;
        Self::check_auto_lock_state(
            &mut guard,
            self.clock.as_ref(),
            &self.clipboard,
            &self.lock_trigger,
        )
    }

    fn lock_state(guard: &mut DaemonState, clipboard: &ConcealedClipboard, reason: LockReason) {
        if let Some(mut rt) = guard.unlocked.take() {
            rt.backend.zeroize_and_clear();
        }
        guard.lock_generation = guard.lock_generation.wrapping_add(1);
        guard.last_lock_reason = Some(reason);
        let _ = clipboard.wipe_now();
    }

    fn check_auto_lock_state(
        guard: &mut DaemonState,
        clock: &dyn ClockSource,
        clipboard: &ConcealedClipboard,
        lock_trigger: &LockTrigger,
    ) -> Option<LockReason> {
        let (trig_seq, trig_reason) = *lock_trigger.tx.borrow();
        if trig_seq != guard.last_trigger_seq {
            guard.last_trigger_seq = trig_seq;
            let r = trig_reason.unwrap_or(LockReason::OsScreenLock);
            Self::lock_state(guard, clipboard, r);
            return Some(r);
        }

        let now_mono = clock.now_mono();
        let now_wall = clock.now_wall();
        let reason = if let Some(rt) = guard.unlocked.as_mut() {
            let mono_idle = now_mono.saturating_sub(rt.last_activity_mono);
            let wall_idle = now_wall
                .duration_since(rt.last_activity_wall)
                .unwrap_or(Duration::ZERO);
            let tick_mono = now_mono.saturating_sub(rt.last_tick_mono);
            let tick_wall = now_wall
                .duration_since(rt.last_tick_wall)
                .unwrap_or(Duration::ZERO);
            let sleep_jump = tick_wall.saturating_sub(tick_mono);

            if sleep_jump > rt.idle_ttl {
                Some(LockReason::SleepJump)
            } else if mono_idle >= rt.idle_ttl || wall_idle >= rt.idle_ttl {
                Some(LockReason::IdleTimeout)
            } else {
                rt.last_tick_mono = now_mono;
                rt.last_tick_wall = now_wall;
                None
            }
        } else {
            None
        };
        if let Some(r) = reason {
            Self::lock_state(guard, clipboard, r);
        }
        reason
    }

    fn touch_activity_state(guard: &mut DaemonState, clock: &dyn ClockSource) {
        if let Some(rt) = guard.unlocked.as_mut() {
            let now_mono = clock.now_mono();
            let now_wall = clock.now_wall();
            rt.last_activity_mono = now_mono;
            rt.last_activity_wall = now_wall;
            rt.last_tick_mono = now_mono;
            rt.last_tick_wall = now_wall;
        }
    }

    /// Starts the OS-authenticated IPC server, optional `SSH_AUTH_SOCK` server,
    /// background idle/sleep-jump ticker, and OS lock watcher until [`Self::shutdown`]
    /// is invoked.
    pub async fn serve(&self) -> Result<()> {
        self.serve_with_ready(None).await
    }

    /// Starts the server and notifies `ready_tx` with the bound socket path
    /// once listening.
    pub async fn serve_with_ready(&self, ready_tx: Option<oneshot::Sender<PathBuf>>) -> Result<()> {
        let mut listener =
            IpcListener::bind(&self.config.socket_path, self.config.peer_policy.clone())?;
        let ssh_server = if let Some(ssh_path) = &self.config.ssh_socket_path {
            if ssh_path == &self.config.socket_path {
                return Err(AgentError::InvalidRequest(
                    "ssh_socket_path must differ from IPC socket_path".into(),
                ));
            }
            Some(SshAgentServer::with_peer_policy(
                ssh_path,
                self.ssh_backend(),
                self.config.peer_policy.clone(),
            )?)
        } else {
            None
        };

        if let Some(tx) = ready_tx {
            let _ = tx.send(listener.address().to_path_buf());
        }

        let ssh_handle = ssh_server.map(|srv| {
            let ssh_shutdown = self.shutdown_tx.subscribe();
            tokio::spawn(async move { srv.serve(ssh_shutdown).await })
        });

        let watcher_shutdown = self.shutdown_tx.subscribe();
        let watcher_trigger = self.lock_trigger.clone();
        let watcher = Arc::clone(&self.watcher);
        let watcher_handle = tokio::spawn(async move {
            watcher.watch(watcher_trigger, watcher_shutdown).await;
        });

        let mut shutdown_rx = self.shutdown_tx.subscribe();
        let mut trigger_rx = self.lock_trigger.subscribe();
        let mut ticker = tokio::time::interval(self.config.sleep_check_interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

        loop {
            tokio::select! {
                accept_res = listener.accept() => {
                    if let Ok(stream) = accept_res {
                        let srv = self.clone_handles();
                        tokio::spawn(async move {
                            srv.serve_connection(stream).await;
                        });
                    }
                }
                _ = ticker.tick() => {
                    let _ = self.check_auto_lock().await;
                }
                changed = trigger_rx.changed() => {
                    if changed.is_ok() {
                        let _ = self.check_auto_lock().await;
                    }
                }
                _ = shutdown_rx.changed() => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                }
            }
        }

        {
            let mut guard = self.state.lock().await;
            guard.shutdown = true;
            Self::lock_state(&mut guard, &self.clipboard, LockReason::Shutdown);
            for mut sess in std::mem::take(&mut guard.nmh_sessions).into_values() {
                sess.zeroize();
            }
        }
        watcher_handle.abort();
        if let Some(h) = ssh_handle {
            let _ = h.await;
        }
        Ok(())
    }

    fn clone_handles(&self) -> ServerConnHandles {
        ServerConnHandles {
            config: self.config.clone(),
            clock: Arc::clone(&self.clock),
            clipboard: Arc::clone(&self.clipboard),
            factory: Arc::clone(&self.factory),
            approval: Arc::clone(&self.approval),
            ssh_sign_policy: Arc::clone(&self.ssh_sign_policy),
            lock_trigger: self.lock_trigger.clone(),
            state: Arc::clone(&self.state),
            unlock_caller: UnlockCaller::LocalIpc,
        }
    }

    /// Processes a single [`AgentRequest`] directly (also callable from unit tests).
    pub async fn handle_request(
        &self,
        req: AgentRequest,
        peer: Option<&PeerIdentity>,
    ) -> AgentResponse {
        self.clone_handles().handle_request(req, peer).await
    }
}

struct AgentServerSshBackend(ServerConnHandles);

#[async_trait]
impl SshAgentBackend for AgentServerSshBackend {
    async fn list_identities(&self) -> Result<Vec<SshIdentity>> {
        match self.0.list_ssh_identities().await {
            Ok(list) => Ok(list),
            Err(AgentError::Locked) => Ok(Vec::new()),
            Err(e) => Err(e),
        }
    }

    async fn sign_raw(
        &self,
        public_blob: &[u8],
        data: &[u8],
        flags: u32,
        peer: Option<&PeerIdentity>,
    ) -> Result<Vec<u8>> {
        self.0
            .sign_ssh_raw_by_blob(public_blob, data, flags, SshRequester::direct(peer))
            .await
    }
}

#[derive(Clone)]
struct ServerConnHandles {
    config: AgentConfig,
    clock: Arc<dyn ClockSource>,
    clipboard: Arc<ConcealedClipboard>,
    factory: Arc<dyn AgentBackendFactory>,
    approval: Arc<dyn ApprovalHandler>,
    ssh_sign_policy: Arc<dyn SshSignPolicy>,
    lock_trigger: LockTrigger,
    state: Arc<Mutex<DaemonState>>,
    /// Who the requests on these handles come from.
    unlock_caller: UnlockCaller,
}

/// Who asked for an SSH signature: the verified peer, and the process a
/// trusted relay says it serves (`forwarded`), which the OS did not verify.
#[derive(Clone, Copy, Default)]
struct SshRequester<'a> {
    peer: Option<&'a PeerIdentity>,
    forwarded: Option<&'a PeerIdentity>,
}

impl<'a> SshRequester<'a> {
    fn direct(peer: Option<&'a PeerIdentity>) -> Self {
        Self {
            peer,
            forwarded: None,
        }
    }
}

#[derive(Clone, Copy)]
enum SshKeyLookup<'a> {
    Selector(&'a str),
    PublicBlob(&'a [u8]),
}

fn resolve_ssh_signing_key(
    entries: Vec<SshKeyEntry>,
    lookup: SshKeyLookup<'_>,
    explicit_flags: Option<u32>,
) -> Result<(SshIdentity, SshPrivateKey, u32)> {
    let mut parsed: Vec<(SshIdentity, SshPrivateKey)> = Vec::with_capacity(entries.len());
    let mut direct_parse_err: Option<AgentError> = None;
    for entry in entries {
        match parse_ssh_key_entry(&entry) {
            Ok(pair) => parsed.push(pair),
            Err(e) => {
                if let SshKeyLookup::Selector(sel) = lookup
                    && (entry.item_id == sel.trim() || entry.item_name == sel.trim())
                {
                    direct_parse_err = Some(e);
                }
            }
        }
    }

    let (identity, priv_key) = match lookup {
        SshKeyLookup::Selector(sel) => {
            let ids: Vec<SshIdentity> = parsed.iter().map(|(id, _)| id.clone()).collect();
            match resolve_unique_identity(&ids, sel) {
                Ok(chosen) => {
                    let fp = chosen.fingerprint_sha256.clone();
                    let item_id = chosen.item_id.clone();
                    parsed
                        .into_iter()
                        .find(|(id, _)| id.fingerprint_sha256 == fp && id.item_id == item_id)
                        .ok_or_else(|| AgentError::NotFound(format!("SSH key {sel:?}")))?
                }
                Err(AgentError::NotFound(_)) if direct_parse_err.is_some() => {
                    return Err(direct_parse_err.expect("checked is_some"));
                }
                Err(e) => return Err(e),
            }
        }
        SshKeyLookup::PublicBlob(blob) => parsed
            .into_iter()
            .find(|(id, _)| id.public_blob == blob)
            .ok_or_else(|| AgentError::NotFound("SSH key for requested public blob".into()))?,
    };

    let effective_flags = explicit_flags.unwrap_or(match priv_key.algorithm() {
        SshKeyAlgorithm::Rsa => {
            return Err(AgentError::Unsupported(crate::ssh::RSA_DEFERRED_MSG.into()));
        }
        SshKeyAlgorithm::Mldsa44Ed25519
        | SshKeyAlgorithm::Ed25519
        | SshKeyAlgorithm::EcdsaNistP256 => 0,
    });
    let unsupported_flags = effective_flags & !(SSH_AGENT_RSA_SHA2_256 | SSH_AGENT_RSA_SHA2_512);
    if unsupported_flags != 0 {
        return Err(AgentError::Unsupported(format!(
            "unsupported SSH agent sign flags: 0x{effective_flags:x}"
        )));
    }
    if priv_key.algorithm() == SshKeyAlgorithm::Rsa {
        return Err(AgentError::Unsupported(crate::ssh::RSA_DEFERRED_MSG.into()));
    }

    Ok((identity, priv_key, effective_flags))
}

impl ServerConnHandles {
    /// Whether the OS-verified `relay` runs an executable trusted to forward
    /// the process it serves.
    fn is_trusted_ssh_relay(&self, relay: &PeerIdentity) -> bool {
        relay.executable.as_deref().is_some_and(|executable| {
            crate::ipc::executable_matches(executable, &self.config.trusted_ssh_relays)
        })
    }

    async fn serve_connection(self, mut stream: IpcStream) {
        let peer = stream.peer().clone();
        while let Ok(Some(req)) = stream.recv::<AgentRequest>().await {
            let resp = self.handle_request(req, Some(&peer)).await;
            if stream.send(&resp).await.is_err() {
                break;
            }
        }
    }

    fn handle_request<'a>(
        &'a self,
        req: AgentRequest,
        peer: Option<&'a PeerIdentity>,
    ) -> Pin<Box<dyn Future<Output = AgentResponse> + Send + 'a>> {
        Box::pin(async move {
            match self.dispatch(req, peer).await {
                Ok(resp) => resp,
                Err(e) => AgentResponse::Error {
                    code: e.code(),
                    message: e.to_string(),
                },
            }
        })
    }

    async fn list_ssh_identities(&self) -> Result<Vec<SshIdentity>> {
        let entries = {
            let mut guard = self.state.lock().await;
            if guard.shutdown {
                return Err(AgentError::Locked);
            }
            AgentServer::check_auto_lock_state(
                &mut guard,
                self.clock.as_ref(),
                &self.clipboard,
                &self.lock_trigger,
            );
            let rt = guard.unlocked.as_mut().ok_or(AgentError::Locked)?;
            let entries = rt.backend.list_ssh_key_entries().await?;
            AgentServer::touch_activity_state(&mut guard, self.clock.as_ref());
            entries
        };
        let mut identities = Vec::new();
        for entry in entries {
            if let Ok((id, priv_key)) = parse_ssh_key_entry(&entry) {
                drop(priv_key);
                identities.push(id);
            }
        }
        Ok(identities)
    }

    async fn sign_ssh_raw_by_selector(
        &self,
        selector: &str,
        data: &[u8],
        flags: u32,
        requester: SshRequester<'_>,
    ) -> Result<Vec<u8>> {
        let (_id, sig) = self
            .sign_ssh_common(
                SshKeyLookup::Selector(selector),
                data,
                Some(flags),
                requester,
            )
            .await?;
        Ok(sig)
    }

    async fn sign_ssh_raw_by_blob(
        &self,
        public_blob: &[u8],
        data: &[u8],
        flags: u32,
        requester: SshRequester<'_>,
    ) -> Result<Vec<u8>> {
        let (_id, sig) = self
            .sign_ssh_common(
                SshKeyLookup::PublicBlob(public_blob),
                data,
                Some(flags),
                requester,
            )
            .await?;
        Ok(sig)
    }

    async fn sign_ssh_common(
        &self,
        lookup: SshKeyLookup<'_>,
        data: &[u8],
        explicit_flags: Option<u32>,
        requester: SshRequester<'_>,
    ) -> Result<(SshIdentity, Vec<u8>)> {
        let entries = {
            let mut guard = self.state.lock().await;
            if guard.shutdown {
                return Err(AgentError::Locked);
            }
            AgentServer::check_auto_lock_state(
                &mut guard,
                self.clock.as_ref(),
                &self.clipboard,
                &self.lock_trigger,
            );
            let rt = guard.unlocked.as_mut().ok_or(AgentError::Locked)?;
            rt.backend.list_ssh_key_entries().await?
        };

        let (identity, priv_key, effective_flags) =
            resolve_ssh_signing_key(entries, lookup, explicit_flags)?;

        let policy_req = SshSignPolicyRequest {
            vault: identity.vault.clone(),
            item_id: identity.item_id.clone(),
            item_name: identity.item_name.clone(),
            key_type: identity.key_type.clone(),
            fingerprint_sha256: identity.fingerprint_sha256.clone(),
            sshsig_namespace: inspect_sshsig_namespace(data),
            flags: effective_flags,
            payload_len: data.len(),
            peer: requester.peer.cloned(),
            forwarded_requester: requester.forwarded.cloned(),
        };
        if !self.ssh_sign_policy.authorize_ssh_sign(&policy_req).await? {
            return Err(AgentError::ActionDenied(
                "SSH signature denied by approval policy".into(),
            ));
        }

        {
            let mut guard = self.state.lock().await;
            if guard.shutdown {
                return Err(AgentError::Locked);
            }
            AgentServer::check_auto_lock_state(
                &mut guard,
                self.clock.as_ref(),
                &self.clipboard,
                &self.lock_trigger,
            );
            if guard.unlocked.is_none() {
                return Err(AgentError::Locked);
            }
            AgentServer::touch_activity_state(&mut guard, self.clock.as_ref());
        }

        let sig = priv_key.sign_wire(data, effective_flags)?;
        drop(priv_key);
        Ok((identity, sig))
    }

    // Exhaustive request dispatch across all `AgentRequest` variants in one place.
    #[allow(clippy::too_many_lines)]
    async fn dispatch(
        &self,
        req: AgentRequest,
        peer: Option<&PeerIdentity>,
    ) -> Result<AgentResponse> {
        // Check auto-lock (idle TTL, sleep-jump, OS lock trigger) before any op.
        {
            let mut guard = self.state.lock().await;
            if guard.shutdown {
                return Err(AgentError::Locked);
            }
            AgentServer::check_auto_lock_state(
                &mut guard,
                self.clock.as_ref(),
                &self.clipboard,
                &self.lock_trigger,
            );
        }

        match req {
            AgentRequest::Status => {
                let guard = self.state.lock().await;
                let (unlocked, active_did, active_label, profile_count, idle_ttl_secs, rem) =
                    if let Some(rt) = guard.unlocked.as_ref() {
                        let mono_idle = self.clock.now_mono().saturating_sub(rt.last_activity_mono);
                        let rem = rt.idle_ttl.saturating_sub(mono_idle).as_secs();
                        (
                            true,
                            rt.backend.active_did(),
                            rt.backend.active_label(),
                            rt.backend.profile_count(),
                            rt.idle_ttl.as_secs(),
                            Some(rem),
                        )
                    } else {
                        (false, None, None, 0, self.config.idle_ttl.as_secs(), None)
                    };
                Ok(AgentResponse::Status(AgentStatus {
                    unlocked,
                    active_did,
                    active_label,
                    profile_count,
                    idle_ttl_secs,
                    idle_remaining_secs: rem,
                    last_lock_reason: guard.last_lock_reason,
                    paired_nmh_sessions: guard
                        .nmh_sessions
                        .values()
                        .filter(|s| s.is_paired())
                        .count(),
                    socket_path: self.config.socket_path.display().to_string(),
                    ssh_socket_path: self
                        .config
                        .ssh_socket_path
                        .as_ref()
                        .map(|p| p.display().to_string()),
                    version: env!("CARGO_PKG_VERSION").to_owned(),
                }))
            }
            AgentRequest::Unlock {
                method,
                profile_did,
                idle_ttl_secs,
            } => {
                let ttl = idle_ttl_secs.map_or(self.config.idle_ttl, |s| {
                    if s == 0 {
                        self.config.idle_ttl
                    } else {
                        Duration::from_secs(s)
                    }
                });
                let (lock_generation_at_start, started_mono, started_wall) = {
                    let mut guard = self.state.lock().await;
                    let now_mono = self.clock.now_mono();
                    let backoff = guard
                        .unlock_backoffs
                        .entry(self.unlock_caller.clone())
                        .or_default();
                    if let Some(retry_after) = backoff.retry_after
                        && now_mono < retry_after
                    {
                        let wait = retry_after.saturating_sub(now_mono).as_secs().max(1);
                        return Err(AgentError::ActionDenied(format!(
                            "too many unlock attempts; try again in {wait}s"
                        )));
                    }
                    // Count the attempt before the backend runs, so guesses
                    // sent in parallel are limited as well.
                    backoff.attempts = backoff.attempts.saturating_add(1);
                    backoff.retry_after =
                        unlock_backoff(backoff.attempts).map(|pause| now_mono + pause);
                    // Dispatch has already applied any pending lock trigger.
                    (guard.lock_generation, now_mono, self.clock.now_wall())
                };
                let unlocked = self.factory.unlock(&method, profile_did.as_deref()).await;
                let mut backend = match unlocked {
                    Ok(backend) => backend,
                    Err(error) => {
                        // Only rejected credentials count. A network or PDS
                        // failure, a missing keyring or a malformed request
                        // gives back the attempt it took.
                        if error.code() != AgentErrorCode::Unauthorized {
                            let mut guard = self.state.lock().await;
                            if let Some(backoff) =
                                guard.unlock_backoffs.get_mut(&self.unlock_caller)
                            {
                                backoff.attempts = backoff.attempts.saturating_sub(1);
                                backoff.retry_after = unlock_backoff(backoff.attempts)
                                    .map(|pause| started_mono + pause);
                            }
                        }
                        return Err(error);
                    }
                };
                let now_mono = self.clock.now_mono();
                let now_wall = self.clock.now_wall();
                let status = {
                    let mut guard = self.state.lock().await;
                    guard.unlock_backoffs.remove(&self.unlock_caller);
                    // A lock trigger raised while the backend was opening may
                    // not have reached the state yet; apply it now.
                    let (trigger_seq, _) = *self.lock_trigger.tx.borrow();
                    if trigger_seq != guard.last_trigger_seq {
                        AgentServer::check_auto_lock_state(
                            &mut guard,
                            self.clock.as_ref(),
                            &self.clipboard,
                            &self.lock_trigger,
                        );
                    }
                    if guard.shutdown || guard.lock_generation != lock_generation_at_start {
                        // The user (or the OS) locked while this unlock was
                        // in flight. The lock wins: never install the backend.
                        backend.zeroize_and_clear();
                        return Err(AgentError::Locked);
                    }
                    // The machine may have slept while the backend was opening
                    // (a slow PDS sign-in, say) on a system with no OS sleep
                    // signal. Wall-clock time keeps running across a suspend
                    // and monotonic time does not, as the idle ticker checks.
                    let slept = now_wall
                        .duration_since(started_wall)
                        .unwrap_or(Duration::ZERO)
                        .saturating_sub(now_mono.saturating_sub(started_mono));
                    if slept > ttl {
                        backend.zeroize_and_clear();
                        AgentServer::lock_state(&mut guard, &self.clipboard, LockReason::SleepJump);
                        return Err(AgentError::Locked);
                    }
                    if let Some(mut old) = guard.unlocked.take() {
                        old.backend.zeroize_and_clear();
                    }
                    guard.last_lock_reason = None;
                    let active_did = backend.active_did();
                    let active_label = backend.active_label();
                    let profile_count = backend.profile_count();
                    let paired = guard
                        .nmh_sessions
                        .values()
                        .filter(|s| s.is_paired())
                        .count();
                    guard.unlocked = Some(UnlockedRuntime {
                        backend,
                        idle_ttl: ttl,
                        last_activity_mono: now_mono,
                        last_activity_wall: now_wall,
                        last_tick_mono: now_mono,
                        last_tick_wall: now_wall,
                    });
                    AgentStatus {
                        unlocked: true,
                        active_did,
                        active_label,
                        profile_count,
                        idle_ttl_secs: ttl.as_secs(),
                        idle_remaining_secs: Some(ttl.as_secs()),
                        last_lock_reason: None,
                        paired_nmh_sessions: paired,
                        socket_path: self.config.socket_path.display().to_string(),
                        ssh_socket_path: self
                            .config
                            .ssh_socket_path
                            .as_ref()
                            .map(|p| p.display().to_string()),
                        version: env!("CARGO_PKG_VERSION").to_owned(),
                    }
                };
                Ok(AgentResponse::Status(status))
            }
            AgentRequest::Lock => {
                let mut guard = self.state.lock().await;
                AgentServer::lock_state(&mut guard, &self.clipboard, LockReason::Manual);
                Ok(AgentResponse::Ok)
            }
            AgentRequest::ListProfiles => {
                let mut guard = self.state.lock().await;
                let rt = guard.unlocked.as_mut().ok_or(AgentError::Locked)?;
                let (profiles, active_did) = rt.backend.list_profiles().await?;
                AgentServer::touch_activity_state(&mut guard, self.clock.as_ref());
                Ok(AgentResponse::Profiles {
                    profiles,
                    active_did,
                })
            }
            AgentRequest::SwitchProfile { did } => {
                let mut guard = self.state.lock().await;
                let rt = guard.unlocked.as_mut().ok_or(AgentError::Locked)?;
                rt.backend.switch_profile(&did).await?;
                AgentServer::touch_activity_state(&mut guard, self.clock.as_ref());
                Ok(AgentResponse::Ok)
            }
            AgentRequest::ListVaults => {
                let mut guard = self.state.lock().await;
                let rt = guard.unlocked.as_mut().ok_or(AgentError::Locked)?;
                let vaults = rt.backend.list_vaults().await?;
                AgentServer::touch_activity_state(&mut guard, self.clock.as_ref());
                Ok(AgentResponse::Vaults { vaults })
            }
            AgentRequest::ResolveVault { vault } => {
                let mut guard = self.state.lock().await;
                let rt = guard.unlocked.as_mut().ok_or(AgentError::Locked)?;
                let summary = rt.backend.resolve_vault(&vault).await?;
                AgentServer::touch_activity_state(&mut guard, self.clock.as_ref());
                Ok(AgentResponse::Vaults {
                    vaults: vec![summary],
                })
            }
            AgentRequest::SearchItems {
                vault,
                query,
                include_archived,
                include_trashed,
            } => {
                let mut guard = self.state.lock().await;
                let rt = guard.unlocked.as_mut().ok_or(AgentError::Locked)?;
                let items = rt
                    .backend
                    .search_items(vault.as_deref(), &query, include_archived, include_trashed)
                    .await?;
                AgentServer::touch_activity_state(&mut guard, self.clock.as_ref());
                Ok(AgentResponse::SearchResults { items })
            }
            AgentRequest::GetItem { vault, name_or_id } => {
                let mut guard = self.state.lock().await;
                let rt = guard.unlocked.as_mut().ok_or(AgentError::Locked)?;
                let detail = rt.backend.get_item(&vault, &name_or_id).await?;
                AgentServer::touch_activity_state(&mut guard, self.clock.as_ref());
                Ok(AgentResponse::Item(detail))
            }
            AgentRequest::PutItem { vault, item } => {
                let mut guard = self.state.lock().await;
                let rt = guard.unlocked.as_mut().ok_or(AgentError::Locked)?;
                let (vault, item_id, version) = rt.backend.put_item(&vault, item).await?;
                AgentServer::touch_activity_state(&mut guard, self.clock.as_ref());
                Ok(AgentResponse::ItemSaved {
                    vault,
                    item_id,
                    version,
                })
            }
            AgentRequest::GetTotp { vault, name_or_id } => {
                let mut guard = self.state.lock().await;
                let rt = guard.unlocked.as_mut().ok_or(AgentError::Locked)?;
                let totp = rt.backend.get_totp(&vault, &name_or_id).await?;
                AgentServer::touch_activity_state(&mut guard, self.clock.as_ref());
                Ok(AgentResponse::Totp(totp))
            }
            AgentRequest::EnvForVault { vault } => {
                let mut guard = self.state.lock().await;
                let rt = guard.unlocked.as_mut().ok_or(AgentError::Locked)?;
                let env = rt.backend.env_for_vault(&vault).await?;
                AgentServer::touch_activity_state(&mut guard, self.clock.as_ref());
                Ok(AgentResponse::Env(env))
            }
            AgentRequest::CreatePasskey { vault, request } => {
                let mut guard = self.state.lock().await;
                let rt = guard.unlocked.as_mut().ok_or(AgentError::Locked)?;
                let created = rt.backend.create_passkey(&vault, request).await?;
                AgentServer::touch_activity_state(&mut guard, self.clock.as_ref());
                Ok(AgentResponse::PasskeyCreated(created))
            }
            AgentRequest::GetPasskeyAssertion { vault, request } => {
                let mut guard = self.state.lock().await;
                let rt = guard.unlocked.as_mut().ok_or(AgentError::Locked)?;
                let assertion = rt
                    .backend
                    .get_passkey_assertion(vault.as_deref(), request)
                    .await?;
                AgentServer::touch_activity_state(&mut guard, self.clock.as_ref());
                Ok(AgentResponse::PasskeyAssertion(assertion))
            }
            AgentRequest::PairingCode { action } => {
                let mut guard = self.state.lock().await;
                expire_unpaired_nmh_sessions(&mut guard.nmh_sessions, self.clock.unix_secs());
                match action {
                    PairingCodeAction::ListPending => {
                        // Sessions whose handshake is incomplete have no SAS
                        // code yet and cannot be confirmed.
                        let pending = guard
                            .nmh_sessions
                            .values()
                            .filter_map(|s| {
                                Some(PendingPairing {
                                    session_id: s.session_id().to_owned(),
                                    origin: s.origin().to_owned(),
                                    sas_code: s.sas_code()?.to_owned(),
                                    created_at: s.created_at(),
                                    confirmed: s.is_paired(),
                                })
                            })
                            .collect();
                        Ok(AgentResponse::Pairing {
                            pending,
                            confirmed: false,
                        })
                    }
                    PairingCodeAction::Get { session_id } => {
                        let s = guard.nmh_sessions.get(&session_id).ok_or_else(|| {
                            AgentError::NotFound(format!("NMH session {session_id}"))
                        })?;
                        let sas_code = s.sas_code().ok_or_else(|| {
                            AgentError::PairingRequired(format!(
                                "NMH session {session_id} has not finished its handshake"
                            ))
                        })?;
                        let confirmed = s.is_paired();
                        Ok(AgentResponse::Pairing {
                            pending: vec![PendingPairing {
                                session_id: s.session_id().to_owned(),
                                origin: s.origin().to_owned(),
                                sas_code: sas_code.to_owned(),
                                created_at: s.created_at(),
                                confirmed,
                            }],
                            confirmed,
                        })
                    }
                    PairingCodeAction::Confirm { session_id, code } => {
                        let s = guard.nmh_sessions.get_mut(&session_id).ok_or_else(|| {
                            AgentError::NotFound(format!("NMH session {session_id}"))
                        })?;
                        s.confirm_pairing(&code)?;
                        let entry = PendingPairing {
                            session_id: s.session_id().to_owned(),
                            origin: s.origin().to_owned(),
                            sas_code: s.sas_code().unwrap_or_default().to_owned(),
                            created_at: s.created_at(),
                            confirmed: true,
                        };
                        Ok(AgentResponse::Pairing {
                            pending: vec![entry],
                            confirmed: true,
                        })
                    }
                }
            }
            AgentRequest::ApproveAction {
                action,
                summary,
                origin,
                vault,
                item,
                confirm_code,
            } => {
                let approved = self
                    .approval
                    .approve(
                        action,
                        &summary,
                        origin.as_deref(),
                        vault.as_deref(),
                        item.as_deref(),
                        confirm_code.as_deref(),
                    )
                    .await?;
                Ok(AgentResponse::Approval(ActionApproval {
                    action,
                    summary,
                    origin,
                    vault,
                    item,
                    approved,
                }))
            }
            AgentRequest::ListSshIdentities => {
                let identities = self.list_ssh_identities().await?;
                Ok(AgentResponse::SshIdentities { identities })
            }
            AgentRequest::SshSign(payload) => {
                let raw_data = Zeroizing::new(decode_b64_any(&payload.data_b64, "SSH sign data")?);
                if let Some(ns) = payload.namespace.as_deref() {
                    let signed_data =
                        build_sshsig_signed_data(ns, SshSigHashAlgorithm::Sha512, &raw_data)?;
                    let (identity, sig_blob) = self
                        .sign_ssh_common(
                            SshKeyLookup::Selector(&payload.key_id),
                            &signed_data,
                            None,
                            SshRequester::direct(peer),
                        )
                        .await?;
                    let armor = create_ssh_sig_armor(
                        &identity.public_blob,
                        ns,
                        SshSigHashAlgorithm::Sha512,
                        &sig_blob,
                    )?;
                    Ok(AgentResponse::SshSign(SshSignResult { signature: armor }))
                } else {
                    let (_identity, sig_blob) = self
                        .sign_ssh_common(
                            SshKeyLookup::Selector(&payload.key_id),
                            &raw_data,
                            None,
                            SshRequester::direct(peer),
                        )
                        .await?;
                    Ok(AgentResponse::SshSign(SshSignResult {
                        signature: BASE64_STD.encode(&sig_blob),
                    }))
                }
            }
            AgentRequest::SshSignRaw {
                key_id,
                data_b64,
                flags,
                requested_by,
            } => {
                let data = Zeroizing::new(decode_b64_any(&data_b64, "SSH raw sign data")?);
                // A relay such as the standalone SSH agent proxy names the
                // process it serves. Only a relay running a trusted executable
                // (by default the agent's own) is believed; the forwarded
                // process must pass the same peer policy, and the approval
                // policy sees it as unverified, beside the verified relay.
                let forwarded = match (requested_by.as_ref(), peer) {
                    (Some(forwarded), Some(relay)) if self.is_trusted_ssh_relay(relay) => {
                        let requester = forwarded.to_peer_identity()?;
                        self.config.peer_policy.check(&requester)?;
                        Some(requester)
                    }
                    (Some(_), _) if self.config.peer_policy.allowed_executables.is_some() => {
                        // With an executable allow-list, a request through an
                        // untrusted relay could reach the agent for a process
                        // the list refuses, so it is refused too.
                        return Err(AgentError::Unauthorized(
                            "only a trusted relay may sign on behalf of another process; \
                             restart dern-agent if it was upgraded"
                                .into(),
                        ));
                    }
                    // Any other process may claim a requester, so the claim is
                    // ignored and the verified peer alone is judged and shown.
                    _ => None,
                };
                let requester = SshRequester {
                    peer,
                    forwarded: forwarded.as_ref(),
                };
                let sig = self
                    .sign_ssh_raw_by_selector(&key_id, &data, flags, requester)
                    .await?;
                Ok(AgentResponse::SshSignRaw {
                    signature_b64: BASE64_STD.encode(&sig),
                })
            }
            AgentRequest::NmhExchange { origin, message } => {
                self.handle_nmh_exchange(&origin, message).await
            }
        }
    }

    async fn handle_nmh_exchange(
        &self,
        caller_origin: &str,
        message: NmhWireMessage,
    ) -> Result<AgentResponse> {
        let canonical_origin =
            validate_extension_origin(caller_origin, &self.config.allowed_nmh_origins)?;
        match message {
            NmhWireMessage::Hello { ref origin, .. } => {
                let hello_origin =
                    validate_extension_origin(origin, &self.config.allowed_nmh_origins)?;
                if hello_origin != canonical_origin {
                    return Err(AgentError::Unauthorized(
                        "NMH Hello origin does not match Native Messaging caller origin".into(),
                    ));
                }
                let now_secs = self.clock.unix_secs();
                let (session, server_hello) = NmhServerSession::accept_hello(
                    &message,
                    &self.config.allowed_nmh_origins,
                    self.config.require_nmh_pairing,
                    now_secs,
                )?;
                let mut guard = self.state.lock().await;
                admit_nmh_session(&mut guard.nmh_sessions, session, now_secs);
                Ok(AgentResponse::NmhExchange(server_hello))
            }
            NmhWireMessage::ConfirmPairing {
                session_id,
                sas_code,
            } => {
                let approved = self
                    .approval
                    .approve(
                        ActionKind::NmhPairing,
                        &format!("Confirm Native Messaging pairing for {canonical_origin}"),
                        Some(&canonical_origin),
                        None,
                        None,
                        Some(&sas_code),
                    )
                    .await?;
                if !approved {
                    return Err(AgentError::ActionDenied(
                        "NMH pairing confirmation must be approved on dern-agent".into(),
                    ));
                }
                let mut guard = self.state.lock().await;
                expire_unpaired_nmh_sessions(&mut guard.nmh_sessions, self.clock.unix_secs());
                let sess = guard
                    .nmh_sessions
                    .get_mut(&session_id)
                    .ok_or_else(|| AgentError::NotFound(format!("NMH session {session_id}")))?;
                if sess.origin() != canonical_origin {
                    return Err(AgentError::Unauthorized(
                        "NMH session origin mismatch".into(),
                    ));
                }
                sess.confirm_pairing(&sas_code)?;
                Ok(AgentResponse::NmhExchange(NmhWireMessage::ConfirmPairing {
                    session_id,
                    sas_code,
                }))
            }
            NmhWireMessage::RevealNonce { ref session_id, .. } => {
                self.handle_nmh_reveal(&canonical_origin, session_id, &message)
                    .await
            }
            NmhWireMessage::Encrypted { ref session_id, .. } => {
                let sid = session_id.clone();
                self.handle_nmh_encrypted(&canonical_origin, &sid, &message)
                    .await
            }
            NmhWireMessage::ServerHello { .. }
            | NmhWireMessage::NonceAccepted { .. }
            | NmhWireMessage::Error { .. } => Err(AgentError::Protocol(
                "unexpected server message sent to agent NMH endpoint".into(),
            )),
        }
    }

    async fn handle_nmh_reveal(
        &self,
        canonical_origin: &str,
        session_id: &str,
        message: &NmhWireMessage,
    ) -> Result<AgentResponse> {
        let mut guard = self.state.lock().await;
        expire_unpaired_nmh_sessions(&mut guard.nmh_sessions, self.clock.unix_secs());
        let sess = guard
            .nmh_sessions
            .get_mut(session_id)
            .ok_or_else(|| AgentError::NotFound(format!("NMH session {session_id}")))?;
        if sess.origin() != canonical_origin {
            return Err(AgentError::Unauthorized(
                "NMH session origin mismatch".into(),
            ));
        }
        let acknowledgement = sess.accept_nonce_reveal(message)?;
        Ok(AgentResponse::NmhExchange(acknowledgement))
    }

    async fn handle_nmh_encrypted(
        &self,
        canonical_origin: &str,
        sid: &str,
        message: &NmhWireMessage,
    ) -> Result<AgentResponse> {
        let inner_req = {
            let mut guard = self.state.lock().await;
            expire_unpaired_nmh_sessions(&mut guard.nmh_sessions, self.clock.unix_secs());
            let sess = guard
                .nmh_sessions
                .get_mut(sid)
                .ok_or_else(|| AgentError::NotFound(format!("NMH session {sid}")))?;
            if sess.origin() != canonical_origin {
                return Err(AgentError::Unauthorized(
                    "NMH session origin mismatch".into(),
                ));
            }
            match sess.open_request(message) {
                Ok(req) => req,
                Err(e @ AgentError::PairingRequired(_)) => {
                    let err_resp = AgentResponse::Error {
                        code: e.code(),
                        message: e.to_string(),
                    };
                    let wire = sess.seal_response(&err_resp)?;
                    return Ok(AgentResponse::NmhExchange(wire));
                }
                Err(e) => return Err(e),
            }
        };
        // Pairing confirmation and action approval belong to the local user on
        // direct IPC. A paired browser session must not read other sessions'
        // SAS codes, confirm their pairing or approve actions for itself.
        if matches!(
            inner_req,
            AgentRequest::NmhExchange { .. }
                | AgentRequest::PairingCode { .. }
                | AgentRequest::ApproveAction { .. }
                | AgentRequest::ListSshIdentities
                | AgentRequest::SshSign(_)
                | AgentRequest::SshSignRaw { .. }
        ) {
            return Err(AgentError::Unauthorized(
                "operation is not permitted over browser Native Messaging".into(),
            ));
        }
        let session_handles = ServerConnHandles {
            unlock_caller: UnlockCaller::NativeMessaging(canonical_origin.to_owned()),
            ..self.clone()
        };
        let inner_resp = session_handles.handle_request(inner_req, None).await;
        let mut guard = self.state.lock().await;
        let sess = guard
            .nmh_sessions
            .get_mut(sid)
            .ok_or_else(|| AgentError::NotFound(format!("NMH session {sid}")))?;
        let wire = sess.seal_response(&inner_resp)?;
        Ok(AgentResponse::NmhExchange(wire))
    }
}
