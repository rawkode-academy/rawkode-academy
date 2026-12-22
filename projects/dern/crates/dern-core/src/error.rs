//! Error type shared by the Dern crates.

/// Errors produced by Dern's core logic and its ports.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// A signature did not verify, or was made by an unexpected key.
    #[error("bad signature on {0}")]
    BadSignature(&'static str),
    /// Decryption failed: wrong key, tampered ciphertext or mismatched context.
    #[error("decryption failed for {0}")]
    Decrypt(&'static str),
    /// A record is well formed but violates a protocol rule.
    #[error("protocol violation: {0}")]
    Protocol(String),
    /// A pinned root key differs from the one an account now publishes.
    #[error("root key for {did} changed since it was pinned")]
    RootKeyChanged {
        /// The account whose root key changed.
        did: String,
    },
    /// A record is older than one already seen: a possible rollback.
    #[error("rollback detected for {0}")]
    Rollback(String),
    /// The caller is not allowed to perform the operation.
    #[error("not authorized: {0}")]
    NotAuthorized(String),
    /// `init` found an account that already has Dern keys. Publishing a new
    /// root over them would cut off every device and the existing kit.
    #[error(
        "{did} already uses Dern. On a new device run `dern device join`; \
         if you lost all devices run `dern recover`"
    )]
    AccountExists {
        /// The account that is already set up.
        did: String,
    },
    /// An ordinary write to an item whose latest version has competing
    /// branches from concurrent writers. Writing on top would bury every
    /// branch but the deterministic winner, so the user must choose one
    /// first.
    #[error(
        "item {item_id} has {branches} unresolved conflicting version(s). \
         Run `dern item conflicts` and `dern item resolve` to choose one, then edit it"
    )]
    UnresolvedConflict {
        /// The conflicted item.
        item_id: String,
        /// How many branches compete with the winner.
        branches: usize,
    },
    /// A new or renamed item would take the name of another item.
    #[error("an item named {0:?} already exists in this vault")]
    NameTaken(String),
    /// An item has a newer version than the one an edit was made from.
    #[error("{0:?} was changed since it was opened. Open it again, then edit it")]
    ItemChanged(String),
    /// A requested object does not exist.
    #[error("not found: {0}")]
    NotFound(String),
    /// A state machine received an event that its current state cannot handle.
    #[error("invalid transition: {event} in state {state}")]
    InvalidTransition {
        /// The state the machine was in.
        state: &'static str,
        /// The event it received.
        event: &'static str,
    },
    /// Malformed input such as bad base64 or JSON.
    #[error("malformed {what}: {detail}")]
    Malformed {
        /// What was being parsed.
        what: &'static str,
        /// Why parsing failed.
        detail: String,
    },
    /// An adapter (network, storage, p2p) failed.
    #[error("{port} error: {detail}")]
    Port {
        /// Which port failed.
        port: &'static str,
        /// The adapter's error message.
        detail: String,
    },
    /// Travel Mode is active on this device and the vault is excluded.
    #[error("travel mode is active: vault {vault} is purged and hidden on this device")]
    TravelModeActive {
        /// The excluded vault reference.
        vault: String,
    },
}

impl Error {
    /// Builds a [`Error::Malformed`] from any displayable error.
    pub fn malformed(what: &'static str, err: impl std::fmt::Display) -> Self {
        Self::Malformed {
            what,
            detail: err.to_string(),
        }
    }

    /// Builds a [`Error::Port`] from any displayable error.
    pub fn port(port: &'static str, err: impl std::fmt::Display) -> Self {
        Self::Port {
            port,
            detail: err.to_string(),
        }
    }
}

/// Result alias for Dern operations.
pub type Result<T, E = Error> = std::result::Result<T, E>;
