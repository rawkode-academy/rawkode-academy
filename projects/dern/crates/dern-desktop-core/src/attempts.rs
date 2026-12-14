//! The wrong-secret limit for desktop unlocks.
//!
//! The rule is `dern-session`'s: after five wrong secrets in a row each
//! attempt waits, from 30 seconds doubling to an hour, on the boot clock. It
//! counts every protector alike (passphrase, FIDO2, Secret Service, Touch
//! ID, DPAPI). The count is persisted in a private file in the Dern home so
//! restarting the app does not reset it, and the backend keeps one limiter
//! for its life, whose in-memory floor means deleting the file does not
//! reset it either.

use std::path::{Path, PathBuf};

use dern_session::attempts::{AttemptLimiter, AttemptRecord, AttemptStore};

use crate::state::DesktopError;

/// The file the count is kept in, inside the Dern home.
pub const ATTEMPTS_FILE_NAME: &str = "unlock-attempts.json";

/// The count, kept in a private file.
pub struct FileAttemptStore {
    path: PathBuf,
}

impl FileAttemptStore {
    /// The count kept in `home`.
    #[must_use]
    pub fn in_home(home: &Path) -> Self {
        Self {
            path: home.join(ATTEMPTS_FILE_NAME),
        }
    }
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
        if let Some(directory) = self.path.parent() {
            let _ = std::fs::create_dir_all(directory);
        }
        let staged = self.path.with_extension("json.tmp");
        if write_private(&staged, &raw).is_ok() {
            let _ = std::fs::rename(&staged, &self.path);
        }
    }

    fn clear(&self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// The limiter the backend keeps for its life.
pub type UnlockAttempts = AttemptLimiter<FileAttemptStore>;

/// Whether `error` means the secret was wrong, which counts as an attempt.
/// A missing keyring, a network failure or a malformed request does not.
#[must_use]
pub fn is_wrong_secret(error: &DesktopError) -> bool {
    match error {
        DesktopError::Unauthorized(_)
        | DesktopError::Core(
            dern_core::Error::NotAuthorized(_)
            | dern_core::Error::BadSignature(_)
            | dern_core::Error::Decrypt(_),
        ) => true,
        DesktopError::Agent(agent) => agent.code() == dern_agent::AgentErrorCode::Unauthorized,
        _ => false,
    }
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
    use dern_session::attempts::{FIRST_DELAY_SECS, FREE_ATTEMPTS};
    use dern_session::clock::Moment;

    use super::*;

    #[test]
    fn the_count_survives_a_restart_and_its_file_is_private() {
        let home = tempfile::tempdir().unwrap();
        let now = Moment {
            wall: 1_700_000_000,
            boot: Some(100),
        };
        let attempts = UnlockAttempts::new(FileAttemptStore::in_home(home.path()));
        for _ in 0..FREE_ATTEMPTS {
            assert_eq!(attempts.wait_remaining(now), 0);
            attempts.record_failure(now);
        }
        let restarted = UnlockAttempts::new(FileAttemptStore::in_home(home.path()));
        assert_eq!(restarted.wait_remaining(now), FIRST_DELAY_SECS);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(home.path().join(ATTEMPTS_FILE_NAME))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn only_a_wrong_secret_counts() {
        assert!(is_wrong_secret(&DesktopError::Unauthorized("no".into())));
        assert!(is_wrong_secret(&DesktopError::Core(
            dern_core::Error::Decrypt("keyring")
        )));
        assert!(is_wrong_secret(&DesktopError::Agent(
            dern_agent::AgentError::Unauthorized("invalid FIDO2 PIN".into())
        )));
        assert!(!is_wrong_secret(&DesktopError::NotFound("keyring".into())));
        assert!(!is_wrong_secret(&DesktopError::Internal("network".into())));
        assert!(!is_wrong_secret(&DesktopError::Locked));
    }
}
