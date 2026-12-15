//! Time as security policy reads it: the wall clock and the boot clock.
//!
//! Deadlines are measured on the boot clock, which counts time asleep and
//! which the user cannot set. On Linux and Android that is
//! `CLOCK_BOOTTIME`; on Apple platforms `CLOCK_MONOTONIC` keeps counting
//! while asleep. Rust's `Instant` is not used, because it pauses in sleep on
//! Apple platforms. The wall clock is kept beside it only to tell whether
//! two boot-clock readings come from the same boot.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// How far apart two readings of the boot time may be and still be the same
/// boot: allows for rounding and small clock corrections.
pub const SAME_BOOT_TOLERANCE_SECS: u64 = 60;

/// A moment, on the wall clock and on the boot clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Moment {
    /// Unix time in seconds, which the user can set.
    pub wall: u64,
    /// Seconds since boot, counting time asleep, when the platform has a
    /// clock for it.
    pub boot: Option<u64>,
}

impl Moment {
    /// Now on the boot clock, with `wall` the caller's reading of the wall
    /// clock in Unix seconds.
    #[must_use]
    pub fn now(wall: u64) -> Self {
        Self {
            wall,
            boot: boot_seconds(),
        }
    }

    /// The wall-clock time the device booted, by this moment's clocks.
    #[must_use]
    pub fn booted_at(self) -> Option<u64> {
        self.boot.map(|boot| self.wall.saturating_sub(boot))
    }

    /// Whether `self` and `other` were read in the same boot, on a wall
    /// clock nobody has moved in between. `None` on either boot clock is
    /// never the same boot.
    #[must_use]
    pub fn same_boot_as(self, other: Self) -> bool {
        match (self.booted_at(), other.booted_at()) {
            (Some(a), Some(b)) => a.abs_diff(b) <= SAME_BOOT_TOLERANCE_SECS,
            _ => false,
        }
    }

    /// Boot-clock seconds from `earlier` to `self`, when both are in the
    /// same boot and the boot clock has not gone backwards.
    #[must_use]
    pub fn boot_seconds_since(self, earlier: Self) -> Option<u64> {
        if !self.same_boot_as(earlier) {
            return None;
        }
        let now = self.boot?;
        let then = earlier.boot?;
        now.checked_sub(then)
    }
}

/// Seconds since boot, counting time asleep. Android and Linux have
/// `CLOCK_BOOTTIME`; on Apple platforms `CLOCK_MONOTONIC` keeps counting
/// while asleep. Other platforms have no such clock here yet (Windows'
/// `QueryInterruptTime` arrives with the Windows port), and the policy fails
/// closed without one.
#[must_use]
pub fn boot_seconds() -> Option<u64> {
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

/// Where the policy reads the time from.
pub trait Clock: Send + Sync {
    /// Now, on both clocks.
    fn now(&self) -> Moment;
}

/// The device's clocks.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Moment {
        let wall = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        Moment::now(wall)
    }
}

/// A clock tests set by hand. It starts at a fixed wall time with the boot
/// clock at [`ManualClock::START_BOOT`].
#[derive(Debug)]
pub struct ManualClock {
    wall: AtomicU64,
    boot: AtomicU64,
    has_boot: AtomicBool,
}

impl ManualClock {
    /// The wall time a new manual clock starts at.
    pub const START_WALL: u64 = 1_700_000_000;
    /// The boot-clock reading a new manual clock starts at.
    pub const START_BOOT: u64 = 10_000;

    /// A clock at [`Self::START_WALL`] and [`Self::START_BOOT`].
    #[must_use]
    pub fn new() -> Self {
        Self::at(Self::START_WALL, Some(Self::START_BOOT))
    }

    /// A clock at `wall`, with the boot clock at `boot` (or none).
    #[must_use]
    pub fn at(wall: u64, boot: Option<u64>) -> Self {
        Self {
            wall: AtomicU64::new(wall),
            boot: AtomicU64::new(boot.unwrap_or_default()),
            has_boot: AtomicBool::new(boot.is_some()),
        }
    }

    /// Real time passing: both clocks move forward by `seconds`.
    pub fn advance(&self, seconds: u64) {
        self.wall.fetch_add(seconds, Ordering::SeqCst);
        self.boot.fetch_add(seconds, Ordering::SeqCst);
    }

    /// The user setting the wall clock to `wall`; the boot clock is not
    /// moved.
    pub fn set_wall(&self, wall: u64) {
        self.wall.store(wall, Ordering::SeqCst);
    }

    /// The device sleeping for `seconds`: both clocks count it.
    pub fn sleep(&self, seconds: u64) {
        self.advance(seconds);
    }

    /// A reboot `seconds` later: the boot clock starts again from `boot`.
    pub fn reboot(&self, seconds: u64, boot: u64) {
        self.wall.fetch_add(seconds, Ordering::SeqCst);
        self.boot.store(boot, Ordering::SeqCst);
    }
}

impl Default for ManualClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for ManualClock {
    fn now(&self) -> Moment {
        Moment {
            wall: self.wall.load(Ordering::SeqCst),
            boot: self
                .has_boot
                .load(Ordering::SeqCst)
                .then(|| self.boot.load(Ordering::SeqCst)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_device_clock_counts_time_since_boot() {
        #[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
        assert!(boot_seconds().is_some());
        assert!(SystemClock.now().wall > ManualClock::START_WALL);
    }

    #[test]
    fn same_boot_needs_both_boot_clocks_and_an_unmoved_wall_clock() {
        let clock = ManualClock::new();
        let start = clock.now();
        clock.advance(100);
        assert!(clock.now().same_boot_as(start));
        assert_eq!(clock.now().boot_seconds_since(start), Some(100));
        clock.set_wall(clock.now().wall + 24 * 60 * 60);
        assert!(!clock.now().same_boot_as(start));
        assert_eq!(clock.now().boot_seconds_since(start), None);
        let none = Moment {
            wall: start.wall,
            boot: None,
        };
        assert!(!none.same_boot_as(none));
    }

    #[test]
    fn a_reboot_is_a_different_boot() {
        let clock = ManualClock::new();
        let start = clock.now();
        clock.reboot(600, 30);
        assert!(!clock.now().same_boot_as(start));
    }
}
