//! The forge's clock (design D12, *Time in tests*).
//!
//! Every identity and signing path that compares times reads [`Services::clock`] through
//! [`now_ms`], never `SystemTime::now()`. The `tartan` binary installs [`SystemClock`]; the test
//! harness installs its own clock, wall-clock time plus an offset it can advance, so tests of
//! hour-, day- and week-long windows run against the real durations. Rivet schedules fire on
//! real time, so a schedule meant for clock time `t` is registered at [`real_time_ms`]`(t)`.
//!
//! [`Services::clock`]: crate::Services::clock

use std::fmt::Debug;
use std::time::Duration;

/// Parameters for exponential backoff with jitter and a circuit-breaker cap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RetryPolicy {
    /// Delay after the first consecutive failure.
    pub(crate) initial: Duration,
    /// Upper bound on the base delay before jitter.
    pub(crate) max_interval: Duration,
    /// Maximum consecutive failures before the circuit breaker trips and stops retrying.
    /// `None` means retry indefinitely (still capped at `max_interval`).
    pub(crate) max_consecutive_failures: Option<u32>,
    /// Symmetric jitter percentage in `0..=50` (e.g., `25` means ±25%).
    pub(crate) jitter_pct: u32,
}

impl RetryPolicy {
    /// Policy of open-issue rollup retries.
    pub(crate) const fn delivery() -> Self {
        Self {
            initial: Duration::from_secs(5),
            max_interval: Duration::from_secs(300),
            max_consecutive_failures: Some(12),
            jitter_pct: 25,
        }
    }

    /// Policy for a recipient of events that cannot be told: it is tried for as long as it is
    /// registered.
    pub(crate) const fn notify() -> Self {
        Self {
            max_consecutive_failures: None,
            ..Self::delivery()
        }
    }

    /// Policy used by repository configuration reconciliation retries (~2 minutes total).
    pub(crate) const fn reconcile() -> Self {
        Self {
            initial: Duration::from_secs(1),
            max_interval: Duration::from_secs(64),
            max_consecutive_failures: Some(7),
            jitter_pct: 25,
        }
    }

    /// Computes the retry delay for a 1-indexed consecutive failure count (`1` = first failure).
    /// Returns `None` once the circuit breaker threshold is exceeded.
    pub(crate) fn delay_for_failure(&self, consecutive_failures: u32) -> Option<Duration> {
        self.delay_for_failure_with_unit(consecutive_failures, random_unit_f64())
    }

    /// Deterministic variant of [`Self::delay_for_failure`] where `unit` is in `[0.0, 1.0)`.
    pub(crate) fn delay_for_failure_with_unit(
        &self,
        consecutive_failures: u32,
        unit: f64,
    ) -> Option<Duration> {
        if consecutive_failures == 0 {
            return Some(self.initial);
        }
        if let Some(max) = self.max_consecutive_failures
            && consecutive_failures > max
        {
            return None;
        }
        let shift = consecutive_failures.saturating_sub(1).min(30);
        let multiplier = 1_u32.checked_shl(shift).unwrap_or(u32::MAX);
        let base = self
            .initial
            .saturating_mul(multiplier)
            .min(self.max_interval);
        let pct = self.jitter_pct.min(50) as f64 / 100.0;
        if pct <= 0.0 {
            return Some(base);
        }
        let clamped_unit = unit.clamp(0.0, 1.0);
        // Map [0.0, 1.0] -> [1.0 - pct, 1.0 + pct].
        let factor = (1.0 - pct) + (2.0 * pct * clamped_unit);
        let jittered_ms = ((base.as_millis() as f64) * factor).round().max(1.0) as u64;
        Some(Duration::from_millis(jittered_ms))
    }
}

/// Per-source stateful exponential backoff tracker with circuit breaker.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RetryBackoff {
    policy: RetryPolicy,
    consecutive_failures: u32,
}

impl RetryBackoff {
    /// Creates a new tracker governed by `policy`.
    pub(crate) const fn new(policy: RetryPolicy) -> Self {
        Self {
            policy,
            consecutive_failures: 0,
        }
    }

    /// Records a failure and returns the next retry delay, or `None` if the circuit breaker
    /// tripped.
    pub(crate) fn record_failure(&mut self) -> Option<Duration> {
        self.consecutive_failures = self.consecutive_failures.saturating_add(1);
        self.policy.delay_for_failure(self.consecutive_failures)
    }

    /// Resets the consecutive failure count after a successful attempt.
    pub(crate) fn record_success(&mut self) {
        self.consecutive_failures = 0;
    }
}

fn random_unit_f64() -> f64 {
    let mut buf = [0_u8; 8];
    if getrandom::fill(&mut buf).is_err() {
        return 0.5;
    }
    let val = u64::from_le_bytes(buf) >> 11;
    (val as f64) / ((1_u64 << 53) as f64)
}

/// A source of the current time.
pub trait Clock: Send + Sync + Debug {
    /// Milliseconds since the Unix epoch, as the forge sees it.
    fn now_ms(&self) -> i64;

    /// How far this clock runs ahead of real time, in milliseconds.
    fn offset_ms(&self) -> i64 {
        0
    }
}

/// Real time. The only clock the `tartan` binary installs; its offset is always zero.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> i64 {
        system_now_ms()
    }
}

/// Real time in milliseconds since the Unix epoch.
pub(crate) fn system_now_ms() -> i64 {
    let elapsed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
}

/// The installed clock's time, or real time before services are installed (unit tests of
/// modules that never reach an actor).
pub(crate) fn now_ms() -> i64 {
    match crate::services::services() {
        Ok(services) => services.clock.now_ms(),
        Err(_) => SystemClock.now_ms(),
    }
}

/// The real time at which a schedule for clock time `clock_ms` must fire: `clock_ms` minus the
/// clock's offset, and never earlier than real now, so a schedule whose clock time has already
/// passed fires at once.
pub fn real_time_ms(clock: &dyn Clock, clock_ms: i64) -> i64 {
    clock_ms
        .saturating_sub(clock.offset_ms())
        .max(system_now_ms())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Real time plus a fixed offset, as the test harness's clock is after an advance.
    #[derive(Debug)]
    struct Ahead(i64);

    impl Clock for Ahead {
        fn now_ms(&self) -> i64 {
            system_now_ms() + self.0
        }

        fn offset_ms(&self) -> i64 {
            self.0
        }
    }

    const HOUR_MS: i64 = 3_600_000;

    #[test]
    fn system_clock_schedules_on_its_own_time() {
        let later = SystemClock.now_ms() + HOUR_MS;
        assert_eq!(real_time_ms(&SystemClock, later), later);
    }

    #[test]
    fn a_clock_time_already_passed_after_an_advance_fires_at_once() {
        // A schedule for "now + 1 hour" registered before the clock was advanced 7 hours: its
        // clock time has passed, so it is due now in real time.
        let clock = Ahead(7 * HOUR_MS);
        let due = SystemClock.now_ms() + HOUR_MS;
        let before = system_now_ms();
        let at = real_time_ms(&clock, due);
        assert!(at >= before && at <= system_now_ms(), "{at} is not now");
    }

    #[test]
    fn a_future_clock_time_keeps_its_distance_in_real_time() {
        let clock = Ahead(7 * HOUR_MS);
        let due = clock.now_ms() + HOUR_MS;
        let at = real_time_ms(&clock, due);
        let expected = system_now_ms() + HOUR_MS;
        assert!((at - expected).abs() < 1000, "{at} is not an hour from now");
    }

    #[test]
    fn retry_policy_grows_exponentially_caps_and_trips_circuit_breaker() {
        let policy = RetryPolicy {
            initial: Duration::from_secs(1),
            max_interval: Duration::from_secs(16),
            max_consecutive_failures: Some(6),
            jitter_pct: 25,
        };
        // Midpoint unit=0.5 produces exact base delay.
        assert_eq!(
            policy.delay_for_failure_with_unit(1, 0.5),
            Some(Duration::from_secs(1))
        );
        assert_eq!(
            policy.delay_for_failure_with_unit(2, 0.5),
            Some(Duration::from_secs(2))
        );
        assert_eq!(
            policy.delay_for_failure_with_unit(3, 0.5),
            Some(Duration::from_secs(4))
        );
        assert_eq!(
            policy.delay_for_failure_with_unit(5, 0.5),
            Some(Duration::from_secs(16))
        );
        // Capped at max_interval.
        assert_eq!(
            policy.delay_for_failure_with_unit(6, 0.5),
            Some(Duration::from_secs(16))
        );
        // Circuit breaker trips past max_consecutive_failures.
        assert_eq!(policy.delay_for_failure_with_unit(7, 0.5), None);
        // Jitter bounds: ±25% around 4s = [3s, 5s].
        assert_eq!(
            policy.delay_for_failure_with_unit(3, 0.0),
            Some(Duration::from_secs(3))
        );
        assert_eq!(
            policy.delay_for_failure_with_unit(3, 1.0),
            Some(Duration::from_secs(5))
        );
    }

    #[test]
    fn retry_backoff_resets_on_success() {
        let mut backoff = RetryBackoff::new(RetryPolicy {
            initial: Duration::from_secs(2),
            max_interval: Duration::from_secs(8),
            max_consecutive_failures: Some(2),
            jitter_pct: 0,
        });
        assert_eq!(backoff.record_failure(), Some(Duration::from_secs(2)));
        assert_eq!(backoff.record_failure(), Some(Duration::from_secs(4)));
        assert_eq!(backoff.record_failure(), None);
        assert_eq!(backoff.consecutive_failures, 3);
        backoff.record_success();
        assert_eq!(backoff.consecutive_failures, 0);
        assert_eq!(backoff.record_failure(), Some(Duration::from_secs(2)));
    }
}
