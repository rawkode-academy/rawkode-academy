//! A limit on wrong unlock secrets that survives app restarts.
//!
//! Each wrong passphrase or device key costs one Argon2id derivation and
//! nothing else, so someone holding the phone could guess for as long as
//! they liked. After [`FREE_ATTEMPTS`] wrong secrets in a row, each further
//! attempt waits, starting at [`FIRST_DELAY_SECS`] and doubling up to
//! [`MAX_DELAY_SECS`]. The count lives in the app's private directory, so
//! closing the app does not reset it, and the right secret clears it.
//!
//! The wait is measured on the boot clock, which counts time asleep and
//! which the user cannot set, so moving the wall clock forward does not end
//! it. A reboot or a wall-clock change, seen as a different boot time,
//! starts the whole wait again rather than ending it.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Wrong secrets in a row before attempts start to wait.
pub(crate) const FREE_ATTEMPTS: u32 = 5;
/// The wait after the first wrong secret beyond [`FREE_ATTEMPTS`].
pub(crate) const FIRST_DELAY_SECS: u64 = 30;
/// The longest wait between attempts.
pub(crate) const MAX_DELAY_SECS: u64 = 60 * 60;

const FILE_NAME: &str = "unlock-attempts.json";

/// How far apart two readings of the boot time may be and still be the same
/// boot: allows for rounding and small clock corrections.
const SAME_BOOT_TOLERANCE_SECS: u64 = 60;

/// A moment, on the wall clock and on the boot clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Moment {
    /// Unix time in seconds, which the user can set.
    pub(crate) wall: u64,
    /// Seconds since boot, counting time asleep, when the platform has a
    /// clock for it.
    pub(crate) boot: Option<u64>,
}

impl Moment {
    /// Now, on both clocks.
    pub(crate) fn now(wall: u64) -> Self {
        Self {
            wall,
            boot: boot_seconds(),
        }
    }

    /// The wall-clock time the device booted, by this moment's clocks.
    fn booted_at(self) -> Option<u64> {
        self.boot.map(|boot| self.wall.saturating_sub(boot))
    }
}

/// Seconds since boot, counting time asleep. Android and Linux have
/// `CLOCK_BOOTTIME`; on Apple platforms `CLOCK_MONOTONIC` keeps counting
/// while asleep.
fn boot_seconds() -> Option<u64> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let clock = rustix::time::ClockId::Boottime;
    #[cfg(target_vendor = "apple")]
    let clock = rustix::time::ClockId::Monotonic;
    #[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
    {
        u64::try_from(rustix::time::clock_gettime(clock).tv_sec).ok()
    }
    #[cfg(not(any(target_os = "linux", target_os = "android", target_vendor = "apple")))]
    {
        None
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Record {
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

impl Record {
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
        (now_boot >= started && booted_at.abs_diff(now_booted_at) <= SAME_BOOT_TOLERANCE_SECS)
            .then(|| now_boot - started)
    }
}

/// The persisted count of wrong unlock secrets for one app install.
pub(crate) struct UnlockAttempts {
    path: PathBuf,
}

impl UnlockAttempts {
    /// The count kept in `home`, the app's private directory.
    pub(crate) fn new(home: &Path) -> Self {
        Self {
            path: home.join(FILE_NAME),
        }
    }

    /// Seconds to wait at `now` before the next attempt, or 0 when one may
    /// run now. Neither moving the wall clock nor rebooting shortens a wait:
    /// both start it again.
    pub(crate) fn wait_remaining(&self, now: Moment) -> u64 {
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
    pub(crate) fn record_failure(&self, now: Moment) {
        let mut record = self.read();
        record.failures = record.failures.saturating_add(1);
        record.start_wait(now);
        self.write(record);
    }

    /// Clears the count after the right secret.
    pub(crate) fn reset(&self) {
        let _ = std::fs::remove_file(&self.path);
    }

    fn read(&self) -> Record {
        std::fs::read(&self.path)
            .ok()
            .and_then(|raw| serde_json::from_slice(&raw).ok())
            .unwrap_or_default()
    }

    fn write(&self, record: Record) {
        let Ok(raw) = serde_json::to_vec(&record) else {
            return;
        };
        let staged = self.path.with_extension("json.tmp");
        if write_private(&staged, &raw).is_ok() {
            let _ = std::fs::rename(&staged, &self.path);
        }
    }
}

/// The wait after `failures` wrong secrets in a row.
pub(crate) fn delay_after(failures: u32) -> u64 {
    if failures < FREE_ATTEMPTS {
        return 0;
    }
    let doublings = (failures - FREE_ATTEMPTS).min(16);
    FIRST_DELAY_SECS
        .saturating_mul(1 << doublings)
        .min(MAX_DELAY_SECS)
}

#[cfg(unix)]
fn write_private(path: &Path, raw: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    use std::os::unix::fs::OpenOptionsExt as _;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(raw)?;
    file.sync_all()
}

#[cfg(not(unix))]
fn write_private(path: &Path, raw: &[u8]) -> std::io::Result<()> {
    std::fs::write(path, raw)
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let dir = tempfile::tempdir().unwrap();
        let now = 1_700_000_000;
        let at = |wall| Moment { wall, boot: None };
        let attempts = UnlockAttempts::new(dir.path());
        for _ in 0..FREE_ATTEMPTS {
            assert_eq!(attempts.wait_remaining(at(now)), 0);
            attempts.record_failure(at(now));
        }
        // A new instance, as after an app restart, reads the same count.
        let reopened = UnlockAttempts::new(dir.path());
        assert_eq!(reopened.wait_remaining(at(now)), FIRST_DELAY_SECS);
        assert_eq!(reopened.wait_remaining(at(now + 10)), FIRST_DELAY_SECS - 10);
        assert_eq!(reopened.wait_remaining(at(now + FIRST_DELAY_SECS)), 0);
        // Setting the clock back does not shorten the wait.
        assert_eq!(reopened.wait_remaining(at(now - 1_000)), FIRST_DELAY_SECS);
        reopened.reset();
        assert_eq!(attempts.wait_remaining(at(now)), 0);
    }

    #[test]
    fn moving_the_wall_clock_forward_does_not_end_the_wait() {
        let dir = tempfile::tempdir().unwrap();
        let wall = 1_700_000_000;
        let boot = 5_000;
        let at = |wall, boot| Moment {
            wall,
            boot: Some(boot),
        };
        let attempts = UnlockAttempts::new(dir.path());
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
    fn the_device_clock_counts_time_since_boot() {
        #[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
        assert!(boot_seconds().is_some());
    }
}
