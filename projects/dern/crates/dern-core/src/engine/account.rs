//! Account creation, recovery, root-key rotation, device certification, and
//! trust-anchor verification.

use std::collections::{BTreeMap, BTreeSet};

use super::identity::check_identity_in;
use super::{CONTACTS_ITEM, Engine, PERSONAL_SKEY};
use crate::bundle::TrustAnchor;
use crate::cert::{self, AccountRecords, VerifiedAccount};
use crate::crypto::VerifyingKey;
use crate::identity;
use crate::item::{self, ItemPlaintext, ItemType};
use crate::keys::{AccountKeys, DeviceId, DeviceKeys, DeviceKind, DevicePublic, LocalIdentity};
use crate::membership::Role;
use crate::nsid;
use crate::pairing::Certifier;
use crate::ports::{Clock, Network, PinStore, RollbackStore, SpacePolicy, TravelStore, TrustStore};
use crate::records::{DeviceRecord, EnvelopeRecord, RootRecord, RootRotationRecord};
use crate::recovery_prf::{Factor, Proof, RecoverySet};
use crate::vault::{self, Recipient, VaultRef};
use crate::view::VaultView;
use crate::{Error, Result};

/// What [`Engine::revoke_device`] did.
#[derive(Debug, Default)]
pub struct RevokeOutcome {
    /// Vaults rotated to a new key.
    pub rotated: Vec<VaultRef>,
    /// Vaults that could not be rotated, with the reason. They stay readable
    /// by the revoked device until rotated.
    pub failed: Vec<(VaultRef, String)>,
}

/// What replacing or retiring recovery passkeys did.
#[derive(Debug)]
pub struct RecoveryRotation {
    /// The signed transition from the old root key to the new one.
    pub record: RootRotationRecord,
    /// Vaults this account owns that were rotated to a new key.
    pub rotated: Vec<VaultRef>,
    /// Vaults this account owns that could not be rotated, with the reason.
    /// The old account key still opens their current epoch until they are
    /// rotated.
    pub failed: Vec<(VaultRef, String)>,
    /// Vaults other accounts own. The old account key opens their current
    /// epoch until their owner rotates them.
    pub shared: Vec<VaultRef>,
}

/// Checks local trust pins and remembered revocations using only [`PinStore`]
/// and [`RollbackStore`].
pub(super) async fn load_pin_and_revocations<S: PinStore + RollbackStore>(
    trust: &S,
    did: &str,
) -> Result<(Option<VerifyingKey>, BTreeSet<DeviceId>)> {
    let pinned = trust.pinned_root(did).await?;
    let remembered = trust.revocations(did).await?;
    Ok((pinned, remembered))
}

/// Reads the local Travel Mode enabled state using only [`TravelStore`].
async fn is_travel_mode_enabled<S: TravelStore>(trust: &S) -> Result<bool> {
    Ok(trust.travel_state().await?.enabled)
}

impl<N: Network, T: TrustStore, C: Clock> Engine<N, T, C> {
    pub(super) fn personal_vault(did: &str) -> Result<VaultRef> {
        VaultRef::parse(&format!(
            "at:space/{did}/{}/{PERSONAL_SKEY}",
            nsid::VAULT_SPACE
        ))
    }

    /// Synthetic account fixture for tests that exercise other protocols.
    #[cfg(any(test, feature = "test-support"))]
    pub async fn test_account(
        net: N,
        trust: T,
        clock: C,
        device_name: &str,
    ) -> Result<(Self, AccountKeys)> {
        cert::validate_device_name(device_name)?;
        Self::ensure_new_account(&net).await?;
        let keys = AccountKeys::generate();
        let (engine, _) = Self::bootstrap(net, trust, clock, keys.clone(), device_name).await?;
        Ok((engine, keys))
    }

    /// Fails with [`Error::AccountExists`] if `net`'s account already has
    /// an identity space holding any identity record or head. Run it before
    /// enrolling a credential, so that nothing is shown or written for an
    /// account that is already set up.
    ///
    /// This guards against mistakes, not attackers: a PDS that hides the
    /// space can still make an account look new, but then the old devices
    /// will refuse the new root because they pinned the old one.
    pub async fn ensure_new_account(net: &N) -> Result<()> {
        let did = net.did();
        match net.identity_records(did).await {
            Ok(served) if !identity::is_empty(did, &served) => Err(Error::AccountExists {
                did: did.to_owned(),
            }),
            Ok(_) | Err(Error::NotFound(_)) => Ok(()),
            Err(e) => Err(e),
        }
    }

    async fn bootstrap(
        net: N,
        trust: T,
        clock: C,
        account: AccountKeys,
        device_name: &str,
    ) -> Result<(Self, VaultRef)> {
        let device = DeviceKeys::generate();
        let did = net.did().to_owned();
        let now = clock.now();
        let root = cert::sign_root(&did, &account, now);
        let cert = cert::certify_device(
            &did,
            account.root(),
            &device.public(),
            device_name,
            DeviceKind::Full,
            now,
        )?;
        let root_key = account.root().verifying_key();
        drop(account);
        net.create_identity_space().await?;
        let me = LocalIdentity {
            did: did.clone(),
            device,
            kind: DeviceKind::Full,
            name: device_name.into(),
            account: None,
        };
        let engine = Self::new(net, trust, clock, me);
        engine
            .publish_identity(|current| {
                if current.root.is_some() || !current.devices.is_empty() {
                    return Err(Error::AccountExists { did: did.clone() });
                }
                Ok(AccountRecords {
                    root: Some(root.clone()),
                    devices: vec![cert.clone()],
                    ..AccountRecords::default()
                })
            })
            .await?;
        engine.trust.pin_root(&did, &root_key).await?;
        let personal = engine
            .create_vault("Personal", SpacePolicy::Personal, Some(PERSONAL_SKEY))
            .await?;
        Ok((engine, personal))
    }

    /// Register independent passkeys without publishing credential IDs or PRF results.
    /// Each factor must have completed an assertion after registration.
    pub async fn init_with_passkeys(
        net: N,
        trust: T,
        clock: C,
        rp: &str,
        factors: &[Factor],
        device_name: &str,
    ) -> Result<Self> {
        cert::validate_device_name(device_name)?;
        Self::ensure_new_account(&net).await?;
        let account = AccountKeys::generate();
        let set = RecoverySet::seal(net.did(), rp, &account, factors)?;
        let root = account.root().verifying_key();
        // Device certificates are public. Keep the descriptive label local.
        let (mut engine, personal) = Self::bootstrap(net, trust, clock, account, "Device").await?;
        device_name.clone_into(&mut engine.me.name);
        engine
            .publish_recovery_set(&personal, rp, &root, &set)
            .await?;
        Ok(engine)
    }

    // Require a complete, verifiable read-back even when the PDS reports
    // success. A later withholding attack still needs independent backups.
    pub(super) async fn publish_recovery_set(
        &self,
        personal: &VaultRef,
        rp: &str,
        root: &VerifyingKey,
        set: &RecoverySet,
    ) -> Result<()> {
        self.put_record_if_match(
            personal,
            &Self::record(nsid::PASSKEY_RECOVERY, RecoverySet::rkey(root), set),
            crate::ports::RecordPrecondition::MustNotExist,
        )
        .await?;
        let snapshot = self.net.snapshot(personal, None).await?;
        if snapshot.vault != *personal {
            return Err(Error::Protocol("unexpected recovery vault".into()));
        }
        let did = &self.me.did;
        let received = RecoverySet::from_snapshot(
            &snapshot,
            did,
            root,
            &crate::recovery_prf::prf_input(did, rp),
        )?;
        if received.revision() != set.revision() {
            return Err(Error::Protocol(
                "unexpected recovery set on read-back".into(),
            ));
        }
        received
            .observe(&self.trust, &crate::recovery_prf::prf_input(did, rp), root)
            .await
    }

    /// Recover with one independent passkey. Never fall back to a password.
    /// Supply an independently confirmed current anchor to reject stale roots before enrolment.
    pub async fn recover_with_passkey(
        net: N,
        trust: T,
        clock: C,
        proof: Proof<'_>,
        device_name: &str,
        expected: Option<&TrustAnchor>,
    ) -> Result<(Self, Vec<(VaultRef, String)>)> {
        cert::validate_device_name(device_name)?;
        let did = net.did().to_owned();
        let verified = check_identity_in(&net, &trust, &did).await?.account;
        let pinned = trust.pinned_root(&did).await?;
        if expected
            .is_some_and(|anchor| TrustAnchor::for_root(&did, verified.root.as_slice()) != *anchor)
        {
            return Err(Error::NotAuthorized(
                "account does not match the confirmed trust anchor".into(),
            ));
        }
        let personal = Self::personal_vault(&did)?;
        let snapshot = net.snapshot(&personal, None).await?;
        if snapshot.vault != personal {
            return Err(Error::Protocol("unexpected recovery vault".into()));
        }
        let scope = proof.challenge.input();
        let set = RecoverySet::from_snapshot(&snapshot, &did, &verified.root, &scope)?;
        let account = set.recover(&did, &verified.root, proof)?;
        set.observe(&trust, &scope, &verified.root).await?;
        if account.account().public_key() != verified.account_key {
            return Err(Error::Protocol("wrong recovery account key".into()));
        }
        let (mut engine, failed) = Self::recover_with_account(
            net,
            trust,
            clock,
            account,
            &verified,
            pinned.as_ref(),
            "Device",
        )
        .await?;
        device_name.clone_into(&mut engine.me.name);
        Ok((engine, failed))
    }

    /// Re-authenticate a sensitive operation on a pinned, active full device.
    pub async fn authorise_passkey(&self, proof: Proof<'_>) -> Result<AccountKeys> {
        let did = &self.me.did;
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
        let scope = proof.challenge.input();
        let set = RecoverySet::from_snapshot(&snapshot, did, &verified.root, &scope)?;
        let account = set.recover(did, &verified.root, proof)?;
        set.observe(&self.trust, &scope, &verified.root).await?;
        if account.account().public_key() != verified.account_key {
            return Err(Error::Protocol("wrong recovery account key".into()));
        }
        Ok(account)
    }

    /// Replace the complete set after fresh user verification. Publish and
    /// read back the new envelopes before switching roots. Never reuse an
    /// epoch for future writes just because the account key changed.
    pub async fn replace_passkeys(
        &self,
        proof: Proof<'_>,
        rp: &str,
        factors: &[Factor],
    ) -> Result<RecoveryRotation> {
        let old = self.authorise_passkey(proof).await?;
        self.rotate_recovery(&old, rp, factors, None).await
    }

    /// Publishes a new recovery set and root, then rotates every vault this
    /// account owns. Retiring a credential must always take effect, so a
    /// vault that cannot be rotated (one owned by another account, or one
    /// with a member that does not verify) never stops the new set or root
    /// from being published: owned vaults that fail are reported instead.
    pub(super) async fn rotate_recovery(
        &self,
        old: &AccountKeys,
        rp: &str,
        factors: &[Factor],
        expected: Option<&str>,
    ) -> Result<RecoveryRotation> {
        let did = &self.me.did;
        let next = AccountKeys::generate();
        let root = next.root().verifying_key();
        let set = RecoverySet::seal(did, rp, &next, factors)?;
        if self.trust.travel_state().await?.enabled {
            return Err(Error::TravelModeActive {
                vault: PERSONAL_SKEY.into(),
            });
        }
        let personal = Self::personal_vault(did)?;
        self.publish_recovery_set(&personal, rp, &root, &set)
            .await?;
        if let Some(revision) = expected {
            self.recovery_edit(rp).await?.check_revision(revision)?;
        }
        let root_rotation = self.rotate_root_key(old, &next).await;
        // Once the new root is out, the old roots' recovery envelopes must
        // go, even when a later step of the root rotation failed: they would
        // still give a retired credential the old root's seed.
        let deleted = if root_rotation.is_ok() || self.root_is_published(&root).await {
            self.delete_superseded_recovery(&personal, &root).await
        } else {
            Ok(())
        };
        let record = root_rotation?;
        let mut rotated = Vec::new();
        let mut failed = Vec::new();
        if let Err(e) = deleted {
            failed.push((
                personal.clone(),
                format!("superseded recovery envelopes were not deleted: {e}"),
            ));
        }
        let mut vaults = self.list_vaults().await?;
        if !vaults.contains(&personal) {
            vaults.push(personal);
        }
        // Vaults another account owns are rotated by their owner; the new
        // account key was wrapped into them by `rotate_root_key`.
        let (owned, shared): (Vec<_>, Vec<_>) =
            vaults.into_iter().partition(|v| v.authority() == did);
        for vault in &owned {
            let result = async {
                let view = self.open_for_rotation(vault).await?;
                self.require_authority_owner(&view)?;
                // A rotation opened this way does not refuse expired grants,
                // so it must remove them rather than wrap them the new key.
                let expired = view.log.expired(self.clock.now());
                self.run_rotation(&view, expired, true).await
            }
            .await;
            match result {
                Ok(_) => rotated.push(vault.clone()),
                Err(e) => failed.push((vault.clone(), e.to_string())),
            }
        }
        for vault in owned.iter().chain(&shared) {
            if let Err(e) = self.delete_superseded_envelopes(vault).await {
                failed.push((
                    vault.clone(),
                    format!("envelopes for the old account key were not deleted: {e}"),
                ));
            }
        }
        Ok(RecoveryRotation {
            record,
            rotated,
            failed,
            shared,
        })
    }

    /// Deletes this account's own envelopes for its old account key from
    /// `vault`, once `rotate_root_key` and the rotation after it wrapped the
    /// same vault keys to the new one. An epoch whose key this device does
    /// not hold keeps its envelope, since nothing replaces it.
    async fn delete_superseded_envelopes(&self, vault: &VaultRef) -> Result<()> {
        let did = &self.me.did;
        let device = self.me.device.id();
        let own: Vec<(String, EnvelopeRecord)> = self
            .own_records(vault)
            .await?
            .into_iter()
            .filter(|raw| raw.collection == nsid::ENVELOPE)
            .filter_map(|raw| Some((raw.rkey.clone(), raw.parse::<EnvelopeRecord>().ok()?)))
            .filter(|(_, env)| env.recipient_did == *did && env.recipient_device.is_none())
            .collect();
        let current = |epoch| EnvelopeRecord::rkey_for(epoch, did, None, &device);
        let replaced: BTreeSet<u64> = own
            .iter()
            .filter(|(rkey, env)| *rkey == current(env.epoch))
            .map(|(_, env)| env.epoch)
            .collect();
        for (rkey, env) in &own {
            if replaced.contains(&env.epoch) && *rkey != current(env.epoch) {
                self.delete_record(vault, nsid::ENVELOPE, rkey).await?;
            }
        }
        Ok(())
    }

    /// Whether `root` is this account's root now: pinned on this device, or
    /// published on the PDS. Only this device holds its seed to sign it.
    async fn root_is_published(&self, root: &VerifyingKey) -> bool {
        if self
            .trust
            .pinned_root(&self.me.did)
            .await
            .is_ok_and(|pinned| pinned.as_ref() == Some(root))
        {
            return true;
        }
        self.verified_account(&self.me.did)
            .await
            .is_ok_and(|account| account.root == *root)
    }

    /// Deletes the recovery envelopes of every root but `root`. A retired
    /// credential still opens the envelopes of the roots it protected, and
    /// with them the old root's seed, which could sign a forked rotation for
    /// peers that still pin that root.
    async fn delete_superseded_recovery(
        &self,
        personal: &VaultRef,
        root: &VerifyingKey,
    ) -> Result<()> {
        let current = RecoverySet::rkey(root);
        let generations = format!("{current}.");
        let snapshot = self.net.snapshot(personal, None).await?;
        let superseded: Vec<String> = snapshot
            .repos
            .iter()
            .filter(|repo| repo.did == self.me.did)
            .flat_map(|repo| &repo.records)
            .filter(|rec| {
                rec.collection == nsid::PASSKEY_RECOVERY
                    && rec.rkey != current
                    && !rec.rkey.starts_with(&generations)
            })
            .map(|rec| rec.rkey.clone())
            .collect();
        for rkey in superseded {
            self.delete_record(personal, nsid::PASSKEY_RECOVERY, &rkey)
                .await?;
        }
        Ok(())
    }

    async fn recover_with_account(
        net: N,
        trust: T,
        clock: C,
        account: AccountKeys,
        verified: &VerifiedAccount,
        pinned: Option<&VerifyingKey>,
        device_name: &str,
    ) -> Result<(Self, Vec<(VaultRef, String)>)> {
        let did = net.did().to_owned();
        if verified.root != account.root().verifying_key() {
            return Err(Error::Protocol(
                "recovery credentials do not match this account".into(),
            ));
        }
        match pinned {
            Some(old_pin) if *old_pin != verified.root => {
                trust.set_pinned_root(&did, old_pin, &verified.root).await?;
            }
            Some(_) => {}
            None => {
                trust.pin_root(&did, &verified.root).await?;
            }
        }
        if !verified.revoked.is_empty() {
            trust.remember_revocations(&did, &verified.revoked).await?;
        }
        let device = DeviceKeys::generate();
        let cert = cert::certify_device(
            &did,
            account.root(),
            &device.public(),
            device_name,
            DeviceKind::Full,
            clock.now(),
        )?;
        let me = LocalIdentity {
            did,
            device,
            kind: DeviceKind::Full,
            name: device_name.into(),
            account: Some(account),
        };
        let mut engine = Self::new(net, trust, clock, me);
        engine
            .publish_identity(|mut current| {
                current.devices.push(cert.clone());
                Ok(current)
            })
            .await?;
        let mut failed = Vec::new();
        for vault in engine.list_vaults().await? {
            if let Err(e) = engine.open_vault(&vault).await {
                failed.push((vault, e.to_string()));
            }
        }
        engine.me.account = None;
        Ok((engine, failed))
    }

    /// Simulate access to test account keys on a fresh device.
    #[cfg(any(test, feature = "test-support"))]
    pub async fn test_recover(
        net: N,
        trust: T,
        clock: C,
        keys: &AccountKeys,
        device_name: &str,
    ) -> Result<(Self, Vec<(VaultRef, String)>)> {
        cert::validate_device_name(device_name)?;
        let account = keys.clone();
        let did = net.did().to_owned();
        let verified = check_identity_in(&net, &trust, &did).await?.account;
        let pinned = trust.pinned_root(&did).await?;
        if verified.root != account.root().verifying_key() {
            return Err(Error::Protocol(
                "the account keys do not match the verified identity".into(),
            ));
        }
        Self::recover_with_account(
            net,
            trust,
            clock,
            account,
            &verified,
            pinned.as_ref(),
            device_name,
        )
        .await
    }

    /// Rotates this account's root and account keys from `old_account` to
    /// `new_account`: publishes a signed [`RootRotationRecord`], publishes the
    /// new [`RootRecord`], re-certifies active root-issued devices and
    /// revocations under `new_account.root()`, updates the local root pin, and
    /// wraps every vault key this device holds, of past epochs too, to the
    /// new account key in all openable writable vaults.
    pub async fn rotate_root_key(
        &self,
        old_account: &AccountKeys,
        new_account: &AccountKeys,
    ) -> Result<RootRotationRecord> {
        self.check_account_keys(old_account).await?;
        let old_vk = old_account.root().verifying_key();
        let new_vk = new_account.root().verifying_key();
        if old_vk == new_vk {
            return Err(Error::Protocol(
                "new root key matches the current root key".into(),
            ));
        }

        let verified = self.verified_account(&self.me.did).await?;
        let pinned = self.trust.pinned_root(&self.me.did).await?;
        let now = self.clock.now();
        let next_seq = verified.rotation_seq.saturating_add(1);
        let rotation_rec =
            cert::sign_root_rotation(&self.me.did, old_account.root(), new_account, next_seq, now);
        let new_root = cert::sign_root(&self.me.did, new_account, now);

        let mut recertified = Vec::new();
        for dev in verified.devices.values() {
            recertified.push(cert::certify_device(
                &self.me.did,
                new_account.root(),
                &dev.public,
                &dev.name,
                dev.kind,
                now,
            )?);
        }
        let resigned_revocations: Vec<_> = verified
            .revoked
            .iter()
            .map(|id| cert::revoke_device(&self.me.did, new_account.root(), id, now))
            .collect();

        // One head carries the whole rotation, so no reader ever sees the
        // new root without its transition, its devices or its revocations.
        // A rotation away from the current root that never took effect is
        // dropped: verification refuses a root with two successors.
        self.publish_identity(|mut next| {
            next.root_rotations
                .retain(|r| r.old_root_key.as_slice() != old_vk.as_slice());
            next.root_rotations.push(rotation_rec.clone());
            next.root = Some(new_root.clone());
            next.devices.clone_from(&recertified);
            next.revocations
                .extend(resigned_revocations.iter().cloned());
            Ok(next)
        })
        .await?;
        if pinned.is_none() {
            self.trust.pin_root(&self.me.did, &new_vk).await?;
        }

        let new_acct_kem = new_account.account().public_key();
        for vault in self.list_vaults().await? {
            // Opened as for reading: a vault that waits for a sweep refuses
            // edits, but its keys must still move to the new account key.
            let Ok(view) = self.open_vault(&vault).await else {
                continue;
            };
            if !view
                .log
                .members()
                .get(&self.me.did)
                .copied()
                .is_some_and(Role::can_write)
            {
                continue;
            }
            for (&epoch, key) in &view.keys {
                if view.log.role_during(&self.me.did, epoch).is_none() {
                    continue;
                }
                let env = vault::wrap_key(
                    &vault,
                    epoch,
                    key,
                    &Recipient {
                        did: &self.me.did,
                        device: None,
                        kem: &new_acct_kem,
                    },
                    &self.author(),
                    self.me.device.signer(),
                )?;
                let rkey = EnvelopeRecord::rkey_for(epoch, &self.me.did, None, &env.author.device);
                self.put_record(&vault, &Self::record(nsid::ENVELOPE, rkey, &env))
                    .await?;
            }
        }
        Ok(rotation_rec)
    }

    /// Verifies an account from the records cached when it last verified,
    /// without the network. `None` if none are cached.
    pub(super) async fn cached_account(&self, did: &str) -> Result<Option<VerifiedAccount>> {
        let Some(records) = self.trust.cached_account(did).await? else {
            return Ok(None);
        };
        let (pinned, remembered) = load_pin_and_revocations(&self.trust, did).await?;
        VerifiedAccount::verify(did, &records, pinned.as_ref(), &remembered).map(Some)
    }

    /// Whether this device has pinned `did`'s root key, that is, whether
    /// the user confirmed its fingerprint.
    pub async fn is_confirmed(&self, did: &str) -> Result<bool> {
        Ok(self.trust.pinned_root(did).await?.is_some())
    }

    /// The trust anchor an account publishes now, for the user to compare
    /// out of band. Verifies the records but pins nothing.
    pub async fn published_anchor(&self, did: &str) -> Result<TrustAnchor> {
        let account = self.verified_account(did).await?;
        Ok(TrustAnchor::for_root(did, account.root.as_slice()))
    }

    /// The two accounts in a short-code introduction with `other`
    /// ([`crate::introduction`]): this account's pinned fingerprint and the
    /// one `other` publishes now. Pins nothing.
    ///
    /// Lets `other` read this account's identity first, as the exchange
    /// needs both sides to read each other. Fails with
    /// [`Error::NotFound`] until `other` has done the same.
    pub async fn introduction_peers(&self, other: &str) -> Result<crate::introduction::Peers> {
        self.share_identity_with(&BTreeSet::from([other.to_owned()]))
            .await?;
        let mine = self.trust_anchor().await?;
        let theirs = self.published_anchor(other).await?;
        let peers = crate::introduction::Peers {
            me: mine.did,
            my_fingerprint: mine.fingerprint,
            other: theirs.did,
            other_fingerprint: theirs.fingerprint,
        };
        peers.role()?;
        Ok(peers)
    }

    /// Pins an account once the user has confirmed its fingerprint, and syncs
    /// the confirmed contact into the account's encrypted `dern.contacts` record
    /// in the Personal vault. Fails, and pins nothing, if the account's root
    /// does not match `anchor`.
    ///
    /// Lets the account read this one's identity first, so that it can
    /// confirm this account in turn. Reading its identity needs the same
    /// from it: until then this fails with [`Error::NotFound`].
    pub async fn confirm_account(&self, anchor: &TrustAnchor) -> Result<VerifiedAccount> {
        if anchor.did != self.me.did {
            self.share_identity_with(&BTreeSet::from([anchor.did.clone()]))
                .await?;
        }
        let account = match self.verified_account(&anchor.did).await {
            Err(Error::NotFound(_)) => {
                return Err(Error::NotFound(format!(
                    "{}'s identity: they have not let this account read it yet. \
                     Ask them to confirm this account, or introduce the two \
                     accounts with a short code",
                    anchor.did
                )));
            }
            other => other?,
        };
        if TrustAnchor::for_root(&anchor.did, account.root.as_slice()) != *anchor {
            return Err(Error::NotAuthorized(format!(
                "the root key {} publishes does not match the confirmed fingerprint",
                anchor.did
            )));
        }
        if !self.is_confirmed(&anchor.did).await? {
            self.trust.pin_root(&anchor.did, &account.root).await?;
            self.trust
                .remember_revocations(&anchor.did, &account.revoked)
                .await?;
        }
        if self.me.kind == DeviceKind::Full && anchor.did != self.me.did {
            self.record_contact(&anchor.did, &anchor.fingerprint)
                .await?;
        }
        Ok(account)
    }

    async fn record_contact(&self, did: &str, fingerprint: &str) -> Result<()> {
        let personal = Self::personal_vault(&self.me.did)?;
        let view = match self.open_for_write(&personal).await {
            Ok(v) => v,
            Err(Error::NotFound(_) | Error::NotAuthorized(_)) => return Ok(()),
            Err(e) => return Err(e),
        };
        let mut fields = view
            .contacts_item()
            .map_or_default(|c| c.plaintext.fields.clone());
        if fields.get(did).map(String::as_str) == Some(fingerprint) {
            return Ok(());
        }
        fields.insert(did.to_owned(), fingerprint.to_owned());
        let now = self.clock.now();
        let existing = view.contacts_item();
        let item_id = existing.map_or(item::CONTACTS_ITEM_ID, |c| c.record.item_id.as_str());
        let mut plaintext =
            ItemPlaintext::new(CONTACTS_ITEM, ItemType::internal(ItemType::CONTACTS));
        plaintext.fields = fields;
        plaintext.created_at = existing.map_or(now, |c| {
            if c.plaintext.created_at == 0 {
                now
            } else {
                c.plaintext.created_at
            }
        });
        plaintext.updated_at = now;
        self.write_version(&view, item_id, &plaintext)
            .await
            .map(|_| ())
    }

    pub(super) async fn verify_and_pin_contact(
        &self,
        contact_did: &str,
        fp: &str,
        warnings: &mut Vec<String>,
    ) -> Result<bool> {
        if contact_did == self.me.did {
            return Ok(false);
        }
        let Ok(parsed) = TrustAnchor::parse(&format!("{contact_did}#{fp}")) else {
            warnings.push(format!("ignoring malformed synced contact {contact_did}"));
            return Ok(false);
        };
        if self.trust.pinned_root(contact_did).await?.is_some() {
            return Ok(false);
        }
        // A synced contact was confirmed on another device of this account:
        // pin it here once its identity verifies against that fingerprint,
        // directly or through a verified rotation from it.
        self.share_identity_with(&BTreeSet::from([contact_did.to_owned()]))
            .await?;
        let served = match self.net.identity_records(contact_did).await {
            Ok(r) => r,
            Err(e) => {
                warnings.push(format!("synced contact {contact_did}: {e}"));
                return Ok(false);
            }
        };
        let marker = self.trust.identity_head(contact_did).await?;
        let remembered = self.trust.revocations(contact_did).await?;
        let mut commit =
            match crate::identity::check(contact_did, &served, marker, None, &remembered) {
                Ok(c) => c,
                Err(e) => {
                    warnings.push(format!(
                        "synced contact {contact_did} failed verification ({e}); not pinned"
                    ));
                    return Ok(false);
                }
            };
        if TrustAnchor::for_root(contact_did, commit.account.root.as_slice()) != parsed {
            let from = commit.records.root_rotations.iter().find_map(|r| {
                (TrustAnchor::for_root(contact_did, r.old_root_key.as_slice()) == parsed)
                    .then(|| VerifyingKey::from_bytes(&r.old_root_key).ok())
                    .flatten()
            });
            let Some(old) = from else {
                warnings.push(format!(
                    "synced contact {contact_did} does not match its root; not pinned"
                ));
                return Ok(false);
            };
            match crate::identity::check(contact_did, &served, marker, Some(&old), &remembered) {
                Ok(c) => commit = c,
                Err(e) => {
                    warnings.push(format!(
                        "synced contact {contact_did} failed verification ({e}); not pinned"
                    ));
                    return Ok(false);
                }
            }
        }
        // Not pinned here yet, so the commit moves no pin: the pin is set
        // to the verified root below.
        commit.pin = None;
        commit.revocations = Some(commit.account.revoked.clone());
        self.trust.commit_identity(contact_did, &commit).await?;
        self.trust
            .pin_root(contact_did, &commit.account.root)
            .await?;
        Ok(true)
    }

    pub(super) async fn import_contacts_from_view(&self, view: &mut VaultView) -> Result<usize> {
        let Some(contacts) = view.contacts_item().cloned() else {
            return Ok(0);
        };
        let mut imported = 0usize;
        for (contact_did, fp) in &contacts.plaintext.fields {
            if self
                .verify_and_pin_contact(contact_did, fp, &mut view.warnings)
                .await?
            {
                imported += 1;
            }
        }
        Ok(imported)
    }

    /// Syncs the account's Personal vault and imports any verified confirmed
    /// contacts from the encrypted `dern.contacts` record into this device's
    /// trust store. Returns the number of newly synced contacts.
    pub async fn sync_contacts(&self) -> Result<usize> {
        let personal = Self::personal_vault(&self.me.did)?;
        let mut already_confirmed = BTreeSet::new();
        if let Some(prev) = self.open_cached(&personal).await?
            && let Some(c) = prev.contacts_item()
        {
            for did in c.plaintext.fields.keys() {
                if did != &self.me.did && self.is_confirmed(did).await? {
                    already_confirmed.insert(did.clone());
                }
            }
        }
        let view = self.open_vault(&personal).await?;
        let Some(contacts) = view.contacts_item() else {
            return Ok(0);
        };
        let mut count = 0usize;
        for did in contacts.plaintext.fields.keys() {
            if did != &self.me.did
                && !already_confirmed.contains(did)
                && self.is_confirmed(did).await?
            {
                count += 1;
            }
        }
        Ok(count)
    }

    /// Returns the encrypted synced contacts map (`did -> root fingerprint`)
    /// from this account's Personal vault.
    pub async fn synced_contacts(&self) -> Result<BTreeMap<String, String>> {
        let personal = Self::personal_vault(&self.me.did)?;
        let view = self.open_vault(&personal).await?;
        Ok(view
            .contacts_item()
            .map_or_default(|c| c.plaintext.fields.clone()))
    }

    /// Verifies an account that keys will be wrapped to: it must be this
    /// account or one the user confirmed.
    pub(super) async fn confirmed_account(&self, did: &str) -> Result<VerifiedAccount> {
        if did != self.me.did && !self.is_confirmed(did).await? {
            return Err(Error::NotAuthorized(format!(
                "{did} has not been confirmed; check its fingerprint first"
            )));
        }
        self.verified_account(did).await
    }

    /// This account's root record and this device's certificate.
    pub async fn my_records(&self) -> Result<(RootRecord, DeviceRecord)> {
        let records = self.identity_of(&self.me.did).await?.records;
        let root = records
            .root
            .ok_or_else(|| Error::NotFound("own root record".into()))?;
        let id = self.me.device.id();
        let cert = records
            .devices
            .into_iter()
            .find(|d| d.device_id == id)
            .ok_or_else(|| Error::NotFound("own device certificate".into()))?;
        Ok((root, cert))
    }

    /// This account's root record, and this device's certificate followed by
    /// the certificates above it. Fails if this device does not count: it
    /// was revoked, or a device above it was.
    pub async fn my_chain(&self) -> Result<(RootRecord, Vec<DeviceRecord>)> {
        let crate::identity::IdentityCommit {
            account, records, ..
        } = self.identity_of(&self.me.did).await?;
        let id = self.me.device.id();
        let me = account.device(&id)?;
        let cert = records
            .devices
            .iter()
            .find(|r| r.device_id == id && r.issuer == me.issuer)
            .cloned()
            .ok_or_else(|| Error::NotFound("own device certificate".into()))?;
        let mut chain = vec![cert];
        chain.extend(account.chain(&records, &id));
        let root = records
            .root
            .ok_or_else(|| Error::NotFound("own root record".into()))?;
        Ok((root, chain))
    }

    /// What this device certifies a new device with when it vouches for it,
    /// without a recovery credential. Only full devices that count may vouch.
    pub async fn vouching_certifier(&self) -> Result<(RootRecord, Certifier)> {
        if self.me.kind != DeviceKind::Full {
            return Err(Error::NotAuthorized(
                "only full devices can add devices".into(),
            ));
        }
        let (root, chain) = self.my_chain().await?;
        Ok((
            root,
            Certifier::Device {
                keys: self.me.device.clone(),
                chain,
            },
        ))
    }

    /// The trust anchor machines should be configured with for this account,
    /// derived from the locally pinned root key and cross-checked against the
    /// account's verified records (including verified root rotation chains).
    pub async fn trust_anchor(&self) -> Result<TrustAnchor> {
        if self.trust.pinned_root(&self.me.did).await?.is_none() {
            return Err(Error::NotAuthorized(format!(
                "root key for {} is not pinned in this device's trust store",
                self.me.did
            )));
        }
        let verified = self.verified_account(&self.me.did).await?;
        let pinned = self.trust.pinned_root(&self.me.did).await?.ok_or_else(|| {
            Error::NotAuthorized(format!(
                "root key for {} is not pinned in this device's trust store",
                self.me.did
            ))
        })?;
        if verified.root != pinned {
            return Err(Error::RootKeyChanged {
                did: self.me.did.clone(),
            });
        }
        Ok(TrustAnchor::for_root(&self.me.did, pinned.as_slice()))
    }

    /// Lists this account's certified devices.
    pub async fn devices(&self) -> Result<VerifiedAccount> {
        self.verified_account(&self.me.did).await
    }

    /// Certifies a device directly, without pairing. Used for machines whose
    /// public keys were handed over out of band.
    pub async fn certify(
        &self,
        account: &AccountKeys,
        device: &DevicePublic,
        name: &str,
        kind: DeviceKind,
    ) -> Result<DeviceRecord> {
        self.check_account_keys(account).await?;
        let cert = cert::certify_device(
            &self.me.did,
            account.root(),
            device,
            name,
            kind,
            self.clock.now(),
        )?;
        self.publish_identity(|mut current| {
            current.devices.push(cert.clone());
            Ok(current)
        })
        .await?;
        Ok(cert)
    }

    /// Adds a device certificate this device issued, by vouching for a new
    /// device while pairing, to the account's identity.
    pub async fn publish_device(&self, cert: &DeviceRecord) -> Result<()> {
        self.publish_identity(|mut current| {
            current.devices.push(cert.clone());
            Ok(current)
        })
        .await
        .map(|_| ())
    }

    pub(super) async fn check_account_keys(&self, account: &AccountKeys) -> Result<()> {
        let published = self.verified_account(&self.me.did).await?;
        if published.root != account.root().verifying_key() {
            return Err(Error::Protocol(
                "the account keys do not match the verified identity".into(),
            ));
        }
        Ok(())
    }

    /// Revokes a device, then rotates every vault it could read that this
    /// account owns, flagging their items for rotation. A vault that fails
    /// does not stop the others; failures are returned with their reason.
    pub async fn revoke_device(
        &self,
        account: &AccountKeys,
        device: &DeviceId,
    ) -> Result<RevokeOutcome> {
        if is_travel_mode_enabled(&self.trust).await? {
            return Err(Error::TravelModeActive {
                vault: "account".into(),
            });
        }
        if *device == self.me.device.id() {
            return Err(Error::Protocol("a device cannot revoke itself".into()));
        }
        self.check_account_keys(account).await?;
        // Revoking a device also revokes every device it vouched for, which
        // may include this one.
        let records = self.identity_of(&self.me.did).await?.records;
        let (pinned, mut remembered) = load_pin_and_revocations(&self.trust, &self.me.did).await?;
        remembered.insert(device.clone());
        let after = VerifiedAccount::verify(&self.me.did, &records, pinned.as_ref(), &remembered)?;
        if !after.devices.contains_key(&self.me.device.id()) {
            return Err(Error::Protocol(format!(
                "revoking {device} would also revoke this device, which it added; \
                 revoke it from another device"
            )));
        }
        let rec = cert::revoke_device(&self.me.did, account.root(), device, self.clock.now());
        self.publish_identity(|mut current| {
            current.revocations.push(rec.clone());
            Ok(current)
        })
        .await?;
        let mut outcome = RevokeOutcome::default();
        for vault in self.list_vaults().await? {
            let result = async {
                let view = self.open_for_rotation(&vault).await?;
                if view.vault.authority() == self.me.did
                    && view.log.members().get(&self.me.did) == Some(&Role::Owner)
                {
                    let expired = view.log.expired(self.clock.now());
                    self.run_rotation(&view, expired, true).await.map(Some)
                } else {
                    Ok(None)
                }
            }
            .await;
            match result {
                Ok(Some(_)) => outcome.rotated.push(vault),
                Ok(None) => {}
                Err(e) => outcome.failed.push((vault, e.to_string())),
            }
        }
        Ok(outcome)
    }

    pub(super) async fn accounts(
        &self,
        dids: &[String],
        warnings: &mut Vec<String>,
    ) -> Result<BTreeMap<String, VerifiedAccount>> {
        self.accounts_for_sync(dids, warnings, true, false).await
    }

    /// Verifies the accounts involved in a vault. With `tolerate_others`,
    /// used when opening a vault to rotate it, another account that cannot
    /// be fetched or no longer matches its pin is left out with a warning,
    /// so a member cannot stop their own removal. A rotation still refuses
    /// to wrap the new key to a member left out.
    pub(super) async fn accounts_for_sync(
        &self,
        dids: &[String],
        warnings: &mut Vec<String>,
        allow_cached: bool,
        tolerate_others: bool,
    ) -> Result<BTreeMap<String, VerifiedAccount>> {
        let fetched =
            futures_util::future::join_all(dids.iter().map(|did| self.verified_account(did))).await;
        let mut out = BTreeMap::new();
        for (did, account) in dids.iter().zip(fetched) {
            let tolerate = tolerate_others && *did != self.me.did;
            // Offline, the records cached when the account last verified
            // stand in, verified again.
            let account = match account {
                Err(e @ Error::Port { .. }) if allow_cached || tolerate => {
                    warnings.push(format!("using cached account for {did}"));
                    match self.cached_account(did).await {
                        Ok(cached) => cached.ok_or(e),
                        Err(cached) if tolerate => Err(cached),
                        Err(cached) => return Err(cached),
                    }
                }
                Err(e @ Error::Port { .. }) => return Err(e),
                other => other,
            };
            match account {
                Ok(a) => {
                    out.insert(did.clone(), a);
                }
                Err(e @ Error::RootKeyChanged { .. }) if !tolerate => return Err(e),
                Err(e) if *did == self.me.did => return Err(e),
                Err(e) => warnings.push(format!("account {did}: {e}")),
            }
        }
        Ok(out)
    }
}
