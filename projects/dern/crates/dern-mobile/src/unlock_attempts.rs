//! A limit on wrong unlock secrets that survives app restarts.
//!
//! Each wrong passphrase or device key costs one Argon2id derivation and
//! nothing else, so someone holding the phone could guess for as long as
//! they liked. After [`FREE_ATTEMPTS`] wrong secrets in a row, each further
//! attempt waits, starting at [`FIRST_DELAY_SECS`] and doubling up to
//! [`MAX_DELAY_SECS`]. The count lives in the app's private directory, so
//! closing the app does not reset it, and the right secret clears it.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Wrong secrets in a row before attempts start to wait.
pub(crate) const FREE_ATTEMPTS: u32 = 5;
/// The wait after the first wrong secret beyond [`FREE_ATTEMPTS`].
pub(crate) const FIRST_DELAY_SECS: u64 = 30;
/// The longest wait between attempts.
pub(crate) const MAX_DELAY_SECS: u64 = 60 * 60;

const FILE_NAME: &str = "unlock-attempts.json";

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Record {
    failures: u32,
    last_failure_at: u64,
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
    /// run now. A clock set back makes the wait longer, never shorter.
    pub(crate) fn wait_remaining(&self, now: u64) -> u64 {
        let record = self.read();
        let delay = delay_after(record.failures);
        if delay == 0 {
            return 0;
        }
        if now < record.last_failure_at {
            return delay;
        }
        record
            .last_failure_at
            .saturating_add(delay)
            .saturating_sub(now)
    }

    /// Counts one more wrong secret, tried at `now`.
    pub(crate) fn record_failure(&self, now: u64) {
        let mut record = self.read();
        record.failures = record.failures.saturating_add(1);
        record.last_failure_at = now;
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
        let attempts = UnlockAttempts::new(dir.path());
        for _ in 0..FREE_ATTEMPTS {
            assert_eq!(attempts.wait_remaining(now), 0);
            attempts.record_failure(now);
        }
        // A new instance, as after an app restart, reads the same count.
        let reopened = UnlockAttempts::new(dir.path());
        assert_eq!(reopened.wait_remaining(now), FIRST_DELAY_SECS);
        assert_eq!(reopened.wait_remaining(now + 10), FIRST_DELAY_SECS - 10);
        assert_eq!(reopened.wait_remaining(now + FIRST_DELAY_SECS), 0);
        // Setting the clock back does not shorten the wait.
        assert_eq!(reopened.wait_remaining(now - 1_000), FIRST_DELAY_SECS);
        reopened.reset();
        assert_eq!(attempts.wait_remaining(now), 0);
    }
}
