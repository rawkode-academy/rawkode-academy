//! Error types for [`crate`] (`dern-agent`).

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Errors returned by `dern-agent` IPC, protectors, clipboard, and Native
/// Messaging components.
#[derive(Debug, Error)]
pub enum AgentError {
    /// The daemon is currently locked and cannot serve secret operations.
    #[error("agent is locked")]
    Locked,
    /// Caller authentication or authorization failed.
    #[error("not authorized: {0}")]
    Unauthorized(String),
    /// Requested vault, profile, item, or passkey was not found.
    #[error("not found: {0}")]
    NotFound(String),
    /// The request payload was invalid or malformed.
    #[error("invalid request: {0}")]
    InvalidRequest(String),
    /// The requested operation is not supported or is stubbed for a later phase.
    #[error("unsupported operation: {0}")]
    Unsupported(String),
    /// Browser Native Messaging pairing has not been confirmed by the user yet.
    #[error("pairing required: {0}")]
    PairingRequired(String),
    /// The user or approval policy denied the requested sensitive action.
    #[error("action denied: {0}")]
    ActionDenied(String),
    /// The name is taken, or the item changed since it was read.
    #[error("{0}")]
    Conflict(String),
    /// IPC transport failure (socket, named pipe, peer credentials, framing).
    #[error("IPC error: {0}")]
    Ipc(String),
    /// Cryptographic failure (AEAD, KEM, HKDF, signature).
    #[error("cryptographic error: {0}")]
    Crypto(String),
    /// Wire or Native Messaging protocol failure.
    #[error("protocol error: {0}")]
    Protocol(String),
    /// OS keychain, Secret Service, DPAPI, or FIDO2 protector failure.
    #[error("key protector error: {0}")]
    Protector(String),
    /// Concealed clipboard failure.
    #[error("clipboard error: {0}")]
    Clipboard(String),
    /// Underlying I/O error.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// JSON serialization/deserialization error.
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    /// Core Dern error.
    #[error(transparent)]
    Core(#[from] dern_core::Error),
}

/// Stable wire error code carried in [`crate::AgentResponse::Error`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AgentErrorCode {
    /// Agent is locked.
    Locked,
    /// Unauthorized caller or wrong credentials.
    Unauthorized,
    /// Requested entity does not exist.
    NotFound,
    /// Invalid request or malformed parameters.
    InvalidRequest,
    /// Unsupported or stubbed operation.
    Unsupported,
    /// Native Messaging channel awaits SAS pairing confirmation.
    PairingRequired,
    /// Action rejected by interactive approval policy.
    ActionDenied,
    /// A write clashed with another item or a newer version.
    Conflict,
    /// Protocol violation.
    Protocol,
    /// Internal or I/O error.
    Internal,
}

impl AgentError {
    /// Maps this error to a stable [`AgentErrorCode`].
    #[must_use]
    pub fn code(&self) -> AgentErrorCode {
        match self {
            Self::Locked => AgentErrorCode::Locked,
            Self::Unauthorized(_)
            | Self::Core(
                dern_core::Error::NotAuthorized(_)
                | dern_core::Error::BadSignature(_)
                | dern_core::Error::Decrypt(_),
            ) => AgentErrorCode::Unauthorized,
            Self::NotFound(_) | Self::Core(dern_core::Error::NotFound(_)) => {
                AgentErrorCode::NotFound
            }
            Self::InvalidRequest(_) | Self::Core(dern_core::Error::Malformed { .. }) => {
                AgentErrorCode::InvalidRequest
            }
            Self::Unsupported(_) => AgentErrorCode::Unsupported,
            Self::PairingRequired(_) => AgentErrorCode::PairingRequired,
            Self::ActionDenied(_) => AgentErrorCode::ActionDenied,
            Self::Conflict(_)
            | Self::Core(dern_core::Error::NameTaken(_) | dern_core::Error::ItemChanged(_)) => {
                AgentErrorCode::Conflict
            }
            Self::Protocol(_) => AgentErrorCode::Protocol,
            Self::Ipc(_)
            | Self::Crypto(_)
            | Self::Protector(_)
            | Self::Clipboard(_)
            | Self::Io(_)
            | Self::Json(_)
            | Self::Core(_) => AgentErrorCode::Internal,
        }
    }

    /// Reconstructs an [`AgentError`] from a wire error response.
    #[must_use]
    pub fn from_wire(code: AgentErrorCode, message: String) -> Self {
        match code {
            AgentErrorCode::Locked => Self::Locked,
            AgentErrorCode::Unauthorized => Self::Unauthorized(message),
            AgentErrorCode::NotFound => Self::NotFound(message),
            AgentErrorCode::InvalidRequest => Self::InvalidRequest(message),
            AgentErrorCode::Unsupported => Self::Unsupported(message),
            AgentErrorCode::PairingRequired => Self::PairingRequired(message),
            AgentErrorCode::ActionDenied => Self::ActionDenied(message),
            AgentErrorCode::Conflict => Self::Conflict(message),
            AgentErrorCode::Protocol | AgentErrorCode::Internal => Self::Protocol(message),
        }
    }
}

/// Convenience result alias for `dern-agent`.
pub type Result<T, E = AgentError> = std::result::Result<T, E>;
