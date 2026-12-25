//! The extension failure vocabulary shared by actor replies and gateway adapters.

use serde::{Deserialize, Serialize};
use tartan_extensions::ExtensionError;

/// A stable wire classification. Unknown future failures are opaque to callers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CallErrorKind {
    /// Insufficient rights.
    Denied,
    /// Missing item.
    NotFound,
    /// Malformed input.
    Invalid,
    /// An edit or installation has changed.
    Conflict,
    /// Retryable failure.
    Unavailable,
    /// Unclassified failure.
    #[serde(other)]
    Internal,
}

impl std::fmt::Display for CallErrorKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Denied => "denied",
            Self::NotFound => "not_found",
            Self::Invalid => "invalid",
            Self::Conflict => "conflict",
            Self::Unavailable => "unavailable",
            Self::Internal => "internal",
        })
    }
}

impl CallErrorKind {
    pub(super) fn from_guest(error: ExtensionError) -> (Self, String) {
        match error {
            ExtensionError::Denied(m) => (Self::Denied, m),
            ExtensionError::NotFound(m) => (Self::NotFound, m),
            ExtensionError::Invalid(m) => (Self::Invalid, m),
            ExtensionError::Conflict(m) => (Self::Conflict, m),
            ExtensionError::Unavailable(m) => (Self::Unavailable, m),
            ExtensionError::Internal(m) => (Self::Internal, m),
        }
    }

    pub(super) fn into_guest(self, message: String) -> ExtensionError {
        match self {
            Self::Denied => ExtensionError::Denied(message),
            Self::NotFound => ExtensionError::NotFound(message),
            Self::Invalid => ExtensionError::Invalid(message),
            Self::Conflict => ExtensionError::Conflict(message),
            Self::Unavailable => ExtensionError::Unavailable(message),
            Self::Internal => ExtensionError::Internal(message),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::CallReply;
    use super::*;
    use serde_json::json;

    #[test]
    fn legacy_errors_round_trip_without_a_pin_hint() {
        for name in [
            "denied",
            "not_found",
            "invalid",
            "conflict",
            "unavailable",
            "internal",
        ] {
            let wire = json!({"failed":{"kind": name, "message":"text"}});
            let reply: CallReply = serde_json::from_value(wire.clone()).expect("legacy failure");
            assert_eq!(serde_json::to_value(&reply).expect("encoded"), wire);
            let CallReply::Failed {
                kind,
                message,
                stale_pin,
            } = reply
            else {
                panic!("failure")
            };
            assert!(!stale_pin);
            assert_eq!(kind.to_string(), name);
            assert_eq!(
                CallErrorKind::from_guest(kind.into_guest(message)),
                (kind, "text".into())
            );
        }
    }
}
