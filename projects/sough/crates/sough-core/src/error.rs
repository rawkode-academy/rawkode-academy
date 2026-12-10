//! Error and result types shared across Sough crates.

use std::fmt;

/// Convenience result alias for Sough operations.
pub type Result<T> = std::result::Result<T, Error>;

/// Domain, protocol and port failure variants.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// Input or remote response did not conform to expected syntax or schema.
    #[error("malformed {what}: {detail}")]
    Malformed {
        /// What failed validation.
        what: &'static str,
        /// Human-readable reason.
        detail: String,
    },

    /// Requested record, subscription or item does not exist.
    #[error("not found: {0}")]
    NotFound(String),

    /// Authentication or space access was rejected.
    #[error("not authorised: {0}")]
    NotAuthorized(String),

    /// Write precondition or state conflict.
    #[error("conflict: {0}")]
    Conflict(String),

    /// Protocol invariant or remote endpoint rule violated.
    #[error("protocol error: {0}")]
    Protocol(String),

    /// Failure inside an external IO port (storage, network, system).
    #[error("{port} error: {detail}")]
    Port {
        /// Port identifier (for example `turso`, `network`, `session-expired`).
        port: &'static str,
        /// Human-readable reason.
        detail: String,
    },
}

impl Error {
    /// Builds a [`Error::Malformed`] error.
    pub fn malformed(what: &'static str, detail: impl fmt::Display) -> Self {
        Self::Malformed {
            what,
            detail: detail.to_string(),
        }
    }

    /// Builds a [`Error::Port`] error.
    pub fn port(port: &'static str, detail: impl fmt::Display) -> Self {
        Self::Port {
            port,
            detail: detail.to_string(),
        }
    }
}
