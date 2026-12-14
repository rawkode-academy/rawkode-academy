//! Recovery edits are short-lived, local and tied to one signed set.
//! Never persist a proof, PRF or the unwrapped account keys.
use super::{Engine, RecoveryRotation};
use crate::crypto::{KemPublicKey, VerifyingKey};
use crate::keys::{AccountKeys, DeviceKind};
use crate::ports::{Clock, Network, RecordPrecondition, TrustStore};
use crate::recovery_prf::{Factor, Proof, RecoverySet, prf_input};
use crate::{Error, Result, nsid};

/// A verified view of recovery credentials on an active, pinned full device.
pub struct RecoveryEdit {
    did: String,
    rp: String,
    root: VerifyingKey,
    kem: KemPublicKey,
    set: RecoverySet,
    proven: Vec<Factor>,
    keys: Option<AccountKeys>,
}

impl RecoveryEdit {
    /// Account-scoped identifiers in enrolment order.
    #[must_use]
    pub fn handles(&self) -> Vec<String> {
        self.set.handles()
    }

    /// Opaque identifier for this signed snapshot, for stale UI checks.
    #[must_use]
    pub fn revision(&self) -> String {
        self.set.revision()
    }

    /// Reject stale confirmations, including a switch to another account.
    pub fn check_revision(&self, expected: &str) -> Result<()> {
        if self.revision() != expected {
            return Err(Error::Protocol(
                "recovery passkeys changed, refresh and retry".into(),
            ));
        }
        Ok(())
    }

    /// Verify both the assertion and the ability to open this account's keys.
    /// Returns the selected handle, so a test can identify an unknown passkey.
    pub fn prove(&mut self, proof: Proof<'_>) -> Result<String> {
        if proof.challenge.rp != self.rp {
            return Err(Error::Protocol("unexpected recovery RP".into()));
        }
        let (keys, factor) = self.set.prove(&self.did, &self.root, proof)?;
        if keys.account().public_key() != self.kem {
            return Err(Error::Protocol("wrong recovery account key".into()));
        }
        let handle = factor.handle();
        if self.proven.iter().any(|f| f.handle() == handle) {
            return Err(Error::Protocol(
                "choose a different retained passkey".into(),
            ));
        }
        self.keys = Some(keys);
        self.proven.push(factor);
        Ok(handle)
    }
}

impl<N: Network, T: TrustStore, C: Clock> Engine<N, T, C> {
    /// Load the current signed recovery set without creating or certifying a device.
    pub async fn recovery_edit(&self, rp: &str) -> Result<RecoveryEdit> {
        let did = &self.me.did;
        if self.trust.travel_state().await?.enabled {
            return Err(Error::TravelModeActive {
                vault: super::PERSONAL_SKEY.into(),
            });
        }
        if !self.is_confirmed(did).await? {
            return Err(Error::NotAuthorized("account root is not pinned".into()));
        }
        let verified = self.confirmed_account(did).await?;
        if self.me.kind != DeviceKind::Full || !verified.devices.contains_key(&self.me.device.id())
        {
            return Err(Error::NotAuthorized("active full device required".into()));
        }
        let personal = Self::personal_vault(did)?;
        let snapshot = self.net.snapshot(&personal, None).await?;
        if snapshot.vault != personal {
            return Err(Error::Protocol("unexpected recovery vault".into()));
        }
        let set = RecoverySet::from_snapshot(&snapshot, did, &verified.root, &prf_input(did, rp))?;
        set.observe(&self.trust, &prf_input(did, rp), &verified.root)
            .await?;
        Ok(RecoveryEdit {
            did: did.clone(),
            rp: rp.into(),
            root: verified.root,
            kem: verified.account_key,
            set,
            proven: Vec::new(),
            keys: None,
        })
    }

    /// Append a verified credential without changing any previous envelope or vault key.
    pub async fn add_recovery_passkey(&self, mut edit: RecoveryEdit, new: Factor) -> Result<()> {
        let keys = edit
            .keys
            .as_ref()
            .ok_or_else(|| Error::NotAuthorized("verify a current passkey".into()))?;
        let current = self.recovery_edit(&edit.rp).await?;
        current.check_revision(&edit.revision())?;
        let personal = Self::personal_vault(&edit.did)?;
        edit.set.append(&edit.did, &edit.rp, keys, &new)?;
        let record = Self::record(
            nsid::PASSKEY_RECOVERY,
            edit.set.append_rkey(&edit.root),
            &edit.set,
        );
        self.put_record_if_match(&personal, &record, RecordPrecondition::MustNotExist)
            .await?;
        self.recovery_edit(&edit.rp)
            .await?
            .check_revision(&edit.revision())
    }

    /// Retire a credential and optionally replace it. Each survivor must have
    /// opened its own envelope so it can protect the newly generated keys.
    /// Owned vaults that could not be rotated are listed in the result.
    pub async fn retire_recovery_passkey(
        &self,
        edit: RecoveryEdit,
        target: &str,
        replacement: Option<Factor>,
    ) -> Result<RecoveryRotation> {
        let revision = edit.revision();
        let mut handles = edit.handles();
        if !handles.iter().any(|id| id == target)
            || replacement
                .as_ref()
                .is_some_and(|f| handles.contains(&f.handle()))
        {
            return Err(Error::Protocol(
                "unknown target or duplicate replacement".into(),
            ));
        }
        handles.retain(|id| id != target);
        if handles.is_empty() && replacement.is_none() {
            return Err(Error::NotAuthorized(
                "cannot remove the last recovery passkey".into(),
            ));
        }
        let keys = edit
            .keys
            .ok_or_else(|| Error::NotAuthorized("verify a current passkey".into()))?;
        let mut retained = edit.proven;
        if handles.is_empty() {
            // The sole current credential authorised its own replacement.
            retained.clear();
        } else {
            if retained.len() != handles.len()
                || retained.iter().any(|f| !handles.contains(&f.handle()))
            {
                return Err(Error::NotAuthorized(
                    "verify every passkey you are keeping".into(),
                ));
            }
            retained.sort_by_key(|f| handles.iter().position(|id| id == &f.handle()));
        }
        retained.extend(replacement);
        self.recovery_edit(&edit.rp)
            .await?
            .check_revision(&revision)?;
        self.rotate_recovery(&keys, &edit.rp, &retained, Some(&revision))
            .await
    }
}
