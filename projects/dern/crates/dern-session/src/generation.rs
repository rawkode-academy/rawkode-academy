//! The lock generation: lock beats unlock, and no secret comes out after a
//! lock.
//!
//! Every lock bumps the generation. Work that unlocks, or that returns a
//! secret, reads a [`Guard`] before it starts and checks it before it
//! publishes: if a lock ran in between, the result is dropped.

use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};

/// The reason a guarded result was refused: a lock ran while it was in
/// flight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Locked;

impl std::fmt::Display for Locked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The stable reason `dern-mobile` returns until it has a typed
        // locked error.
        f.write_str("Dern is locked")
    }
}

impl std::error::Error for Locked {}

/// The lock generation of one session.
#[derive(Debug, Default)]
pub struct Generation {
    value: AtomicU64,
}

/// The generation at the moment some work started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use = "a guard does nothing until it is checked"]
pub struct Guard {
    value: u64,
}

impl Guard {
    /// The generation this guard was taken at.
    #[must_use]
    pub fn value(self) -> u64 {
        self.value
    }
}

impl Generation {
    /// A new session's generation.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The current generation, read before work starts.
    pub fn start(&self) -> Guard {
        Guard {
            value: self.value.load(Ordering::Acquire),
        }
    }

    /// Whether no lock has run since `guard` was taken.
    #[must_use]
    pub fn still_valid(&self, guard: Guard) -> bool {
        self.value.load(Ordering::Acquire) == guard.value
    }

    /// Records a lock: every guard taken before it becomes invalid. Returns
    /// the new generation.
    pub fn bump(&self) -> u64 {
        self.value.fetch_add(1, Ordering::AcqRel).wrapping_add(1)
    }

    /// `result`, unless a lock ran since `guard` was taken. A refused result
    /// is dropped here, so a zeroizing value is wiped.
    pub fn check<T>(&self, guard: Guard, result: T) -> Result<T, Locked> {
        if self.still_valid(guard) {
            Ok(result)
        } else {
            drop(result);
            Err(Locked)
        }
    }

    /// Runs `work`, taking the guard before it starts and checking it once
    /// it finishes: a result that a lock overtook is dropped and refused.
    pub async fn guarded<T, F>(&self, work: F) -> Result<T, Locked>
    where
        F: Future<Output = T>,
    {
        let guard = self.start();
        let result = work.await;
        self.check(guard, result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Polls a future that never waits, without an async runtime.
    fn ready<F: Future>(future: F) -> F::Output {
        let waker = std::task::Waker::noop();
        let mut context = std::task::Context::from_waker(waker);
        let mut future = std::pin::pin!(future);
        match future.as_mut().poll(&mut context) {
            std::task::Poll::Ready(value) => value,
            std::task::Poll::Pending => panic!("the future waited"),
        }
    }

    #[test]
    fn a_result_started_before_a_lock_is_refused() {
        let generation = Generation::new();
        let guard = generation.start();
        assert!(generation.still_valid(guard));
        generation.bump();
        assert!(!generation.still_valid(guard));
        assert_eq!(generation.check(guard, "secret"), Err(Locked));
        let after = generation.start();
        assert_eq!(generation.check(after, "secret"), Ok("secret"));
    }

    #[test]
    fn guarded_refuses_work_a_lock_overtook() {
        let generation = Generation::new();
        let refused = ready(generation.guarded(async {
            generation.bump();
            "secret"
        }));
        assert_eq!(refused, Err(Locked));
        let allowed = ready(generation.guarded(async { "secret" }));
        assert_eq!(allowed, Ok("secret"));
    }

    #[test]
    fn the_refusal_reads_as_the_stable_locked_reason() {
        assert_eq!(Locked.to_string(), "Dern is locked");
    }
}
