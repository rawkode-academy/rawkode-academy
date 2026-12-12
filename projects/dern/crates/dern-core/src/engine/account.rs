//! Account creation, recovery, root-key rotation, device certification, and
//! trust-anchor verification.

use std::collections::{BTreeMap, BTreeSet};

use zeroize::Zeroizing;

use super::{CONTACTS_ITEM, Engine, PERSONAL_SKEY};
use crate::bundle::TrustAnchor;
use crate::cert::{self, VerifiedAccount};
use crate::crypto::VerifyingKey;
use crate::item::{self, ItemPlaintext, ItemType};
use crate::keys::{AccountKeys, DeviceId, DeviceKeys, DeviceKind, DevicePublic, LocalIdentity};
use crate::membership::Role;
use crate::nsid;
use crate::pairing::Certifier;
use crate::ports::{
    Clock, Network, PinStore, RollbackStore, SpacePolicy, TravelStore, TrustStore, VaultCacheStore,
    VaultSnapshot,
};
use crate::records::{DeviceRecord, RecoveryRecord, RootRecord, RootRotationRecord};
use crate::recovery::{self, RecoveryKit, SecretKey};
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

/// Persists a newly verified root key, its revocations, and its cached account
/// records using only the required narrow trust-store sub-traits.
pub(super) async fn pin_verified_contact_in<S: PinStore + RollbackStore + VaultCacheStore>(
    trust: &S,
    did: &str,
    account: &VerifiedAccount,
    records: &crate::cert::AccountRecords,
) -> Result<()> {
    trust.pin_root(did, &account.root).await?;
    if !account.revoked.is_empty() {
        trust.remember_revocations(did, &account.revoked).await?;
    }
    trust.cache_account(did, records).await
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

    /// Creates a brand-new account on this network with a fresh recovery
    /// kit. See [`Engine::init_account_with_kit`].
    pub async fn init_account(
        net: N,
        trust: T,
        clock: C,
        device_name: &str,
    ) -> Result<(Self, RecoveryKit)> {
        let kit = RecoveryKit::generate();
        let engine = Self::init_account_with_kit(net, trust, clock, &kit, device_name).await?;
        Ok((engine, kit))
    }

    /// Fails with [`Error::AccountExists`] if `net`'s account already
    /// publishes a root, root rotation, device or revocation. Run it before
    /// showing a new recovery kit or secret key, so that nothing is shown or
    /// written for an account that is already set up.
    ///
    /// This guards against mistakes, not attackers: a PDS that hides the
    /// records can still make an account look new, but then the old devices
    /// will refuse the new root because they pinned the old one.
    pub async fn ensure_new_account(net: &N) -> Result<()> {
        let did = net.did();
        let records = net.account_records(did).await?;
        if records.root.is_some()
            || !records.devices.is_empty()
            || !records.revocations.is_empty()
            || !records.root_rotations.is_empty()
        {
            return Err(Error::AccountExists {
                did: did.to_owned(),
            });
        }
        Ok(())
    }

    /// Creates a brand-new account on this network from `kit`: the account
    /// keys derived from it, this device's certificate and the personal
    /// vault. Refuses an account that already has Dern records (see
    /// [`Engine::ensure_new_account`]). The account keys are dropped before
    /// returning: only the kit can bring them back.
    pub async fn init_account_with_kit(
        net: N,
        trust: T,
        clock: C,
        kit: &RecoveryKit,
        device_name: &str,
    ) -> Result<Self> {
        cert::validate_device_name(device_name)?;
        Self::ensure_new_account(&net).await?;
        let account = kit.account_keys();
        Ok(Self::bootstrap(net, trust, clock, account, device_name)
            .await?
            .0)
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
        net.publish_root(&root).await?;
        net.publish_device(&cert).await?;
        trust
            .pin_root(&did, &account.root().verifying_key())
            .await?;
        drop(account);
        let me = LocalIdentity {
            did,
            device,
            kind: DeviceKind::Full,
            name: device_name.into(),
            account: None,
        };
        let engine = Self::new(net, trust, clock, me);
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
        let rkey = RecoverySet::rkey(&account.root().verifying_key());
        // Device certificates are public. Keep the descriptive label local.
        let (mut engine, personal) = Self::bootstrap(net, trust, clock, account, "Device").await?;
        device_name.clone_into(&mut engine.me.name);
        engine
            .put_record_if_match(
                &personal,
                &Self::record(nsid::PASSKEY_RECOVERY, rkey, &set),
                crate::ports::RecordPrecondition::MustNotExist,
            )
            .await?;
        Ok(engine)
    }

    /// Recover with one independent passkey. Never fall back to a password.
    pub async fn recover_with_passkey(
        net: N,
        trust: T,
        clock: C,
        proof: Proof<'_>,
        device_name: &str,
    ) -> Result<(Self, Vec<(VaultRef, String)>)> {
        cert::validate_device_name(device_name)?;
        let did = net.did().to_owned();
        let published = net.account_records(&did).await?;
        let (pinned, remembered) = load_pin_and_revocations(&trust, &did).await?;
        let verified = VerifiedAccount::verify(&did, &published, pinned.as_ref(), &remembered)?;
        let personal = Self::personal_vault(&did)?;
        let snapshot = net.snapshot(&personal, None).await?;
        if snapshot.vault != personal {
            return Err(Error::Protocol("unexpected recovery vault".into()));
        }
        let set = RecoverySet::from_snapshot(&snapshot, &did, &verified.root)?;
        let account = set.recover(&did, &verified.root, proof)?;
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
        let set = RecoverySet::from_snapshot(&snapshot, did, &verified.root)?;
        let account = set.recover(did, &verified.root, proof)?;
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
    ) -> Result<RootRotationRecord> {
        let old = self.authorise_passkey(proof).await?;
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
        let mut vaults = self.list_vaults().await?;
        if !vaults.contains(&personal) {
            vaults.push(personal.clone());
        }
        for v in &vaults {
            let view = self.open_for_write(v).await?;
            self.require_authority_owner(&view)?;
            for member in view.log.members().keys() {
                self.confirmed_account(member).await?;
            }
        }
        self.put_record_if_match(
            &personal,
            &Self::record(nsid::PASSKEY_RECOVERY, RecoverySet::rkey(&root), &set),
            crate::ports::RecordPrecondition::MustNotExist,
        )
        .await?;
        let snapshot = self.net.snapshot(&personal, None).await?;
        if snapshot.vault != personal {
            return Err(Error::Protocol("unexpected recovery vault".into()));
        }
        RecoverySet::from_snapshot(&snapshot, did, &root)?
            .verify(&crate::recovery_prf::prf_input(did, rp), &root)?;
        let record = self.rotate_root_key(&old, &next).await?;
        for v in &vaults {
            let view = self.open_for_write(v).await?;
            self.require_authority_owner(&view)?;
            self.run_rotation(&view, vec![], true).await?;
        }
        Ok(record)
    }

    /// Creates a brand-new account using Two-Secret Key Derivation (2SKD):
    /// generates a fresh [`SecretKey`] (`DERN-A1-...`) and independent
    /// [`AccountKeys`], seals the keys inside a [`RecoveryRecord`] under
    /// `MUK(master_password, secret_key)`, publishes the root and device
    /// certificate, creates the Personal vault, and stores the
    /// [`RecoveryRecord`] in the Personal vault.
    ///
    /// Neither `master_password` nor `secret_key` ever leaves the client or
    /// reaches the PDS.
    pub async fn init_account_2skd(
        net: N,
        trust: T,
        clock: C,
        master_password: &str,
        device_name: &str,
    ) -> Result<(Self, SecretKey)> {
        cert::validate_device_name(device_name)?;
        Self::ensure_new_account(&net).await?;
        let secret_key = SecretKey::generate();
        let account = AccountKeys::generate();
        let recovery = recovery::seal_recovery(
            net.did(),
            &account,
            master_password,
            &secret_key,
            clock.now(),
        )?;
        let (engine, personal) = Self::bootstrap(net, trust, clock, account, device_name).await?;
        engine
            .put_record(
                &personal,
                &Self::record(nsid::RECOVERY, RecoveryRecord::RKEY.into(), &recovery),
            )
            .await?;
        Ok((engine, secret_key))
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
        net.publish_device(&cert).await?;
        let me = LocalIdentity {
            did,
            device,
            kind: DeviceKind::Full,
            name: device_name.into(),
            account: Some(account),
        };
        let mut engine = Self::new(net, trust, clock, me);
        let mut failed = Vec::new();
        for vault in engine.list_vaults().await? {
            if let Err(e) = engine.open_vault(&vault).await {
                failed.push((vault, e.to_string()));
            }
        }
        engine.me.account = None;
        Ok((engine, failed))
    }

    /// Enrols a new device from a recovery kit: derives the account keys,
    /// checks them against the published root, certifies this device, and
    /// opens every vault through the envelopes wrapped to the account key,
    /// wrapping their current keys to this device. The account keys are
    /// dropped before returning. Returns the engine and any vaults that could
    /// not be repaired, with the reason.
    pub async fn recover(
        net: N,
        trust: T,
        clock: C,
        kit: &RecoveryKit,
        device_name: &str,
    ) -> Result<(Self, Vec<(VaultRef, String)>)> {
        cert::validate_device_name(device_name)?;
        let account = kit.account_keys();
        let did = net.did().to_owned();
        let published = net.account_records(&did).await?;
        let (pinned, remembered) = load_pin_and_revocations(&trust, &did).await?;
        let verified = VerifiedAccount::verify(&did, &published, pinned.as_ref(), &remembered)?;
        if verified.root != account.root().verifying_key() {
            return Err(Error::Protocol(
                "this recovery kit does not belong to this account".into(),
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

    fn find_recovery_record(did: &str, snapshot: &VaultSnapshot) -> Result<RecoveryRecord> {
        let raw = snapshot
            .repos
            .iter()
            .filter(|r| r.did == did)
            .flat_map(|r| r.records.iter())
            .find(|rec| rec.collection == nsid::RECOVERY && rec.rkey == RecoveryRecord::RKEY)
            .ok_or_else(|| Error::NotFound(format!("2SKD recovery record for {did}")))?;
        raw.parse()
    }

    /// Enrols a new device using 2SKD (`master_password` + `secret_key`):
    /// fetches the account's [`RecoveryRecord`] from its Personal vault,
    /// verifies it against the account's verified root key, unwraps the
    /// [`AccountKeys`] locally, certifies this device, and re-wraps all vaults.
    pub async fn recover_2skd(
        net: N,
        trust: T,
        clock: C,
        master_password: &str,
        secret_key: &SecretKey,
        device_name: &str,
    ) -> Result<(Self, Vec<(VaultRef, String)>)> {
        cert::validate_device_name(device_name)?;
        let did = net.did().to_owned();
        let published = net.account_records(&did).await?;
        let (pinned, remembered) = load_pin_and_revocations(&trust, &did).await?;
        let verified = VerifiedAccount::verify(&did, &published, pinned.as_ref(), &remembered)?;
        let personal = Self::personal_vault(&did)?;
        let snapshot = net.snapshot(&personal, None).await?;
        let recovery_rec = Self::find_recovery_record(&did, &snapshot)?;
        let account = recovery::open_recovery(
            &recovery_rec,
            &did,
            &verified.root,
            master_password,
            secret_key,
        )?;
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

    /// Loads this account's verified [`RecoveryRecord`] from its Personal vault.
    async fn load_recovery_record(&self) -> Result<(VaultRef, VerifiedAccount, RecoveryRecord)> {
        let verified = self.verified_account(&self.me.did).await?;
        let personal = Self::personal_vault(&self.me.did)?;
        // Verify this device still has access to the personal vault.
        let _ = self.open_vault(&personal).await?;
        let snapshot = self.net.snapshot(&personal, None).await?;
        let rec = Self::find_recovery_record(&self.me.did, &snapshot)?;
        Ok((personal, verified, rec))
    }

    /// Rotates the 2SKD Master Password without changing the [`SecretKey`],
    /// account root key, or any vault keys: verifies and opens the existing
    /// [`RecoveryRecord`], re-seals the underlying [`AccountKeys`] under the
    /// new Master Password with a fresh salt, and publishes the new record to
    /// the Personal vault.
    pub async fn rotate_master_password(
        &self,
        old_master_password: &str,
        new_master_password: &str,
        secret_key: &SecretKey,
    ) -> Result<()> {
        let (personal, verified, old_rec) = self.load_recovery_record().await?;
        let new_rec = recovery::rewrap_recovery(
            &old_rec,
            &self.me.did,
            &verified.root,
            old_master_password,
            new_master_password,
            secret_key,
            self.clock.now(),
        )?;
        self.put_record(
            &personal,
            &Self::record(nsid::RECOVERY, RecoveryRecord::RKEY.into(), &new_rec),
        )
        .await
    }

    /// Rotates this account's root and account keys from `old_account` to
    /// `new_account`: publishes a signed [`RootRotationRecord`], publishes the
    /// new [`RootRecord`], re-certifies active root-issued devices and
    /// revocations under `new_account.root()`, updates the local root pin, and
    /// re-wraps account-key envelopes for all openable writable vaults.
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

        let records = self.net.account_records(&self.me.did).await?;
        let (pinned, remembered) = load_pin_and_revocations(&self.trust, &self.me.did).await?;
        let verified =
            VerifiedAccount::verify(&self.me.did, &records, pinned.as_ref(), &remembered)?;
        let now = self.clock.now();
        let next_seq = verified.rotation_seq.saturating_add(1);
        let rotation_rec =
            cert::sign_root_rotation(&self.me.did, old_account.root(), new_account, next_seq, now);
        let new_root = cert::sign_root(&self.me.did, new_account, now);

        let mut recertified = Vec::new();
        for dev in verified.devices.values().filter(|d| d.issuer.is_none()) {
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

        // Publish the transition record BEFORE the new RootRecord so peers
        // never observe the new root without the signed transition chain.
        self.net.publish_root_rotation(&rotation_rec).await?;
        self.net.publish_root(&new_root).await?;
        for cert in &recertified {
            self.net.publish_device(cert).await?;
        }
        for rev in &resigned_revocations {
            self.net.publish_revocation(rev).await?;
        }

        if let Some(old_pin) = pinned {
            self.trust
                .set_pinned_root(&self.me.did, &old_pin, &new_vk)
                .await?;
        } else {
            self.trust.pin_root(&self.me.did, &new_vk).await?;
        }
        let _ = self.verified_account(&self.me.did).await?;

        let new_acct_kem = new_account.account().public_key();
        for vault in self.list_vaults().await? {
            if let Ok(view) = self.open_vault(&vault).await
                && view
                    .log
                    .members()
                    .get(&self.me.did)
                    .copied()
                    .is_some_and(Role::can_write)
                && let Ok(key) = view.current_key()
            {
                let env = vault::wrap_key(
                    &vault,
                    view.epoch(),
                    key,
                    &Recipient {
                        did: &self.me.did,
                        device: None,
                        kem: &new_acct_kem,
                    },
                    &self.author(),
                    self.me.device.signer(),
                )?;
                let rkey =
                    crate::records::EnvelopeRecord::rkey_for(view.epoch(), &self.me.did, None);
                self.put_record(&vault, &Self::record(nsid::ENVELOPE, rkey, &env))
                    .await?;
            }
        }
        Ok(rotation_rec)
    }

    /// Rotates a 2SKD account's root and account keys (and optionally its
    /// [`SecretKey`]): opens the existing [`RecoveryRecord`], generates fresh
    /// [`AccountKeys`], executes [`Self::rotate_root_key`], and seals a new
    /// [`RecoveryRecord`] in the Personal vault.
    pub async fn rotate_root_key_2skd(
        &self,
        master_password: &str,
        secret_key: &SecretKey,
        rotate_secret_key: bool,
    ) -> Result<(RootRotationRecord, Option<SecretKey>)> {
        let (personal, verified, old_rec) = self.load_recovery_record().await?;
        let old_account = recovery::open_recovery(
            &old_rec,
            &self.me.did,
            &verified.root,
            master_password,
            secret_key,
        )?;
        let new_account = AccountKeys::generate();
        let next_sk = rotate_secret_key.then(SecretKey::generate);
        let active_sk = next_sk.as_ref().unwrap_or(secret_key);
        let new_rec = recovery::seal_recovery(
            &self.me.did,
            &new_account,
            master_password,
            active_sk,
            self.clock.now(),
        )?;
        let rotation = self.rotate_root_key(&old_account, &new_account).await?;
        drop(old_account);
        drop(new_account);
        self.put_record(
            &personal,
            &Self::record(nsid::RECOVERY, RecoveryRecord::RKEY.into(), &new_rec),
        )
        .await?;
        Ok((rotation, next_sk))
    }

    /// Renders a self-contained Emergency Kit PDF for printing and offline storage.
    pub async fn export_emergency_kit_pdf(
        &self,
        handle: &str,
        secret_key: &SecretKey,
    ) -> Result<Zeroizing<Vec<u8>>> {
        let anchor = self.trust_anchor().await?;
        Ok(recovery::emergency_kit_pdf(
            &self.me.did,
            handle,
            secret_key,
            &anchor.fingerprint,
        ))
    }

    /// Fetches and verifies an account against its pinned root, if any.
    /// Never pins an unpinned account: an account becomes trusted only through
    /// [`Self::confirm_account`] or [`Self::join_vault`]. Verified
    /// [`RootRotationRecord`] chains update the already-pinned root atomically
    /// via [`PinStore::set_pinned_root`]. Revocations seen once for a
    /// confirmed account stay in force even if the PDS later hides them.
    pub async fn verified_account(&self, did: &str) -> Result<VerifiedAccount> {
        let records = self.net.account_records(did).await?;
        let (pinned, remembered) = load_pin_and_revocations(&self.trust, did).await?;
        let account = VerifiedAccount::verify(did, &records, pinned.as_ref(), &remembered)?;
        if let Some(old_pin) = pinned.as_ref().filter(|_| account.rotated_from_pinned) {
            self.trust
                .set_pinned_root(did, old_pin, &account.root)
                .await?;
        }
        if (pinned.is_some() || account.rotated_from_pinned) && account.revoked != remembered {
            self.trust
                .remember_revocations(did, &account.revoked)
                .await?;
        }
        self.trust.cache_account(did, &records).await?;
        Ok(account)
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

    /// Pins an account once the user has confirmed its fingerprint, and syncs
    /// the confirmed contact into the account's encrypted `dern.contacts` record
    /// in the Personal vault. Fails, and pins nothing, if the published root
    /// does not match `anchor`.
    pub async fn confirm_account(&self, anchor: &TrustAnchor) -> Result<VerifiedAccount> {
        let account = self.verified_account(&anchor.did).await?;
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
        let view = match self.open_vault(&personal).await {
            Ok(v) => v,
            Err(Error::NotFound(_) | Error::NotAuthorized(_)) => return Ok(()),
            Err(e) => return Err(e),
        };
        let mut fields = view
            .contacts_item()
            .map(|c| c.plaintext.fields.clone())
            .unwrap_or_default();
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
        let records = match self.net.account_records(contact_did).await {
            Ok(r) => r,
            Err(e) => {
                warnings.push(format!("synced contact {contact_did}: {e}"));
                return Ok(false);
            }
        };
        let remembered = self.trust.revocations(contact_did).await?;
        let verified =
            if records.root.as_ref().is_some_and(|r| {
                TrustAnchor::for_root(contact_did, r.root_key.as_slice()) == parsed
            }) {
                VerifiedAccount::verify(contact_did, &records, None, &remembered)
            } else if let Some(rot_old) = records.root_rotations.iter().find_map(|r| {
                (TrustAnchor::for_root(contact_did, r.old_root_key.as_slice()) == parsed)
                    .then(|| VerifyingKey::from_bytes(&r.old_root_key).ok())
                    .flatten()
            }) {
                VerifiedAccount::verify(contact_did, &records, Some(&rot_old), &remembered)
            } else {
                warnings.push(format!(
                    "synced contact {contact_did} does not match its published root; not pinned"
                ));
                return Ok(false);
            };
        match verified {
            Ok(account) => {
                pin_verified_contact_in(&self.trust, contact_did, &account, &records).await?;
                Ok(true)
            }
            Err(e) => {
                warnings.push(format!(
                    "synced contact {contact_did} failed verification ({e}); not pinned"
                ));
                Ok(false)
            }
        }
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
            .map(|c| c.plaintext.fields.clone())
            .unwrap_or_default())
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
        let records = self.net.account_records(&self.me.did).await?;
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
        let records = self.net.account_records(&self.me.did).await?;
        let (pinned, remembered) = load_pin_and_revocations(&self.trust, &self.me.did).await?;
        let account =
            VerifiedAccount::verify(&self.me.did, &records, pinned.as_ref(), &remembered)?;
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
    /// without the recovery kit. Only full devices that count may vouch.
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
        self.net.publish_device(&cert).await?;
        Ok(cert)
    }

    /// Checks that `kit` belongs to this account, against its verified,
    /// published root.
    pub async fn verify_kit(&self, kit: &RecoveryKit) -> Result<()> {
        self.check_account_keys(&kit.account_keys()).await
    }

    async fn check_account_keys(&self, account: &AccountKeys) -> Result<()> {
        let published = self.verified_account(&self.me.did).await?;
        if published.root != account.root().verifying_key() {
            return Err(Error::Protocol(
                "this recovery kit does not belong to this account".into(),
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
        let records = self.net.account_records(&self.me.did).await?;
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
        self.net.publish_revocation(&rec).await?;
        self.trust
            .remember_revocations(&self.me.did, &BTreeSet::from([device.clone()]))
            .await?;
        let mut outcome = RevokeOutcome::default();
        for vault in self.list_vaults().await? {
            let result = async {
                let view = self.open_vault(&vault).await?;
                if view.vault.authority() == self.me.did
                    && view.log.members().get(&self.me.did) == Some(&Role::Owner)
                {
                    self.run_rotation(&view, vec![], true).await.map(Some)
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
        self.accounts_for_sync(dids, warnings, true).await
    }

    pub(super) async fn accounts_for_sync(
        &self,
        dids: &[String],
        warnings: &mut Vec<String>,
        allow_cached: bool,
    ) -> Result<BTreeMap<String, VerifiedAccount>> {
        let fetched =
            futures_util::future::join_all(dids.iter().map(|did| self.verified_account(did))).await;
        let mut out = BTreeMap::new();
        for (did, account) in dids.iter().zip(fetched) {
            // Offline, the records cached when the account last verified
            // stand in, verified again.
            let account = match account {
                Err(e @ Error::Port { .. }) if allow_cached => {
                    self.cached_account(did).await?.ok_or(e)
                }
                Err(e @ Error::Port { .. }) => return Err(e),
                other => other,
            };
            match account {
                Ok(a) => {
                    out.insert(did.clone(), a);
                }
                Err(e @ Error::RootKeyChanged { .. }) => return Err(e),
                Err(e) if *did == self.me.did => return Err(e),
                Err(e) => warnings.push(format!("account {did}: {e}")),
            }
        }
        Ok(out)
    }
}
