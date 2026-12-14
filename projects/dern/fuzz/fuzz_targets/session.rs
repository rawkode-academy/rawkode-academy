//! The session policy under arbitrary app events and clock moves, and the
//! website-icon host rule under arbitrary URLs.
//!
//! Exercises `dern_session::SessionState` (every input, with wall-clock
//! jumps, sleeps and reboots of the manual clock) and checks that no
//! deadline is ever already passed or later than the policy allows, that
//! the OS-lock and sleep inputs always lock, and that `icon_host` only ever
//! returns a public-looking host name.
#![no_main]

use dern_session::icons::icon_host;
use dern_session::{
    Clock as _, Decision, LockReason, ManualClock, SessionPolicy, SessionState, UnlockOrigin,
};
use libfuzzer_sys::fuzz_target;

fn check_icon_host(data: &[u8]) {
    let text = String::from_utf8_lossy(data);
    let bindings: Vec<&str> = text.split('\n').collect();
    let Some(host) = icon_host(bindings.iter().copied()) else {
        return;
    };
    let host = host.as_str();
    assert!(
        host.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-'),
        "{host}"
    );
    let labels: Vec<&str> = host.split('.').collect();
    assert!(labels.len() >= 2 && labels.iter().all(|l| !l.is_empty()), "{host}");
    let top_level = labels[labels.len() - 1];
    assert!(top_level.len() >= 2 && !top_level.bytes().all(|b| b.is_ascii_digit()), "{host}");
    assert!(
        !["localhost", "local", "internal", "lan", "home", "arpa", "onion"].contains(&top_level),
        "{host}"
    );
    assert!(host.parse::<std::net::IpAddr>().is_err(), "{host}");
}

fn check_session(data: &[u8]) {
    let Some((&ttl, rest)) = data.split_first() else {
        return;
    };
    let Some((&grace, events)) = rest.split_first() else {
        return;
    };
    let policy = SessionPolicy::new(u64::from(ttl) * 15, u64::from(grace) * 15);
    let clock = ManualClock::new();
    let mut state = SessionState::new(policy);
    for pair in events.chunks(2) {
        let (kind, amount) = (pair[0], pair.get(1).copied().unwrap_or_default());
        let now = clock.now();
        let decision = match kind % 12 {
            0 => {
                clock.advance(u64::from(amount));
                continue;
            }
            1 => {
                clock.set_wall(u64::from(amount) << 24);
                continue;
            }
            2 => {
                clock.reboot(u64::from(amount), u64::from(amount));
                continue;
            }
            3 => state.activity(now),
            4 => state.backgrounded(now),
            5 => state.foregrounded(now),
            6 => state.unlocked(UnlockOrigin::App, now),
            7 => state.unlocked(UnlockOrigin::Extension, now),
            8 => state.poll(now),
            9 => {
                let decision = state.os_locked();
                assert_eq!(decision, Decision::LockNow(LockReason::OsLocked));
                decision
            }
            10 => {
                let decision = state.system_sleep();
                assert_eq!(decision, Decision::LockNow(LockReason::Sleep));
                decision
            }
            _ => state.set_policy(
                SessionPolicy::new(u64::from(amount) * 15, u64::from(amount) * 7),
                now,
            ),
        };
        match decision {
            Decision::Deadline(at) => {
                let boot = now.boot.expect("the manual clock has a boot clock");
                assert!(state.is_unlocked());
                assert!(at > boot, "deadline {at} already passed at {boot}");
                assert!(
                    at - boot <= state.policy().idle_ttl_secs(),
                    "deadline {at} more than the idle timeout after {boot}"
                );
                assert_eq!(state.next_wake(), Some(at));
            }
            Decision::LockNow(_) | Decision::Locked => {
                assert!(!state.is_unlocked());
                assert_eq!(state.next_wake(), None);
            }
        }
    }
}

fuzz_target!(|data: &[u8]| {
    let Some((&selector, rest)) = data.split_first() else {
        return;
    };
    if selector % 2 == 0 {
        check_session(rest);
    } else {
        check_icon_host(rest);
    }
});
