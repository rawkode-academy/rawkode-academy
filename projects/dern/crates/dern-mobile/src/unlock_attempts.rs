//! A limit on wrong unlock secrets that survives app restarts.
//!
//! The rule lives in [`dern_session::attempts`]: after
//! [`FREE_ATTEMPTS`] wrong secrets in a row, each further attempt waits,
//! starting at 30 seconds and doubling up to an hour, measured on the boot
//! clock. This module persists the count in the app's private directory, so
//! closing the app does not reset it, and the right secret clears it.

use std::path::{Path, PathBuf};

#[cfg(test)]
pub(crate) use dern_session::attempts::FREE_ATTEMPTS;
use dern_session::attempts::{AttemptLimiter, AttemptRecord, AttemptStore};
pub(crate) use dern_session::clock::Moment;

const FILE_NAME: &str = "unlock-attempts.json";

/// The count, kept in a private file in `home`.
struct FileAttemptStore {
    path: PathBuf,
}

impl AttemptStore for FileAttemptStore {
    fn load(&self) -> Option<AttemptRecord> {
        std::fs::read(&self.path)
            .ok()
            .and_then(|raw| serde_json::from_slice(&raw).ok())
    }

    fn save(&self, record: &AttemptRecord) {
        let Ok(raw) = serde_json::to_vec(record) else {
            return;
        };
        let staged = self.path.with_extension("json.tmp");
        if write_private(&staged, &raw).is_ok() {
            let _ = std::fs::rename(&staged, &self.path);
        }
    }

    fn clear(&self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// The persisted count of wrong unlock secrets for one app install.
pub(crate) struct UnlockAttempts {
    limiter: AttemptLimiter<FileAttemptStore>,
}

impl UnlockAttempts {
    /// The count kept in `home`, the app's private directory.
    pub(crate) fn new(home: &Path) -> Self {
        Self {
            // A new limiter is made for every attempt, so it keeps no
            // in-memory floor; the app-wide limiter arrives with the
            // session layer.
            limiter: AttemptLimiter::without_floor(FileAttemptStore {
                path: home.join(FILE_NAME),
            }),
        }
    }

    /// Seconds to wait at `now` before the next attempt, or 0 when one may
    /// run now. Neither moving the wall clock nor rebooting shortens a wait:
    /// both start it again.
    pub(crate) fn wait_remaining(&self, now: Moment) -> u64 {
        self.limiter.wait_remaining(now)
    }

    /// Counts one more wrong secret, tried at `now`.
    pub(crate) fn record_failure(&self, now: Moment) {
        self.limiter.record_failure(now);
    }

    /// Clears the count after the right secret.
    pub(crate) fn reset(&self) {
        self.limiter.reset();
    }
}

#[cfg(unix)]
pub(crate) fn write_private(path: &Path, raw: &[u8]) -> std::io::Result<()> {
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
pub(crate) fn write_private(path: &Path, raw: &[u8]) -> std::io::Result<()> {
    std::fs::write(path, raw)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dern_session::attempts::FIRST_DELAY_SECS;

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
    fn the_file_keeps_its_format() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(FILE_NAME),
            br#"{"failures":5,"last_failure_at":1700000000}"#,
        )
        .unwrap();
        let attempts = UnlockAttempts::new(dir.path());
        let at = |wall| Moment { wall, boot: None };
        assert_eq!(
            attempts.wait_remaining(at(1_700_000_010)),
            FIRST_DELAY_SECS - 10
        );
    }
}
