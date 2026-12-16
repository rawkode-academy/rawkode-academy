//! Enterprise, compliance, and platform capabilities: encrypted account
//! index, Travel Mode, machine bundles/CRLs, signed audit logs, Shamir recovery
//! shares, and OIDC workload federation.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{Engine, INDEX_ITEM};
use crate::audit_log::{AuditAction, AuditChain, AuditEntry};
use crate::bundle::{self, Bundle, IssueCrl, MachinePublic, SealBundle, SignedCrl};
use crate::crypto::KemKey;
use crate::item::{self, ItemPlaintext, ItemType};
use crate::keys::{AccountKeys, DeviceKind};
use crate::ports::{Clock, Network, TravelStore, TrustStore};
use crate::records::ItemRecord;
use crate::shamir::{self, RecoveryShareRecord, SealRecoveryShare, ShamirShare};
use crate::travel::{TravelDisableReport, TravelModePolicy, TravelModeState, TravelPurgeReport};
use crate::vault::VaultRef;
use crate::workload::{
    self, DEFAULT_CLOCK_SKEW_SECS, IssueWorkloadBundle, IssuedWorkloadBundle, JwkSet,
    WorkloadPolicy,
};
use crate::{Error, Result};

/// Per-vault UI ordering and display metadata synced via [`AccountIndex`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultMetaEntry {
    /// Display order index (lower values first).
    #[serde(default)]
    pub order: u32,
    /// Optional user-selected icon or colour label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Whether the vault is pinned in the UI.
    #[serde(default)]
    pub pinned: bool,
    /// Optional local display label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Whether this vault is marked safe to retain on a device during Travel Mode.
    #[serde(default)]
    pub safe_for_travel: bool,
}

/// Encrypted Personal Account Index synced inside the owner's Personal vault
/// (`kind: "dern.index"`, `item_id: "dern-index"`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountIndex {
    /// Vault references known to this account.
    #[serde(default)]
    pub known_vaults: Vec<VaultRef>,
    /// Confirmed contacts (`did -> root fingerprint`).
    #[serde(default)]
    pub verified_contacts: BTreeMap<String, String>,
    /// Per-vault ordering and display metadata keyed by `VaultRef` string.
    #[serde(default)]
    pub vault_meta: BTreeMap<String, VaultMetaEntry>,
    /// Favourite item identifiers (`<vault>|<item_id>` or `<item_id>`).
    #[serde(default)]
    pub favorite_items: Vec<String>,
    /// Dismissed Watchtower alert keys.
    #[serde(default)]
    pub watchtower_dismissals: BTreeSet<String>,
    /// Last modification time in Unix seconds.
    #[serde(default)]
    pub updated_at: u64,
}

/// Reads the Travel Mode state using only [`TravelStore`].
async fn read_travel_state<S: TravelStore>(trust: &S) -> Result<TravelModeState> {
    trust.travel_state().await
}

impl<N: Network, T: TrustStore, C: Clock> Engine<N, T, C> {
    // ─── Encrypted Account Index ────────────────────────────────────────────

    /// Syncs the encrypted `dern.index` item from this account's Personal vault,
    /// registering any newly discovered `known_vaults` and verifying/pinning any
    /// newly discovered `verified_contacts` against their published roots.
    pub async fn sync_account_index(&self) -> Result<AccountIndex> {
        let personal = Self::personal_vault(&self.me.did)?;
        let mut view = self.open_vault(&personal).await?;
        let travel = read_travel_state(&self.trust).await?;
        let has_index = view.index_item().is_some();
        let mut index = match view.index_item() {
            Some(item) => match item.plaintext.fields.get("index") {
                Some(raw) => serde_json::from_str::<AccountIndex>(raw)
                    .map_err(|e| Error::malformed("account index", e))?,
                None => AccountIndex::default(),
            },
            None => AccountIndex::default(),
        };
        if has_index && !travel.enabled {
            // Vaults marked unsafe here whose mark never reached the index
            // stay unsafe; the index is only a copy of the other devices'.
            let mut next_travel = travel.clone();
            next_travel.mark_synced(&index);
            next_travel.adopt_synced_policy(TravelModePolicy::from_account_index(&index));
            next_travel.updated_at = self.clock.now();
            self.trust.save_travel_state(&next_travel).await?;
        }
        for vault in &index.known_vaults {
            if travel.is_vault_accessible(vault) {
                self.trust.remember_vault(vault).await?;
            }
        }
        for (did, fp) in &index.verified_contacts {
            let _ = self
                .verify_and_pin_contact(did, fp, &mut view.warnings)
                .await?;
        }
        let mut known = self.trust.known_vaults().await?;
        for v in &index.known_vaults {
            if !known.contains(v) {
                known.push(v.clone());
            }
        }
        if travel.enabled {
            known.retain(|v| travel.is_vault_accessible(v));
        }
        known.sort();
        known.dedup();
        index.known_vaults = known;
        if let Some(contacts) = view.contacts_item() {
            for (did, fp) in &contacts.plaintext.fields {
                index
                    .verified_contacts
                    .entry(did.clone())
                    .or_insert_with(|| fp.clone());
            }
        }
        let travel = read_travel_state(&self.trust).await?;
        if !travel.enabled && !travel.unsynced_unsafe.is_empty() && self.me.kind == DeviceKind::Full
        {
            // Try to publish the unsafe marks made offline; they stay
            // applied here either way.
            for v in &travel.unsynced_unsafe {
                index
                    .vault_meta
                    .entry(v.to_string())
                    .or_default()
                    .safe_for_travel = false;
            }
            match self.push_account_index(&index).await {
                Ok(_) | Err(Error::Port { .. } | Error::NotFound(_)) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(index)
    }

    /// Writes `index` into the encrypted `dern.index` item in this account's
    /// Personal vault and updates local `known_vaults`. Vaults this device
    /// marked unsafe while the index was out of reach are written as unsafe.
    pub async fn push_account_index(&self, index: &AccountIndex) -> Result<ItemRecord> {
        if self.me.kind != DeviceKind::Full {
            return Err(Error::NotAuthorized(
                "only full devices can update the account index".into(),
            ));
        }
        let personal = Self::personal_vault(&self.me.did)?;
        let view = self.open_for_write(&personal).await?;
        let travel = read_travel_state(&self.trust).await?;
        let now = self.clock.now();
        let mut to_save = index.clone();
        to_save.updated_at = now;
        for v in &travel.unsynced_unsafe {
            to_save
                .vault_meta
                .entry(v.to_string())
                .or_default()
                .safe_for_travel = false;
        }
        for v in &to_save.known_vaults {
            if travel.is_vault_accessible(v) {
                self.trust.remember_vault(v).await?;
            }
        }
        if !travel.enabled {
            let mut next_travel = travel.clone();
            next_travel.adopt_synced_policy(TravelModePolicy::from_account_index(&to_save));
            next_travel.updated_at = now;
            self.trust.save_travel_state(&next_travel).await?;
        }
        let encoded =
            serde_json::to_string(&to_save).map_err(|e| Error::malformed("account index", e))?;
        let existing = view.index_item();
        let item_id = existing.map_or(item::INDEX_ITEM_ID, |i| i.record.item_id.as_str());
        let mut plaintext = ItemPlaintext::new(INDEX_ITEM, ItemType::internal(ItemType::INDEX));
        plaintext.fields.insert("index".into(), encoded);
        plaintext.created_at = existing.map_or(now, |i| {
            if i.plaintext.created_at == 0 {
                now
            } else {
                i.plaintext.created_at
            }
        });
        plaintext.updated_at = now;
        let record = self.write_version(&view, item_id, &plaintext).await?;
        if !travel.unsynced_unsafe.is_empty() {
            let mut after = read_travel_state(&self.trust).await?;
            after.mark_synced(&to_save);
            self.trust.save_travel_state(&after).await?;
        }
        Ok(record)
    }

    // ─── Machines ───────────────────────────────────────────────────────────

    /// Seals a vault's `env` items into a bundle for one machine.
    pub async fn seal_bundle(
        &self,
        vault: &VaultRef,
        machine: &MachinePublic,
        ttl: u64,
    ) -> Result<Bundle> {
        let view = self.open_for_write(vault).await?;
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

    /// Issues a short-lived [`SignedCrl`] snapshot listing this account's
    /// verified revoked devices (published and locally remembered), signed by
    /// the account root key in `account`, which [`Self::authorise_passkey`]
    /// unlocks. Machines accept only root-signed CRLs: a device could sign a
    /// CRL that leaves itself out, or that revokes every other device.
    pub async fn issue_crl(&self, account: &AccountKeys, ttl: u64) -> Result<SignedCrl> {
        self.check_account_keys(account).await?;
        let verified = self.verified_account(&self.me.did).await?;
        let (root, _) = self.my_chain().await?;
        bundle::issue_crl(&IssueCrl {
            issuer_did: &self.me.did,
            issuer_root: &root,
            revoked: &verified.revoked,
            root: account.root(),
            now: self.clock.now(),
            ttl,
        })
    }

    // ─── Travel Mode & Per-Device Vault Scoping ─────────────────────────────

    /// Returns the current per-device Travel Mode state persisted in the
    /// encrypted [`TrustStore`].
    pub async fn travel_status(&self) -> Result<TravelModeState> {
        read_travel_state(&self.trust).await
    }

    /// Returns whether `vault` is marked `safe_for_travel = true` on this device.
    pub async fn is_vault_safe_for_travel(&self, vault: &VaultRef) -> Result<bool> {
        Ok(read_travel_state(&self.trust).await?.policy.is_safe(vault))
    }

    /// Marks `vault` as `safe_for_travel` (`true` or `false`), persisting the
    /// flag locally and (on full devices when the Personal vault is reachable)
    /// syncing it through the encrypted [`AccountIndex`].
    ///
    /// Refuses with [`Error::TravelModeActive`] while Travel Mode is enabled.
    pub async fn set_vault_safe_for_travel(
        &self,
        vault: &VaultRef,
        safe: bool,
    ) -> Result<TravelModeState> {
        let mut state = read_travel_state(&self.trust).await?;
        if state.enabled {
            return Err(Error::TravelModeActive {
                vault: vault.to_string(),
            });
        }
        state.mark(vault, safe);
        state.updated_at = self.clock.now();
        self.trust.save_travel_state(&state).await?;

        if self.me.kind == DeviceKind::Full
            && let Ok(personal) = Self::personal_vault(&self.me.did)
        {
            match self.open_vault(&personal).await {
                Ok(view) => {
                    let mut index = match view.index_item() {
                        Some(item) => match item.plaintext.fields.get("index") {
                            Some(raw) => serde_json::from_str::<AccountIndex>(raw)
                                .map_err(|e| Error::malformed("account index", e))?,
                            None => AccountIndex::default(),
                        },
                        None => AccountIndex::default(),
                    };
                    // Only seed vaults the index has no entry for: this
                    // device's other flags may be stale, and must not undo a
                    // vault marked unsafe on another device.
                    for safe_v in state.policy.safe_vaults() {
                        index
                            .vault_meta
                            .entry(safe_v.to_string())
                            .or_insert_with(|| VaultMetaEntry {
                                safe_for_travel: true,
                                ..Default::default()
                            });
                    }
                    index
                        .vault_meta
                        .entry(vault.to_string())
                        .or_default()
                        .safe_for_travel = safe;
                    self.push_account_index(&index).await?;
                    return read_travel_state(&self.trust).await;
                }
                Err(Error::NotFound(_) | Error::Port { .. }) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(state)
    }

    /// Enables Travel Mode on this device and immediately purges all excluded
    /// (`!safe_for_travel`) vault keys, snapshots, item index rows, outbox
    /// writes, sync cursors, and pending rotation plans from [`TrustStore`]
    /// and in-memory view caches.
    pub async fn enable_travel_mode(&self) -> Result<TravelPurgeReport> {
        let mut state = read_travel_state(&self.trust).await?;
        if !state.enabled
            && let Ok(personal) = Self::personal_vault(&self.me.did)
            && let Ok(view) = self.open_vault(&personal).await
            && let Some(item) = view.index_item()
            && let Some(raw) = item.plaintext.fields.get("index")
        {
            let index = serde_json::from_str::<AccountIndex>(raw)
                .map_err(|e| Error::malformed("account index", e))?;
            // A vault stays only if both the index and this device's own
            // policy mark it safe, so a vault marked unsafe here whose index
            // update never landed is still purged.
            let synced = TravelModePolicy::from_account_index(&index);
            state.policy = TravelModePolicy::from_safe_vaults(
                state
                    .policy
                    .safe_vaults()
                    .iter()
                    .filter(|v| synced.is_safe(v))
                    .cloned(),
            );
        }

        let mut all_vaults = self.trust.known_vaults().await?;
        if let Ok(listed) = self.net.list_vaults().await {
            all_vaults.extend(listed);
        }
        all_vaults.sort();
        all_vaults.dedup();

        let now = self.clock.now();
        state.enabled = true;
        state.updated_at = now;
        if state.enabled_at.is_none() {
            state.enabled_at = Some(now);
        }

        let purge = self.trust.enable_travel_mode_and_purge(&state).await;
        // The store can commit Travel Mode and its purge, then fail while it
        // scrubs the deleted rows from its files. Drop the excluded vaults'
        // in-memory views before reporting any error, so they never outlive a
        // purge that already happened.
        self.forget_all_excluded(&state.policy);
        let mut purged_set: BTreeSet<VaultRef> = purge?.into_iter().collect();

        let mut retained = Vec::new();
        for v in all_vaults {
            if state.policy.is_safe(&v) {
                retained.push(v);
            } else {
                purged_set.insert(v);
            }
        }
        Ok(TravelPurgeReport {
            state,
            purged_vaults: purged_set.into_iter().collect(),
            retained_vaults: retained,
        })
    }

    /// Disables Travel Mode on this device and re-syncs vaults from the
    /// network into the local encrypted [`TrustStore`].
    pub async fn disable_travel_mode(&self) -> Result<TravelDisableReport> {
        let mut state = read_travel_state(&self.trust).await?;
        state.enabled = false;
        state.updated_at = self.clock.now();
        state.enabled_at = None;
        self.trust.save_travel_state(&state).await?;

        let _ = self.sync_account_index().await;
        let state = read_travel_state(&self.trust).await?;

        let mut vaults = match self.list_vaults().await {
            Ok(v) => v,
            Err(_) => self.trust.known_vaults().await?,
        };
        vaults.sort();
        vaults.dedup();

        let mut synced_vaults = Vec::new();
        let mut failed_vaults = Vec::new();
        for vault in vaults {
            match self.open_vault(&vault).await {
                Ok(_) => synced_vaults.push(vault),
                Err(e) => failed_vaults.push((vault, e.to_string())),
            }
        }
        Ok(TravelDisableReport {
            state,
            synced_vaults,
            failed_vaults,
        })
    }

    // ─── Signed Tamper-Evident Team Audit Log ───────────────────────────────

    /// Appends a hash-chained, ML-DSA-65 signed [`AuditEntry`] to `vault`'s
    /// audit log and publishes it via [`crate::ports::VaultTransport::put_audit_entry`].
    ///
    /// Each member writes to their own repository, so two members appending at
    /// once can both write the same `seq`. Readers keep both entries and
    /// report the fork, so the event is published once and never lost.
    ///
    /// If the entry this device verified as the head before has since been
    /// deleted, the event is still recorded on what remains, but the verified
    /// head does not move, so [`Self::audit_log`] keeps reporting the deletion
    /// until [`Self::reset_audit_head`] accepts it.
    pub async fn append_audit_event(
        &self,
        vault: &VaultRef,
        action: AuditAction,
        target: Option<&str>,
        metadata: BTreeMap<String, String>,
    ) -> Result<AuditEntry> {
        self.require_travel_accessible(vault).await?;
        let pinned = self.trust.audit_high_waters(vault).await?;
        let (mut chain, intact) = match self.load_audit_log(vault, &pinned).await {
            Ok(chain) => (chain, true),
            Err(Error::Rollback(_)) => (self.load_audit_log(vault, &[]).await?, false),
            Err(e) => return Err(e),
        };
        let entry = chain
            .append(
                action,
                self.clock.now(),
                &self.author(),
                self.me.device.signer(),
                target,
                metadata,
            )?
            .clone();
        self.net.put_audit_entry(vault, &entry).await?;
        if intact {
            let updated = chain.merge_audit_pins(&pinned);
            self.trust.set_audit_high_waters(vault, &updated).await?;
        }
        Ok(entry)
    }

    /// Forgets the audit head this device verified for `vault`, after an
    /// [`Error::Rollback`] from [`Self::audit_log`] has been looked into, and
    /// returns the log as it now stands, whose head becomes the new one.
    /// Until then the deletion keeps being reported.
    pub async fn reset_audit_head(&self, vault: &VaultRef) -> Result<AuditChain> {
        self.require_travel_accessible(vault).await?;
        let chain = self.load_audit_log(vault, &[]).await?;
        self.trust
            .replace_audit_high_water(vault, chain.head().map(|h| (h.seq, h.entry_hash())))
            .await?;
        Ok(chain)
    }

    /// Fetches and verifies `vault`'s signed, hash-chained audit log against
    /// the vault's verified membership log and every actor's pinned account
    /// and certified device keys. Entries from anyone who was never a member
    /// are rejected; entries from former members or revoked devices count
    /// only when a current member's later entry confirms them.
    ///
    /// The log is rebuilt with [`AuditChain::verify_unordered`], which keeps
    /// every entry that verifies on any branch and reports forks, gaps and
    /// entries that fail verification in [`AuditChain::warnings`] rather than
    /// failing the whole log. The head is remembered in the [`TrustStore`],
    /// and a later read that no longer lists it, because it was deleted,
    /// fails with [`Error::Rollback`] until [`Self::reset_audit_head`].
    pub async fn audit_log(&self, vault: &VaultRef) -> Result<AuditChain> {
        let pinned = self.trust.audit_high_waters(vault).await?;
        let chain = self.load_audit_log(vault, &pinned).await?;
        let updated = chain.merge_audit_pins(&pinned);
        if !updated.is_empty() {
            self.trust.set_audit_high_waters(vault, &updated).await?;
        }
        Ok(chain)
    }

    async fn load_audit_log(
        &self,
        vault: &VaultRef,
        pinned: &[(u64, [u8; 32])],
    ) -> Result<AuditChain> {
        self.require_travel_accessible(vault).await?;
        let view = self.open_vault(vault).await?;
        let allowed_actors: BTreeSet<&str> = view
            .log
            .entries()
            .iter()
            .flat_map(|e| e.members.iter().map(|m| m.did.as_str()))
            .collect();
        let raw_entries = self.net.list_audit_entries(vault).await?;
        let mut entries = Vec::with_capacity(raw_entries.len());
        let mut dids = BTreeSet::new();
        let mut rejected = Vec::new();
        for (repo_did, entry) in raw_entries {
            if entry.actor.did != repo_did {
                rejected.push(format!(
                    "audit entry seq {} was rejected: stored outside its actor's repo {repo_did}",
                    entry.seq
                ));
                continue;
            }
            if !allowed_actors.contains(entry.actor.did.as_str()) {
                rejected.push(format!(
                    "audit entry seq {} was rejected: actor {} is not a verified member of {vault}",
                    entry.seq, entry.actor.did
                ));
                continue;
            }
            dids.insert(entry.actor.did.clone());
            entries.push(entry);
        }
        let did_list: Vec<String> = dids.into_iter().collect();
        let mut warnings = Vec::new();
        let accounts = self.accounts(&did_list, &mut warnings).await?;
        let members: BTreeSet<String> = view.log.members().into_keys().collect();
        let mut chain = AuditChain::verify_unordered_with_pins(
            vault.as_str(),
            entries,
            &accounts,
            &members,
            pinned,
        )?;
        chain.add_warnings(rejected.into_iter().chain(warnings));
        Ok(chain)
    }

    /// Fetches, verifies, and exports `vault`'s audit log as SIEM JSONL lines.
    pub async fn export_audit_jsonl(&self, vault: &VaultRef) -> Result<String> {
        Ok(self.audit_log(vault).await?.to_jsonl())
    }

    // ─── Shamir Secret Recovery Shares ────────────────────────────────────────

    /// Seals `share` to confirmed contact `recipient_did`'s X-Wing account key
    /// and signs the resulting [`RecoveryShareRecord`] with this device.
    pub async fn seal_recovery_share_for(
        &self,
        recipient_did: &str,
        share: &ShamirShare,
        generation: u64,
    ) -> Result<RecoveryShareRecord> {
        if self.me.kind != crate::keys::DeviceKind::Full {
            return Err(Error::NotAuthorized(
                "only full devices may seal recovery shares".into(),
            ));
        }
        let recipient = self.confirmed_account(recipient_did).await?;
        let my_device = self.me.device.id();
        shamir::seal_recovery_share(
            &SealRecoveryShare {
                issuer_did: &self.me.did,
                issuer_device: Some(&my_device),
                signer: self.me.device.signer(),
                recipient_did,
                recipient_device: None,
                recipient_kem: &recipient.account_key,
                generation,
                now: self.clock.now(),
            },
            share,
        )
    }

    /// Verifies `record` against the issuer's confirmed account and decrypts
    /// the wrapped [`ShamirShare`] with `recipient_kem`.
    pub async fn open_recovery_share_from(
        &self,
        record: &RecoveryShareRecord,
        recipient_kem: &KemKey,
    ) -> Result<ShamirShare> {
        let issuer = self.confirmed_account(&record.issuer_did).await?;
        shamir::open_recovery_share_from_account(record, &issuer, &self.me.did, recipient_kem)
    }

    // ─── OIDC Workload Federation ───────────────────────────────────────────

    /// Verifies `oidc_token` against `jwks` and `policy` and issues a scoped
    /// ephemeral machine [`Bundle`] for `vault`.
    pub async fn issue_workload_bundle(
        &self,
        policy: &WorkloadPolicy,
        oidc_token: &str,
        jwks: &JwkSet,
        vault: &VaultRef,
        requested_ttl_secs: Option<u64>,
    ) -> Result<IssuedWorkloadBundle> {
        self.require_travel_accessible(vault).await?;
        let view = self.open_for_write(vault).await?;
        let env = self.env_from_view(&view)?;
        let (root, chain) = self.my_chain().await?;
        let (cert, above) = chain
            .split_first()
            .ok_or_else(|| Error::NotFound("own device certificate".into()))?;
        workload::issue_workload_bundle(&IssueWorkloadBundle {
            policy,
            oidc_token,
            jwks,
            vault,
            epoch: view.epoch(),
            env: &env,
            issuer: &self.me,
            issuer_root: &root,
            issuer_device: cert,
            issuer_chain: above,
            ephemeral_machine: None,
            requested_ttl_secs,
            clock_skew_secs: DEFAULT_CLOCK_SKEW_SECS,
            now: self.clock.now(),
        })
    }
}
