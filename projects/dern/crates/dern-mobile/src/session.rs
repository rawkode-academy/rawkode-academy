//! Session enforcement: the idle and background deadlines, lifecycle
//! events, the lock fan-out and the session policy, applied from
//! `dern-session`.
//!
//! A client made with [`DernClient::with_session`] owns its deadlines. The
//! app reports activity and lifecycle events; Rust decides when to lock,
//! locks from an idle task while the process runs, and also checks the
//! deadline on every call, so a frozen or suspended process that wakes past
//! its deadline locks before it answers. A client made with
//! [`DernClient::new`] keeps today's behaviour: the app decides when to lock.
//!
//! Every lock, whatever its cause, runs one fan-out (see
//! [`DernClient::lock_with_reason`]) and then calls the registered
//! [`LockListener`].

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use dern_session::policy::{
    DEFAULT_BACKGROUND_GRACE_SECS, DEFAULT_IDLE_TTL_SECS, MAX_IDLE_TTL_SECS, MIN_IDLE_TTL_SECS,
};
use dern_session::{Clock, Decision, Moment};
use dern_store::{Keyring, StoredSessionPolicy};
use zeroize::Zeroizing;

use crate::{DernClient, DernError, DeviceStatus, Protection, ReauthTicket, Result, locked};

/// The longest the idle task sleeps before it checks the deadline again.
/// Its timer pauses while the device sleeps on some platforms, so it never
/// trusts one long sleep; the lazy check on every call and the platform's
/// wake-up alarm cover the rest.
const IDLE_TASK_MAX_SLEEP: Duration = Duration::from_secs(30);

/// How long a session may stay unlocked: the idle timeout and the
/// background grace, in seconds. Rust clamps both: the idle timeout to
/// [`session_policy_limits`], the grace to at most the idle timeout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct SessionPolicy {
    /// How long a session may stay unlocked without activity in the main
    /// app, in seconds.
    pub idle_ttl_secs: u64,
    /// How long the main app may stay unlocked once backgrounded, in
    /// seconds. 0, the default, locks as soon as it is backgrounded.
    pub background_grace_secs: u64,
}

impl From<dern_session::SessionPolicy> for SessionPolicy {
    fn from(policy: dern_session::SessionPolicy) -> Self {
        Self {
            idle_ttl_secs: policy.idle_ttl_secs(),
            background_grace_secs: policy.background_grace_secs(),
        }
    }
}

impl From<SessionPolicy> for dern_session::SessionPolicy {
    fn from(policy: SessionPolicy) -> Self {
        Self::new(policy.idle_ttl_secs, policy.background_grace_secs)
    }
}

fn from_stored(policy: StoredSessionPolicy) -> dern_session::SessionPolicy {
    dern_session::SessionPolicy::new(policy.idle_ttl_secs, policy.background_grace_secs)
}

fn stored(policy: dern_session::SessionPolicy) -> StoredSessionPolicy {
    StoredSessionPolicy {
        idle_ttl_secs: policy.idle_ttl_secs(),
        background_grace_secs: policy.background_grace_secs(),
    }
}

/// The limits and defaults of the session policy, for settings screens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct SessionPolicyLimits {
    /// The shortest idle timeout, in seconds.
    pub min_idle_ttl_secs: u64,
    /// The longest idle timeout, in seconds.
    pub max_idle_ttl_secs: u64,
    /// The idle timeout a new install has, in seconds.
    pub default_idle_ttl_secs: u64,
    /// The background grace a new install has, in seconds.
    pub default_background_grace_secs: u64,
}

/// The limits and defaults of the session policy, as `dern-session`
/// enforces them.
#[uniffi::export]
#[must_use]
pub fn session_policy_limits() -> SessionPolicyLimits {
    SessionPolicyLimits {
        min_idle_ttl_secs: MIN_IDLE_TTL_SECS,
        max_idle_ttl_secs: MAX_IDLE_TTL_SECS,
        default_idle_ttl_secs: DEFAULT_IDLE_TTL_SECS,
        default_background_grace_secs: DEFAULT_BACKGROUND_GRACE_SECS,
    }
}

/// Which process the client runs in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SessionProcess {
    /// The main app. On Android the autofill, credential and process-text
    /// sheets share its process: they unlock with
    /// [`DernClient::unlock_from`] and [`UnlockOrigin::Extension`].
    App,
    /// A separate extension process, such as the iOS credential provider.
    /// Every unlock in it is an extension unlock, whatever the caller asks.
    Extension,
}

/// How a client made with [`DernClient::with_session`] runs its session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct SessionConfiguration {
    /// The policy until the keyring holds one; `None` means the
    /// `dern-session` defaults. The keyring's sealed policy replaces it at
    /// the first unlock.
    pub policy_default: Option<SessionPolicy>,
    /// Which process this client runs in.
    pub process: SessionProcess,
}

/// Where an unlock came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum UnlockOrigin {
    /// The main app.
    App,
    /// An autofill sheet, a credential sheet, process-text or the iOS
    /// extension. It never extends the main app's deadline and activity does
    /// not count; the session lasts at most the idle timeout from the
    /// unlock, and the main app takes it over on coming to the foreground
    /// only within the background grace counted from that unlock.
    Extension,
}

impl From<UnlockOrigin> for dern_session::UnlockOrigin {
    fn from(origin: UnlockOrigin) -> Self {
        match origin {
            UnlockOrigin::App => Self::App,
            UnlockOrigin::Extension => Self::Extension,
        }
    }
}

/// Why a session locked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum LockReason {
    /// The user, or the app on the user's behalf, asked to lock.
    Explicit,
    /// The idle deadline passed.
    Idle,
    /// The app stayed in the background past its grace period.
    Background,
    /// The screen turned off, the OS session locked or protected data went
    /// away.
    OsLocked,
    /// The system is about to sleep.
    Sleep,
    /// The clocks show the system slept without a notification.
    SleepJump,
    /// The app is quitting.
    Quit,
    /// The local account was reset.
    AccountReset,
    /// The account's PDS data was purged.
    Purge,
}

impl From<dern_session::LockReason> for LockReason {
    fn from(reason: dern_session::LockReason) -> Self {
        use dern_session::LockReason as Reason;
        match reason {
            Reason::Explicit => Self::Explicit,
            Reason::Idle => Self::Idle,
            Reason::Background => Self::Background,
            Reason::OsLocked => Self::OsLocked,
            Reason::Sleep => Self::Sleep,
            Reason::SleepJump => Self::SleepJump,
            Reason::Quit => Self::Quit,
            Reason::AccountReset => Self::AccountReset,
            Reason::Purge => Self::Purge,
        }
    }
}

impl From<LockReason> for dern_session::LockReason {
    fn from(reason: LockReason) -> Self {
        match reason {
            LockReason::Explicit => Self::Explicit,
            LockReason::Idle => Self::Idle,
            LockReason::Background => Self::Background,
            LockReason::OsLocked => Self::OsLocked,
            LockReason::Sleep => Self::Sleep,
            LockReason::SleepJump => Self::SleepJump,
            LockReason::Quit => Self::Quit,
            LockReason::AccountReset => Self::AccountReset,
            LockReason::Purge => Self::Purge,
        }
    }
}

/// The session as the app shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct SessionState {
    /// Whether the device is set up and unlocked, after the deadline check.
    pub status: DeviceStatus,
    /// Seconds left before the idle or background lock, while unlocked.
    pub idle_remaining_secs: Option<u64>,
    /// The boot-clock second the session locks at, while unlocked: schedule
    /// a wake-up for it (Android `ELAPSED_REALTIME_WAKEUP` uses this clock),
    /// because a frozen process runs no timer.
    pub next_wake_boot_secs: Option<u64>,
    /// Whether the user allowed screenshots until the next lock. Every lock
    /// resets it.
    pub screen_capture_allowed: bool,
}

/// Told about every lock, whatever its cause. Called on a Rust worker
/// thread that may block, after Rust has released its own locks, so it may
/// call back into the client; post UI work to the main thread. Locking
/// again from it is a new lock and calls it again.
#[uniffi::export(with_foreign)]
pub trait LockListener: Send + Sync {
    /// The session locked for `reason`: wipe the UI, autofill caches,
    /// pending saves and revealed values.
    fn on_locked(&self, reason: LockReason);
}

/// The session a client made with [`DernClient::with_session`] runs.
pub(crate) struct Session {
    clock: Arc<dyn Clock>,
    process: SessionProcess,
    policy_default: dern_session::SessionPolicy,
    machine: std::sync::Mutex<dern_session::SessionState>,
    screen_capture_allowed: AtomicBool,
    /// Wakes the idle task to look at the deadline again.
    wake: tokio::sync::Notify,
    /// How many times the idle task has woken, so tests can show it parks.
    #[cfg(feature = "test-support")]
    pub(crate) idle_task_turns: std::sync::atomic::AtomicU64,
    /// Set when the client goes away, so the idle task ends.
    closed: AtomicBool,
}

impl Session {
    fn new(configuration: SessionConfiguration, clock: Arc<dyn Clock>) -> Self {
        let policy_default = configuration
            .policy_default
            .map_or_else(dern_session::SessionPolicy::default, Into::into);
        Self {
            clock,
            process: configuration.process,
            policy_default,
            machine: std::sync::Mutex::new(dern_session::SessionState::new(policy_default)),
            screen_capture_allowed: AtomicBool::new(false),
            wake: tokio::sync::Notify::new(),
            #[cfg(feature = "test-support")]
            idle_task_turns: std::sync::atomic::AtomicU64::new(0),
            closed: AtomicBool::new(false),
        }
    }

    fn machine(&self) -> std::sync::MutexGuard<'_, dern_session::SessionState> {
        // The machine holds no secret, and every transition leaves it
        // consistent, so a panic elsewhere never makes it unusable.
        self.machine
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn clock(&self) -> Arc<dyn Clock> {
        Arc::clone(&self.clock)
    }

    pub(crate) fn now(&self) -> Moment {
        self.clock.now()
    }

    /// Checks the deadline without waking the idle task. A poll moves no
    /// deadline, and a poll that decides to lock wakes the task through
    /// [`Self::locked`]; waking it here would make the idle task, which
    /// polls on every turn, wake itself forever.
    pub(crate) fn poll(&self) -> Decision {
        let now = self.now();
        self.machine().poll(now)
    }

    /// Runs one event through the machine and wakes the idle task, which
    /// re-reads the deadline. The caller holds the client's `unlocked`
    /// mutex, so the machine and the unlocked state never disagree once it
    /// is released.
    pub(crate) fn decide(
        &self,
        event: impl FnOnce(&mut dern_session::SessionState, Moment) -> Decision,
    ) -> Decision {
        let now = self.now();
        let decision = event(&mut self.machine(), now);
        self.wake.notify_one();
        decision
    }

    /// The origin an unlock asked for, as this process may have it: an
    /// extension process only ever unlocks as an extension.
    pub(crate) fn origin(&self, asked: UnlockOrigin) -> UnlockOrigin {
        match self.process {
            SessionProcess::App => asked,
            SessionProcess::Extension => UnlockOrigin::Extension,
        }
    }

    /// The policy the keyring holds, or this client's default.
    pub(crate) fn policy_or_default(
        &self,
        stored: Option<StoredSessionPolicy>,
    ) -> dern_session::SessionPolicy {
        stored.map_or(self.policy_default, from_stored)
    }

    /// Records a lock the facade ran: the machine forgets the session and
    /// the screenshot opt-in resets.
    pub(crate) fn locked(&self) {
        self.machine().locked();
        self.screen_capture_allowed.store(false, Ordering::Release);
        self.wake.notify_one();
    }

    fn close(&self) {
        self.closed.store(true, Ordering::Release);
        self.wake.notify_one();
    }
}

/// Locks the client when its deadline passes, while the process runs. It
/// holds the client weakly, so dropping the client ends it.
async fn idle_task(client: Weak<DernClient>, session: Arc<Session>) {
    loop {
        if session.closed.load(Ordering::Acquire) {
            return;
        }
        let remaining = {
            let now = session.now();
            let machine = session.machine();
            machine
                .is_unlocked()
                .then(|| machine.idle_remaining_secs(now).unwrap_or(0))
        };
        match remaining {
            None => session.wake.notified().await,
            Some(seconds) => {
                let sleep = IDLE_TASK_MAX_SLEEP.min(Duration::from_secs(seconds));
                tokio::select! {
                    () = tokio::time::sleep(sleep) => {}
                    () = session.wake.notified() => {}
                }
            }
        }
        #[cfg(feature = "test-support")]
        session.idle_task_turns.fetch_add(1, Ordering::Relaxed);
        let Some(client) = client.upgrade() else {
            return;
        };
        // Polls without waking itself: see `Session::poll`.
        drop(client.unlocked_guard().await);
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl DernClient {
    /// A client keeping its keyring and database in `home` that enforces
    /// the session policy itself: it locks on its own when the idle or
    /// background deadline passes (from a timer, and on the next call even
    /// when the timer could not run), and runs the lock fan-out on every
    /// lock. A new client always starts locked.
    #[uniffi::constructor]
    // Async so that UniFFI runs it on its Tokio runtime, where it spawns the
    // idle task; it has nothing to await itself.
    #[allow(clippy::unused_async, clippy::unused_async_trait_impl)]
    pub async fn with_session(home: String, configuration: SessionConfiguration) -> Arc<Self> {
        Self::with_session_clock(home, configuration, Arc::new(dern_session::SystemClock))
    }

    /// The user did something in the main app: extends the idle deadline.
    /// Never call it from an autofill, credential or process-text window.
    pub async fn record_activity(&self) {
        self.session_event(dern_session::SessionState::activity)
            .await;
    }

    /// The main app went to the background. With the default grace of 0
    /// this locks at once.
    pub async fn app_backgrounded(&self) {
        self.session_event(dern_session::SessionState::backgrounded)
            .await;
    }

    /// The main app came to the foreground. A deadline that passed in the
    /// background locks first, and a session an extension unlocked locks
    /// unless the background grace counted from that unlock still covers it.
    pub async fn app_foregrounded(&self) {
        self.session_event(dern_session::SessionState::foregrounded)
            .await;
    }

    /// The screen turned off, the OS session locked or protected data went
    /// away. Always locks, whatever the policy and whichever constructor
    /// made the client.
    pub async fn os_locked(&self) {
        self.lock_for(dern_session::LockReason::OsLocked).await;
    }

    /// The system is about to sleep. Always locks, whatever the policy and
    /// whichever constructor made the client.
    pub async fn system_sleep(&self) {
        self.lock_for(dern_session::LockReason::Sleep).await;
    }

    /// Locks, telling the lock listener `reason`. [`DernClient::lock`] is
    /// the same with [`LockReason::Explicit`]. Every lock runs, in order:
    /// the lock generation is bumped; the engine and the in-memory
    /// protection are dropped; a pending OAuth sign-in is cancelled (on a
    /// client made with [`DernClient::with_session`] only: a legacy client
    /// keeps it, so a screen-off during set-up does not end the browser
    /// sign-in), a pending PDS purge session revoked and every blocked
    /// set-up or sponsor approval resolved as refused; then, with no Rust
    /// lock held, the listener is called.
    pub async fn lock_with_reason(&self, reason: LockReason) {
        self.lock_for(reason.into()).await;
    }

    /// Opens the keyring with `protection`, like [`DernClient::unlock`],
    /// telling the session where the unlock came from. An extension unlock
    /// never extends the main app's deadline. In an extension process every
    /// unlock is an extension unlock.
    pub async fn unlock_from(
        &self,
        protection: Protection,
        origin: UnlockOrigin,
    ) -> Result<crate::AccountInfo> {
        self.unlock_with_origin(protection, origin).await
    }

    /// Registers the listener every lock calls, replacing any earlier one.
    pub fn register_lock_listener(&self, listener: Arc<dyn LockListener>) {
        *self
            .lock_listener
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(listener);
    }

    /// The session now, after checking the deadline: a passed deadline
    /// locks here. Android's wake-up alarm calls it.
    pub async fn session_state(&self) -> SessionState {
        let unlocked = self.unlocked_guard().await.is_some();
        let status = if unlocked {
            DeviceStatus::Unlocked
        } else if self.keyring_path().exists() {
            DeviceStatus::Locked
        } else {
            DeviceStatus::NotSetUp
        };
        let Some(session) = &self.session else {
            return SessionState {
                status,
                idle_remaining_secs: None,
                next_wake_boot_secs: None,
                screen_capture_allowed: false,
            };
        };
        let now = session.now();
        let machine = session.machine();
        SessionState {
            status,
            idle_remaining_secs: machine.idle_remaining_secs(now),
            next_wake_boot_secs: machine.next_wake(),
            screen_capture_allowed: unlocked
                && session.screen_capture_allowed.load(Ordering::Acquire),
        }
    }

    /// Allows or forbids screenshots of the main app until the next lock.
    /// Needs the app unlocked; every lock forbids them again.
    pub async fn set_screen_capture_allowed(&self, allowed: bool) -> Result<()> {
        let session = self.require_session()?;
        let guard = self.unlocked_guard().await;
        if guard.is_none() {
            return Err(locked());
        }
        session
            .screen_capture_allowed
            .store(allowed, Ordering::Release);
        Ok(())
    }

    /// The session policy in force: the keyring's once unlocked, else this
    /// client's default.
    pub fn session_policy(&self) -> SessionPolicy {
        match &self.session {
            Some(session) => session.machine().policy().into(),
            None => dern_session::SessionPolicy::default().into(),
        }
    }

    /// Sets the session policy and seals it in the keyring. Needs the app
    /// unlocked. Tightening is always allowed. Loosening (a longer idle
    /// timeout or background grace) needs `reauthentication`, the current
    /// passphrase or device key, which counts against the wrong-attempt
    /// limit. Returns the policy as clamped and stored.
    pub async fn set_session_policy(
        &self,
        policy: SessionPolicy,
        reauthentication: Option<Protection>,
    ) -> Result<SessionPolicy> {
        let reauthentication = reauthentication.map(Zeroizing::new);
        let session = self.require_session()?;
        let requested = dern_session::SessionPolicy::from(policy);
        let generation = self.lock_generation();
        if self.unlocked_guard().await.is_none() {
            return Err(locked());
        }
        let current = session.machine().policy();
        if requested.is_looser_than(current) {
            let protection = reauthentication.ok_or_else(|| {
				DernError::new(
					"a longer idle timeout or background grace needs the current passphrase or device key",
				)
			})?;
            self.reauthenticate(&protection).await?;
        }
        self.seal_session_policy(session, requested, generation)
            .await
    }

    /// [`Self::set_session_policy`] with loosening authorised by `reauth`,
    /// a [`crate::ReauthScope::LoosenPolicy`] ticket, instead of the unlock
    /// secret. Tightening needs none, and a ticket passed with it is left
    /// unspent.
    pub async fn set_session_policy_with_reauth(
        &self,
        policy: SessionPolicy,
        reauth: Option<ReauthTicket>,
    ) -> Result<SessionPolicy> {
        let session = self.require_session()?;
        let requested = dern_session::SessionPolicy::from(policy);
        let generation = self.lock_generation();
        if self.unlocked_guard().await.is_none() {
            return Err(locked());
        }
        let current = session.machine().policy();
        if requested.is_looser_than(current) {
            let reauth = reauth.ok_or_else(|| {
                DernError::new("a longer idle timeout or background grace needs re-authentication")
            })?;
            self.redeem_reauth(&reauth, dern_session::reauth::ReauthScope::LoosenPolicy)
                .await?;
        }
        self.seal_session_policy(session, requested, generation)
            .await
    }
}

impl DernClient {
    /// Seals `requested` in the keyring and applies it, unless a lock ran
    /// since `generation`.
    async fn seal_session_policy(
        &self,
        session: &Session,
        requested: dern_session::SessionPolicy,
        generation: u64,
    ) -> Result<SessionPolicy> {
        let protection = self
            .protection
            .lock()
            .map_err(|_| DernError::new("protection lock poisoned"))?
            .clone()
            .ok_or_else(locked)?;
        if !self.unlocked_since(generation) {
            return Err(locked());
        }
        let path = self.keyring_path();
        let protector = protection.protector()?;
        let sealed = stored(requested);
        tokio::task::spawn_blocking(move || {
            Keyring::new(&path, protector).update(|contents| {
                contents.session_policy = Some(sealed);
                Ok(())
            })
        })
        .await
        .map_err(|e| DernError::new(format!("keyring update task failed: {e}")))??;
        let mut guard = self.unlocked.lock().await;
        if !self.unlocked_since(generation) {
            return Err(locked());
        }
        let Some(unlocked) = guard.as_mut() else {
            return Err(locked());
        };
        unlocked.contents.session_policy = Some(sealed);
        let decision = session.decide(|machine, now| machine.set_policy(requested, now));
        if let Decision::LockNow(reason) = decision {
            self.lock_holding(guard, reason).await;
        }
        Ok(requested.into())
    }

    /// [`DernClient::with_session`] on `clock`, for tests that move time by
    /// hand. Call it inside a Tokio runtime: it spawns the idle task.
    #[must_use]
    pub fn with_session_clock(
        home: String,
        configuration: SessionConfiguration,
        clock: Arc<dyn Clock>,
    ) -> Arc<Self> {
        let session = Arc::new(Session::new(configuration, clock));
        let client = Arc::new(Self::build(home, Some(Arc::clone(&session))));
        tokio::spawn(idle_task(Arc::downgrade(&client), session));
        client
    }

    fn require_session(&self) -> Result<&Arc<Session>> {
        self.session.as_ref().ok_or_else(|| {
            DernError::new("this client has no session policy; make it with with_session")
        })
    }

    /// Runs a lifecycle event through the session machine, locking when it
    /// says so. A client without a session ignores it.
    async fn session_event(
        &self,
        event: impl FnOnce(&mut dern_session::SessionState, Moment) -> Decision,
    ) {
        let Some(session) = &self.session else {
            return;
        };
        let guard = self.unlocked.lock().await;
        if let Decision::LockNow(reason) = session.decide(event) {
            self.lock_holding(guard, reason).await;
        }
    }

    /// Ends the idle task once the client goes away.
    pub(crate) fn close_session(&self) {
        if let Some(session) = &self.session {
            session.close();
        }
    }
}
