//! The session policy and the state machine that turns app events into lock
//! deadlines.
//!
//! The defaults are the owner's: an idle lock after [`DEFAULT_IDLE_TTL_SECS`],
//! adjustable within [`MIN_IDLE_TTL_SECS`] to [`MAX_IDLE_TTL_SECS`], and a
//! lock as soon as the app is backgrounded unless the user opts in to keeping
//! it unlocked briefly in the background, never for longer than the idle
//! timeout. Locking on screen-off, OS lock, protected data going away and
//! system sleep is always on: it is not a policy field, so no setting and no
//! bug can turn it off.
//!
//! Deadlines live in memory only and are measured on the boot clock, so a
//! wall-clock change never moves them and a new process always starts
//! locked. Without a boot clock the machine fails closed: it locks.

use serde::{Deserialize, Serialize};

use crate::clock::Moment;
use crate::reason::LockReason;

/// The idle timeout a new policy has, in seconds.
pub const DEFAULT_IDLE_TTL_SECS: u64 = 300;
/// The shortest idle timeout a user can choose, in seconds.
pub const MIN_IDLE_TTL_SECS: u64 = 30;
/// The longest idle timeout a user can choose, in seconds.
pub const MAX_IDLE_TTL_SECS: u64 = 60 * 60;
/// The background grace a new policy has: none, the app locks as soon as it
/// is backgrounded.
pub const DEFAULT_BACKGROUND_GRACE_SECS: u64 = 0;

/// How long a session may stay unlocked without use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "PolicyFields")]
pub struct SessionPolicy {
    idle_ttl_secs: u64,
    background_grace_secs: u64,
}

/// The serialised form, clamped on the way in so a tampered or older value
/// can never loosen the policy past its limits.
#[derive(Deserialize)]
struct PolicyFields {
    #[serde(default = "default_idle_ttl")]
    idle_ttl_secs: u64,
    #[serde(default)]
    background_grace_secs: u64,
}

fn default_idle_ttl() -> u64 {
    DEFAULT_IDLE_TTL_SECS
}

impl From<PolicyFields> for SessionPolicy {
    fn from(fields: PolicyFields) -> Self {
        Self::new(fields.idle_ttl_secs, fields.background_grace_secs)
    }
}

impl Default for SessionPolicy {
    fn default() -> Self {
        Self::new(DEFAULT_IDLE_TTL_SECS, DEFAULT_BACKGROUND_GRACE_SECS)
    }
}

impl SessionPolicy {
    /// A policy with an idle timeout of `idle_ttl_secs`, clamped to
    /// [`MIN_IDLE_TTL_SECS`]..=[`MAX_IDLE_TTL_SECS`], and a background grace
    /// of `background_grace_secs`, clamped to at most the idle timeout.
    #[must_use]
    pub fn new(idle_ttl_secs: u64, background_grace_secs: u64) -> Self {
        let idle_ttl_secs = idle_ttl_secs.clamp(MIN_IDLE_TTL_SECS, MAX_IDLE_TTL_SECS);
        Self {
            idle_ttl_secs,
            background_grace_secs: background_grace_secs.min(idle_ttl_secs),
        }
    }

    /// The explicit opt-in: stay unlocked in the background for up to the
    /// idle timeout.
    #[must_use]
    pub fn keeping_unlocked_in_background(idle_ttl_secs: u64) -> Self {
        Self::new(idle_ttl_secs, u64::MAX)
    }

    /// The idle timeout, in seconds.
    #[must_use]
    pub fn idle_ttl_secs(self) -> u64 {
        self.idle_ttl_secs
    }

    /// How long the app may stay unlocked once backgrounded, in seconds.
    #[must_use]
    pub fn background_grace_secs(self) -> u64 {
        self.background_grace_secs
    }

    /// Whether the app locks as soon as it is backgrounded.
    #[must_use]
    pub fn lock_on_background(self) -> bool {
        self.background_grace_secs == 0
    }

    /// Whether `self` keeps a session unlocked longer than `other` in any
    /// situation. Loosening needs fresh re-authentication; tightening never
    /// does.
    #[must_use]
    pub fn is_looser_than(self, other: Self) -> bool {
        self.idle_ttl_secs > other.idle_ttl_secs
            || self.background_grace_secs > other.background_grace_secs
    }
}

/// Where an unlock came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum UnlockOrigin {
    /// The main app.
    App,
    /// An autofill sheet, a credential sheet, process-text or the iOS
    /// extension. It never extends the main app's deadline, and activity
    /// does not count. The session lasts at most the idle timeout from the
    /// unlock, so a fill can finish whatever the background grace. The main
    /// app takes it over on coming to the foreground only as if the app had
    /// gone to the background at that unlock: within the background grace,
    /// so never under the default grace of 0.
    Extension,
}

/// What the client must do after an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// No session is unlocked.
    Locked,
    /// The session stays unlocked until this boot-clock second at the
    /// latest; the client schedules a wake for it.
    Deadline(u64),
    /// Lock now, for this reason.
    LockNow(LockReason),
}

#[derive(Debug, Clone, Copy)]
struct Unlocked {
    origin: UnlockOrigin,
    /// The boot-clock second the deadline counts from: the last activity in
    /// the main app, or the unlock itself.
    last_activity: u64,
}

/// The session state machine. It holds no secret and nothing in it is
/// persisted.
#[derive(Debug, Clone)]
pub struct SessionState {
    policy: SessionPolicy,
    unlocked: Option<Unlocked>,
    /// The boot-clock second the app went to the background, while it is
    /// there.
    background_since: Option<u64>,
    /// The latest boot-clock reading seen, to notice a clock that goes
    /// backwards.
    last_seen: Option<u64>,
}

impl SessionState {
    /// A locked session, with the app in the foreground.
    #[must_use]
    pub fn new(policy: SessionPolicy) -> Self {
        Self {
            policy,
            unlocked: None,
            background_since: None,
            last_seen: None,
        }
    }

    /// The policy in force.
    #[must_use]
    pub fn policy(&self) -> SessionPolicy {
        self.policy
    }

    /// Whether a session is unlocked, as of the last event.
    #[must_use]
    pub fn is_unlocked(&self) -> bool {
        self.unlocked.is_some()
    }

    /// Whether the app is in the background, as of the last event.
    #[must_use]
    pub fn is_backgrounded(&self) -> bool {
        self.background_since.is_some()
    }

    /// The boot-clock second the session locks at, if one is unlocked. The
    /// client schedules a wake for it, because a frozen process runs no
    /// timer.
    #[must_use]
    pub fn next_wake(&self) -> Option<u64> {
        self.deadline().map(|(at, _)| at)
    }

    /// Seconds left before the idle or background lock, if a session is
    /// unlocked.
    #[must_use]
    pub fn idle_remaining_secs(&self, now: Moment) -> Option<u64> {
        let (at, _) = self.deadline()?;
        Some(at.saturating_sub(now.boot?))
    }

    /// The facade unlocked a session from `origin`. The facade polls before
    /// it unlocks, so a session whose deadline passed unnoticed locks (and
    /// runs the lock fan-out) rather than being silently replaced.
    pub fn unlocked(&mut self, origin: UnlockOrigin, now: Moment) -> Decision {
        let Some(boot) = self.observe(now) else {
            return self.lock_now(LockReason::Idle);
        };
        match (self.unlocked, origin) {
            // A sheet unlocking an unlocked session never extends it.
            (Some(_), UnlockOrigin::Extension) => {}
            // Unlocking in the main app is activity in the main app.
            (Some(_), UnlockOrigin::App) => {
                if let Some(decision) = self.expired(boot) {
                    return decision;
                }
                self.unlocked = Some(Unlocked {
                    origin: UnlockOrigin::App,
                    last_activity: boot,
                });
            }
            (None, origin) => {
                self.unlocked = Some(Unlocked {
                    origin,
                    last_activity: boot,
                });
            }
        }
        self.evaluate(boot)
    }

    /// The user did something in the main app. Activity in the background,
    /// or in a session a sheet unlocked before the app came to the
    /// foreground, does not count.
    pub fn activity(&mut self, now: Moment) -> Decision {
        let Some(boot) = self.observe(now) else {
            return self.lock_now(LockReason::Idle);
        };
        if let Some(decision) = self.expired(boot) {
            return decision;
        }
        if self.background_since.is_none()
            && let Some(session) = &mut self.unlocked
            && session.origin == UnlockOrigin::App
        {
            session.last_activity = session.last_activity.max(boot);
        }
        self.evaluate(boot)
    }

    /// The main app went to the background.
    pub fn backgrounded(&mut self, now: Moment) -> Decision {
        let Some(boot) = self.observe(now) else {
            // The app is in the background whatever the clock says.
            self.background_since
                .get_or_insert(self.last_seen.unwrap_or_default());
            return self.lock_now(LockReason::Idle);
        };
        // A deadline that passed before the app went counts as passed.
        let expired = self.expired(boot);
        // A second notification never moves the moment it went.
        self.background_since.get_or_insert(boot);
        expired.unwrap_or_else(|| self.evaluate(boot))
    }

    /// The main app came to the foreground. A deadline that passed in the
    /// background locks first; coming back never extends it. A session a
    /// sheet unlocked locks unless the background grace, counted from that
    /// unlock, still covers it: with the default grace of 0 the main app
    /// never shows the vault without its own unlock.
    pub fn foregrounded(&mut self, now: Moment) -> Decision {
        let Some(boot) = self.observe(now) else {
            self.background_since = None;
            return self.lock_now(LockReason::Idle);
        };
        // The app is in the foreground even when the session locks now, so
        // the next unlock is not treated as one in the background.
        let expired = self.expired(boot);
        self.background_since = None;
        if let Some(decision) = expired {
            return decision;
        }
        if let Some(session) = &mut self.unlocked
            && session.origin == UnlockOrigin::Extension
        {
            // An extension session's anchor is its unlock: activity never
            // moves it.
            let grace_ends = session
                .last_activity
                .saturating_add(self.policy.background_grace_secs);
            if boot >= grace_ends {
                return self.lock_now(LockReason::Background);
            }
            // From now on the main app's activity counts, but the deadline
            // still runs from the sheet's unlock.
            session.origin = UnlockOrigin::App;
        }
        self.evaluate(boot)
    }

    /// The screen turned off, the OS session locked or protected data went
    /// away. Always locks, whatever the policy.
    pub fn os_locked(&mut self) -> Decision {
        self.lock_now(LockReason::OsLocked)
    }

    /// The system is about to sleep. Always locks, whatever the policy.
    pub fn system_sleep(&mut self) -> Decision {
        self.lock_now(LockReason::Sleep)
    }

    /// The app is quitting. Always locks.
    pub fn quit(&mut self) -> Decision {
        self.lock_now(LockReason::Quit)
    }

    /// The facade locked for its own reason (an explicit lock, a reset).
    pub fn locked(&mut self) {
        self.unlocked = None;
    }

    /// Checks the deadline at `now`: the timer's and every call's lazy
    /// check.
    pub fn poll(&mut self, now: Moment) -> Decision {
        let Some(boot) = self.observe(now) else {
            return if self.unlocked.is_some() {
                self.lock_now(LockReason::Idle)
            } else {
                Decision::Locked
            };
        };
        self.evaluate(boot)
    }

    /// Replaces the policy and checks the deadline under it. The caller
    /// requires re-authentication first when
    /// [`SessionPolicy::is_looser_than`] the current one.
    pub fn set_policy(&mut self, policy: SessionPolicy, now: Moment) -> Decision {
        self.policy = policy;
        self.poll(now)
    }

    /// The boot-clock reading of `now`, or `None` when there is none or it
    /// went backwards; either way the session must lock.
    fn observe(&mut self, now: Moment) -> Option<u64> {
        let boot = now.boot?;
        if self.last_seen.is_some_and(|seen| boot < seen) {
            return None;
        }
        self.last_seen = Some(boot);
        Some(boot)
    }

    fn lock_now(&mut self, reason: LockReason) -> Decision {
        self.unlocked = None;
        Decision::LockNow(reason)
    }

    /// The deadline of the unlocked session and the lock reason it carries.
    fn deadline(&self) -> Option<(u64, LockReason)> {
        let session = self.unlocked?;
        let idle = session
            .last_activity
            .saturating_add(self.policy.idle_ttl_secs);
        match (session.origin, self.background_since) {
            (UnlockOrigin::App, Some(since)) => {
                let background = since.saturating_add(self.policy.background_grace_secs);
                Some(if background <= idle {
                    (background, LockReason::Background)
                } else {
                    (idle, LockReason::Idle)
                })
            }
            _ => Some((idle, LockReason::Idle)),
        }
    }

    /// Locks when the deadline has passed at `boot`.
    fn expired(&mut self, boot: u64) -> Option<Decision> {
        let (at, reason) = self.deadline()?;
        (boot >= at).then(|| self.lock_now(reason))
    }

    fn evaluate(&mut self, boot: u64) -> Decision {
        if let Some(decision) = self.expired(boot) {
            return decision;
        }
        match self.deadline() {
            Some((at, _)) => Decision::Deadline(at),
            None => Decision::Locked,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::{Clock as _, ManualClock};

    fn unlocked_app(policy: SessionPolicy, clock: &ManualClock) -> SessionState {
        let mut state = SessionState::new(policy);
        assert!(matches!(
            state.unlocked(UnlockOrigin::App, clock.now()),
            Decision::Deadline(_)
        ));
        state
    }

    #[test]
    fn defaults_are_the_owner_decisions() {
        let policy = SessionPolicy::default();
        assert_eq!(policy.idle_ttl_secs(), 300);
        assert_eq!(policy.background_grace_secs(), 0);
        assert!(policy.lock_on_background());
    }

    #[test]
    fn the_policy_is_clamped() {
        assert_eq!(SessionPolicy::new(1, 0).idle_ttl_secs(), MIN_IDLE_TTL_SECS);
        assert_eq!(
            SessionPolicy::new(u64::MAX, 0).idle_ttl_secs(),
            MAX_IDLE_TTL_SECS
        );
        assert_eq!(SessionPolicy::new(300, 900).background_grace_secs(), 300);
        assert_eq!(
            SessionPolicy::keeping_unlocked_in_background(600).background_grace_secs(),
            600
        );
        let tampered: SessionPolicy =
            serde_json::from_str(r#"{"idle_ttl_secs":999999,"background_grace_secs":999999}"#)
                .unwrap();
        assert_eq!(tampered.idle_ttl_secs(), MAX_IDLE_TTL_SECS);
        assert_eq!(tampered.background_grace_secs(), MAX_IDLE_TTL_SECS);
        let empty: SessionPolicy = serde_json::from_str("{}").unwrap();
        assert_eq!(empty, SessionPolicy::default());
    }

    #[test]
    fn looser_means_any_longer_window() {
        let base = SessionPolicy::default();
        assert!(SessionPolicy::new(600, 0).is_looser_than(base));
        assert!(SessionPolicy::new(300, 60).is_looser_than(base));
        assert!(!SessionPolicy::new(60, 0).is_looser_than(base));
        assert!(!base.is_looser_than(base));
    }

    #[test]
    fn idle_expiry_locks_and_activity_extends() {
        let clock = ManualClock::new();
        let mut state = unlocked_app(SessionPolicy::default(), &clock);
        clock.advance(200);
        assert!(matches!(state.activity(clock.now()), Decision::Deadline(_)));
        clock.advance(299);
        assert!(matches!(state.poll(clock.now()), Decision::Deadline(_)));
        assert_eq!(state.idle_remaining_secs(clock.now()), Some(1));
        clock.advance(1);
        assert_eq!(state.poll(clock.now()), Decision::LockNow(LockReason::Idle));
        assert!(!state.is_unlocked());
        assert_eq!(state.poll(clock.now()), Decision::Locked);
        assert_eq!(state.next_wake(), None);
    }

    #[test]
    fn backgrounding_locks_at_once_by_default() {
        let clock = ManualClock::new();
        let mut state = unlocked_app(SessionPolicy::default(), &clock);
        assert_eq!(
            state.backgrounded(clock.now()),
            Decision::LockNow(LockReason::Background)
        );
    }

    #[test]
    fn the_background_opt_in_keeps_at_most_the_idle_timeout() {
        let clock = ManualClock::new();
        let mut state = unlocked_app(SessionPolicy::keeping_unlocked_in_background(300), &clock);
        clock.advance(100);
        assert_eq!(
            state.backgrounded(clock.now()),
            Decision::Deadline(ManualClock::START_BOOT + 300)
        );
        // Activity in the background does not count.
        clock.advance(100);
        state.activity(clock.now());
        assert_eq!(state.next_wake(), Some(ManualClock::START_BOOT + 300));
        clock.advance(100);
        assert_eq!(
            state.foregrounded(clock.now()),
            Decision::LockNow(LockReason::Idle)
        );
    }

    #[test]
    fn coming_back_after_a_background_lock_is_in_the_foreground() {
        let clock = ManualClock::new();
        let mut state = unlocked_app(SessionPolicy::keeping_unlocked_in_background(60), &clock);
        state.backgrounded(clock.now());
        clock.advance(120);
        assert_eq!(
            state.foregrounded(clock.now()),
            Decision::LockNow(LockReason::Background)
        );
        assert!(!state.is_backgrounded());
        assert!(matches!(
            state.unlocked(UnlockOrigin::App, clock.now()),
            Decision::Deadline(_)
        ));
    }

    #[test]
    fn going_to_the_background_after_the_deadline_still_counts_as_backgrounded() {
        let clock = ManualClock::new();
        let mut state = unlocked_app(SessionPolicy::default(), &clock);
        clock.advance(400);
        assert_eq!(
            state.backgrounded(clock.now()),
            Decision::LockNow(LockReason::Idle)
        );
        assert!(state.is_backgrounded());
    }

    #[test]
    fn os_lock_sleep_and_quit_always_lock() {
        for policy in [
            SessionPolicy::default(),
            SessionPolicy::keeping_unlocked_in_background(MAX_IDLE_TTL_SECS),
        ] {
            let clock = ManualClock::new();
            let mut state = unlocked_app(policy, &clock);
            assert_eq!(state.os_locked(), Decision::LockNow(LockReason::OsLocked));
            let mut state = unlocked_app(policy, &clock);
            assert_eq!(state.system_sleep(), Decision::LockNow(LockReason::Sleep));
            let mut state = unlocked_app(policy, &clock);
            assert_eq!(state.quit(), Decision::LockNow(LockReason::Quit));
            assert!(!state.is_unlocked());
        }
    }

    #[test]
    fn an_extension_unlock_never_extends_the_app_deadline() {
        let clock = ManualClock::new();
        let mut state = unlocked_app(SessionPolicy::default(), &clock);
        let deadline = state.next_wake().unwrap();
        clock.advance(100);
        state.unlocked(UnlockOrigin::Extension, clock.now());
        assert_eq!(state.next_wake(), Some(deadline));
    }

    #[test]
    fn an_extension_session_never_reaches_the_main_app_by_default() {
        let clock = ManualClock::new();
        let mut state = SessionState::new(SessionPolicy::default());
        state.backgrounded(clock.now());
        // The sheet's session holds for the fill, whatever the grace.
        assert_eq!(
            state.unlocked(UnlockOrigin::Extension, clock.now()),
            Decision::Deadline(ManualClock::START_BOOT + 300)
        );
        clock.advance(5);
        assert_eq!(
            state.foregrounded(clock.now()),
            Decision::LockNow(LockReason::Background)
        );
        assert!(!state.is_unlocked());
        assert!(!state.is_backgrounded());
        // A process the autofill service started never saw the app go to
        // the background; the main app still needs its own unlock.
        let mut state = SessionState::new(SessionPolicy::default());
        state.unlocked(UnlockOrigin::Extension, clock.now());
        assert_eq!(
            state.foregrounded(clock.now()),
            Decision::LockNow(LockReason::Background)
        );
    }

    #[test]
    fn the_background_opt_in_lets_the_app_take_over_a_recent_extension_session() {
        let clock = ManualClock::new();
        let policy = SessionPolicy::new(300, 60);
        let mut state = SessionState::new(policy);
        state.backgrounded(clock.now());
        state.unlocked(UnlockOrigin::Extension, clock.now());
        clock.advance(60);
        assert_eq!(
            state.foregrounded(clock.now()),
            Decision::LockNow(LockReason::Background)
        );
        let mut state = SessionState::new(policy);
        state.backgrounded(clock.now());
        state.unlocked(UnlockOrigin::Extension, clock.now());
        clock.advance(59);
        assert!(matches!(
            state.foregrounded(clock.now()),
            Decision::Deadline(_)
        ));
    }

    #[test]
    fn an_extension_session_ignores_activity_until_the_app_is_foregrounded() {
        let clock = ManualClock::new();
        let mut state = SessionState::new(SessionPolicy::keeping_unlocked_in_background(300));
        state.backgrounded(clock.now());
        let Decision::Deadline(deadline) = state.unlocked(UnlockOrigin::Extension, clock.now())
        else {
            panic!("an extension unlock must hold for the fill");
        };
        assert_eq!(deadline, ManualClock::START_BOOT + 300);
        clock.advance(100);
        state.activity(clock.now());
        assert_eq!(state.next_wake(), Some(deadline));
        // Coming to the foreground keeps the deadline; later activity in
        // the main app counts.
        state.foregrounded(clock.now());
        assert_eq!(state.next_wake(), Some(deadline));
        clock.advance(10);
        state.activity(clock.now());
        assert_eq!(state.next_wake(), Some(ManualClock::START_BOOT + 410));
    }

    #[test]
    fn a_wall_clock_change_never_moves_the_deadline() {
        let clock = ManualClock::new();
        let mut state = unlocked_app(SessionPolicy::default(), &clock);
        let deadline = state.next_wake();
        clock.set_wall(0);
        assert_eq!(
            state.poll(clock.now()),
            Decision::Deadline(deadline.unwrap())
        );
        clock.set_wall(u64::MAX / 2);
        assert_eq!(
            state.poll(clock.now()),
            Decision::Deadline(deadline.unwrap())
        );
    }

    #[test]
    fn sleep_counts_towards_the_deadline() {
        let clock = ManualClock::new();
        let mut state = unlocked_app(SessionPolicy::default(), &clock);
        clock.sleep(301);
        assert_eq!(
            state.foregrounded(clock.now()),
            Decision::LockNow(LockReason::Idle)
        );
    }

    #[test]
    fn no_boot_clock_or_a_clock_going_backwards_fails_closed() {
        let mut state = SessionState::new(SessionPolicy::default());
        let no_boot = Moment {
            wall: 1,
            boot: None,
        };
        assert_eq!(
            state.unlocked(UnlockOrigin::App, no_boot),
            Decision::LockNow(LockReason::Idle)
        );
        let clock = ManualClock::new();
        let mut state = unlocked_app(SessionPolicy::default(), &clock);
        let earlier = Moment {
            wall: clock.now().wall,
            boot: Some(ManualClock::START_BOOT - 1),
        };
        assert_eq!(state.poll(earlier), Decision::LockNow(LockReason::Idle));
    }

    #[test]
    fn tightening_the_policy_can_lock_at_once() {
        let clock = ManualClock::new();
        let mut state = unlocked_app(SessionPolicy::new(600, 0), &clock);
        clock.advance(120);
        assert_eq!(
            state.set_policy(SessionPolicy::new(60, 0), clock.now()),
            Decision::LockNow(LockReason::Idle)
        );
    }
}
