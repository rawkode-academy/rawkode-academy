//! Why a session locked.

use serde::{Deserialize, Serialize};

/// Why a session locked. Clients show it and the lock fan-out passes it to
/// every listener; it never loosens what a lock does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LockReason {
    /// The user, or a client on the user's behalf, asked to lock.
    Explicit,
    /// The idle deadline passed.
    Idle,
    /// The app stayed in the background past its grace period.
    Background,
    /// The screen turned off, the OS session locked or the platform's
    /// protected data went away.
    OsLocked,
    /// The system is about to sleep.
    Sleep,
    /// The clocks show the system slept without a notification.
    SleepJump,
    /// The app is quitting.
    Quit,
    /// The local account was reset.
    AccountReset,
    /// The account's PDS data was purged.
    Purge,
}

impl LockReason {
    /// Every reason, for exhaustive tests and listeners.
    pub const ALL: [Self; 9] = [
        Self::Explicit,
        Self::Idle,
        Self::Background,
        Self::OsLocked,
        Self::Sleep,
        Self::SleepJump,
        Self::Quit,
        Self::AccountReset,
        Self::Purge,
    ];

    /// A stable name for logs and bindings.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Explicit => "explicit",
            Self::Idle => "idle",
            Self::Background => "background",
            Self::OsLocked => "osLocked",
            Self::Sleep => "sleep",
            Self::SleepJump => "sleepJump",
            Self::Quit => "quit",
            Self::AccountReset => "accountReset",
            Self::Purge => "purge",
        }
    }
}

impl std::fmt::Display for LockReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_unique_and_match_the_serialised_form() {
        let mut names: Vec<&str> = LockReason::ALL.iter().map(|r| r.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), LockReason::ALL.len());
        for reason in LockReason::ALL {
            let raw = serde_json::to_string(&reason).unwrap();
            assert_eq!(raw, format!("\"{reason}\""));
        }
    }
}
