//! Vault sync, delta caching, envelope wrapping, invitations, membership
//! updates, and crash-safe key rotation.

use std::collections::{BTreeMap, BTreeSet};

use super::Engine;
use super::items::{indexed_meta_for, next_version};
use crate::bundle::TrustAnchor;
use crate::cert::VerifiedAccount;
use crate::encoding::Bytes;
use crate::fsm::StateMachine as _;
use crate::item::{self, ItemPlaintext, SealItem};
use crate::keys::{DeviceId, DeviceKind, DevicePublic};
use crate::membership::{self, MembershipLog, NewEntry, Role};
use crate::nsid;
use crate::passkey;
use crate::ports::{
    Clock, IndexedItemMeta, ItemMark, Network, RecordPrecondition, RepoDelta, RepoSnapshot,
    RollbackStore, RotationStore, SpacePolicy, SyncCursor, TravelStore, TrustStore,
    VaultCacheStore, VaultSnapshot,
};
use crate::records::{InviteRecord, ItemRecord, MetaRecord, RawRecord};
use crate::rotation::{Plan, Rotation, RotationEffect, RotationEvent};
use crate::vault::{self, Recipient, VaultKey, VaultRef};
use crate::view::{self, VaultView, ViewContext, ViewItem};
use crate::{Error, Result};

const MEMBERSHIP_RACE: &str = "another of your devices changed this vault's members or key \
    first, so this change was not made; run it again if it is still needed";
const ROTATION_UNDER_WAY: &str = "another of your devices is rotating this vault's key; let it \
    finish, or if it stopped, run `dern vault rotate` here, then try again";

/// What [`Engine::sweep_auto`] did on one vault.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SweepOutcome {
    /// Expired members removed.
    pub removed: Vec<String>,
    /// Whether rotation was also triggered by revoked member device alerts.
    pub rotated_for_revocations: bool,
    /// Whether rotation was also triggered by members who replaced their
    /// account key.
    pub rotated_for_replaced_keys: bool,
    /// New epoch if the vault was rotated.
    pub new_epoch: Option<u64>,
}

/// A shareable vault invitation produced by [`Engine::create_invite`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultInvitation {
    /// Invited vault reference.
    pub vault: VaultRef,
    /// Decrypted vault name.
    pub vault_name: String,
    /// Inviting authority DID.
    pub inviter_did: String,
    /// Recipient DID.
    pub recipient_did: String,
    /// Granted role.
    pub role: Role,
    /// Optional expiry timestamp in Unix seconds.
    pub expires_at: Option<u64>,
    /// Deep link (`dern://join/<vault_ref>#<fingerprint>`).
    pub link: String,
}

/// Vaults that a search by name could neither open nor rule out, gathered
/// by [`Engine::note_unopened_vault`].
///
/// Passing over a vault that fails to open would let whoever breaks it (its
/// host, or a writer's own repository) hand its name to another vault, or
/// turn a tampered secret into one that is merely absent. The search instead
/// asks [`UnopenedVaults::blocking`] whether its result still stands.
#[derive(Debug, Default)]
pub struct UnopenedVaults {
    vaults: Vec<(VaultRef, Error)>,
}

impl UnopenedVaults {
    /// The vault, and why it failed to open, that stops a search by name
    /// settling on `matches`; `None` if the search may settle.
    ///
    /// A search may settle when nothing was left unopened, when it found
    /// several matches (the caller reports those as ambiguous anyway), or
    /// when its only match is a vault `me` is the authority of and every
    /// vault left unopened belongs to someone else. Whoever broke those
    /// (their owner, a writer or their host) cannot have handed the search
    /// a vault of their own, and cannot stop `me` reaching `me`'s vaults by
    /// name. A broken vault of `me`'s own still stops the search, since it
    /// may share its name with the match.
    #[must_use]
    pub fn blocking(self, me: &str, matches: &[&VaultRef]) -> Option<(VaultRef, Error)> {
        let only_others_unopened = self.vaults.iter().all(|(vault, _)| vault.authority() != me);
        let first = self.vaults.into_iter().next()?;
        match matches {
            [only] if only.authority() == me && only_others_unopened => None,
            [_, _, ..] => None,
            _ => Some(first),
        }
    }

    /// Whether no vault was left unopened.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.vaults.is_empty()
    }
}

/// A shared vault discovered via [`Engine::discover_invites`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredInvite {
    /// Vault reference.
    pub vault: VaultRef,
    /// Vault authority DID.
    pub authority: String,
    /// Published root key SHA-256 fingerprint of the authority.
    pub fingerprint: String,
    /// Whether this device has already pinned `authority`'s root key.
    pub confirmed: bool,
    /// Verified decrypted vault name (populated only when `confirmed` and readable).
    pub vault_name: Option<String>,
    /// Verified granted role (populated only when `confirmed` and readable).
    pub role: Option<Role>,
    /// Optional expiry timestamp in Unix seconds.
    pub expires_at: Option<u64>,
}

/// Parses a `dern://join/<vault_ref>#<fingerprint>` deep link into its
/// [`VaultRef`] and pinned [`TrustAnchor`].
pub fn parse_invite_link(link: &str) -> Result<(VaultRef, TrustAnchor)> {
    let trimmed = link.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(Error::malformed(
            "invite link",
            "whitespace or control characters",
        ));
    }
    let rest = trimmed
        .strip_prefix("dern://join/")
        .ok_or_else(|| Error::malformed("invite link", "must start with dern://join/"))?;
    let (vault_and_query, fp) = rest
        .split_once('#')
        .ok_or_else(|| Error::malformed("invite link", "missing #<fingerprint>"))?;
    let vault_raw = vault_and_query.split('?').next().unwrap_or(vault_and_query);
    let vault = VaultRef::parse(vault_raw)?;
    let anchor = TrustAnchor::parse(&format!("{}#{fp}", vault.authority()))?;
    Ok((vault, anchor))
}

/// Formats a `dern://join/<vault_ref>#<fingerprint>` deep link for `vault`
/// and `anchor` (verifying `anchor.did == vault.authority()`).
pub fn format_invite_link(vault: &VaultRef, anchor: &TrustAnchor) -> Result<String> {
    if anchor.did != vault.authority() {
        return Err(Error::NotAuthorized(format!(
            "anchor {} does not match vault authority {}",
            anchor.did,
            vault.authority()
        )));
    }
    Ok(format!("dern://join/{vault}#{}", anchor.fingerprint))
}

/// Checks `vault` accessibility under Travel Mode using only [`TravelStore`].
async fn require_travel_accessible_in<S: TravelStore>(trust: &S, vault: &VaultRef) -> Result<()> {
    trust.travel_state().await?.require_vault_accessible(vault)
}

/// Loads anti-rollback marks and Travel Mode state needed to build a [`VaultView`]
/// using only [`TravelStore`] and [`RollbackStore`].
async fn load_view_trust_state<S: TravelStore + RollbackStore>(
    trust: &S,
    vault: &VaultRef,
) -> Result<(
    crate::travel::TravelModeState,
    BTreeMap<String, ItemMark>,
    Option<(u64, [u8; 32])>,
)> {
    let travel = trust.travel_state().await?;
    let item_hw = trust.item_high_water(vault).await?;
    let meta_hw = trust.meta_high_water(vault).await?;
    Ok((travel, item_hw, meta_hw))
}

/// Loads pending rotation state using only [`RotationStore`].
async fn load_pending_rotation_in<S: RotationStore>(
    trust: &S,
    vault: &VaultRef,
) -> Result<Option<Rotation>> {
    trust.pending_rotation(vault).await
}

/// Persists a verified vault's cache snapshot and delta cursors using only
/// [`VaultCacheStore`].
async fn persist_fresh_cache_in<S: VaultCacheStore>(
    trust: &S,
    snapshot: &VaultSnapshot,
    cursors: &[SyncCursor],
) -> Result<()> {
    trust.cache_snapshot(snapshot).await?;
    for cursor in cursors {
        trust.save_sync_cursor(cursor).await?;
    }
    Ok(())
}

impl<N: Network, T: TrustStore, C: Clock> Engine<N, T, C> {
    // ─── Vaults ─────────────────────────────────────────────────────────────

    /// Lists the vaults this account can see (filtered to travel-safe vaults
    /// when Travel Mode is enabled).
    pub async fn list_vaults(&self) -> Result<Vec<VaultRef>> {
        let travel = self.trust.travel_state().await?;
        let mut vaults = self.net.list_vaults().await?;
        vaults.extend(self.trust.known_vaults().await?);
        if travel.enabled {
            vaults.retain(|v| travel.is_vault_accessible(v));
        }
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
        if self.trust.travel_state().await?.enabled {
            return Err(Error::TravelModeActive {
                vault: skey.unwrap_or(name).to_owned(),
            });
        }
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
        self.create_entry(&vault, &entry).await?;
        Ok(vault)
    }

    /// Lists every writer's repo, reusing unchanged ones from `cached`.
    /// With `tolerate_others`, a repo other than this account's that cannot
    /// be fetched does not fail the sync: its cached copy stands in, or it
    /// is left out, and its account is returned in the set of unsynced
    /// repos. A member who makes their own host fail must not be able to
    /// stop the owner removing them.
    async fn sync_snapshot_incremental(
        &self,
        vault: &VaultRef,
        cached: Option<&VaultSnapshot>,
        tolerate_others: bool,
    ) -> Result<(VaultSnapshot, Vec<SyncCursor>, BTreeSet<String>)> {
        let writers = self.net.space_writers(vault).await?;
        let mut repos = Vec::with_capacity(writers.len());
        let mut new_cursors = Vec::new();
        let mut unsynced = BTreeSet::new();
        for (did, remote_rev) in writers {
            let cached_repo = cached.and_then(|c| c.repos.iter().find(|r| r.did == did));
            let cursor = self.trust.sync_cursor(vault, &did).await?;
            if let Some(prev_repo) = cached_repo
                && remote_rev.is_some()
                && prev_repo.rev.as_ref() == remote_rev.as_ref()
                && cursor.as_ref().and_then(|c| c.rev.as_ref()) == remote_rev.as_ref()
            {
                repos.push(prev_repo.clone());
                continue;
            }
            let effective_cursor = cached_repo.and_then(|prev| {
                cursor
                    .as_ref()
                    .filter(|c| prev.rev.is_some() && prev.rev == c.rev)
            });
            let delta = match self
                .net
                .list_space_records_since(vault, &did, remote_rev.as_deref(), effective_cursor)
                .await
            {
                Ok(delta) => delta,
                Err(_) if tolerate_others && did != self.me.did => {
                    if let Some(prev_repo) = cached_repo {
                        repos.push(prev_repo.clone());
                    }
                    unsynced.insert(did);
                    continue;
                }
                Err(e) => return Err(e),
            };
            match delta {
                RepoDelta::Unchanged { .. } => {
                    if let Some(prev_repo) = cached_repo {
                        repos.push(prev_repo.clone());
                    } else {
                        repos.push(RepoSnapshot {
                            did,
                            records: Vec::new(),
                            rev: remote_rev,
                        });
                    }
                }
                RepoDelta::Incremental {
                    upserted,
                    deleted,
                    rev,
                    mut cursor,
                } => {
                    let mut map: BTreeMap<(String, String), RawRecord> = cached_repo
                        .map_or_default(|r| {
                            r.records
                                .iter()
                                .map(|rec| {
                                    ((rec.collection.clone(), rec.rkey.clone()), rec.clone())
                                })
                                .collect()
                        });
                    for (col, rkey) in deleted {
                        map.remove(&(col, rkey));
                    }
                    for rec in upserted {
                        map.insert((rec.collection.clone(), rec.rkey.clone()), rec);
                    }
                    cursor.updated_at = self.clock.now();
                    new_cursors.push(cursor);
                    repos.push(RepoSnapshot {
                        did,
                        records: map.into_values().collect(),
                        rev,
                    });
                }
                RepoDelta::Full {
                    records,
                    rev,
                    mut cursor,
                } => {
                    cursor.updated_at = self.clock.now();
                    new_cursors.push(cursor);
                    repos.push(RepoSnapshot { did, records, rev });
                }
            }
        }
        Ok((
            VaultSnapshot {
                vault: vault.clone(),
                repos,
            },
            new_cursors,
            unsynced,
        ))
    }

    pub(super) async fn sync_item_index_from_view(&self, view: &VaultView) -> Result<()> {
        let entries: Vec<IndexedItemMeta> = view
            .latest
            .values()
            .filter(|i| !i.plaintext.deleted && !i.plaintext.kind.is_internal())
            .map(|i| indexed_meta_for(&view.vault, &i.record, &i.plaintext))
            .collect();
        self.trust.upsert_item_index(&view.vault, &entries).await
    }

    /// Syncs and verifies a vault, persisting high-water marks, delta sync
    /// cursors, and the encrypted item index. Falls back to the cached
    /// snapshot when the network is unreachable.
    pub async fn open_vault(&self, vault: &VaultRef) -> Result<VaultView> {
        self.sync_view(vault, true, false).await
    }

    /// Require online synchronisation for sensitive writes. A successful sync
    /// cannot prove a malicious host has disclosed its newest revision.
    pub async fn open_for_write(&self, vault: &VaultRef) -> Result<VaultView> {
        self.sync_view(vault, false, false).await
    }

    // A sweep must be able to resolve alerts, but may never fall back to cached membership.
    pub(super) async fn open_for_rotation(&self, vault: &VaultRef) -> Result<VaultView> {
        self.sync_view(vault, false, true).await
    }

    /// Opens a vault between the steps of a rotation already under way. A
    /// repo another account's host will not serve does not stop the
    /// rotation, so a member cannot block their own removal by making their
    /// host fail; its cached copy stands in.
    async fn open_while_rotating(&self, vault: &VaultRef) -> Result<VaultView> {
        self.sync_view(vault, true, true).await
    }

    /// [`Self::open_while_rotating`] for a step of `machine` that collects
    /// items. Refuses when a member the rotation keeps, other than one in
    /// `departing`, has a repo that could not be fetched: the new epoch
    /// would lose what that repo holds.
    async fn open_rotation_source(
        &self,
        vault: &VaultRef,
        machine: &Rotation,
        departing: &[String],
    ) -> Result<VaultView> {
        let view = self.open_while_rotating(vault).await?;
        if let Some(did) = view.unsynced.iter().find(|did| {
            machine
                .plan_ref()
                .is_some_and(|plan| plan.members.contains_key(*did))
                && !departing.contains(did)
        }) {
            return Err(Error::port(
                "network",
                format!("cannot fetch the repository of vault member {did}"),
            ));
        }
        Ok(view)
    }

    /// Syncs `vault`'s snapshot. Offline, falls back to `cached` when
    /// `allow_cached`. Returns the snapshot, whether it is fresh, the delta
    /// cursors to save and the repos that could not be fetched.
    async fn fetch_snapshot(
        &self,
        vault: &VaultRef,
        cached: &mut Option<VaultSnapshot>,
        allow_cached: bool,
        rotating: bool,
        warnings: &mut Vec<String>,
    ) -> Result<(VaultSnapshot, bool, Vec<SyncCursor>, BTreeSet<String>)> {
        let (mut snapshot, fresh, cursors, unsynced) = match self
            .sync_snapshot_incremental(vault, cached.as_ref(), rotating)
            .await
        {
            Ok((s, cursors, unsynced)) => (s, true, cursors, unsynced),
            Err(e @ Error::Port { .. }) if allow_cached => {
                warnings.push(format!("offline, using cached copy: {e}"));
                (cached.take().ok_or(e)?, false, Vec::new(), BTreeSet::new())
            }
            Err(e) => return Err(e),
        };
        if snapshot.vault != *vault {
            return Err(Error::Protocol("unexpected vault snapshot".into()));
        }
        for did in &unsynced {
            warnings.push(format!("cannot fetch the repository of {did}"));
        }
        if fresh && let Some(cached) = cached.as_ref() {
            keep_withheld_items(cached, &mut snapshot, warnings);
        }
        Ok((snapshot, fresh, cursors, unsynced))
    }

    /// Verifies vault members with no repository in this snapshot, who can
    /// still hold an envelope, so their revocations count before a write.
    async fn verify_missing_members(
        &self,
        missing: Vec<String>,
        accounts: &mut BTreeMap<String, VerifiedAccount>,
        warnings: &mut Vec<String>,
        can_repair: &mut bool,
        tolerate: bool,
    ) -> Result<()> {
        for did in missing {
            match self.verified_account(&did).await {
                Ok(account) => {
                    accounts.insert(did, account);
                }
                // A member who has not opened this vault since joining
                // has not let this account read their identity yet, so
                // there is nothing of theirs to check. One this device
                // has read before cannot vanish quietly: that is how a
                // host would hide a revocation.
                Err(e @ Error::NotFound(_)) if self.trust.cached_account(&did).await?.is_none() => {
                    *can_repair = false;
                    warnings.push(format!("cannot verify vault member {did} yet: {e}"));
                }
                Err(e) if tolerate => {
                    *can_repair = false;
                    warnings.push(format!("cannot verify vault member {did}: {e}"));
                }
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    /// Every member needs to read this account's identity to verify what
    /// it writes here. Granting is idempotent and only adds.
    async fn share_identity_with_members(&self, view: &VaultView, warnings: &mut Vec<String>) {
        let members: BTreeSet<String> = view.log.members().into_keys().collect();
        if let Err(e) = self.share_identity_with(&members).await {
            warnings.push(format!(
                "could not let this vault's members read this account: {e}"
            ));
        }
    }

    async fn sync_view(
        &self,
        vault: &VaultRef,
        allow_cached: bool,
        rotating: bool,
    ) -> Result<VaultView> {
        self.require_travel_accessible(vault).await?;
        self.require_confirmed_authority(vault).await?;
        let generation = self.views.lock().expect("lock").generation;
        let mut warnings = Vec::new();
        // A cache that no longer parses is only a cache: list everything.
        let mut cached = self.trust.cached_snapshot(vault).await.ok().flatten();
        let (snapshot, fresh, pending_cursors, unsynced) = self
            .fetch_snapshot(vault, &mut cached, allow_cached, rotating, &mut warnings)
            .await?;
        let mut accounts = self
            .accounts_for_sync(
                &view::involved_dids(&snapshot),
                &mut warnings,
                allow_cached,
                rotating,
            )
            .await?;
        let (mut view, mut item_hw) = self.build_view(&snapshot, &accounts).await?;
        // Members without a repository in this snapshot can still hold an
        // envelope. Check their revocations before encrypting another write.
        let mut can_repair = fresh && warnings.is_empty();
        let missing: Vec<_> = view
            .log
            .members()
            .into_keys()
            .filter(|did| !accounts.contains_key(did))
            .collect();
        if !missing.is_empty() && fresh {
            self.verify_missing_members(
                missing,
                &mut accounts,
                &mut warnings,
                &mut can_repair,
                allow_cached || rotating,
            )
            .await?;
            (view, item_hw) = self.build_view(&snapshot, &accounts).await?;
        }
        if fresh {
            self.share_identity_with_members(&view, &mut warnings).await;
        }
        view.warnings.splice(0..0, warnings);
        view.unsynced = unsynced;
        self.trust.remember_vault(vault).await?;
        self.trust
            .set_item_high_water(vault, &view.high_water(&item_hw))
            .await?;
        let head = view.log.head();
        self.trust
            .set_meta_high_water(vault, (head.seq, head.digest()))
            .await?;
        let mut rotation_pending = false;
        if let Some(rot) = load_pending_rotation_in(&self.trust, vault).await? {
            if rot.target_epoch() <= view.epoch() {
                let members = view.log.members();
                if rot
                    .plan_ref()
                    .is_none_or(|p| p.removed.iter().all(|d| !members.contains_key(d)))
                {
                    self.trust.clear_rotation(vault).await?;
                } else {
                    rotation_pending = true;
                    view.warnings.push(format!(
                        "interrupted key rotation to epoch {} is pending; run `dern vault rotate` to resume",
                        rot.target_epoch()
                    ));
                }
            } else {
                rotation_pending = true;
                view.warnings.push(format!(
                    "interrupted key rotation to epoch {} is pending; run `dern vault rotate` to resume",
                    rot.target_epoch()
                ));
            }
        }
        // Cached only once it verified and the marks it set are saved, so
        // the cache never holds a snapshot older than the marks. Also avoid
        // overwriting the pre-removal snapshot while a rotation is pending.
        if fresh {
            if !rotation_pending
                && view.unsynced.is_empty()
                && (!pending_cursors.is_empty() || cached.as_ref() != Some(&snapshot))
            {
                persist_fresh_cache_in(&self.trust, &snapshot, &pending_cursors).await?;
            }
            if Self::personal_vault(&self.me.did).is_ok_and(|p| p == *vault) {
                let _ = self.import_contacts_from_view(&mut view).await?;
            }
        }
        self.sync_item_index_from_view(&view).await?;
        let needs_rotation = !view.revocation_alerts.is_empty() || !view.expired_grants.is_empty();
        if !allow_cached && (rotation_pending || (!rotating && needs_rotation)) {
            return Err(Error::NotAuthorized(
                "vault requires a sweep or key rotation before writing".into(),
            ));
        }
        if can_repair && !rotation_pending && !needs_rotation {
            self.repair_envelopes(&mut view, accounts).await;
            self.restore_left_behind(&mut view).await;
        }
        self.keep_view(generation, &view);
        Ok(view)
    }

    /// Opens a vault from what this device already holds, without the
    /// network: the view kept in memory since the last sync, or else the
    /// cached snapshot and account records, verified in full against the
    /// pinned roots and high-water marks. `None` if nothing usable is
    /// cached. The result may be stale; [`Engine::open_vault`] syncs.
    pub async fn open_cached(&self, vault: &VaultRef) -> Result<Option<VaultView>> {
        self.require_travel_accessible(vault).await?;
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

    /// Notes a vault that failed to open with `error` during a search by
    /// name, unless it cannot be the vault the search is after: its
    /// authority was never confirmed, so it was never usable here; Travel
    /// Mode hides it; or the copy this device holds shows `could_match` is
    /// false for it. A rollback or a changed root key is returned, since
    /// either stops every search.
    pub async fn note_unopened_vault(
        &self,
        unopened: &mut UnopenedVaults,
        vault: &VaultRef,
        error: Error,
        could_match: impl Fn(&VaultView) -> bool,
    ) -> Result<()> {
        match error {
            Error::Rollback(_) | Error::RootKeyChanged { .. } => return Err(error),
            Error::TravelModeActive { .. } => return Ok(()),
            _ => {}
        }
        let authority = vault.authority();
        if authority != self.me.did && !self.is_confirmed(authority).await? {
            return Ok(());
        }
        if let Ok(Some(cached)) = self.open_cached(vault).await
            && !could_match(&cached)
        {
            return Ok(());
        }
        unopened.vaults.push((vault.clone(), error));
        Ok(())
    }

    pub(super) async fn require_travel_accessible(&self, vault: &VaultRef) -> Result<()> {
        require_travel_accessible_in(&self.trust, vault).await
    }

    pub(super) async fn require_confirmed_authority(&self, vault: &VaultRef) -> Result<()> {
        let authority = vault.authority();
        if authority != self.me.did && !self.is_confirmed(authority).await? {
            return Err(Error::NotAuthorized(format!(
                "the authority of {vault}, {authority}, has not been confirmed; \
                 join it with their fingerprint first"
            )));
        }
        Ok(())
    }

    pub(super) async fn build_view(
        &self,
        snapshot: &VaultSnapshot,
        accounts: &BTreeMap<String, VerifiedAccount>,
    ) -> Result<(VaultView, BTreeMap<String, ItemMark>)> {
        let (travel, item_hw, meta_hw) =
            load_view_trust_state(&self.trust, &snapshot.vault).await?;
        let view = view::build_scoped(
            snapshot,
            &ViewContext {
                me: &self.me,
                accounts,
                item_high_water: &item_hw,
                meta_high_water: meta_hw,
                now: self.clock.now(),
            },
            &travel,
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

    pub(super) async fn put_record(&self, vault: &VaultRef, record: &RawRecord) -> Result<()> {
        self.forget(vault);
        self.net.put_record(vault, record).await
    }

    pub(super) async fn put_record_if_match(
        &self,
        vault: &VaultRef,
        record: &RawRecord,
        precondition: RecordPrecondition<'_>,
    ) -> Result<Option<String>> {
        self.forget(vault);
        self.net
            .put_record_if_match(vault, record, precondition)
            .await
    }

    pub(super) async fn create_records(
        &self,
        vault: &VaultRef,
        records: &[RawRecord],
    ) -> Result<()> {
        self.forget(vault);
        self.net.create_records(vault, records).await
    }

    pub(super) async fn delete_record(
        &self,
        vault: &VaultRef,
        collection: &str,
        rkey: &str,
    ) -> Result<()> {
        self.forget(vault);
        self.net.delete_record(vault, collection, rkey).await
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
        self.require_travel_accessible(vault).await?;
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
                    let verified = self.verified_account(authority).await?;
                    if TrustAnchor::for_root(authority, verified.root.as_slice()) != *anchor {
                        return Err(Error::RootKeyChanged {
                            did: authority.into(),
                        });
                    }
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

    /// Writes every version a key rotation left behind (see
    /// [`VaultView::left_behind`]) again under the current key. The writer
    /// does so for its own versions and the authority for anyone's, so an
    /// item comes back whichever of them opens the vault next. Failures
    /// become warnings: the next sync tries again.
    async fn restore_left_behind(&self, view: &mut VaultView) {
        if view.left_behind.is_empty() || self.require_item_writer(view).is_err() {
            return;
        }
        let authority = self.require_authority_owner(view).is_ok();
        let full = self.me.kind == DeviceKind::Full;
        for (id, item) in std::mem::take(&mut view.left_behind) {
            let author = &item.record.author;
            let mine = author.did == self.me.did && (full || author.device == self.me.device.id());
            if !(mine || (authority && full)) {
                view.left_behind.insert(id, item);
                continue;
            }
            match self.restore_one_left_behind(view, &item).await {
                Ok(restored) => {
                    view.history
                        .entry(id.clone())
                        .or_default()
                        .push(restored.clone());
                    view.latest.insert(id, restored);
                }
                Err(e) => {
                    view.warnings.push(format!(
                        "item {id} was saved while the vault's key was being rotated and could \
                         not be restored yet: {e}"
                    ));
                    view.left_behind.insert(id, item);
                }
            }
        }
    }

    async fn restore_one_left_behind(&self, view: &VaultView, item: &ViewItem) -> Result<ViewItem> {
        let mut plaintext = item.plaintext.clone();
        mark_non_owner_origin(&view.log, item, &mut plaintext);
        let members = view.log.members();
        // As for the items the rotation did see: someone it removed knew the
        // key this version was saved under.
        let flag = view
            .log
            .entries()
            .iter()
            .filter(|e| e.epoch >= item.record.epoch)
            .flat_map(|e| &e.members)
            .any(|m| !members.contains_key(&m.did));
        plaintext.needs_rotation |= flag && !plaintext.deleted && !plaintext.kind.is_internal();
        if flag {
            let _ = passkey::mark_passkey_needs_rotation(&mut plaintext);
        }
        // The new version builds on the one left behind, and goes after the
        // rotation's own.
        let below = view
            .latest
            .get(&item.record.item_id)
            .filter(|cur| cur.record.version > item.record.version)
            .unwrap_or(item);
        let mut version = next_version(below.record.version)?;
        let mut retried = false;
        loop {
            let record = item::seal(
                &SealItem {
                    vault: &view.vault,
                    item_id: &item.record.item_id,
                    epoch: view.epoch(),
                    key: view.current_key()?,
                    version,
                    prev: Some(item.record.digest()),
                    created_at: Some(self.clock.now()),
                    author: &self.author(),
                },
                self.me.device.signer(),
                &plaintext,
            )?;
            let rkey = ItemRecord::rkey_for(&record.item_id, version);
            let raw = Self::record(nsid::ITEM, rkey, &record);
            match self
                .put_record_if_match(&view.vault, &raw, RecordPrecondition::MustNotExist)
                .await
            {
                Ok(_) => return Ok(ViewItem { record, plaintext }),
                Err(
                    e @ Error::Port {
                        port: "conflict", ..
                    },
                ) if !retried => {
                    let own = self.own_records(&view.vault).await?;
                    version = self
                        .version_past_abandoned(view, &own, below)
                        .await?
                        .ok_or(e)?;
                    retried = true;
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// Whether the authority has added a membership entry after the head of
    /// `view`, judged by the record's name alone: only a hint to sync again.
    /// `false` if the host cannot be asked.
    pub(super) async fn membership_moved_on(&self, view: &VaultView) -> bool {
        let head = view.log.head().seq;
        // Another sync on this device may already have accepted a newer head.
        if let Ok(Some((seen, _))) = self.trust.meta_high_water(&view.vault).await
            && seen > head
        {
            return true;
        }
        let next = MetaRecord::rkey_for(head + 1);
        let is_next = |r: &RawRecord| r.collection == nsid::META && r.rkey == next;
        let authority = view.vault.authority();
        let Ok(cursor) = self.trust.sync_cursor(&view.vault, authority).await else {
            return false;
        };
        let Ok(mut revs) = self.net.space_writers(&view.vault).await else {
            return false;
        };
        let rev = revs.remove(authority).flatten();
        if rev.is_some() && cursor.as_ref().is_some_and(|c| c.rev == rev) {
            return false;
        }
        match self
            .net
            .list_space_records_since(&view.vault, authority, rev.as_deref(), cursor.as_ref())
            .await
        {
            Ok(RepoDelta::Full { records, .. }) => records.iter().any(is_next),
            Ok(RepoDelta::Incremental { upserted, .. }) => upserted.iter().any(is_next),
            Ok(RepoDelta::Unchanged { .. }) | Err(_) => false,
        }
    }

    pub(super) async fn put_envelope(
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
        let rkey =
            crate::records::EnvelopeRecord::rkey_for(epoch, did, device_id, &env.author.device);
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
            let view = match self.open_for_write(&vault).await {
                Ok(v) => v,
                Err(Error::NotAuthorized(_) | Error::NotFound(_))
                    if vault.authority() != self.me.did =>
                {
                    continue;
                }
                Err(e) => return Err(e),
            };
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
        let view = self.open_for_write(vault).await?;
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

    // ─── In-App Invitations ─────────────────────────────────────────────────

    /// Builds a `dern://join/<vault_ref>#<fingerprint>` deep link for `vault`.
    pub async fn create_invite_link(&self, vault: &VaultRef) -> Result<String> {
        let _ = self.open_for_write(vault).await?;
        let authority = vault.authority();
        let anchor = if authority == self.me.did {
            self.trust_anchor().await?
        } else {
            let pinned = self.trust.pinned_root(authority).await?.ok_or_else(|| {
                Error::NotAuthorized(format!("{authority} is not confirmed in trust store"))
            })?;
            TrustAnchor::for_root(authority, pinned.as_slice())
        };
        format_invite_link(vault, &anchor)
    }

    /// Parses and accepts a `dern://join/<vault_ref>#<fingerprint>` deep link,
    /// pinning the authority's fingerprint if confirmed and opening the vault.
    pub async fn accept_invite_link(&self, link: &str) -> Result<VaultView> {
        let (vault, anchor) = parse_invite_link(link)?;
        self.join_vault(&vault, Some(&anchor)).await
    }

    /// Shares `vault` with `recipient_did`, publishes an encrypted
    /// `academy.rawkode.dern.invite` record for in-app discovery, and returns
    /// the invitation with its `dern://join/...` deep link.
    pub async fn create_invite(
        &self,
        vault: &VaultRef,
        recipient_did: &str,
        role: Role,
        expires_at: Option<u64>,
    ) -> Result<VaultInvitation> {
        self.share(vault, recipient_did, role, expires_at).await?;
        let view = self.open_for_write(vault).await?;
        let key = view.current_key()?;
        let aad = InviteRecord::name_aad(
            vault.as_str(),
            &self.me.did,
            recipient_did,
            role,
            expires_at,
        );
        let (name_nonce, name_ct) = key.0.seal(&aad, view.name.as_bytes());
        let mut rec = InviteRecord {
            ty: crate::records::types::INVITE.into(),
            vault: vault.as_str().into(),
            inviter_did: self.me.did.clone(),
            recipient_did: recipient_did.to_owned(),
            role,
            name_nonce,
            name_ct,
            expires_at,
            created_at: self.clock.now(),
            author: self.author(),
            sig: Bytes::default(),
        };
        rec.sig = self.me.device.signer().sign(rec.transcript().as_bytes());
        self.put_record(
            vault,
            &Self::record(nsid::INVITE, InviteRecord::rkey_for(recipient_did), &rec),
        )
        .await?;
        let anchor = self.trust_anchor().await?;
        let link = format_invite_link(vault, &anchor)?;
        Ok(VaultInvitation {
            vault: vault.clone(),
            vault_name: view.name,
            inviter_did: self.me.did.clone(),
            recipient_did: recipient_did.to_owned(),
            role,
            expires_at,
            link,
        })
    }

    /// Discovers unjoined shared spaces this account has access to, surfacing
    /// authority fingerprints and (when already confirmed) verified invite
    /// details without blindly trusting unconfirmed authorities.
    pub async fn discover_invites(&self) -> Result<Vec<DiscoveredInvite>> {
        if self.trust.travel_state().await?.enabled {
            return Ok(Vec::new());
        }
        let known: BTreeSet<VaultRef> = self.trust.known_vaults().await?.into_iter().collect();
        let spaces = self.net.discover_spaces().await?;
        let mut out = Vec::new();
        for space in spaces {
            if known.contains(&space) || space.authority() == self.me.did {
                continue;
            }
            let authority = space.authority().to_owned();
            let confirmed = self.is_confirmed(&authority).await?;
            let Ok(anchor) = self.published_anchor(&authority).await else {
                continue;
            };
            let mut invite = DiscoveredInvite {
                vault: space.clone(),
                authority: authority.clone(),
                fingerprint: anchor.fingerprint,
                confirmed,
                vault_name: None,
                role: None,
                expires_at: None,
            };
            if confirmed && let Ok(snapshot) = self.net.snapshot(&space, None).await {
                let mut warnings = Vec::new();
                if let Ok(accounts) = self
                    .accounts(&view::involved_dids(&snapshot), &mut warnings)
                    .await
                    && let Ok((view, _)) = self.build_view(&snapshot, &accounts).await
                {
                    invite.vault_name = Some(view.name.clone());
                    invite.role = view.log.members().get(&self.me.did).copied();
                    invite.expires_at = view.log.expiries().get(&self.me.did).copied();
                    // The invite may only supply a display name, and only
                    // from an unrevoked device of the authority. The role
                    // and expiry stay as the signed membership log has them.
                    if view.revocation_alerts.is_empty()
                        && let Some(key) = view.current_key().ok()
                        && let Some(raw_inv) = snapshot
                            .repos
                            .iter()
                            .filter(|r| r.did == authority)
                            .flat_map(|r| r.records.iter())
                            .find(|r| {
                                r.collection == nsid::INVITE
                                    && r.rkey == InviteRecord::rkey_for(&self.me.did)
                            })
                        && let Ok(inv_rec) = raw_inv.parse::<InviteRecord>()
                        && inv_rec.author.did == authority
                        && inv_rec.vault == space.as_str()
                        && inv_rec.recipient_did == self.me.did
                        && let Some(acct) = accounts.get(&authority)
                        && let Ok(dev) = acct.device(&inv_rec.author.device)
                        && inv_rec.verify(&dev.public.sign).is_ok()
                    {
                        let aad = InviteRecord::name_aad(
                            &inv_rec.vault,
                            &inv_rec.inviter_did,
                            &inv_rec.recipient_did,
                            inv_rec.role,
                            inv_rec.expires_at,
                        );
                        if let Ok(pt_name) = key.0.open(
                            "invite name",
                            &inv_rec.name_nonce,
                            &aad,
                            inv_rec.name_ct.as_slice(),
                        ) && let Ok(name_str) = std::str::from_utf8(&pt_name)
                        {
                            invite.vault_name = Some(name_str.to_owned());
                        }
                    }
                }
            }
            out.push(invite);
        }
        Ok(out)
    }

    // ─── Membership & Key Rotation ──────────────────────────────────────────

    pub(super) fn require_authority_owner(&self, view: &VaultView) -> Result<()> {
        if view.vault.authority() != self.me.did
            || view.log.members().get(&self.me.did) != Some(&Role::Owner)
        {
            return Err(Error::NotAuthorized(
                "only the vault's authority can change membership".into(),
            ));
        }
        Ok(())
    }

    pub(super) async fn append_entry(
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
        self.create_entry(&view.vault, &entry).await
    }

    /// Writes a membership entry without ever replacing one that counts.
    ///
    /// Every entry sits at a record key made from its position in the log,
    /// so two devices of this account that extend the log at once compete
    /// for one key. Replacing the entry that got there first would make
    /// every device that already accepted it refuse the vault as rolled
    /// back, for good. The write is create-only instead, and the second
    /// device gets a `conflict` error. Only an entry the verified log
    /// rejects (such as one a revoked device left there to block this
    /// position) is removed to make room.
    async fn create_entry(&self, vault: &VaultRef, entry: &MetaRecord) -> Result<()> {
        let raw = Self::record(nsid::META, MetaRecord::rkey_for(entry.seq), entry);
        let conflict = match self
            .put_record_if_match(vault, &raw, RecordPrecondition::MustNotExist)
            .await
        {
            Ok(_) => return Ok(()),
            Err(
                e @ Error::Port {
                    port: "conflict", ..
                },
            ) => e,
            Err(e) => return Err(e),
        };
        let own = self.own_records(vault).await?;
        let Some(existing) = own
            .iter()
            .find(|r| r.collection == nsid::META && r.rkey == raw.rkey)
        else {
            return Err(conflict);
        };
        // A retried request can land and then report a conflict on itself.
        if existing.value == raw.value {
            return Ok(());
        }
        if entry.seq == 0 || self.open_while_rotating(vault).await?.log.head().seq >= entry.seq {
            return Err(Error::port("conflict", MEMBERSHIP_RACE));
        }
        self.delete_record(vault, nsid::META, &raw.rkey).await?;
        self.put_record_if_match(vault, &raw, RecordPrecondition::MustNotExist)
            .await
            .map(|_| ())
    }

    /// Everything this account's own repo of `vault` holds, as served now.
    pub(super) async fn own_records(&self, vault: &VaultRef) -> Result<Vec<RawRecord>> {
        Ok(
            match self
                .net
                .list_space_records_since(vault, &self.me.did, None, None)
                .await?
            {
                RepoDelta::Full { records, .. } => records,
                RepoDelta::Incremental { upserted, .. } => upserted,
                RepoDelta::Unchanged { .. } => vec![],
            },
        )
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
        let view = self.open_for_write(vault).await?;
        self.require_authority_owner(&view)?;
        if did == self.me.did {
            return Err(Error::Protocol(
                "the authority cannot change its own grant".into(),
            ));
        }
        self.share_identity_with(&BTreeSet::from([did.to_owned()]))
            .await?;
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
        let _ = self.resume_rotation(vault).await?;
        let view = self.open_for_rotation(vault).await?;
        let expired = view.log.expired(self.clock.now());
        if expired.is_empty() {
            return Ok(expired);
        }
        self.require_authority_owner(&view)?;
        self.run_rotation(&view, expired.clone(), false).await?;
        Ok(expired)
    }

    /// Removes expired grants AND rotates the vault key if a revoked device
    /// or a replaced account key of any member still opens the current epoch.
    pub async fn sweep_auto(&self, vault: &VaultRef) -> Result<SweepOutcome> {
        let _ = self.resume_rotation(vault).await?;
        let view = self.open_for_rotation(vault).await?;
        let expired = view.log.expired(self.clock.now());
        let has_revocations = !view.revocation_alerts.is_empty();
        let has_replaced_keys = !view.replaced_account_keys.is_empty();
        if expired.is_empty() && !has_revocations && !has_replaced_keys {
            return Ok(SweepOutcome::default());
        }
        self.require_authority_owner(&view)?;
        let epoch = self
            .run_rotation(&view, expired.clone(), has_revocations)
            .await?;
        Ok(SweepOutcome {
            removed: expired,
            rotated_for_revocations: has_revocations,
            rotated_for_replaced_keys: has_replaced_keys,
            new_epoch: Some(epoch),
        })
    }

    /// Removes an account from a vault and rotates its key. Returns the new
    /// epoch.
    pub async fn unshare(&self, vault: &VaultRef, did: &str) -> Result<u64> {
        if let Some(saved) = load_pending_rotation_in(&self.trust, vault).await? {
            // An interrupted rotation that keeps `did` is finished first,
            // without waiting on `did`'s host or wrapping them its key, then
            // `did` is removed by a rotation of its own.
            let departing = [did.to_owned()];
            let epoch = self
                .drive_rotation(vault, saved.clone(), None, &departing)
                .await?;
            if saved
                .plan_ref()
                .is_some_and(|p| p.removed.iter().any(|d| d == did))
            {
                return Ok(epoch);
            }
        }
        let view = self.open_for_rotation(vault).await?;
        self.require_authority_owner(&view)?;
        if did == self.me.did {
            return Err(Error::Protocol("the authority cannot remove itself".into()));
        }
        if !view.log.members().contains_key(did) {
            return Err(Error::NotFound(format!("{did} is not a member")));
        }
        self.run_rotation(&view, vec![did.to_owned()], false).await
    }

    /// Rotates a vault's key without changing membership (or resumes an
    /// interrupted rotation if one is pending).
    pub async fn rotate(&self, vault: &VaultRef) -> Result<u64> {
        if let Some(epoch) = self.resume_rotation(vault).await? {
            return Ok(epoch);
        }
        let view = self.open_for_rotation(vault).await?;
        self.require_authority_owner(&view)?;
        self.run_rotation(&view, vec![], false).await
    }

    /// Resumes an interrupted key rotation on `vault` if one is persisted in
    /// the trust store.
    pub async fn resume_rotation(&self, vault: &VaultRef) -> Result<Option<u64>> {
        let Some(saved) = load_pending_rotation_in(&self.trust, vault).await? else {
            return Ok(None);
        };
        let cached_latest = self.cached_latest_items(vault).await;
        let view = self.open_while_rotating(vault).await?;
        self.require_authority_owner(&view)?;
        let merged = merge_latest_items(cached_latest.as_ref(), &view.latest_to_carry_over());
        let epoch = self
            .drive_rotation(vault, saved, Some(&merged), &[])
            .await?;
        Ok(Some(epoch))
    }

    pub(super) async fn run_rotation(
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

    /// Rotates to a new epoch whose members are `members` minus `removed`,
    /// resuming any previously interrupted rotation first.
    async fn run_rotation_to(
        &self,
        view: &VaultView,
        members: BTreeMap<String, Role>,
        expiries: BTreeMap<String, u64>,
        removed: Vec<String>,
        compromised: bool,
    ) -> Result<u64> {
        if let Some(saved) = load_pending_rotation_in(&self.trust, &view.vault).await? {
            let cached_latest = self.cached_latest_items(&view.vault).await;
            let base = merge_latest_items(cached_latest.as_ref(), &view.latest_to_carry_over());
            let done_epoch = self
                .drive_rotation(&view.vault, saved, Some(&base), &removed)
                .await?;
            let refreshed = self.open_while_rotating(&view.vault).await?;
            let cur_members = refreshed.log.members();
            let already_removed = removed.iter().all(|d| !cur_members.contains_key(d));
            if removed.is_empty()
                && !compromised
                && members == cur_members
                && expiries == refreshed.log.expiries()
            {
                return Ok(done_epoch);
            }
            if !removed.is_empty() && already_removed {
                return Ok(done_epoch);
            }
            let updated_members: BTreeMap<String, Role> = cur_members
                .into_iter()
                .map(|(d, r)| (d.clone(), members.get(&d).copied().unwrap_or(r)))
                .collect();
            let updated_expiries: BTreeMap<String, u64> = refreshed
                .log
                .expiries()
                .into_iter()
                .filter_map(|(d, e)| {
                    if members.contains_key(&d) {
                        expiries.get(&d).copied().or(Some(e)).map(|v| (d, v))
                    } else {
                        Some((d, e))
                    }
                })
                .collect();
            return self
                .start_fresh_rotation(
                    &refreshed,
                    updated_members,
                    updated_expiries,
                    removed,
                    compromised,
                )
                .await;
        }
        self.start_fresh_rotation(view, members, expiries, removed, compromised)
            .await
    }

    async fn start_fresh_rotation(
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
        // A repo that could not be fetched may hold items the new epoch
        // would lose. Only a member being removed may be left behind.
        if let Some(did) = view
            .unsynced
            .iter()
            .find(|d| members.contains_key(*d) && !removed.contains(d))
        {
            return Err(Error::port(
                "network",
                format!("cannot fetch the repository of vault member {did}"),
            ));
        }
        let machine = Rotation::plan(
            view.vault.clone(),
            view.log.head().digest(),
            view.epoch(),
            members,
            expiries,
            removed,
            compromised,
        );
        self.drive_rotation(
            &view.vault,
            machine,
            Some(&view.latest_to_carry_over()),
            &[],
        )
        .await
    }

    async fn cached_latest_items(&self, vault: &VaultRef) -> Option<BTreeMap<String, ViewItem>> {
        let snapshot = self.trust.cached_snapshot(vault).await.ok().flatten()?;
        let mut accounts = BTreeMap::new();
        for did in view::involved_dids(&snapshot) {
            if let Ok(Some(a)) = self.cached_account(&did).await {
                accounts.insert(did, a);
            }
        }
        let (view, _) = self.build_view(&snapshot, &accounts).await.ok()?;
        Some(view.latest_to_carry_over())
    }

    /// Runs `machine` to completion. `departing` are members the caller is
    /// about to remove with a rotation of its own: a resumed rotation that
    /// still keeps them neither waits on their host nor wraps them its key.
    async fn drive_rotation(
        &self,
        vault: &VaultRef,
        machine: Rotation,
        initial_latest: Option<&BTreeMap<String, ViewItem>>,
        departing: &[String],
    ) -> Result<u64> {
        let epoch = self
            .run_rotation_steps(vault, machine, initial_latest, departing)
            .await?;
        // Someone may have saved between the last sync and the new epoch.
        // Opening the vault writes that again under the new key. The
        // rotation itself is done, so if this fails the next sync does it.
        let _ = self.open_for_write(vault).await;
        Ok(epoch)
    }

    async fn run_rotation_steps(
        &self,
        vault: &VaultRef,
        mut machine: Rotation,
        initial_latest: Option<&BTreeMap<String, ViewItem>>,
        departing: &[String],
    ) -> Result<u64> {
        // Carry pre-removal items (including items authored by a just-removed
        // member whose repo is no longer served once RevokeSpaceAccess runs)
        // across Reencrypt and pre-Activate catch-up.
        let mut preserved_latest: BTreeMap<String, ViewItem> = match initial_latest {
            Some(items) => items.clone(),
            None => self.cached_latest_items(vault).await.unwrap_or_default(),
        };
        let mut sealed_sources: BTreeMap<String, (u64, [u8; 32])> = BTreeMap::new();
        let mut event = if let Some(effect) = machine.resume_effect() {
            if let Some(plan) = machine.plan_ref() {
                let view = self.open_while_rotating(vault).await?;
                if self.is_rotation_active(&view, plan).await? {
                    self.trust.clear_rotation(vault).await?;
                    return Ok(plan.new_epoch);
                }
            }
            if let Some(plan) = machine.plan_ref() {
                for did in plan.members.keys().filter(|d| !departing.contains(d)) {
                    self.confirmed_account(did).await?;
                }
            }
            self.execute_rotation_step(
                &machine,
                effect,
                &mut preserved_latest,
                &mut sealed_sources,
                departing,
            )
            .await?;
            RotationEvent::Applied
        } else if let Rotation::Done { epoch } = machine {
            self.trust.clear_rotation(vault).await?;
            return Ok(epoch);
        } else {
            RotationEvent::Start
        };

        loop {
            let (next, effects) = machine.handle(event)?;
            machine = next;
            if let Rotation::Done { epoch } = machine {
                self.trust.clear_rotation(vault).await?;
                return Ok(epoch);
            }
            // Persist state BEFORE executing the step's side effects so a crash
            // resumes with the exact same new_epoch, VaultKey, and plan.
            self.trust.save_rotation(vault, &machine).await?;
            for effect in effects {
                self.execute_rotation_step(
                    &machine,
                    effect,
                    &mut preserved_latest,
                    &mut sealed_sources,
                    departing,
                )
                .await?;
            }
            event = RotationEvent::Applied;
        }
    }

    /// Whether `view` already is in the epoch `plan` creates, with its key.
    /// If another device extended the log first instead, the plan can never
    /// take effect: it is dropped, and the caller gets an error rather than
    /// a success, since the members it was to remove may still be there.
    async fn is_rotation_active(&self, view: &VaultView, plan: &Plan) -> Result<bool> {
        if view.log.encrypted_under(plan.new_epoch, &plan.new_key) {
            return Ok(true);
        }
        if view.log.head().digest() == plan.base {
            return Ok(false);
        }
        self.trust.clear_rotation(&view.vault).await?;
        Err(Error::port("conflict", MEMBERSHIP_RACE))
    }

    /// Re-encrypts every item in `items` not yet sealed from its current
    /// source into `epoch`. Each write is create-only, so a version another
    /// device of this account wrote meanwhile is never replaced: the vault is
    /// synced again and the item re-encrypted on top of it. A version that
    /// another rotation left behind is stepped over. A record that already
    /// holds exactly this re-encryption (a resumed rotation) counts as
    /// written. A version a non-owner wrote keeps that account in its
    /// `origin`. Returns how many items were written, or stops early once
    /// the vault is already in `epoch`.
    pub(super) async fn reencrypt_delta_items(
        &self,
        source: &VaultView,
        items: &mut BTreeMap<String, ViewItem>,
        epoch: u64,
        key: &VaultKey,
        flag_items: bool,
        sealed_sources: &mut BTreeMap<String, (u64, [u8; 32])>,
    ) -> Result<usize> {
        // The log of any view of the vault says who could write each
        // earlier epoch, which is all the source versions need.
        let (vault, log) = (&source.vault, &source.log);
        let view = source;
        let now = self.clock.now();
        let mut count = 0usize;
        let ids: Vec<String> = items.keys().cloned().collect();
        for id in ids {
            let mut conflicts = 0usize;
            let mut free = None;
            loop {
                let Some(cur) = items.get(&id).cloned() else {
                    break;
                };
                let source = (cur.record.version, cur.record.digest());
                if sealed_sources.get(&id) == Some(&source) {
                    break;
                }
                let mut plaintext = cur.plaintext.clone();
                mark_non_owner_origin(log, &cur, &mut plaintext);
                plaintext.needs_rotation |=
                    flag_items && !plaintext.deleted && !plaintext.kind.is_internal();
                if flag_items {
                    let _ = passkey::mark_passkey_needs_rotation(&mut plaintext);
                }
                let rec = item::seal(
                    &SealItem {
                        vault,
                        item_id: &cur.record.item_id,
                        epoch,
                        key,
                        version: free
                            .take()
                            .map_or_else(|| next_version(cur.record.version), Ok)?,
                        prev: Some(cur.record.digest()),
                        created_at: Some(now),
                        author: &self.author(),
                    },
                    self.me.device.signer(),
                    &plaintext,
                )?;
                let rkey = crate::records::ItemRecord::rkey_for(&rec.item_id, rec.version);
                let raw = Self::record(nsid::ITEM, rkey, &rec);
                match self
                    .put_record_if_match(vault, &raw, RecordPrecondition::MustNotExist)
                    .await
                {
                    Ok(_) => {}
                    Err(
                        e @ Error::Port {
                            port: "conflict", ..
                        },
                    ) => {
                        let own = self.own_records(vault).await?;
                        if !self.holds_reencryption(&own, &rec, &cur, key, &plaintext) {
                            conflicts += 1;
                            if conflicts > super::items::MAX_WRITE_CONFLICT_RETRIES {
                                return Err(e);
                            }
                            free = self.version_past_abandoned(view, &own, &cur).await?;
                            if free.is_some() {
                                continue;
                            }
                            let view = self.open_while_rotating(vault).await?;
                            if view.epoch() >= epoch {
                                return Ok(count);
                            }
                            *items = merge_latest_items(Some(items), &view.latest_to_carry_over());
                            continue;
                        }
                    }
                    Err(e) => return Err(e),
                }
                sealed_sources.insert(id.clone(), source);
                count += 1;
                break;
            }
        }
        Ok(count)
    }

    /// Whether `own`, the records of this account's repo, already holds the
    /// re-encryption `rec` stands for: the same item, epoch and predecessor,
    /// decrypting under the new `key` to the same plaintext. The record is
    /// still verified in full when the next view is built.
    fn holds_reencryption(
        &self,
        own: &[RawRecord],
        rec: &ItemRecord,
        source: &ViewItem,
        key: &VaultKey,
        plaintext: &item::ItemPlaintext,
    ) -> bool {
        let source_digest = source.record.digest();
        own_versions(own, &rec.item_id).any(|existing| {
            existing.vault == rec.vault
                && existing.epoch == rec.epoch
                && existing.version > source.record.version
                && existing.author.did == self.me.did
                && existing
                    .prev
                    .as_ref()
                    .is_some_and(|p| p.as_slice() == source_digest.as_slice())
                && item::open(&existing, key).is_ok_and(|opened| opened == *plaintext)
        })
    }

    /// Refuses an edit of an item that a rotation which is not yet in force
    /// has already re-encrypted. An edit slipped in behind the rotation could
    /// be left out of the new epoch.
    pub(super) fn refuse_edit_under_rotation(
        view: &VaultView,
        own: &[RawRecord],
        cur: &ViewItem,
    ) -> Result<()> {
        if view.vault.authority() == cur.record.author.did
            && own_versions(own, &cur.record.item_id)
                .any(|r| r.version > cur.record.version && r.epoch > view.epoch())
        {
            return Err(Error::port("conflict", ROTATION_UNDER_WAY));
        }
        Ok(())
    }

    /// The first free version after `cur` when the ones in between were
    /// written by a rotation that did not take effect, or `None` if the next
    /// version is an ordinary write (or is free). Such a version is one in
    /// an epoch after the current one, or one that a device of this account
    /// signed in the current epoch under a key the log does not use. It is
    /// left where it is, since the rotation may still be under way.
    pub(super) async fn version_past_abandoned(
        &self,
        view: &VaultView,
        own: &[RawRecord],
        cur: &ViewItem,
    ) -> Result<Option<u64>> {
        // Only an owner may leave a gap in an item's versions, and only the
        // authority rotates, so only its repo holds such records.
        if view.vault.authority() != self.me.did {
            return Ok(None);
        }
        let taken: BTreeMap<u64, ItemRecord> = own_versions(own, &cur.record.item_id)
            .map(|r| (r.version, r))
            .collect();
        let me = self.verified_account(&self.me.did).await?;
        let abandoned = |r: &ItemRecord| {
            r.epoch > view.epoch()
                || (r.epoch == view.epoch()
                    && me
                        .any_device(&r.author.device)
                        .is_some_and(|d| item::verify(r, &d.public.sign).is_ok())
                    && view
                        .current_key()
                        .is_ok_and(|key| item::open(r, key).is_err()))
        };
        let first = next_version(cur.record.version)?;
        let mut version = first;
        while let Some(rec) = taken.get(&version) {
            if !abandoned(rec) {
                return Ok(None);
            }
            version = next_version(version)?;
        }
        Ok((version > first).then_some(version))
    }

    pub(super) async fn execute_rotation_step(
        &self,
        machine: &Rotation,
        effect: RotationEffect,
        preserved_latest: &mut BTreeMap<String, ViewItem>,
        sealed_sources: &mut BTreeMap<String, (u64, [u8; 32])>,
        departing: &[String],
    ) -> Result<()> {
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
            } => {
                let members: Vec<String> = members
                    .into_iter()
                    .filter(|did| !departing.contains(did))
                    .collect();
                self.wrap_to_members(&vault, epoch, &key, &members).await
            }
            RotationEffect::Reencrypt {
                vault,
                epoch,
                key,
                flag_items,
            } => {
                let view = self
                    .open_rotation_source(&vault, machine, departing)
                    .await?;
                if let Some(plan) = machine.plan_ref()
                    && self.is_rotation_active(&view, plan).await?
                {
                    return Ok(());
                }
                *preserved_latest =
                    merge_latest_items(Some(preserved_latest), &view.latest_to_carry_over());
                self.reencrypt_delta_items(
                    &view,
                    preserved_latest,
                    epoch,
                    &key,
                    flag_items,
                    sealed_sources,
                )
                .await?;
                Ok(())
            }
            RotationEffect::Activate {
                vault,
                epoch,
                key,
                members,
                expiries,
            } => {
                let flag_items = machine.plan_ref().is_some_and(|p| p.flag_items);
                // Re-sync right before Activate so any concurrent writer updates
                // written under the old epoch during Reencrypt are picked up and
                // re-encrypted into `epoch` (zero lost writes).
                let mut fresh_view = self
                    .open_rotation_source(&vault, machine, departing)
                    .await?;
                let plan = machine
                    .plan_ref()
                    .ok_or_else(|| Error::Protocol("rotation has no plan".into()))?;
                if self.is_rotation_active(&fresh_view, plan).await? {
                    return Ok(());
                }
                for _ in 0..2 {
                    *preserved_latest = merge_latest_items(
                        Some(preserved_latest),
                        &fresh_view.latest_to_carry_over(),
                    );
                    let delta = self
                        .reencrypt_delta_items(
                            &fresh_view,
                            preserved_latest,
                            epoch,
                            &key,
                            flag_items,
                            sealed_sources,
                        )
                        .await?;
                    if delta == 0 {
                        break;
                    }
                    fresh_view = self
                        .open_rotation_source(&vault, machine, departing)
                        .await?;
                    if self.is_rotation_active(&fresh_view, plan).await? {
                        return Ok(());
                    }
                }
                let appended = self
                    .append_entry(&fresh_view, epoch, &key, members, expiries)
                    .await;
                self.settle_activation(&vault, plan, appended).await
            }
        }
    }

    /// Another device's entry may have taken the place of the one that ends
    /// `plan`. That is success only if the log uses the plan's key.
    async fn settle_activation(
        &self,
        vault: &VaultRef,
        plan: &Plan,
        appended: Result<()>,
    ) -> Result<()> {
        if let Err(Error::Port {
            port: "conflict", ..
        }) = &appended
        {
            let view = self.open_while_rotating(vault).await?;
            if self.is_rotation_active(&view, plan).await? {
                return Ok(());
            }
        }
        appended
    }
}

/// Notes who wrote `item` in `plaintext`, before an owner signs it again,
/// unless its author is an owner. A non-owner chose the content, so
/// owner-only rules (exported variables, links, name collisions) must still
/// refuse it. The author must be an owner in the current epoch too: a version
/// a rotation left behind can be newer than its author's demotion.
fn mark_non_owner_origin(log: &MembershipLog, item: &ViewItem, plaintext: &mut ItemPlaintext) {
    let did = &item.record.author.did;
    let owner = |epoch| log.role_during(did, epoch) == Some(Role::Owner);
    if plaintext.origin.is_none() && !(owner(item.record.epoch) && owner(log.epoch())) {
        plaintext.origin = Some(did.clone());
    }
}

/// Every version of `item_id` among `records`, unverified.
fn own_versions(records: &[RawRecord], item_id: &str) -> impl Iterator<Item = ItemRecord> {
    records
        .iter()
        .filter(|r| r.collection == nsid::ITEM)
        .filter_map(|r| r.parse::<ItemRecord>().ok())
        .filter(move |r| r.item_id == item_id)
}

/// Adds to `snapshot` every item `cached` holds that no repo lists any more.
/// Dern never deletes an item's last record, not even a deleted item's, so a
/// host stopped returning it. Keeping the copy means a host cannot make this
/// device forget the item, or a key rotation leave it behind. The kept
/// records stay apart from the repos, whose records follow the host's
/// revisions, and are verified like any others.
fn keep_withheld_items(
    cached: &VaultSnapshot,
    snapshot: &mut VaultSnapshot,
    warnings: &mut Vec<String>,
) {
    let item_id = |r: &RawRecord| {
        (r.collection == nsid::ITEM)
            .then(|| r.parse::<ItemRecord>().ok())
            .flatten()
            .map(|rec| rec.item_id)
    };
    let listed: BTreeSet<String> = snapshot
        .repos
        .iter()
        .flat_map(|repo| &repo.records)
        .filter_map(item_id)
        .collect();
    let mut kept: BTreeMap<String, BTreeMap<String, RawRecord>> = BTreeMap::new();
    let mut withheld = BTreeSet::new();
    for repo in &cached.repos {
        for record in &repo.records {
            if let Some(id) = item_id(record)
                && !listed.contains(&id)
            {
                kept.entry(repo.did.clone())
                    .or_default()
                    .insert(record.rkey.clone(), record.clone());
                withheld.insert(id);
            }
        }
    }
    for id in withheld {
        warnings.push(format!(
            "the server no longer returns item {id}; using the copy on this device"
        ));
    }
    snapshot
        .repos
        .extend(kept.into_iter().map(|(did, records)| RepoSnapshot {
            did,
            records: records.into_values().collect(),
            rev: None,
        }));
}

fn merge_latest_items(
    base: Option<&BTreeMap<String, ViewItem>>,
    newer: &BTreeMap<String, ViewItem>,
) -> BTreeMap<String, ViewItem> {
    let mut out = base.cloned().unwrap_or_default();
    for (id, cand) in newer {
        let replace = out.get(id).is_none_or(|cur| {
            (cand.record.version, cand.record.epoch, cand.record.digest())
                > (cur.record.version, cur.record.epoch, cur.record.digest())
        });
        if replace {
            out.insert(id.clone(), cand.clone());
        }
    }
    out
}
