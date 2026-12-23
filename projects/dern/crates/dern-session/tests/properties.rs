//! Property tests for the session policy, driven by a manual clock.

use dern_session::attempts::{AttemptLimiter, AttemptStore as _, MemoryAttemptStore};
use dern_session::clipboard::{ClipboardRecord, DigestKey, Ownership};
use dern_session::reauth::{ReauthScope, TICKET_TTL_SECS, TicketRefusal, Tickets};
use dern_session::{
    Clock as _, Decision, Generation, LockReason, ManualClock, SessionPolicy, SessionState,
    UnlockOrigin,
};
use proptest::prelude::*;

#[derive(Debug, Clone)]
enum Event {
    Advance(u64),
    WallJump(u64),
    Activity,
    Backgrounded,
    Foregrounded,
    UnlockApp,
    UnlockExtension,
    Poll,
    OsLocked,
    Sleep,
}

fn event() -> impl Strategy<Value = Event> {
    prop_oneof![
        4 => (0u64..400).prop_map(Event::Advance),
        1 => any::<u64>().prop_map(|w| Event::WallJump(w % 4_000_000_000)),
        3 => Just(Event::Activity),
        2 => Just(Event::Backgrounded),
        2 => Just(Event::Foregrounded),
        2 => Just(Event::UnlockApp),
        1 => Just(Event::UnlockExtension),
        2 => Just(Event::Poll),
        1 => Just(Event::OsLocked),
        1 => Just(Event::Sleep),
    ]
}

fn policy() -> impl Strategy<Value = SessionPolicy> {
    (0u64..5_000, 0u64..5_000).prop_map(|(ttl, grace)| SessionPolicy::new(ttl, grace))
}

/// Runs `events` and returns every decision, checking the deadline bounds
/// as it goes.
fn run(policy: SessionPolicy, events: &[Event], with_wall_jumps: bool) -> Vec<Decision> {
    let clock = ManualClock::new();
    let mut state = SessionState::new(policy);
    let ttl = policy.idle_ttl_secs();
    let grace = policy.background_grace_secs();
    // The model: the latest moment the deadline may count from, whether the
    // app is in the background and since when, and whether the session is
    // the main app's.
    let mut latest_anchor: Option<u64> = None;
    let mut background_since: Option<u64> = None;
    let mut app_session = false;
    let mut decisions = Vec::new();
    for event in events {
        let now = clock.now();
        let boot = now.boot.unwrap();
        let decision = match event {
            Event::Advance(seconds) => {
                clock.advance(*seconds);
                continue;
            }
            Event::WallJump(wall) => {
                if with_wall_jumps {
                    clock.set_wall(*wall);
                }
                continue;
            }
            Event::Activity => {
                if state.is_unlocked() && background_since.is_none() && app_session {
                    latest_anchor = Some(boot);
                }
                state.activity(now)
            }
            Event::Backgrounded => {
                background_since.get_or_insert(boot);
                state.backgrounded(now)
            }
            Event::Foregrounded => {
                let sheet_session = state.is_unlocked() && !app_session;
                let decision = state.foregrounded(now);
                background_since = None;
                // The main app takes over a sheet's session only within the
                // background grace counted from the sheet's unlock, so never
                // under the default grace of 0.
                if sheet_session {
                    let unlocked_at = latest_anchor.expect("an unlocked session has an anchor");
                    if boot >= unlocked_at + grace {
                        assert!(
                            matches!(decision, Decision::LockNow(_)),
                            "a sheet's session reached the main app: {decision:?}"
                        );
                    }
                }
                if state.is_unlocked() {
                    app_session = true;
                }
                decision
            }
            Event::UnlockApp => {
                latest_anchor = Some(boot);
                app_session = true;
                state.unlocked(UnlockOrigin::App, now)
            }
            Event::UnlockExtension => {
                if !state.is_unlocked() {
                    latest_anchor = Some(boot);
                    app_session = false;
                }
                state.unlocked(UnlockOrigin::Extension, now)
            }
            Event::Poll => state.poll(now),
            Event::OsLocked => {
                let decision = state.os_locked();
                assert_eq!(decision, Decision::LockNow(LockReason::OsLocked));
                decision
            }
            Event::Sleep => {
                let decision = state.system_sleep();
                assert_eq!(decision, Decision::LockNow(LockReason::Sleep));
                decision
            }
        };
        match decision {
            Decision::Deadline(at) => {
                assert!(state.is_unlocked());
                // Never already passed.
                assert!(at > boot, "deadline {at} at {boot}");
                // Never later than the latest anchor plus the idle timeout.
                let anchor = latest_anchor.expect("an unlocked session has an anchor");
                assert!(at <= anchor + ttl, "deadline {at} past {anchor} + {ttl}");
                // Never later than the background moment plus the grace
                // while the main app's session is in the background. A
                // sheet's session is bounded by the idle timeout from its
                // unlock (above) and cannot reach the main app past the
                // grace (checked on `Foregrounded`).
                if let Some(since) = background_since
                    && app_session
                {
                    assert!(at <= since + grace, "deadline {at} past {since} + {grace}");
                }
                assert_eq!(state.next_wake(), Some(at));
                assert!(state.idle_remaining_secs(now).unwrap() <= ttl);
            }
            Decision::LockNow(_) | Decision::Locked => {
                assert!(!state.is_unlocked());
                assert_eq!(state.next_wake(), None);
                latest_anchor = None;
            }
        }
        decisions.push(decision);
    }
    decisions
}

proptest! {
    #[test]
    fn deadlines_stay_within_the_policy(
        policy in policy(),
        events in proptest::collection::vec(event(), 0..80),
    ) {
        run(policy, &events, true);
    }

    #[test]
    fn a_wall_clock_change_never_changes_a_decision(
        policy in policy(),
        events in proptest::collection::vec(event(), 0..80),
    ) {
        prop_assert_eq!(run(policy, &events, true), run(policy, &events, false));
    }

    #[test]
    fn os_lock_and_sleep_lock_under_every_policy(policy in policy(), wait in 0u64..4_000) {
        let clock = ManualClock::new();
        let mut state = SessionState::new(policy);
        state.unlocked(UnlockOrigin::App, clock.now());
        clock.advance(wait);
        prop_assert_eq!(state.os_locked(), Decision::LockNow(LockReason::OsLocked));
        state.unlocked(UnlockOrigin::App, clock.now());
        prop_assert_eq!(state.system_sleep(), Decision::LockNow(LockReason::Sleep));
        prop_assert!(!state.is_unlocked());
    }

    #[test]
    fn the_generation_refuses_any_result_started_before_a_lock(
        steps in proptest::collection::vec(any::<bool>(), 1..40),
    ) {
        // `true` starts work, `false` locks; every piece of work is checked
        // at the end.
        let generation = Generation::new();
        let mut work = Vec::new();
        let mut locks_after = Vec::new();
        for step in &steps {
            if *step {
                work.push(generation.start());
                locks_after.push(false);
            } else {
                generation.bump();
                locks_after.fill(true);
            }
        }
        for (guard, locked) in work.into_iter().zip(locks_after) {
            prop_assert_eq!(generation.check(guard, ()).is_ok(), !locked);
        }
    }

    #[test]
    fn a_ticket_is_redeemed_at_most_once_and_only_as_issued(
        wait in 0u64..120,
        lock in any::<bool>(),
        scope_index in 0usize..ReauthScope::ALL.len(),
        same_did in any::<bool>(),
    ) {
        let (mut tickets, generation, clock) =
            (Tickets::new(), Generation::new(), ManualClock::new());
        let challenge = tickets.begin(&generation, ReauthScope::Export, "did:plc:a", [1; 32], clock.now());
        let ticket = tickets
            .complete(&generation, &challenge.nonce(), ReauthScope::Export, "did:plc:a", [2; 32], clock.now())
            .unwrap();
        clock.advance(wait);
        if lock {
            generation.bump();
        }
        let scope = ReauthScope::ALL[scope_index];
        let did = if same_did { "did:plc:a" } else { "did:plc:b" };
        let first = tickets.redeem(&generation, ticket, scope, did, clock.now());
        let valid = !lock && scope == ReauthScope::Export && same_did && wait < TICKET_TTL_SECS;
        prop_assert_eq!(first.is_ok(), valid);
        prop_assert_eq!(
            tickets.redeem(&generation, ticket, ReauthScope::Export, "did:plc:a", clock.now()),
            Err(TicketRefusal::Unknown)
        );
    }

    #[test]
    fn the_clipboard_wipe_spares_a_replaced_clip_and_clears_an_unknown_one(
        wait in 0u64..120,
        current in proptest::option::of(proptest::collection::vec(any::<u8>(), 0..16)),
    ) {
        let key = DigestKey::from_random_bytes([5; 32]);
        let clock = ManualClock::new();
        let record = ClipboardRecord::new(&key, b"copied secret", None, clock.now());
        clock.advance(wait);
        let ownership = record.ownership_of(&key, current.as_deref());
        let expected_ownership = match &current {
            None => Ownership::Unknown,
            Some(value) if value == b"copied secret" => Ownership::Owned,
            Some(_) => Ownership::NotOwned,
        };
        prop_assert_eq!(ownership, expected_ownership);
        prop_assert_eq!(
            record.should_clear(ownership, clock.now()),
            wait >= 30 && ownership != Ownership::NotOwned
        );
    }

    #[test]
    fn the_attempt_floor_survives_deleting_the_store(failures in 0u32..20) {
        let clock = ManualClock::new();
        let limiter = AttemptLimiter::new(MemoryAttemptStore::default());
        for _ in 0..failures {
            limiter.record_failure(clock.now());
        }
        let before = limiter.wait_remaining(clock.now());
        limiter.store().clear();
        prop_assert_eq!(limiter.wait_remaining(clock.now()), before);
    }
}
