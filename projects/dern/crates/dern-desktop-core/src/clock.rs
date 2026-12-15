//! Time for the desktop session: the boot clock, read through
//! `dern-agent`'s [`ClockSource`] so tests can set it by hand.

use std::time::{Duration, Instant, SystemTime};

use dern_agent::ClockSource;
use dern_session::clock::{Moment, boot_seconds};

/// The desktop's clock. Its monotonic reading is the boot clock, which counts
/// time asleep (`CLOCK_BOOTTIME` on Linux, `CLOCK_MONOTONIC` on macOS), so an
/// idle deadline passes while the machine sleeps. Where there is no boot
/// clock yet (Windows), it falls back to [`Instant`], which may pause in
/// sleep; the sleep-jump check and the OS sleep watcher cover that case.
#[derive(Debug)]
pub struct BootClockSource {
    origin: Instant,
}

impl Default for BootClockSource {
    fn default() -> Self {
        Self {
            origin: Instant::now(),
        }
    }
}

impl ClockSource for BootClockSource {
    fn now_mono(&self) -> Duration {
        boot_seconds().map_or_else(|| self.origin.elapsed(), Duration::from_secs)
    }

    fn now_wall(&self) -> SystemTime {
        SystemTime::now()
    }
}

/// Now, as `dern-session` reads time: the wall clock, and the clock's
/// monotonic reading as the boot clock.
#[must_use]
pub fn moment(clock: &dyn ClockSource) -> Moment {
    Moment {
        wall: clock.unix_secs(),
        boot: Some(clock.now_mono().as_secs()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_boot_clock_moves_forward_and_reads_as_one_boot() {
        let clock = BootClockSource::default();
        let first = moment(&clock);
        let second = moment(&clock);
        assert!(second.boot >= first.boot);
        assert!(second.same_boot_as(first));
    }
}
