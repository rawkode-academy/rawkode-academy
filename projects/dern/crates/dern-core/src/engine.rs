//! The application service: Dern's use cases, written against the [`ports`].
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

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use crate::bundle::{self, Bundle, MachinePublic, SealBundle, TrustAnchor};
use crate::cert::{self, VerifiedAccount};
use crate::fsm::StateMachine as _;
use crate::item::{self, ItemPlaintext, ItemType, SealItem};
use crate::keys::{AccountKeys, DeviceId, DeviceKeys, DeviceKind, DevicePublic, LocalIdentity};
use crate::membership::{self, NewEntry, Role};
use crate::nsid;
use crate::pairing::Certifier;
use crate::ports::{Clock, ItemMark, Network, SpacePolicy, TrustStore, VaultSnapshot};
use crate::records::{AuthorRef, DeviceRecord, ItemRecord, RawRecord, RootRecord, to_value};
use crate::recovery::RecoveryKit;
use crate::rotation::{Rotation, RotationEffect, RotationEvent};
use crate::schema::{self, ConfigModule, Evaluated, Evaluator, ItemData, PassThrough};
use crate::vault::{self, Recipient, VaultKey, VaultRef};
use crate::view::{self, VaultView, ViewContext};
use crate::{Error, Result};

/// Space key of every account's personal vault.
pub const PERSONAL_SKEY: &str = "personal";
/// Name of the hidden item holding a vault's config module.
pub const CONFIG_ITEM: &str = ".dern/config";

/// Dern's use cases for one signed-in device.
pub struct Engine<N, T, C> {
    net: N,
    trust: T,
    clock: C,
    me: LocalIdentity,
    evaluator: Arc<dyn Evaluator>,
    views: Mutex<ViewCache>,
}

/// Verified views kept in memory while the engine lives, so reads need not
/// sync. Every write through the engine forgets the vault's view first.
#[derive(Default)]
struct ViewCache {
    /// Bumped by every forget, so a sync that started before a write
    /// cannot store the view it built from the older snapshot.
    generation: u64,
    views: BTreeMap<VaultRef, VaultView>,
    /// Vaults written to since they were last synced, whose cached
    /// snapshots lack the write.
    written: BTreeSet<VaultRef>,
}

/// A vault's config module and the version it was read at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultConfig {
    /// The module's files.
    pub module: ConfigModule,
    /// Item version of the config, for optimistic concurrency on push.
    pub version: u64,
}

/// A resolved item: its vault, record and evaluated value.
#[derive(Debug, Clone)]
pub struct ResolvedItem {
    /// The vault the item actually lives in (differs from the one asked
    /// about when the item is a shared link).
    pub vault: VaultRef,
    /// The decrypted item.
    pub plaintext: ItemPlaintext,
    /// The item unified with its type, derived fields included.
    pub value: serde_json::Value,
    /// Version of the item.
    pub version: u64,
}

/// What [`Engine::revoke_device`] did.
#[derive(Debug, Default)]
pub struct RevokeOutcome {
    /// Vaults rotated to a new key.
    pub rotated: Vec<VaultRef>,
    /// Vaults that could not be rotated, with the reason. They stay readable
    /// by the revoked device until rotated.
    pub failed: Vec<(VaultRef, String)>,
}

/// Fields for a new or updated item.
#[derive(Debug, Clone)]
pub struct ItemInput {
    /// Item name.
    pub name: String,
    /// Item type.
    pub kind: ItemType,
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
            evaluator: Arc::new(PassThrough),
            views: Mutex::default(),
        }
    }

    /// Uses `evaluator` to validate and evaluate vaults that have a config.
    #[must_use]
    pub fn with_evaluator(mut self, evaluator: Arc<dyn Evaluator>) -> Self {
        self.evaluator = evaluator;
        self
    }

    /// This device's identity.
    pub fn identity(&self) -> &LocalIdentity {
        &self.me
    }

    /// The network adapter.
    pub fn network(&self) -> &N {
        &self.net
    }

    /// The trust store.
    pub fn trust(&self) -> &T {
        &self.trust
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
    /// publishes a root, a device or a revocation. Run it before showing a
    /// new recovery kit, so that nothing is shown or written for an account
    /// that is already set up.
    ///
    /// This guards against mistakes, not attackers: a PDS that hides the
    /// records can still make an account look new, but then the old devices
    /// will refuse the new root because they pinned the old one.
    pub async fn ensure_new_account(net: &N) -> Result<()> {
        let did = net.did();
        let records = net.account_records(did).await?;
        if records.root.is_some() || !records.devices.is_empty() || !records.revocations.is_empty()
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
        engine
            .create_vault("Personal", SpacePolicy::Personal, Some(PERSONAL_SKEY))
            .await?;
        Ok(engine)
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
        let pinned = trust.pinned_root(&did).await?;
        let remembered = trust.revocations(&did).await?;
        let verified = VerifiedAccount::verify(&did, &published, pinned.as_ref(), &remembered)?;
        if verified.root != account.root().verifying_key() {
            return Err(Error::Protocol(
                "this recovery kit does not belong to this account".into(),
            ));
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

    /// Fetches and verifies an account against its pinned root, if any.
    /// Never pins: an account becomes trusted only through
    /// [`Self::confirm_account`] or [`Self::join_vault`], after the user has
    /// checked its fingerprint. Revocations seen once for a confirmed account
    /// stay in force even if the PDS later hides them.
    pub async fn verified_account(&self, did: &str) -> Result<VerifiedAccount> {
        let records = self.net.account_records(did).await?;
        let pinned = self.trust.pinned_root(did).await?;
        let remembered = self.trust.revocations(did).await?;
        let account = VerifiedAccount::verify(did, &records, pinned.as_ref(), &remembered)?;
        if pinned.is_some() && account.revoked != remembered {
            self.trust
                .remember_revocations(did, &account.revoked)
                .await?;
        }
        self.trust.cache_account(did, &records).await?;
        Ok(account)
    }

    /// Verifies an account from the records cached when it last verified,
    /// without the network. `None` if none are cached.
    async fn cached_account(&self, did: &str) -> Result<Option<VerifiedAccount>> {
        let Some(records) = self.trust.cached_account(did).await? else {
            return Ok(None);
        };
        let pinned = self.trust.pinned_root(did).await?;
        let remembered = self.trust.revocations(did).await?;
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

    /// Pins an account once the user has confirmed its fingerprint. Fails,
    /// and pins nothing, if the published root does not match `anchor`.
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
        Ok(account)
    }

    /// Verifies an account that keys will be wrapped to: it must be this
    /// account or one the user confirmed.
    async fn confirmed_account(&self, did: &str) -> Result<VerifiedAccount> {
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
        let pinned = self.trust.pinned_root(&self.me.did).await?;
        let remembered = self.trust.revocations(&self.me.did).await?;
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
    /// account's verified records.
    pub async fn trust_anchor(&self) -> Result<TrustAnchor> {
        let pinned = self.trust.pinned_root(&self.me.did).await?.ok_or_else(|| {
            Error::NotAuthorized(format!(
                "root key for {} is not pinned in this device's trust store",
                self.me.did
            ))
        })?;
        let verified = self.verified_account(&self.me.did).await?;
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
        if *device == self.me.device.id() {
            return Err(Error::Protocol("a device cannot revoke itself".into()));
        }
        self.check_account_keys(account).await?;
        // Revoking a device also revokes every device it vouched for, which
        // may include this one.
        let records = self.net.account_records(&self.me.did).await?;
        let pinned = self.trust.pinned_root(&self.me.did).await?;
        let mut remembered = self.trust.revocations(&self.me.did).await?;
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

    async fn accounts(
        &self,
        dids: &[String],
        warnings: &mut Vec<String>,
    ) -> Result<BTreeMap<String, VerifiedAccount>> {
        let fetched =
            futures_util::future::join_all(dids.iter().map(|did| self.verified_account(did))).await;
        let mut out = BTreeMap::new();
        for (did, account) in dids.iter().zip(fetched) {
            // Offline, the records cached when the account last verified
            // stand in, verified again.
            let account = match account {
                Err(e @ Error::Port { .. }) => self.cached_account(did).await?.ok_or(e),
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

    // ─── Vaults ─────────────────────────────────────────────────────────────

    /// Lists the vaults this account can see.
    pub async fn list_vaults(&self) -> Result<Vec<VaultRef>> {
        let mut vaults = self.net.list_vaults().await?;
        vaults.extend(self.trust.known_vaults().await?);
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
                expiries: BTreeMap::new(),
                prev: None,
                author: &self.author(),
            },
            self.me.device.signer(),
        );
        self.put_record(
            &vault,
            &Self::record(nsid::META, crate::records::MetaRecord::rkey_for(0), &entry),
        )
        .await?;
        Ok(vault)
    }

    /// Syncs and verifies a vault, persisting high-water marks. Falls back to
    /// the cached snapshot when the network is unreachable. Repos that have
    /// not changed since the cached snapshot are not listed again, but the
    /// whole snapshot is verified as if they had been.
    pub async fn open_vault(&self, vault: &VaultRef) -> Result<VaultView> {
        self.require_confirmed_authority(vault).await?;
        let generation = self.views.lock().expect("lock").generation;
        let mut warnings = Vec::new();
        // A cache that no longer parses is only a cache: list everything.
        let cached = self.trust.cached_snapshot(vault).await.ok().flatten();
        let (snapshot, fresh) = match self.net.snapshot(vault, cached.as_ref()).await {
            Ok(s) => (s, true),
            Err(e @ Error::Port { .. }) => {
                warnings.push(format!("offline, using cached copy: {e}"));
                (cached.ok_or(e)?, false)
            }
            Err(e) => return Err(e),
        };
        let accounts = self
            .accounts(&view::involved_dids(&snapshot), &mut warnings)
            .await?;
        let (mut view, item_hw) = self.build_view(&snapshot, &accounts).await?;
        view.warnings.splice(0..0, warnings);
        self.trust.remember_vault(vault).await?;
        self.trust
            .set_item_high_water(vault, &view.high_water(&item_hw))
            .await?;
        let head = view.log.head();
        self.trust
            .set_meta_high_water(vault, (head.seq, head.digest()))
            .await?;
        // Cached only once it verified and the marks it set are saved, so
        // the cache never holds a snapshot older than the marks.
        if fresh {
            self.trust.cache_snapshot(&snapshot).await?;
        }
        self.repair_envelopes(&mut view, accounts).await;
        self.keep_view(generation, &view);
        Ok(view)
    }

    /// Opens a vault from what this device already holds, without the
    /// network: the view kept in memory since the last sync, or else the
    /// cached snapshot and account records, verified in full against the
    /// pinned roots and high-water marks. `None` if nothing usable is
    /// cached. The result may be stale; [`Engine::open_vault`] syncs.
    pub async fn open_cached(&self, vault: &VaultRef) -> Result<Option<VaultView>> {
        {
            let cache = self.views.lock().expect("lock");
            if let Some(view) = cache.views.get(vault) {
                return Ok(Some(view.clone()));
            }
            if cache.written.contains(vault) {
                return Ok(None);
            }
        }
        self.require_confirmed_authority(vault).await?;
        let generation = self.views.lock().expect("lock").generation;
        let Some(snapshot) = self.trust.cached_snapshot(vault).await.ok().flatten() else {
            return Ok(None);
        };
        let mut accounts = BTreeMap::new();
        for did in view::involved_dids(&snapshot) {
            match self.cached_account(&did).await {
                Ok(Some(a)) => {
                    accounts.insert(did, a);
                }
                Ok(None) if did != self.me.did => {}
                Ok(None) => return Ok(None),
                Err(e @ Error::RootKeyChanged { .. }) => return Err(e),
                Err(_) => {}
            }
        }
        // A cache that does not verify, say one older than the marks, is
        // not an attack on this device: syncing will tell.
        let Ok((view, _)) = self.build_view(&snapshot, &accounts).await else {
            return Ok(None);
        };
        self.keep_view(generation, &view);
        Ok(Some(view))
    }

    /// The vault as this device last saw it if it holds a usable copy, or
    /// else synced.
    pub async fn read_vault(&self, vault: &VaultRef) -> Result<VaultView> {
        match self.open_cached(vault).await? {
            Some(view) => Ok(view),
            None => self.open_vault(vault).await,
        }
    }

    async fn require_confirmed_authority(&self, vault: &VaultRef) -> Result<()> {
        let authority = vault.authority();
        if authority != self.me.did && !self.is_confirmed(authority).await? {
            return Err(Error::NotAuthorized(format!(
                "the authority of {vault}, {authority}, has not been confirmed; \
                 join it with their fingerprint first"
            )));
        }
        Ok(())
    }

    async fn build_view(
        &self,
        snapshot: &VaultSnapshot,
        accounts: &BTreeMap<String, VerifiedAccount>,
    ) -> Result<(VaultView, BTreeMap<String, ItemMark>)> {
        let item_hw = self.trust.item_high_water(&snapshot.vault).await?;
        let meta_hw = self.trust.meta_high_water(&snapshot.vault).await?;
        let view = view::build(
            snapshot,
            &ViewContext {
                me: &self.me,
                accounts,
                item_high_water: &item_hw,
                meta_high_water: meta_hw,
            },
        )?;
        Ok((view, item_hw))
    }

    fn keep_view(&self, generation: u64, view: &VaultView) {
        let mut cache = self.views.lock().expect("lock");
        if cache.generation == generation {
            cache.views.insert(view.vault.clone(), view.clone());
            cache.written.remove(&view.vault);
        }
    }

    /// Drops a vault's kept view before it is written to, so the next read
    /// syncs.
    fn forget(&self, vault: &VaultRef) {
        let mut cache = self.views.lock().expect("lock");
        cache.generation += 1;
        cache.views.remove(vault);
        cache.written.insert(vault.clone());
    }

    async fn put_record(&self, vault: &VaultRef, record: &RawRecord) -> Result<()> {
        self.forget(vault);
        self.net.put_record(vault, record).await
    }

    async fn put_members(&self, vault: &VaultRef, members: &BTreeMap<String, Role>) -> Result<()> {
        self.forget(vault);
        self.net.put_members(vault, members).await
    }

    async fn remove_members(&self, vault: &VaultRef, dids: &[String]) -> Result<()> {
        self.forget(vault);
        self.net.remove_members(vault, dids).await
    }

    /// Joins a vault shared with this account. When `trust` is provided, it
    /// is always verified against the vault's authority even if that account
    /// was already confirmed. When `trust` is omitted, the authority must
    /// already be confirmed.
    pub async fn join_vault(
        &self,
        vault: &VaultRef,
        trust: Option<&TrustAnchor>,
    ) -> Result<VaultView> {
        let authority = vault.authority();
        if let Some(anchor) = trust {
            if anchor.did != authority {
                return Err(Error::NotAuthorized(format!(
                    "the fingerprint is for {}, but {vault} belongs to {authority}",
                    anchor.did
                )));
            }
            if let Some(pinned) = self.trust.pinned_root(authority).await? {
                if TrustAnchor::for_root(authority, pinned.as_slice()) != *anchor {
                    return Err(Error::RootKeyChanged {
                        did: authority.into(),
                    });
                }
            } else {
                self.confirm_account(anchor).await?;
            }
        } else if authority != self.me.did && !self.is_confirmed(authority).await? {
            return Err(Error::NotAuthorized(format!(
                "{authority} has not been confirmed; pass their fingerprint to join"
            )));
        }
        self.open_vault(vault).await
    }

    /// Wraps the current key to certified full devices that lack an envelope:
    /// this account's own full devices always, and every member's full devices
    /// if this account is an owner. Machine devices are never auto-wrapped.
    /// Members are taken from the verified log, never from unverified records.
    /// Failures become warnings: a reader may not be allowed to write at all.
    async fn repair_envelopes(
        &self,
        view: &mut VaultView,
        mut accounts: BTreeMap<String, VerifiedAccount>,
    ) {
        let epoch = view.epoch();
        let Ok(key) = view.current_key().cloned() else {
            return;
        };
        let members = view.log.members();
        let owner = members.get(&self.me.did) == Some(&Role::Owner);
        let mut warnings = Vec::new();
        for did in members.keys() {
            if !(*did == self.me.did || owner) {
                continue;
            }
            if *did != self.me.did && !matches!(self.is_confirmed(did).await, Ok(true)) {
                warnings.push(format!(
                    "not wrapping the key to {did}: their fingerprint has not been confirmed"
                ));
                continue;
            }
            if !accounts.contains_key(did) {
                match self.verified_account(did).await {
                    Ok(a) => {
                        accounts.insert(did.clone(), a);
                    }
                    Err(e) => {
                        warnings.push(format!("account {did}: {e}"));
                        continue;
                    }
                }
            }
            for (id, device) in &accounts[did].devices {
                if device.kind != DeviceKind::Full {
                    continue;
                }
                if view.has_envelope(epoch, did, Some(&id.0)) {
                    continue;
                }
                match self
                    .put_envelope(&view.vault, epoch, &key, did, Some(&device.public))
                    .await
                {
                    Ok(()) => view
                        .envelopes
                        .push((epoch, did.clone(), Some(id.0.clone()))),
                    Err(e) => warnings.push(format!("could not wrap the key to {did}/{id}: {e}")),
                }
            }
        }
        view.warnings.extend(warnings);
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
            account_key = self.confirmed_account(did).await?.account_key;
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
        self.put_record(vault, &Self::record(nsid::ENVELOPE, rkey, &env))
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
            let account = self.confirmed_account(did).await?;
            for device in account
                .devices
                .values()
                .filter(|d| d.kind == DeviceKind::Full)
            {
                self.put_envelope(vault, epoch, key, did, Some(&device.public))
                    .await?;
            }
            self.put_envelope(vault, epoch, key, did, None).await?;
        }
        Ok(())
    }

    /// Makes sure a newly enrolled full device of this account has the current
    /// key of every vault this device can open. Machine devices are never
    /// auto-wrapped all vaults and return `Ok(0)`.
    pub async fn wrap_for_new_device(&self, device: &DevicePublic) -> Result<usize> {
        let account = self.verified_account(&self.me.did).await?;
        let verified = account.device(&device.id)?;
        if verified.public != *device {
            return Err(Error::Protocol(format!(
                "device {} public keys do not match its certificate",
                device.id
            )));
        }
        if verified.kind != DeviceKind::Full {
            return Ok(0);
        }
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
            }
            count += 1;
        }
        Ok(count)
    }

    /// Explicitly wraps `vault`'s current key to one certified device of this
    /// account (for example, granting a [`DeviceKind::Machine`] device access
    /// to a single scoped vault).
    pub async fn wrap_for_device(&self, vault: &VaultRef, device: &DeviceId) -> Result<()> {
        let view = self.open_vault(vault).await?;
        let account = self.verified_account(&self.me.did).await?;
        let verified = account.device(device)?;
        if !view.has_envelope(view.epoch(), &self.me.did, Some(&device.0)) {
            self.put_envelope(
                vault,
                view.epoch(),
                view.current_key()?,
                &self.me.did,
                Some(&verified.public),
            )
            .await?;
        }
        Ok(())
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
        let (version, prev) = match view.latest.get(item_id) {
            Some(cur) => (next_version(cur.record.version)?, Some(cur.record.digest())),
            None => (1, None),
        };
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
        self.put_record(
            &view.vault,
            &Self::record(nsid::ITEM, ItemRecord::rkey_for(item_id, version), &rec),
        )
        .await?;
        Ok(rec)
    }

    /// Items handed to the evaluator: live, user-visible items.
    fn item_data(view: &VaultView) -> BTreeMap<String, ItemData> {
        view.items()
            .into_iter()
            .filter(|(_, i)| !i.plaintext.kind.is_internal())
            .map(|(name, i)| {
                (
                    name.to_owned(),
                    ItemData {
                        kind: i.plaintext.kind.clone(),
                        fields: i.plaintext.fields.clone(),
                    },
                )
            })
            .collect()
    }

    fn owner_item_names(view: &VaultView) -> BTreeSet<String> {
        view.items()
            .into_iter()
            .filter(|(_, i)| {
                !i.plaintext.kind.is_internal()
                    && view.log.role_during(&i.record.author.did, i.record.epoch)
                        == Some(Role::Owner)
            })
            .map(|(name, _)| name.to_owned())
            .collect()
    }

    /// The vault's config module, if it has one.
    #[must_use]
    pub fn config_of(view: &VaultView) -> Option<VaultConfig> {
        view.config_item().map(|i| VaultConfig {
            module: i.plaintext.fields.clone(),
            version: i.record.version,
        })
    }

    fn evaluate_view_isolated(
        &self,
        view: &VaultView,
        items: &BTreeMap<String, ItemData>,
        extra_protected: &[&str],
    ) -> Result<(Evaluated, Vec<String>)> {
        let mut protected = Self::owner_item_names(view);
        for &name in extra_protected {
            protected.insert(name.to_owned());
        }
        match Self::config_of(view) {
            Some(cfg) => {
                schema::validate_module(&cfg.module)?;
                self.evaluator
                    .evaluate_isolated(&cfg.module, items, &protected)
            }
            None => PassThrough
                .evaluate(&ConfigModule::new(), items)
                .map(|e| (e, Vec::new())),
        }
    }

    /// Evaluates every item of a vault against its config, quarantining any
    /// malformed non-owner writer items.
    pub async fn evaluate(&self, vault: &VaultRef) -> Result<Evaluated> {
        let view = self.open_vault(vault).await?;
        self.evaluate_view_isolated(&view, &Self::item_data(&view), &[])
            .map(|(evaluated, _)| evaluated)
    }

    /// Evaluates every item of a vault against its config and returns any
    /// view and quarantine warnings.
    pub async fn evaluate_with_warnings(
        &self,
        vault: &VaultRef,
    ) -> Result<(Evaluated, Vec<String>)> {
        let view = self.open_vault(vault).await?;
        let (evaluated, quarantine_warnings) =
            self.evaluate_view_isolated(&view, &Self::item_data(&view), &[])?;
        let mut warnings = view.warnings;
        warnings.extend(quarantine_warnings);
        Ok((evaluated, warnings))
    }

    /// Reads a vault's config module.
    pub async fn config(&self, vault: &VaultRef) -> Result<Option<VaultConfig>> {
        Ok(Self::config_of(&self.open_vault(vault).await?))
    }

    /// Replaces a vault's config module. `base` is the version it was pulled
    /// at; if someone pushed since, this fails rather than overwriting. The
    /// new module must accept every existing valid item (pre-existing broken
    /// non-owner writer items are isolated).
    pub async fn put_config(
        &self,
        vault: &VaultRef,
        module: ConfigModule,
        base: Option<u64>,
    ) -> Result<u64> {
        schema::validate_module(&module)?;
        let view = self.open_vault(vault).await?;
        if view.log.members().get(&self.me.did) != Some(&Role::Owner) {
            return Err(Error::NotAuthorized(
                "only owners can change a vault's config".into(),
            ));
        }
        let current = Self::config_of(&view);
        if current.as_ref().map(|c| c.version) != base {
            return Err(Error::Protocol(format!(
                "config of {} changed since it was pulled (now v{}); pull first",
                view.name,
                current.map_or(0, |c| c.version)
            )));
        }
        if current.as_ref().is_some_and(|c| c.module == module) {
            return Ok(base.unwrap_or_default());
        }
        let all_items = Self::item_data(&view);
        if current.is_some()
            && let Ok((valid_now, _)) = self.evaluate_view_isolated(&view, &all_items, &[])
        {
            let filtered: BTreeMap<String, ItemData> = all_items
                .into_iter()
                .filter(|(name, _)| valid_now.items.contains_key(name))
                .collect();
            self.evaluator.evaluate(&module, &filtered)?;
        } else {
            let owners = Self::owner_item_names(&view);
            self.evaluator
                .evaluate_isolated(&module, &all_items, &owners)?;
        }
        let item_id = if view.latest.contains_key(item::CONFIG_ITEM_ID) {
            item::CONFIG_ITEM_ID.to_owned()
        } else if let Some(existing) = view.config_item() {
            existing.record.item_id.clone()
        } else {
            item::CONFIG_ITEM_ID.to_owned()
        };
        let plaintext = ItemPlaintext {
            name: CONFIG_ITEM.into(),
            kind: ItemType::internal(ItemType::CONFIG),
            fields: module,
            notes: None,
            deleted: false,
            needs_rotation: false,
        };
        Ok(self
            .write_version(&view, &item_id, &plaintext)
            .await?
            .version)
    }

    /// Creates or updates an item by name, validating it against the vault's
    /// config. Writing to a shared item's link writes to the shared copy.
    pub async fn put_item(&self, vault: &VaultRef, input: ItemInput) -> Result<ItemRecord> {
        if input.name.starts_with('.') || input.kind.is_internal() {
            return Err(Error::Protocol(
                "item names starting with '.' and dern.* types are reserved".into(),
            ));
        }
        let view = self.open_vault(vault).await?;
        if let Some(link) = view.items().get(input.name.as_str())
            && let Some((target, name)) = trusted_link(&view, link)?
        {
            let mut input = input;
            input.name = name;
            return self.put_item_direct(&target, input).await;
        }
        self.put_item_in(&view, input).await
    }

    /// Writes an item into a link's target vault, never following further
    /// links.
    async fn put_item_direct(&self, vault: &VaultRef, input: ItemInput) -> Result<ItemRecord> {
        let view = self.open_vault(vault).await?;
        if view
            .items()
            .get(input.name.as_str())
            .is_some_and(|i| i.plaintext.kind.as_str() == ItemType::LINK)
        {
            return Err(Error::Protocol("links do not chain".into()));
        }
        self.put_item_in(&view, input).await
    }

    async fn put_item_in(&self, view: &VaultView, input: ItemInput) -> Result<ItemRecord> {
        let mut items = Self::item_data(view);
        items.insert(
            input.name.clone(),
            ItemData {
                kind: input.kind.clone(),
                fields: input.fields.clone(),
            },
        );
        self.evaluate_view_isolated(view, &items, &[input.name.as_str()])?;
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
        self.write_version(view, &item_id, &plaintext).await
    }

    /// Reads an item, following a shared link, evaluated against its config.
    pub async fn get_item(&self, vault: &VaultRef, name: &str) -> Result<ResolvedItem> {
        let view = self.open_vault(vault).await?;
        let item = view.item(name)?;
        if let Some((target, target_item)) = trusted_link(&view, item)? {
            let view = self.open_vault(&target).await?;
            let item = view.item(&target_item)?;
            if item.plaintext.kind.as_str() == ItemType::LINK {
                return Err(Error::Protocol("links do not chain".into()));
            }
            return self.resolve(&view, &target_item, item);
        }
        self.resolve(&view, name, item)
    }

    /// Reads an item as [`Engine::get_item`] does, but from the copy this
    /// device holds when it has one: see [`Engine::read_vault`].
    pub async fn read_item(&self, vault: &VaultRef, name: &str) -> Result<ResolvedItem> {
        let view = self.read_vault(vault).await?;
        let item = view.item(name)?;
        if let Some((target, target_item)) = trusted_link(&view, item)? {
            let view = self.read_vault(&target).await?;
            let item = view.item(&target_item)?;
            if item.plaintext.kind.as_str() == ItemType::LINK {
                return Err(Error::Protocol("links do not chain".into()));
            }
            return self.resolve(&view, &target_item, item);
        }
        self.resolve(&view, name, item)
    }

    fn resolve(&self, view: &VaultView, name: &str, item: &view::ViewItem) -> Result<ResolvedItem> {
        let (evaluated, _warnings) =
            self.evaluate_view_isolated(view, &Self::item_data(view), &[name])?;
        Ok(ResolvedItem {
            vault: view.vault.clone(),
            value: evaluated.items.get(name).cloned().unwrap_or_default(),
            plaintext: item.plaintext.clone(),
            version: item.record.version,
        })
    }

    /// Deletes an item by writing a tombstone version. Deleting a link
    /// removes only the link.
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

    fn env_from_view(&self, view: &VaultView) -> Result<BTreeMap<String, String>> {
        let (evaluated, _warnings) =
            self.evaluate_view_isolated(view, &Self::item_data(view), &[])?;
        let env = if let Some(env) = evaluated.env {
            env
        } else {
            view.items()
                .values()
                .filter(|i| i.plaintext.kind.as_str() == ItemType::ENV)
                .filter(|i| {
                    view.log.role_during(&i.record.author.did, i.record.epoch) == Some(Role::Owner)
                })
                .flat_map(|i| i.plaintext.fields.clone())
                .collect()
        };
        crate::env_policy::validate_env(&env)?;
        Ok(env)
    }

    /// The vault's environment: its config's `env` if it defines one,
    /// otherwise the fields of every `#Env` item whose latest version an
    /// owner wrote, later names winning. Enforces [`crate::env_policy`].
    pub async fn env(&self, vault: &VaultRef) -> Result<BTreeMap<String, String>> {
        let view = self.open_vault(vault).await?;
        self.env_from_view(&view)
    }

    /// Shares one item: moves it into a new single-item vault shared with
    /// `did`, and leaves a link in its place. Returns the new vault.
    pub async fn share_item(
        &self,
        vault: &VaultRef,
        name: &str,
        did: &str,
        role: Role,
        expires_at: Option<u64>,
    ) -> Result<VaultRef> {
        let view = self.open_vault(vault).await?;
        let item = view.item(name)?;
        if let Some((target, _)) = trusted_link(&view, item)? {
            self.share(&target, did, role, expires_at).await?;
            return Ok(target);
        }
        if item.plaintext.kind.is_internal() {
            return Err(Error::Protocol(format!("{name} cannot be shared")));
        }
        let share = self
            .create_vault(&format!("{}/{name}", view.name), SpacePolicy::Members, None)
            .await?;
        if let Some(cfg) = Self::config_of(&view) {
            self.put_config(&share, cfg.module, None).await?;
        }
        let plaintext = item.plaintext.clone();
        self.put_item(
            &share,
            ItemInput {
                name: plaintext.name.clone(),
                kind: plaintext.kind.clone(),
                fields: plaintext.fields.clone(),
                notes: plaintext.notes.clone(),
            },
        )
        .await?;
        self.share(&share, did, role, expires_at).await?;
        let link = ItemPlaintext {
            name: name.into(),
            kind: ItemType::internal(ItemType::LINK),
            fields: BTreeMap::from([
                ("vault".to_owned(), share.as_str().to_owned()),
                ("item".to_owned(), name.to_owned()),
            ]),
            notes: None,
            deleted: false,
            needs_rotation: false,
        };
        self.write_version(&view, &item.record.item_id, &link)
            .await?;
        Ok(share)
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
        expiries: BTreeMap<String, u64>,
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
                expiries,
                prev: Some(head),
                author: &self.author(),
            },
            self.me.device.signer(),
        );
        self.put_record(
            &view.vault,
            &Self::record(
                nsid::META,
                crate::records::MetaRecord::rkey_for(seq),
                &entry,
            ),
        )
        .await
    }

    /// Shares a vault with another account, optionally until `expires_at`
    /// (Unix seconds). Expiry takes effect when an owner runs [`Self::sweep`].
    pub async fn share(
        &self,
        vault: &VaultRef,
        did: &str,
        role: Role,
        expires_at: Option<u64>,
    ) -> Result<()> {
        let view = self.open_vault(vault).await?;
        self.require_authority_owner(&view)?;
        if did == self.me.did {
            return Err(Error::Protocol(
                "the authority cannot change its own grant".into(),
            ));
        }
        self.confirmed_account(did).await?;
        let mut members = view.log.members();
        let previous = members.insert(did.into(), role);
        let mut expiries = view.log.expiries();
        match expires_at {
            Some(at) if at <= self.clock.now() => {
                return Err(Error::Protocol("expiry is in the past".into()));
            }
            Some(at) => expiries.insert(did.into(), at),
            None => expiries.remove(did),
        };
        self.put_members(vault, &BTreeMap::from([(did.to_owned(), role)]))
            .await?;
        // A demotion takes effect only with a new key: the old one would let
        // the member keep writing as before.
        if previous.is_some_and(|p| p > role) {
            self.run_rotation_to(&view, members, expiries, vec![], false)
                .await?;
            return Ok(());
        }
        self.wrap_to_members(vault, view.epoch(), view.current_key()?, &[did.to_owned()])
            .await?;
        self.append_entry(&view, view.epoch(), view.current_key()?, members, expiries)
            .await
    }

    /// Removes every member whose grant has expired and rotates the key, if
    /// anyone was removed. Returns the removed accounts.
    pub async fn sweep(&self, vault: &VaultRef) -> Result<Vec<String>> {
        let view = self.open_vault(vault).await?;
        let expired = view.log.expired(self.clock.now());
        if expired.is_empty() {
            return Ok(expired);
        }
        self.require_authority_owner(&view)?;
        self.run_rotation(&view, expired.clone(), false).await?;
        Ok(expired)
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
        self.run_rotation(&view, vec![did.to_owned()], false).await
    }

    /// Rotates a vault's key without changing membership.
    pub async fn rotate(&self, vault: &VaultRef) -> Result<u64> {
        let view = self.open_vault(vault).await?;
        self.require_authority_owner(&view)?;
        self.run_rotation(&view, vec![], false).await
    }

    async fn run_rotation(
        &self,
        view: &VaultView,
        removed: Vec<String>,
        compromised: bool,
    ) -> Result<u64> {
        self.run_rotation_to(
            view,
            view.log.members(),
            view.log.expiries(),
            removed,
            compromised,
        )
        .await
    }

    /// Rotates to a new epoch whose members are `members` minus `removed`.
    async fn run_rotation_to(
        &self,
        view: &VaultView,
        members: BTreeMap<String, Role>,
        expiries: BTreeMap<String, u64>,
        removed: Vec<String>,
        compromised: bool,
    ) -> Result<u64> {
        // Check every recipient before writing anything, so an unconfirmed
        // member stops the rotation instead of leaving it half done.
        for did in members.keys().filter(|d| !removed.contains(d)) {
            self.confirmed_account(did).await?;
        }
        let mut machine = Rotation::plan(
            view.vault.clone(),
            view.epoch(),
            members,
            expiries,
            removed,
            compromised,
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
                    self.remove_members(&vault, &dids).await?;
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
                    plaintext.needs_rotation |=
                        flag_items && !plaintext.deleted && !plaintext.kind.is_internal();
                    let rec = item::seal(
                        &SealItem {
                            vault: &vault,
                            item_id: &cur.record.item_id,
                            epoch,
                            key: &key,
                            version: next_version(cur.record.version)?,
                            prev: Some(cur.record.digest()),
                            author: &self.author(),
                        },
                        self.me.device.signer(),
                        &plaintext,
                    )?;
                    let rkey = ItemRecord::rkey_for(&rec.item_id, rec.version);
                    self.put_record(&vault, &Self::record(nsid::ITEM, rkey, &rec))
                        .await?;
                }
                Ok(())
            }
            RotationEffect::Activate {
                epoch,
                key,
                members,
                expiries,
                ..
            } => {
                self.append_entry(view, epoch, &key, members, expiries)
                    .await
            }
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
        let view = self.open_vault(vault).await?;
        let env = self.env_from_view(&view)?;
        let (root, chain) = self.my_chain().await?;
        let (cert, above) = chain
            .split_first()
            .ok_or_else(|| Error::NotFound("own device certificate".into()))?;
        bundle::seal(&SealBundle {
            vault: vault.as_str(),
            epoch: view.epoch(),
            env: &env,
            issuer: &self.me,
            issuer_root: &root,
            issuer_device: cert,
            issuer_chain: above,
            recipient: machine,
            now: self.clock.now(),
            ttl,
        })
    }
}

#[cfg(test)]
mod tests;

/// If `item` is a link to a shared item, its vault and item name.
fn link_target(item: &ItemPlaintext) -> Option<(VaultRef, String)> {
    if item.kind.as_str() != ItemType::LINK {
        return None;
    }
    let vault = VaultRef::parse(item.fields.get("vault")?).ok()?;
    Some((vault, item.fields.get("item")?.clone()))
}

/// A link's target, if `item` is a link that may be followed: written by an
/// owner of this vault, pointing into a vault that owner is the authority of.
/// Anyone else's link would let a writer redirect reads and writes of an item
/// into a vault they control.
fn trusted_link(view: &VaultView, item: &view::ViewItem) -> Result<Option<(VaultRef, String)>> {
    let Some((target, name)) = link_target(&item.plaintext) else {
        if item.plaintext.kind.as_str() == ItemType::LINK {
            return Err(Error::malformed("link", "missing vault or item"));
        }
        return Ok(None);
    };
    let author = &item.record.author.did;
    if view.log.role_during(author, item.record.epoch) != Some(Role::Owner)
        || target.authority() != author
    {
        return Err(Error::NotAuthorized(format!(
            "link {} was not written by the owner of its target",
            item.plaintext.name
        )));
    }
    Ok(Some((target, name)))
}

/// The version after `v`, refusing to grow past [`view::MAX_VERSION`].
fn next_version(v: u64) -> Result<u64> {
    v.checked_add(1)
        .filter(|n| *n <= view::MAX_VERSION)
        .ok_or_else(|| Error::Protocol("item version limit reached".into()))
}
