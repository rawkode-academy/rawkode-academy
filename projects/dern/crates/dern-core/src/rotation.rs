//! Key rotation as a state machine.
//!
//! Rotation runs when a member is removed or a device is revoked. The order
//! of steps is chosen so that readers never see a half-rotated vault:
//!
//! ```text
//! RevokingAccess ─▶ WrappingKeys ─▶ Reencrypting ─▶ Activating ─▶ Done
//! ```
//!
//! 1. Revoke space access for removed members, so the PDS stops serving them.
//! 2. Wrap the new epoch's key to every remaining member's devices and
//!    account key.
//! 3. Re-encrypt every item under the new key as a new version in the
//!    owner's repo, flagging items a removed party could read as
//!    `needs_rotation`.
//! 4. Append the membership entry that makes the new epoch current. Until this
//!    lands, readers ignore the new epoch's records and keep using the old one.

use std::collections::BTreeMap;

use crate::fsm::StateMachine;
use crate::membership::Role;
use crate::vault::{VaultKey, VaultRef};
use crate::{Error, Result};

/// What a rotation will do.
#[derive(Debug, Clone)]
pub struct Plan {
    /// Vault being rotated.
    pub vault: VaultRef,
    /// The epoch being created.
    pub new_epoch: u64,
    /// Its key.
    pub new_key: VaultKey,
    /// Accounts losing access.
    pub removed: Vec<String>,
    /// Members after rotation.
    pub members: BTreeMap<String, Role>,
    /// Expiry times carried over for remaining members.
    pub expiries: BTreeMap<String, u64>,
    /// Whether removed parties could read existing items.
    pub flag_items: bool,
}

/// Rotation state. Each non-terminal state names the step in progress.
#[derive(Debug, Clone)]
pub enum Rotation {
    /// Ready to start.
    Planned(Plan),
    /// Waiting for space access to be revoked.
    RevokingAccess(Plan),
    /// Waiting for the new key to be wrapped to remaining members.
    WrappingKeys(Plan),
    /// Waiting for items to be re-encrypted.
    Reencrypting(Plan),
    /// Waiting for the membership entry that activates the epoch.
    Activating(Plan),
    /// Finished.
    Done {
        /// The epoch now in force.
        epoch: u64,
    },
}

/// Inputs to [`Rotation`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RotationEvent {
    /// Begin the rotation.
    Start,
    /// The driver finished the last requested effect.
    Applied,
}

/// Work [`Rotation`] asks its driver to do.
#[derive(Debug, Clone)]
pub enum RotationEffect {
    /// Remove these accounts from the space's member list.
    RevokeSpaceAccess {
        /// Vault.
        vault: VaultRef,
        /// Accounts to remove.
        dids: Vec<String>,
    },
    /// Wrap `key` to every device and account key of `members`.
    WrapKeys {
        /// Vault.
        vault: VaultRef,
        /// Epoch.
        epoch: u64,
        /// Key to wrap.
        key: VaultKey,
        /// Recipients.
        members: Vec<String>,
    },
    /// Re-encrypt every item under `key` as a new version.
    Reencrypt {
        /// Vault.
        vault: VaultRef,
        /// Epoch.
        epoch: u64,
        /// Key.
        key: VaultKey,
        /// Mark items as needing their secrets rotated.
        flag_items: bool,
    },
    /// Append the membership entry for the new epoch.
    Activate {
        /// Vault.
        vault: VaultRef,
        /// Epoch.
        epoch: u64,
        /// Key, to encrypt the vault name.
        key: VaultKey,
        /// Members after rotation.
        members: BTreeMap<String, Role>,
        /// Expiry times of remaining members.
        expiries: BTreeMap<String, u64>,
    },
}

impl Rotation {
    /// Plans a rotation from the current epoch. Items are flagged for
    /// rotation if anyone is removed, or if `compromised` (a device that
    /// could read them was revoked).
    #[must_use]
    pub fn plan(
        vault: VaultRef,
        current_epoch: u64,
        members: BTreeMap<String, Role>,
        expiries: BTreeMap<String, u64>,
        removed: Vec<String>,
        compromised: bool,
    ) -> Self {
        let flag_items = compromised || !removed.is_empty();
        let keep = |d: &String| !removed.contains(d);
        let members = members.into_iter().filter(|(d, _)| keep(d)).collect();
        let expiries = expiries.into_iter().filter(|(d, _)| keep(d)).collect();
        Self::Planned(Plan {
            vault,
            new_epoch: current_epoch.saturating_add(1),
            new_key: VaultKey::generate(),
            removed,
            members,
            expiries,
            flag_items,
        })
    }
}

impl StateMachine for Rotation {
    type Event = RotationEvent;
    type Effect = RotationEffect;

    fn state_name(&self) -> &'static str {
        match self {
            Self::Planned(_) => "Planned",
            Self::RevokingAccess(_) => "RevokingAccess",
            Self::WrappingKeys(_) => "WrappingKeys",
            Self::Reencrypting(_) => "Reencrypting",
            Self::Activating(_) => "Activating",
            Self::Done { .. } => "Done",
        }
    }

    fn handle(self, event: RotationEvent) -> Result<(Self, Vec<RotationEffect>)> {
        let state = self.state_name();
        let invalid = |event: &'static str| Error::InvalidTransition { state, event };
        match (self, event) {
            (Self::Planned(p), RotationEvent::Start) => {
                let effect = RotationEffect::RevokeSpaceAccess {
                    vault: p.vault.clone(),
                    dids: p.removed.clone(),
                };
                Ok((Self::RevokingAccess(p), vec![effect]))
            }
            (Self::RevokingAccess(p), RotationEvent::Applied) => {
                let effect = RotationEffect::WrapKeys {
                    vault: p.vault.clone(),
                    epoch: p.new_epoch,
                    key: p.new_key.clone(),
                    members: p.members.keys().cloned().collect(),
                };
                Ok((Self::WrappingKeys(p), vec![effect]))
            }
            (Self::WrappingKeys(p), RotationEvent::Applied) => {
                let effect = RotationEffect::Reencrypt {
                    vault: p.vault.clone(),
                    epoch: p.new_epoch,
                    key: p.new_key.clone(),
                    flag_items: p.flag_items,
                };
                Ok((Self::Reencrypting(p), vec![effect]))
            }
            (Self::Reencrypting(p), RotationEvent::Applied) => {
                let effect = RotationEffect::Activate {
                    vault: p.vault.clone(),
                    epoch: p.new_epoch,
                    key: p.new_key.clone(),
                    members: p.members.clone(),
                    expiries: p.expiries.clone(),
                };
                Ok((Self::Activating(p), vec![effect]))
            }
            (Self::Activating(p), RotationEvent::Applied) => {
                Ok((Self::Done { epoch: p.new_epoch }, vec![]))
            }
            (_, RotationEvent::Start) => Err(invalid("Start")),
            (_, RotationEvent::Applied) => Err(invalid("Applied")),
        }
    }

    fn is_terminal(&self) -> bool {
        matches!(self, Self::Done { .. })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsm;

    #[test]
    fn steps_through_rotation_in_order() {
        let vault = VaultRef::parse("at:space/did:plc:a/academy.rawkode.dern.vault/v").unwrap();
        let members = BTreeMap::from([
            ("did:plc:a".to_owned(), Role::Owner),
            ("did:plc:b".to_owned(), Role::Writer),
        ]);
        let rot = Rotation::plan(
            vault,
            1,
            members,
            BTreeMap::new(),
            vec!["did:plc:b".into()],
            false,
        );
        let (rot, effects) = fsm::run(
            rot,
            [
                RotationEvent::Start,
                RotationEvent::Applied,
                RotationEvent::Applied,
                RotationEvent::Applied,
                RotationEvent::Applied,
            ],
        )
        .unwrap();
        assert!(rot.is_terminal());
        let kinds: Vec<&str> = effects
            .iter()
            .map(|e| match e {
                RotationEffect::RevokeSpaceAccess { .. } => "revoke",
                RotationEffect::WrapKeys { members, .. } => {
                    assert_eq!(members, &["did:plc:a".to_owned()]);
                    "wrap"
                }
                RotationEffect::Reencrypt { flag_items, .. } => {
                    assert!(flag_items);
                    "reencrypt"
                }
                RotationEffect::Activate { epoch, .. } => {
                    assert_eq!(*epoch, 2);
                    "activate"
                }
            })
            .collect();
        assert_eq!(kinds, ["revoke", "wrap", "reencrypt", "activate"]);
        assert!(rot.handle(RotationEvent::Applied).is_err());
    }
}
