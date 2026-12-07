//! The local device's lifecycle as a state machine.
//!
//! ```text
//! Fresh ──InitAccount──▶ Active
//!   │                     ▲  │
//!   └─BeginPairing─▶ Pairing ─Paired┘  └─Revoked─▶ Revoked
//!          │
//!          └─PairingFailed─▶ Fresh
//! ```
//!
//! The CLI persists this state and refuses vault operations unless the device
//! is `Active`.

use serde::{Deserialize, Serialize};

use crate::fsm::StateMachine;
use crate::keys::DeviceId;
use crate::{Error, Result};

/// Lifecycle state of this device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum DeviceState {
    /// No identity yet.
    Fresh,
    /// Waiting to be enrolled by another device.
    Pairing,
    /// Enrolled and usable.
    Active {
        /// Account.
        did: String,
        /// This device.
        device: DeviceId,
    },
    /// Revoked; must not be used.
    Revoked {
        /// Account.
        did: String,
        /// This device.
        device: DeviceId,
    },
}

/// Inputs to [`DeviceState`].
#[derive(Debug, Clone)]
pub enum DeviceEvent {
    /// A new account was created on this device.
    InitAccount {
        /// Account.
        did: String,
        /// This device.
        device: DeviceId,
    },
    /// Pairing started.
    BeginPairing,
    /// Pairing completed.
    Paired {
        /// Account.
        did: String,
        /// This device.
        device: DeviceId,
    },
    /// Pairing failed or was cancelled.
    PairingFailed,
    /// This device was found to be revoked.
    Revoked,
}

impl DeviceState {
    /// Returns the account and device if active, or an error otherwise.
    pub fn require_active(&self) -> Result<(&str, &DeviceId)> {
        match self {
            Self::Active { did, device } => Ok((did, device)),
            Self::Revoked { .. } => {
                Err(Error::NotAuthorized("this device has been revoked".into()))
            }
            _ => Err(Error::NotAuthorized(
                "this device is not set up; run `kist init` or `kist device join`".into(),
            )),
        }
    }
}

impl StateMachine for DeviceState {
    type Event = DeviceEvent;
    type Effect = ();

    fn state_name(&self) -> &'static str {
        match self {
            Self::Fresh => "Fresh",
            Self::Pairing => "Pairing",
            Self::Active { .. } => "Active",
            Self::Revoked { .. } => "Revoked",
        }
    }

    fn handle(self, event: DeviceEvent) -> Result<(Self, Vec<()>)> {
        let state = self.state_name();
        let next = match (self, event) {
            (Self::Fresh, DeviceEvent::InitAccount { did, device })
            | (Self::Pairing, DeviceEvent::Paired { did, device }) => Self::Active { did, device },
            (Self::Fresh, DeviceEvent::BeginPairing) => Self::Pairing,
            (Self::Pairing, DeviceEvent::PairingFailed) => Self::Fresh,
            (Self::Active { did, device }, DeviceEvent::Revoked) => Self::Revoked { did, device },
            (_, ev) => {
                return Err(Error::InvalidTransition {
                    state,
                    event: match ev {
                        DeviceEvent::InitAccount { .. } => "InitAccount",
                        DeviceEvent::BeginPairing => "BeginPairing",
                        DeviceEvent::Paired { .. } => "Paired",
                        DeviceEvent::PairingFailed => "PairingFailed",
                        DeviceEvent::Revoked => "Revoked",
                    },
                });
            }
        };
        Ok((next, vec![]))
    }

    fn is_terminal(&self) -> bool {
        matches!(self, Self::Revoked { .. })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_devices_cannot_be_initialised_twice() {
        let dev = DeviceId("d".into());
        let (s, _) = DeviceState::Fresh
            .handle(DeviceEvent::InitAccount {
                did: "did:a".into(),
                device: dev.clone(),
            })
            .unwrap();
        assert!(s.require_active().is_ok());
        assert!(
            s.clone()
                .handle(DeviceEvent::InitAccount {
                    did: "did:a".into(),
                    device: dev
                })
                .is_err()
        );
        let (s, _) = s.handle(DeviceEvent::Revoked).unwrap();
        assert!(s.require_active().is_err());
    }
}
