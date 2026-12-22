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
//!
//! Two devices of one account may rotate the same vault at once. Neither
//! replaces a record the other wrote: envelopes are keyed by the wrapping
//! device, item versions step over the other attempt's, and the entry in
//! step 4 is create-only, so exactly one attempt takes effect. The other
//! stops with an error, and never reports a removal that did not happen.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::crypto::SymmetricKey;
use crate::encoding::Bytes;
use crate::fsm::StateMachine;
use crate::membership::Role;
use crate::vault::{VaultKey, VaultRef};
use crate::{Error, Result};

mod vault_key_serde {
    use super::{Bytes, SymmetricKey, VaultKey, Zeroizing};
    use serde::{Deserialize as _, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(key: &VaultKey, s: S) -> Result<S::Ok, S::Error> {
        let b = Bytes(key.0.expose().to_vec());
        serde::Serialize::serialize(&b, s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<VaultKey, D::Error> {
        let mut bytes = Bytes::deserialize(d)?;
        let raw = Zeroizing::new(
            bytes
                .to_array("vault key")
                .map_err(serde::de::Error::custom)?,
        );
        zeroize::Zeroize::zeroize(&mut bytes.0);
        Ok(VaultKey(SymmetricKey::from_bytes(*raw)))
    }
}

/// What a rotation will do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    /// Vault being rotated.
    pub vault: VaultRef,
    /// Digest of the membership entry this plan was made from. The new
    /// epoch is only ever chained onto exactly this entry, so a change
    /// another device made meanwhile is never undone.
    pub base: [u8; 32],
    /// The epoch being created.
    pub new_epoch: u64,
    /// Its key.
    #[serde(with = "vault_key_serde")]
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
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

/// Alias for persisted rotation state stored in [`crate::ports::TrustStore`].
pub type RotationPlan = Rotation;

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
    /// Plans a rotation from the current epoch, whose newest membership
    /// entry has the digest `base`. Items are flagged for rotation if anyone
    /// is removed, or if `compromised` (a device that could read them was
    /// revoked).
    #[must_use]
    pub fn plan(
        vault: VaultRef,
        base: [u8; 32],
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
            base,
            new_epoch: current_epoch.saturating_add(1),
            new_key: VaultKey::generate(),
            removed,
            members,
            expiries,
            flag_items,
        })
    }

    /// Returns the underlying [`Plan`] unless rotation is already `Done`.
    #[must_use]
    pub fn plan_ref(&self) -> Option<&Plan> {
        match self {
            Self::Planned(p)
            | Self::RevokingAccess(p)
            | Self::WrappingKeys(p)
            | Self::Reencrypting(p)
            | Self::Activating(p) => Some(p),
            Self::Done { .. } => None,
        }
    }

    /// Returns the vault reference for this rotation, unless `Done`.
    #[must_use]
    pub fn vault(&self) -> Option<&VaultRef> {
        self.plan_ref().map(|p| &p.vault)
    }

    /// Returns the target epoch of this rotation.
    #[must_use]
    pub fn target_epoch(&self) -> u64 {
        match self {
            Self::Done { epoch } => *epoch,
            _ => self.plan_ref().expect("non-Done has plan").new_epoch,
        }
    }

    /// Re-emits the in-flight effect for an interrupted non-terminal state so
    /// a driver can resume safely without repeating earlier steps.
    #[must_use]
    pub fn resume_effect(&self) -> Option<RotationEffect> {
        match self {
            Self::RevokingAccess(p) => Some(RotationEffect::RevokeSpaceAccess {
                vault: p.vault.clone(),
                dids: p.removed.clone(),
            }),
            Self::WrappingKeys(p) => Some(RotationEffect::WrapKeys {
                vault: p.vault.clone(),
                epoch: p.new_epoch,
                key: p.new_key.clone(),
                members: p.members.keys().cloned().collect(),
            }),
            Self::Reencrypting(p) => Some(RotationEffect::Reencrypt {
                vault: p.vault.clone(),
                epoch: p.new_epoch,
                key: p.new_key.clone(),
                flag_items: p.flag_items,
            }),
            Self::Activating(p) => Some(RotationEffect::Activate {
                vault: p.vault.clone(),
                epoch: p.new_epoch,
                key: p.new_key.clone(),
                members: p.members.clone(),
                expiries: p.expiries.clone(),
            }),
            Self::Planned(_) | Self::Done { .. } => None,
        }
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
            [0; 32],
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

    #[test]
    fn rotation_states_round_trip_through_json_and_resume_effects() {
        let vault = VaultRef::parse(
            "at:space/did:plc:aaaaaaaaaaaaaaaaaaaaaaaa/academy.rawkode.dern.vault/v",
        )
        .unwrap();
        let members = BTreeMap::from([
            ("did:plc:aaaaaaaaaaaaaaaaaaaaaaaa".to_owned(), Role::Owner),
            ("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb".to_owned(), Role::Writer),
        ]);
        let mut rot = Rotation::plan(
            vault,
            [0; 32],
            2,
            members,
            BTreeMap::from([("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb".to_owned(), 5_000)]),
            vec!["did:plc:bbbbbbbbbbbbbbbbbbbbbbbb".into()],
            true,
        );
        assert!(rot.resume_effect().is_none());
        let expected_names = [
            "RevokingAccess",
            "WrappingKeys",
            "Reencrypting",
            "Activating",
        ];
        let mut event = RotationEvent::Start;
        for name in expected_names {
            let (next, _) = rot.handle(event).unwrap();
            assert_eq!(next.state_name(), name);
            let encoded = serde_json::to_vec(&next).unwrap();
            let decoded: Rotation = serde_json::from_slice(&encoded).unwrap();
            assert_eq!(decoded, next);
            assert!(decoded.resume_effect().is_some());
            assert_eq!(decoded.target_epoch(), 3);
            rot = decoded;
            event = RotationEvent::Applied;
        }
        let (done, fx) = rot.handle(RotationEvent::Applied).unwrap();
        assert!(fx.is_empty());
        assert!(done.is_terminal());
        assert!(done.resume_effect().is_none());
        let encoded = serde_json::to_vec(&done).unwrap();
        let decoded: Rotation = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(decoded, done);
    }
}
