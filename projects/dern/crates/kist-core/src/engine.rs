//! The application service: Kist's use cases, written against the [`ports`].
//!
//! The engine owns no IO of its own. It reads untrusted records through
//! [`VaultTransport`] and [`Directory`], turns them into verified state with
//! [`view::build`], and writes new records through [`VaultTransport`] and
//! [`Publisher`]. Multi-step changes are driven through state machines
//! ([`Rotation`]).
//!
//! [`ports`]: crate::ports
//! [`Directory`]: crate::ports::Directory
//! [`Publisher`]: crate::ports::Publisher
//! [`VaultTransport`]: crate::ports::VaultTransport

use std::collections::BTreeMap;

use crate::bundle::{self, Bundle, MachinePublic, SealBundle, TrustAnchor};
use crate::cert::{self, VerifiedAccount};
use crate::fsm::StateMachine as _;
use crate::item::{self, ItemKind, ItemPlaintext, SealItem};
use crate::keys::{AccountKeys, DeviceId, DeviceKeys, DeviceKind, DevicePublic, LocalIdentity};
use crate::membership::{self, NewEntry, Role};
use crate::nsid;
use crate::ports::{Clock, Network, SpacePolicy, TrustStore};
use crate::records::{
    AuthorRef, DeviceRecord, ItemRecord, RawRecord, RecoveryRecord, RootRecord, to_value,
};
use crate::recovery::RecoveryKit;
use crate::rotation::{Rotation, RotationEffect, RotationEvent};
use crate::vault::{self, Recipient, VaultKey, VaultRef};
use crate::view::{self, VaultView, ViewContext};
use crate::{Error, Result};

/// Space key of every account's personal vault.
pub const PERSONAL_SKEY: &str = "personal";
/// Space key of every account's recovery backup space.
pub const RECOVERY_SKEY: &str = "recovery";

/// Kist's use cases for one signed-in device.
pub struct Engine<N, T, C> {
    net: N,
    trust: T,
    clock: C,
    me: LocalIdentity,
}

/// Fields for a new or updated item.
#[derive(Debug, Clone)]
pub struct ItemInput {
    /// Item name.
    pub name: String,
    /// Item kind.
    pub kind: ItemKind,
    /// Fields.
    pub fields: BTreeMap<String, String>,
    /// Notes.
    pub notes: Option<String>,
}

impl<N: Network, T: TrustStore, C: Clock> Engine<N, T, C> {
    /// Creates an engine for an enrolled device.
    pub fn new(net: N, trust: T, clock: C, me: LocalIdentity) -> Self {
        Self {
            net,
            trust,
            clock,
            me,
        }
    }

    /// This device's identity.
    pub fn identity(&self) -> &LocalIdentity {
        &self.me
    }

    /// The network adapter.
    pub fn network(&self) -> &N {
        &self.net
    }

    fn author(&self) -> AuthorRef {
        AuthorRef {
            did: self.me.did.clone(),
            device: self.me.device.id(),
        }
    }

    fn record<R: serde::Serialize>(collection: &str, rkey: String, value: &R) -> RawRecord {
        RawRecord {
            collection: collection.into(),
            rkey,
            value: to_value(value),
        }
    }

    // ─── Accounts ───────────────────────────────────────────────────────────

    /// Creates a brand-new account on this network: account keys, this
    /// device's certificate, the personal vault and the recovery backup.
    pub async fn init_account(
        net: N,
        trust: T,
        clock: C,
        device_name: &str,
    ) -> Result<(Self, RecoveryKit)> {
        let account = AccountKeys::generate();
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
        );
        net.publish_root(&root).await?;
        net.publish_device(&cert).await?;
        trust
            .pin_root(&did, &account.root().verifying_key())
            .await?;

        let kit = RecoveryKit::generate();
        let backup = kit.seal(&account);
        let me = LocalIdentity {
            did,
            device,
            kind: DeviceKind::Full,
            name: device_name.into(),
            account: Some(account),
        };
        let engine = Self::new(net, trust, clock, me);
        let recovery = engine
            .net
            .create_vault(Some(RECOVERY_SKEY), SpacePolicy::Personal)
            .await?;
        engine
            .net
            .put_record(
                &recovery,
                &Self::record(nsid::RECOVERY, "self".into(), &backup),
            )
            .await?;
        engine
            .create_vault("Personal", SpacePolicy::Personal, Some(PERSONAL_SKEY))
            .await?;
        Ok((engine, kit))
    }

    /// Restores account keys from a recovery kit onto a new device, which is
    /// certified and published. Existing vaults open through the envelopes
    /// wrapped to the account key.
    pub async fn recover(
        net: N,
        trust: T,
        clock: C,
        kit: &RecoveryKit,
        device_name: &str,
    ) -> Result<Self> {
        let did = net.did().to_owned();
        let recovery = VaultRef::parse(&format!(
            "at:space/{did}/{}/{RECOVERY_SKEY}",
            nsid::VAULT_SPACE
        ))?;
        let snapshot = net.snapshot(&recovery).await?;
        let raw = snapshot
            .repos
            .iter()
            .filter(|r| r.did == did)
            .flat_map(|r| r.records.iter())
            .find(|r| r.collection == nsid::RECOVERY)
            .ok_or_else(|| Error::NotFound("recovery backup".into()))?;
        let account = kit.open(&raw.parse::<RecoveryRecord>()?)?;

        let published = net.account_records(&did).await?;
        let verified = VerifiedAccount::verify(&did, &published, None)?;
        if verified.root != account.root().verifying_key() {
            return Err(Error::RootKeyChanged { did });
        }
        trust.pin_root(&did, &verified.root).await?;
        let device = DeviceKeys::generate();
        let cert = cert::certify_device(
            &did,
            account.root(),
            &device.public(),
            device_name,
            DeviceKind::Full,
            clock.now(),
        );
        net.publish_device(&cert).await?;
        let me = LocalIdentity {
            did,
            device,
            kind: DeviceKind::Full,
            name: device_name.into(),
            account: Some(account),
        };
        Ok(Self::new(net, trust, clock, me))
    }

    /// Fetches, verifies and pins (on first use) an account.
    pub async fn verified_account(&self, did: &str) -> Result<VerifiedAccount> {
        let records = self.net.account_records(did).await?;
        let pinned = self.trust.pinned_root(did).await?;
        let account = VerifiedAccount::verify(did, &records, pinned.as_ref())?;
        if pinned.is_none() {
            self.trust.pin_root(did, &account.root).await?;
        }
        Ok(account)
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

    /// The trust anchor machines should be configured with for this account.
    pub async fn trust_anchor(&self) -> Result<TrustAnchor> {
        let (root, _) = self.my_records().await?;
        Ok(TrustAnchor::for_root(
            &self.me.did,
            root.root_key.as_slice(),
        ))
    }

    /// Lists this account's certified devices.
    pub async fn devices(&self) -> Result<VerifiedAccount> {
        self.verified_account(&self.me.did).await
    }

    /// Certifies a device directly, without pairing. Used for machines whose
    /// public keys were handed over out of band.
    pub async fn certify(
        &self,
        device: &DevicePublic,
        name: &str,
        kind: DeviceKind,
    ) -> Result<DeviceRecord> {
        let account = self.me.account()?;
        let cert = cert::certify_device(
            &self.me.did,
            account.root(),
            device,
            name,
            kind,
            self.clock.now(),
        );
        self.net.publish_device(&cert).await?;
        Ok(cert)
    }

    /// Revokes a device and rotates every vault this account owns.
    pub async fn revoke_device(&self, device: &DeviceId) -> Result<Vec<VaultRef>> {
        if *device == self.me.device.id() {
            return Err(Error::Protocol("a device cannot revoke itself".into()));
        }
        let account = self.me.account()?;
        let rec = cert::revoke_device(&self.me.did, account.root(), device, self.clock.now());
        self.net.publish_revocation(&rec).await?;
        let mut rotated = Vec::new();
        for vault in self.list_vaults().await? {
            let view = self.open_vault(&vault).await?;
            if view.log.members().get(&self.me.did) == Some(&Role::Owner) {
                self.run_rotation(&view, vec![]).await?;
                rotated.push(vault);
            }
        }
        Ok(rotated)
    }

    async fn accounts(
        &self,
        dids: &[String],
        warnings: &mut Vec<String>,
    ) -> Result<BTreeMap<String, VerifiedAccount>> {
        let mut out = BTreeMap::new();
        for did in dids {
            match self.verified_account(did).await {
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

    // ─── Vaults ─────────────────────────────────────────────────────────────

    /// Lists the vaults this account can see, excluding the recovery space.
    pub async fn list_vaults(&self) -> Result<Vec<VaultRef>> {
        let mut vaults = self.net.list_vaults().await?;
        vaults.extend(self.trust.known_vaults().await?);
        vaults.retain(|v| !(v.authority() == self.me.did && v.skey() == RECOVERY_SKEY));
        vaults.sort();
        vaults.dedup();
        Ok(vaults)
    }

    /// Creates a vault with this account as authority and sole owner.
    pub async fn create_vault(
        &self,
        name: &str,
        policy: SpacePolicy,
        skey: Option<&str>,
    ) -> Result<VaultRef> {
        let vault = self.net.create_vault(skey, policy).await?;
        let key = VaultKey::generate();
        self.wrap_to_members(&vault, 1, &key, std::slice::from_ref(&self.me.did))
            .await?;
        let entry = membership::sign_entry(
            NewEntry {
                vault: &vault,
                seq: 0,
                epoch: 1,
                key: &key,
                name,
                members: BTreeMap::from([(self.me.did.clone(), Role::Owner)]),
                prev: None,
                author: &self.author(),
            },
            self.me.device.signer(),
        );
        self.net
            .put_record(
                &vault,
                &Self::record(nsid::META, crate::records::MetaRecord::rkey_for(0), &entry),
            )
            .await?;
        Ok(vault)
    }

    /// Syncs and verifies a vault, persisting high-water marks. Falls back to
    /// the cached snapshot when the network is unreachable.
    pub async fn open_vault(&self, vault: &VaultRef) -> Result<VaultView> {
        let mut warnings = Vec::new();
        let snapshot = match self.net.snapshot(vault).await {
            Ok(s) => {
                self.trust.cache_snapshot(&s).await?;
                s
            }
            Err(e @ Error::Port { .. }) => {
                warnings.push(format!("offline, using cached copy: {e}"));
                self.trust.cached_snapshot(vault).await?.ok_or(e)?
            }
            Err(e) => return Err(e),
        };
        let accounts = self
            .accounts(&view::involved_dids(&snapshot), &mut warnings)
            .await?;
        let item_hw = self.trust.item_high_water(vault).await?;
        let meta_hw = self.trust.meta_high_water(vault).await?;
        let mut view = view::build(
            &snapshot,
            &ViewContext {
                me: &self.me,
                accounts: &accounts,
                item_high_water: &item_hw,
                meta_high_water: meta_hw,
            },
        )?;
        view.warnings.splice(0..0, warnings);
        self.trust.remember_vault(vault).await?;
        self.trust
            .set_item_high_water(vault, &view.high_water())
            .await?;
        self.trust
            .set_meta_high_water(vault, view.log.head().seq)
            .await?;
        self.repair_envelopes(&view, &accounts).await?;
        Ok(view)
    }

    /// Wraps the current key to certified devices that lack an envelope:
    /// this account's own devices always, and every member's devices if this
    /// account is an owner.
    async fn repair_envelopes(
        &self,
        view: &VaultView,
        accounts: &BTreeMap<String, VerifiedAccount>,
    ) -> Result<()> {
        let epoch = view.epoch();
        let Ok(key) = view.current_key() else {
            return Ok(());
        };
        let owner = view.log.members().get(&self.me.did) == Some(&Role::Owner);
        for (did, account) in accounts {
            let member = view.log.members().contains_key(did);
            if !(member && (*did == self.me.did || owner)) {
                continue;
            }
            for (id, device) in &account.devices {
                if !view.has_envelope(epoch, did, Some(&id.0)) {
                    self.put_envelope(&view.vault, epoch, key, did, Some(&device.public))
                        .await?;
                }
            }
        }
        Ok(())
    }

    async fn put_envelope(
        &self,
        vault: &VaultRef,
        epoch: u64,
        key: &VaultKey,
        did: &str,
        device: Option<&DevicePublic>,
    ) -> Result<()> {
        let account_key;
        let (device_id, kem) = if let Some(d) = device {
            (Some(&d.id), &d.kem)
        } else {
            account_key = self.verified_account(did).await?.account_key;
            (None, &account_key)
        };
        let env = vault::wrap_key(
            vault,
            epoch,
            key,
            &Recipient {
                did,
                device: device_id,
                kem,
            },
            &self.author(),
            self.me.device.signer(),
        )?;
        let rkey = crate::records::EnvelopeRecord::rkey_for(epoch, did, device_id);
        self.net
            .put_record(vault, &Self::record(nsid::ENVELOPE, rkey, &env))
            .await
    }

    async fn wrap_to_members(
        &self,
        vault: &VaultRef,
        epoch: u64,
        key: &VaultKey,
        members: &[String],
    ) -> Result<()> {
        for did in members {
            let account = self.verified_account(did).await?;
            for device in account.devices.values() {
                self.put_envelope(vault, epoch, key, did, Some(&device.public))
                    .await?;
            }
            self.put_envelope(vault, epoch, key, did, None).await?;
        }
        Ok(())
    }

    /// Wraps the current key of every vault this device can open to a newly
    /// enrolled device of this account.
    pub async fn wrap_for_new_device(&self, device: &DevicePublic) -> Result<usize> {
        let mut count = 0;
        for vault in self.list_vaults().await? {
            let view = self.open_vault(&vault).await?;
            if !view.has_envelope(view.epoch(), &self.me.did, Some(&device.id.0)) {
                self.put_envelope(
                    &vault,
                    view.epoch(),
                    view.current_key()?,
                    &self.me.did,
                    Some(device),
                )
                .await?;
                count += 1;
            }
        }
        Ok(count)
    }

    // ─── Items ──────────────────────────────────────────────────────────────

    async fn write_version(
        &self,
        view: &VaultView,
        item_id: &str,
        plaintext: &ItemPlaintext,
    ) -> Result<ItemRecord> {
        let my_role = view.log.members().get(&self.me.did).copied();
        if !my_role.is_some_and(Role::can_write) {
            return Err(Error::NotAuthorized(format!(
                "{} may not write to this vault",
                self.me.did
            )));
        }
        let (version, prev) = view.latest.get(item_id).map_or((1, None), |cur| {
            (cur.record.version + 1, Some(cur.record.digest()))
        });
        let rec = item::seal(
            &SealItem {
                vault: &view.vault,
                item_id,
                epoch: view.epoch(),
                key: view.current_key()?,
                version,
                prev,
                author: &self.author(),
            },
            self.me.device.signer(),
            plaintext,
        )?;
        self.net
            .put_record(
                &view.vault,
                &Self::record(nsid::ITEM, ItemRecord::rkey_for(item_id, version), &rec),
            )
            .await?;
        Ok(rec)
    }

    /// Creates or updates an item by name.
    pub async fn put_item(&self, vault: &VaultRef, input: ItemInput) -> Result<ItemRecord> {
        let view = self.open_vault(vault).await?;
        let item_id = view
            .items()
            .get(input.name.as_str())
            .map_or_else(item::new_item_id, |i| i.record.item_id.clone());
        let plaintext = ItemPlaintext {
            name: input.name,
            kind: input.kind,
            fields: input.fields,
            notes: input.notes,
            deleted: false,
            needs_rotation: false,
        };
        self.write_version(&view, &item_id, &plaintext).await
    }

    /// Deletes an item by writing a tombstone version.
    pub async fn delete_item(&self, vault: &VaultRef, name: &str) -> Result<()> {
        let view = self.open_vault(vault).await?;
        let cur = view.item(name)?;
        let mut tomb = cur.plaintext.clone();
        tomb.deleted = true;
        tomb.fields.clear();
        tomb.notes = None;
        self.write_version(&view, &cur.record.item_id, &tomb)
            .await
            .map(|_| ())
    }

    /// Environment variables from every `env` item, later names winning.
    pub async fn env(&self, vault: &VaultRef) -> Result<BTreeMap<String, String>> {
        let view = self.open_vault(vault).await?;
        Ok(view
            .items()
            .values()
            .filter(|i| i.plaintext.kind == ItemKind::Env)
            .flat_map(|i| i.plaintext.fields.clone())
            .collect())
    }

    // ─── Membership ─────────────────────────────────────────────────────────

    fn require_authority_owner(&self, view: &VaultView) -> Result<()> {
        if view.vault.authority() != self.me.did
            || view.log.members().get(&self.me.did) != Some(&Role::Owner)
        {
            return Err(Error::NotAuthorized(
                "only the vault's authority can change membership".into(),
            ));
        }
        Ok(())
    }

    async fn append_entry(
        &self,
        view: &VaultView,
        epoch: u64,
        key: &VaultKey,
        members: BTreeMap<String, Role>,
    ) -> Result<()> {
        let head = view.log.head();
        let seq = head.seq + 1;
        let entry = membership::sign_entry(
            NewEntry {
                vault: &view.vault,
                seq,
                epoch,
                key,
                name: &view.name,
                members,
                prev: Some(head),
                author: &self.author(),
            },
            self.me.device.signer(),
        );
        self.net
            .put_record(
                &view.vault,
                &Self::record(
                    nsid::META,
                    crate::records::MetaRecord::rkey_for(seq),
                    &entry,
                ),
            )
            .await
    }

    /// Shares a vault with another account.
    pub async fn share(&self, vault: &VaultRef, did: &str, role: Role) -> Result<()> {
        let view = self.open_vault(vault).await?;
        self.require_authority_owner(&view)?;
        self.verified_account(did).await?;
        let mut members = view.log.members();
        members.insert(did.into(), role);
        self.net
            .put_members(vault, &BTreeMap::from([(did.to_owned(), role)]))
            .await?;
        self.wrap_to_members(vault, view.epoch(), view.current_key()?, &[did.to_owned()])
            .await?;
        self.append_entry(&view, view.epoch(), view.current_key()?, members)
            .await
    }

    /// Removes an account from a vault and rotates its key. Returns the new
    /// epoch.
    pub async fn unshare(&self, vault: &VaultRef, did: &str) -> Result<u64> {
        let view = self.open_vault(vault).await?;
        self.require_authority_owner(&view)?;
        if did == self.me.did {
            return Err(Error::Protocol("the authority cannot remove itself".into()));
        }
        if !view.log.members().contains_key(did) {
            return Err(Error::NotFound(format!("{did} is not a member")));
        }
        self.run_rotation(&view, vec![did.to_owned()]).await
    }

    /// Rotates a vault's key without changing membership.
    pub async fn rotate(&self, vault: &VaultRef) -> Result<u64> {
        let view = self.open_vault(vault).await?;
        self.require_authority_owner(&view)?;
        self.run_rotation(&view, vec![]).await
    }

    async fn run_rotation(&self, view: &VaultView, removed: Vec<String>) -> Result<u64> {
        let mut machine = Rotation::plan(
            view.vault.clone(),
            view.epoch(),
            view.log.members(),
            removed,
        );
        let mut event = RotationEvent::Start;
        loop {
            let (next, effects) = machine.handle(event)?;
            machine = next;
            for effect in effects {
                self.apply_rotation(view, effect).await?;
            }
            if let Rotation::Done { epoch } = machine {
                return Ok(epoch);
            }
            event = RotationEvent::Applied;
        }
    }

    async fn apply_rotation(&self, view: &VaultView, effect: RotationEffect) -> Result<()> {
        match effect {
            RotationEffect::RevokeSpaceAccess { vault, dids } => {
                if !dids.is_empty() {
                    self.net.remove_members(&vault, &dids).await?;
                }
                Ok(())
            }
            RotationEffect::WrapKeys {
                vault,
                epoch,
                key,
                members,
            } => self.wrap_to_members(&vault, epoch, &key, &members).await,
            RotationEffect::Reencrypt {
                vault,
                epoch,
                key,
                flag_items,
            } => {
                for cur in view.latest.values() {
                    let mut plaintext = cur.plaintext.clone();
                    plaintext.needs_rotation |= flag_items && !plaintext.deleted;
                    let rec = item::seal(
                        &SealItem {
                            vault: &vault,
                            item_id: &cur.record.item_id,
                            epoch,
                            key: &key,
                            version: cur.record.version + 1,
                            prev: Some(cur.record.digest()),
                            author: &self.author(),
                        },
                        self.me.device.signer(),
                        &plaintext,
                    )?;
                    let rkey = ItemRecord::rkey_for(&rec.item_id, rec.version);
                    self.net
                        .put_record(&vault, &Self::record(nsid::ITEM, rkey, &rec))
                        .await?;
                }
                Ok(())
            }
            RotationEffect::Activate {
                epoch,
                key,
                members,
                ..
            } => self.append_entry(view, epoch, &key, members).await,
        }
    }

    // ─── Machines ───────────────────────────────────────────────────────────

    /// Seals a vault's `env` items into a bundle for one machine.
    pub async fn seal_bundle(
        &self,
        vault: &VaultRef,
        machine: &MachinePublic,
        ttl: u64,
    ) -> Result<Bundle> {
        let env = self.env(vault).await?;
        let view = self.open_vault(vault).await?;
        let (root, cert) = self.my_records().await?;
        bundle::seal(&SealBundle {
            vault: vault.as_str(),
            epoch: view.epoch(),
            env: &env,
            issuer: &self.me,
            issuer_root: &root,
            issuer_device: &cert,
            recipient: machine,
            now: self.clock.now(),
            ttl,
        })
    }
}

#[cfg(test)]
mod tests;
