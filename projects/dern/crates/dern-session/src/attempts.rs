//! A limit on wrong unlock secrets that survives app restarts.
//!
//! Each wrong passphrase costs one Argon2id derivation and nothing else, so
//! someone holding the device could guess for as long as they liked. After
//! [`FREE_ATTEMPTS`] wrong secrets in a row, each further attempt waits,
//! starting at [`FIRST_DELAY_SECS`] and doubling up to [`MAX_DELAY_SECS`].
//! The count is persisted through an [`AttemptStore`] the facade provides,
//! so closing the app does not reset it, and the right secret clears it.
//! The limiter also keeps the count in memory, so deleting the persisted
//! record does not reset it within a process.
//!
//! The wait is measured on the boot clock, which counts time asleep and
//! which the user cannot set, so moving the wall clock forward does not end
//! it. A reboot or a wall-clock change, seen as a different boot time,
//! starts the whole wait again rather than ending it.

use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::clock::Moment;

/// Wrong secrets in a row before attempts start to wait.
pub const FREE_ATTEMPTS: u32 = 5;
/// The wait after the first wrong secret beyond [`FREE_ATTEMPTS`].
pub const FIRST_DELAY_SECS: u64 = 30;
/// The longest wait between attempts.
pub const MAX_DELAY_SECS: u64 = 60 * 60;

/// The persisted count of wrong secrets. Its serialised form is the one
/// `dern-mobile` has always written to `unlock-attempts.json`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttemptRecord {
    failures: u32,
    last_failure_at: u64,
    /// The boot clock when the current wait started.
    #[serde(default)]
    wait_started_boot: Option<u64>,
    /// The wall-clock boot time when the current wait started, which tells
    /// whether the boot clock still counts from the same boot.
    #[serde(default)]
    booted_at: Option<u64>,
}

impl AttemptRecord {
    /// Wrong secrets in a row so far.
    #[must_use]
    pub fn failures(&self) -> u32 {
        self.failures
    }

    /// Starts the current wait at `now`.
    fn start_wait(&mut self, now: Moment) {
        self.last_failure_at = now.wall;
        self.wait_started_boot = now.boot;
        self.booted_at = now.booted_at();
    }

    /// The boot-clock seconds since the wait started, when `now` is in the
    /// same boot and on a wall clock nobody has moved.
    fn boot_elapsed(&self, now: Moment) -> Option<u64> {
        let started = self.wait_started_boot?;
        let booted_at = self.booted_at?;
        let now_boot = now.boot?;
        let now_booted_at = now.booted_at()?;
        (now_boot >= started
            && booted_at.abs_diff(now_booted_at) <= crate::clock::SAME_BOOT_TOLERANCE_SECS)
            .then(|| now_boot - started)
    }
}

/// Where the limiter persists its count. The facade implements it over a
/// private file; it holds no secret.
pub trait AttemptStore: Send + Sync {
    /// The persisted record, or `None` when there is none or it cannot be
    /// read.
    fn load(&self) -> Option<AttemptRecord>;
    /// Persists `record`. Failures are ignored: the in-memory floor still
    /// holds the count for this process.
    fn save(&self, record: &AttemptRecord);
    /// Removes the persisted record.
    fn clear(&self);
}

/// An [`AttemptStore`] that persists nothing, for tests and for callers that
/// rely on the in-memory floor alone.
#[derive(Debug, Default)]
pub struct MemoryAttemptStore {
    record: Mutex<Option<AttemptRecord>>,
}

impl AttemptStore for MemoryAttemptStore {
    fn load(&self) -> Option<AttemptRecord> {
        *self
            .record
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn save(&self, record: &AttemptRecord) {
        *self
            .record
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(*record);
    }

    fn clear(&self) {
        *self
            .record
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }
}

/// The wrong-secret limiter: the persisted count plus an in-memory floor.
#[derive(Debug)]
pub struct AttemptLimiter<S> {
    store: S,
    /// The highest count this limiter has seen, so deleting the store does
    /// not reset it while the limiter lives.
    floor: Mutex<Option<AttemptRecord>>,
    /// Whether the floor is kept at all.
    keeps_floor: bool,
}

impl<S: AttemptStore> AttemptLimiter<S> {
    /// A limiter over `store`, with an empty in-memory floor. A facade
    /// keeps one for the life of the process, so deleting the store does
    /// not reset the count.
    pub fn new(store: S) -> Self {
        Self {
            store,
            floor: Mutex::new(None),
            keeps_floor: true,
        }
    }

    /// A limiter that trusts `store` alone, for a facade that makes a new
    /// limiter for every attempt and so could not keep a floor anyway. This
    /// is how `dern-mobile` counted before it held one limiter for the
    /// process; it is not weaker than that.
    pub fn without_floor(store: S) -> Self {
        Self {
            store,
            floor: Mutex::new(None),
            keeps_floor: false,
        }
    }

    /// The store this limiter persists to.
    pub fn store(&self) -> &S {
        &self.store
    }

    /// Seconds to wait at `now` before the next attempt, or 0 when one may
    /// run now. Neither moving the wall clock nor rebooting shortens a wait:
    /// both start it again.
    pub fn wait_remaining(&self, now: Moment) -> u64 {
        let mut record = self.read();
        let delay = delay_after(record.failures);
        if delay == 0 {
            return 0;
        }
        if now.boot.is_none() {
            // No boot clock: the wall clock, which can only lengthen a wait
            // when set back.
            if now.wall < record.last_failure_at {
                return delay;
            }
            return record
                .last_failure_at
                .saturating_add(delay)
                .saturating_sub(now.wall);
        }
        if let Some(elapsed) = record.boot_elapsed(now) {
            return delay.saturating_sub(elapsed);
        }
        // A reboot, a moved wall clock or a count from before the boot
        // clock was kept: the wait starts again from now.
        record.start_wait(now);
        self.write(record);
        delay
    }

    /// Counts one more wrong secret, tried at `now`.
    pub fn record_failure(&self, now: Moment) {
        let mut record = self.read();
        record.failures = record.failures.saturating_add(1);
        record.start_wait(now);
        self.write(record);
    }

    /// Clears the count after the right secret.
    pub fn reset(&self) {
        *self.floor_guard() = None;
        self.store.clear();
    }

    /// The persisted record, or the in-memory floor when that has seen more
    /// failures (the persisted record was deleted or rolled back).
    fn read(&self) -> AttemptRecord {
        let stored = self.store.load().unwrap_or_default();
        match *self.floor_guard() {
            Some(floor) if floor.failures > stored.failures => floor,
            _ => stored,
        }
    }

    fn write(&self, record: AttemptRecord) {
        if self.keeps_floor {
            *self.floor_guard() = Some(record);
        }
        self.store.save(&record);
    }

    fn floor_guard(&self) -> std::sync::MutexGuard<'_, Option<AttemptRecord>> {
        self.floor
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// The wait after `failures` wrong secrets in a row.
#[must_use]
pub fn delay_after(failures: u32) -> u64 {
    if failures < FREE_ATTEMPTS {
        return 0;
    }
    let doublings = (failures - FREE_ATTEMPTS).min(16);
    FIRST_DELAY_SECS
        .saturating_mul(1 << doublings)
        .min(MAX_DELAY_SECS)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limiter() -> AttemptLimiter<MemoryAttemptStore> {
        AttemptLimiter::new(MemoryAttemptStore::default())
    }

    #[test]
    fn the_wait_starts_after_the_free_attempts_and_doubles_to_a_cap() {
        for failures in 0..FREE_ATTEMPTS {
            assert_eq!(delay_after(failures), 0);
        }
        assert_eq!(delay_after(FREE_ATTEMPTS), FIRST_DELAY_SECS);
        assert_eq!(delay_after(FREE_ATTEMPTS + 1), FIRST_DELAY_SECS * 2);
        assert_eq!(delay_after(FREE_ATTEMPTS + 2), FIRST_DELAY_SECS * 4);
        assert_eq!(delay_after(u32::MAX), MAX_DELAY_SECS);
    }

    #[test]
    fn the_count_persists_and_the_right_secret_clears_it() {
        let now = 1_700_000_000;
        let at = |wall| Moment { wall, boot: None };
        let attempts = limiter();
        for _ in 0..FREE_ATTEMPTS {
            assert_eq!(attempts.wait_remaining(at(now)), 0);
            attempts.record_failure(at(now));
        }
        // A new limiter over the same persisted record, as after an app
        // restart, reads the same count.
        let reopened = AttemptLimiter::new(MemoryAttemptStore::default());
        reopened.store().save(&attempts.store().load().unwrap());
        assert_eq!(reopened.wait_remaining(at(now)), FIRST_DELAY_SECS);
        assert_eq!(reopened.wait_remaining(at(now + 10)), FIRST_DELAY_SECS - 10);
        assert_eq!(reopened.wait_remaining(at(now + FIRST_DELAY_SECS)), 0);
        // Setting the clock back does not shorten the wait.
        assert_eq!(reopened.wait_remaining(at(now - 1_000)), FIRST_DELAY_SECS);
        reopened.reset();
        assert_eq!(reopened.wait_remaining(at(now)), 0);
        assert!(reopened.store().load().is_none());
    }

    #[test]
    fn moving_the_wall_clock_forward_does_not_end_the_wait() {
        let wall = 1_700_000_000;
        let boot = 5_000;
        let at = |wall, boot| Moment {
            wall,
            boot: Some(boot),
        };
        let attempts = limiter();
        for _ in 0..FREE_ATTEMPTS {
            attempts.record_failure(at(wall, boot));
        }
        // Real time passing counts on the boot clock.
        assert_eq!(
            attempts.wait_remaining(at(wall + 10, boot + 10)),
            FIRST_DELAY_SECS - 10
        );
        // The wall clock set a day forward: the wait starts again, it does
        // not end.
        let day = 24 * 60 * 60;
        assert_eq!(
            attempts.wait_remaining(at(wall + 11 + day, boot + 11)),
            FIRST_DELAY_SECS
        );
        assert_eq!(
            attempts.wait_remaining(at(wall + 21 + day, boot + 21)),
            FIRST_DELAY_SECS - 10
        );
        // A reboot resets the boot clock: the wait starts again too.
        assert_eq!(
            attempts.wait_remaining(at(wall + 2 * day, 30)),
            FIRST_DELAY_SECS
        );
        assert_eq!(
            attempts.wait_remaining(at(wall + 2 * day + FIRST_DELAY_SECS, 30 + FIRST_DELAY_SECS)),
            0
        );
    }

    #[test]
    fn the_in_memory_floor_survives_deleting_the_store() {
        let now = Moment {
            wall: 1_700_000_000,
            boot: Some(5_000),
        };
        let attempts = limiter();
        for _ in 0..=FREE_ATTEMPTS {
            attempts.record_failure(now);
        }
        assert_eq!(attempts.wait_remaining(now), FIRST_DELAY_SECS * 2);
        // Someone with access to the app's files deletes the record.
        attempts.store().clear();
        assert_eq!(attempts.wait_remaining(now), FIRST_DELAY_SECS * 2);
        // The next wrong secret counts on from the floor, and writes the
        // count back.
        attempts.record_failure(now);
        assert_eq!(attempts.wait_remaining(now), FIRST_DELAY_SECS * 4);
        assert_eq!(
            attempts.store().load().map(|r| r.failures()),
            Some(FREE_ATTEMPTS + 2)
        );
    }

    #[test]
    fn without_a_floor_the_store_alone_counts() {
        let now = Moment {
            wall: 1_700_000_000,
            boot: Some(5_000),
        };
        let attempts = AttemptLimiter::without_floor(MemoryAttemptStore::default());
        for _ in 0..FREE_ATTEMPTS {
            attempts.record_failure(now);
        }
        assert_eq!(attempts.wait_remaining(now), FIRST_DELAY_SECS);
        attempts.store().clear();
        assert_eq!(attempts.wait_remaining(now), 0);
    }

    #[test]
    fn a_rolled_back_store_does_not_lower_the_count() {
        let now = Moment {
            wall: 1_700_000_000,
            boot: Some(5_000),
        };
        let attempts = limiter();
        attempts.record_failure(now);
        let early = attempts.store().load().unwrap();
        for _ in 0..FREE_ATTEMPTS {
            attempts.record_failure(now);
        }
        attempts.store().save(&early);
        assert_eq!(attempts.wait_remaining(now), FIRST_DELAY_SECS * 2);
    }

    #[test]
    fn the_record_reads_what_dern_mobile_wrote() {
        let old: AttemptRecord =
            serde_json::from_str(r#"{"failures":6,"last_failure_at":1700000000}"#).unwrap();
        assert_eq!(old.failures(), 6);
        let raw = serde_json::to_string(&old).unwrap();
        assert_eq!(
            raw,
            r#"{"failures":6,"last_failure_at":1700000000,"wait_started_boot":null,"booted_at":null}"#
        );
    }
}
