//! Passkey creation, attachment, assertion signing, deletion, and FIDO CXF
//! import/export.

use std::collections::{BTreeMap, BTreeSet};

use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use super::Engine;
use super::items::{
    BatchItem, RichItemInput, concerns_one_entry, find_active_or_archived_by_name, find_user_item,
    item_data_of, linked_active_item, linked_item, trusted_link,
};
use crate::encoding::Bytes;
use crate::export_auth::{ExportAuthorization, ExportFormat, verify_export_authorization};
use crate::item::{self, ItemType};
use crate::membership::Role;
use crate::passkey::{
    self, PasskeyAssertionResponse, PasskeyCreateRequest, PasskeyCreateResponse, PasskeyCredential,
    PasskeyGetRequest,
};
use crate::ports::{Clock, Network, TravelStore, TrustStore, VaultCacheStore};
use crate::records::ItemRecord;
use crate::vault::VaultRef;
use crate::view::{VaultView, ViewItem};
use crate::{Error, Result};

/// A `WebAuthn` / FIDO2 passkey stored in a vault (`#Passkey` item or attached
/// to a `#Login` item), together with its vault and item coordinates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasskeyEntry {
    /// Vault where the item (or shared link to it) lives.
    pub vault: VaultRef,
    /// Target vault holding the encrypted item (differs from `vault` when
    /// followed through a shared link).
    pub target_vault: VaultRef,
    /// Decrypted display name of `vault`.
    pub vault_name: String,
    /// Stable item identifier holding this passkey.
    pub item_id: String,
    /// Item name in `vault`.
    pub item_name: String,
    /// Item type (`#Passkey` or `#Login`).
    pub item_kind: ItemType,
    /// `true` when attached to a `#Login` (or other non-`#Passkey` item).
    pub attached: bool,
    /// Whether the item is flagged `needs_rotation`.
    pub needs_rotation: bool,
    /// Decrypted passkey credential.
    pub credential: PasskeyCredential,
}

impl Zeroize for PasskeyEntry {
    fn zeroize(&mut self) {
        self.vault_name.zeroize();
        self.item_id.zeroize();
        self.item_name.zeroize();
        self.attached.zeroize();
        self.needs_rotation.zeroize();
        self.credential.zeroize();
    }
}

impl Drop for PasskeyEntry {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for PasskeyEntry {}

/// A passkey to import, and the vault it goes to.
#[derive(Debug, Clone)]
pub struct PasskeyPlacement {
    /// The vault to save it in.
    pub vault: VaultRef,
    /// The passkey.
    pub credential: PasskeyCredential,
}

/// Where Dern already keeps a passkey.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredPasskey {
    /// The name of the vault it is in.
    pub vault_name: String,
    /// The name of the item that holds it.
    pub item_name: String,
    /// Whether it is the same passkey: the same relying party, user and key.
    /// If not, another passkey has its credential id.
    pub same: bool,
}

/// What [`Engine::import_passkeys`] did with one passkey.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PasskeyImportOutcome {
    /// Saved, as the item with this name.
    Saved {
        /// The item's name.
        item_name: String,
    },
    /// Dern already has its credential id, so nothing was written. Dern's copy
    /// stays as it is.
    Stored(StoredPasskey),
    /// The vault can't hold this passkey, and why.
    Refused(String),
    /// The vault could not be written to, and why. The write may still have
    /// landed; importing it again finds it.
    NotSaved(String),
}

/// Every passkey Dern has, by credential id, with the names of its vault and
/// item.
type StoredCredentials = BTreeMap<Vec<u8>, (String, String, PasskeyCredential)>;

fn stored_match(stored: &StoredCredentials, cred: &PasskeyCredential) -> Option<StoredPasskey> {
    let (vault_name, item_name, existing) = stored.get(cred.credential_id.as_slice())?;
    Some(StoredPasskey {
        vault_name: vault_name.clone(),
        item_name: item_name.clone(),
        same: is_same_credential(existing, cred),
    })
}

/// Adds the passkeys of `view`'s active and archived items to `stored`.
fn collect_stored(stored: &mut StoredCredentials, view: &VaultView) {
    let items = view.latest.values().filter(|item| {
        !item.plaintext.deleted && !item.plaintext.is_trashed() && item.plaintext.has_passkey()
    });
    for item in items {
        for cred in passkey::item_passkeys(&item.plaintext).unwrap_or_default() {
            stored
                .entry(cred.credential_id.as_slice().to_vec())
                .or_insert_with(|| (view.name.clone(), item.plaintext.name.clone(), cred));
        }
    }
}

/// Resolves cached target vaults for passkey listing using only [`TravelStore`]
/// and [`VaultCacheStore`].
async fn resolve_passkey_target_vaults<S: TravelStore + VaultCacheStore>(
    trust: &S,
    vault: Option<&VaultRef>,
    cached: bool,
) -> Result<Option<Vec<VaultRef>>> {
    let travel = trust.travel_state().await?;
    match vault {
        Some(v) => {
            travel.require_vault_accessible(v)?;
            Ok(Some(vec![v.clone()]))
        }
        None if cached => {
            let mut known = trust.known_vaults().await?;
            if travel.enabled {
                known.retain(|v| travel.is_vault_accessible(v));
            }
            if known.is_empty() {
                Ok(None)
            } else {
                Ok(Some(known))
            }
        }
        None => Ok(None),
    }
}

impl<N: Network, T: TrustStore, C: Clock> Engine<N, T, C> {
    fn collect_existing_credential_ids(view: &VaultView, rp_id: &str) -> Vec<Bytes> {
        let mut out = Vec::new();
        for item in view.items().into_values() {
            if item.plaintext.has_passkey()
                && let Ok(creds) = passkey::item_passkeys(&item.plaintext)
            {
                for cred in creds {
                    if cred.rp_id.eq_ignore_ascii_case(rp_id) {
                        out.push(cred.credential_id.clone());
                    }
                }
            }
        }
        out
    }

    fn unique_passkey_name(
        view: &VaultView,
        used_names: &BTreeSet<String>,
        desired: &str,
        cred_id_b64: &str,
    ) -> String {
        let taken = |cand: &str| {
            used_names.contains(cand) || find_active_or_archived_by_name(view, cand).is_some()
        };
        if !taken(desired) {
            return desired.to_owned();
        }
        let prefix = &cred_id_b64[..cred_id_b64.len().min(8)];
        let candidate = format!("{desired} [{prefix}]");
        if !taken(&candidate) {
            return candidate;
        }
        for n in 2u32.. {
            let numbered = format!("{desired} [{prefix}-{n}]");
            if !taken(&numbered) {
                return numbered;
            }
        }
        unreachable!("infinite iterator")
    }

    async fn read_vault_if(&self, vault: &VaultRef, cached: bool) -> Result<VaultView> {
        if cached {
            self.read_vault(vault).await
        } else {
            self.open_vault(vault).await
        }
    }

    /// Creates a new `WebAuthn` passkey in `vault`, storing it either as a
    /// standalone `#Passkey` item or attached to an existing `#Login` item
    /// (`attach_to_login`, following shared links).
    pub async fn create_passkey(
        &self,
        vault: &VaultRef,
        req: &PasskeyCreateRequest,
        item_name: Option<&str>,
        attach_to_login: Option<&str>,
    ) -> Result<(ItemRecord, PasskeyCreateResponse)> {
        let view = self.open_for_write(vault).await?;
        let mut effective_req = req.clone();
        if let Some(login_ref) = attach_to_login {
            let cur = find_user_item(&view, login_ref)?;
            if let Some((target_vault, id)) = trusted_link(&view, cur)? {
                let target_view = self.open_for_write(&target_vault).await?;
                let target_cur = linked_item(&target_view, &id)?;
                if effective_req.existing_credential_ids.is_empty() {
                    effective_req.existing_credential_ids =
                        Self::collect_existing_credential_ids(&target_view, &effective_req.rp_id);
                }
                let resp = passkey::create_credential(&effective_req, self.clock.now())?;
                let mut next_pt = target_cur.plaintext.clone();
                passkey::attach_passkey(&mut next_pt, &resp.credential)?;
                next_pt.updated_at = self.clock.now();
                if !next_pt.archived {
                    let mut items = Self::item_data(&target_view);
                    items.insert(next_pt.name.clone(), item_data_of(&next_pt));
                    self.evaluate_view_isolated(&target_view, &items, &[next_pt.name.as_str()])?;
                }
                let rec = self
                    .write_version(&target_view, &target_cur.record.item_id, &next_pt)
                    .await?;
                return Ok((rec, resp));
            }
            if effective_req.existing_credential_ids.is_empty() {
                effective_req.existing_credential_ids =
                    Self::collect_existing_credential_ids(&view, &effective_req.rp_id);
            }
            let resp = passkey::create_credential(&effective_req, self.clock.now())?;
            let mut next_pt = cur.plaintext.clone();
            passkey::attach_passkey(&mut next_pt, &resp.credential)?;
            next_pt.updated_at = self.clock.now();
            if !next_pt.archived {
                let mut items = Self::item_data(&view);
                items.insert(next_pt.name.clone(), item_data_of(&next_pt));
                self.evaluate_view_isolated(&view, &items, &[next_pt.name.as_str()])?;
            }
            let rec = self
                .write_version(&view, &cur.record.item_id, &next_pt)
                .await?;
            return Ok((rec, resp));
        }

        if effective_req.existing_credential_ids.is_empty() {
            effective_req.existing_credential_ids =
                Self::collect_existing_credential_ids(&view, &effective_req.rp_id);
        }
        let resp = passkey::create_credential(&effective_req, self.clock.now())?;
        let mut pt = resp.credential.to_item_plaintext(item_name);
        if item_name.is_none() {
            pt.name = Self::unique_passkey_name(
                &view,
                &BTreeSet::new(),
                &pt.name,
                &resp.credential.credential_id_b64(),
            );
        }
        let rec = self
            .put_item_in(
                &view,
                RichItemInput {
                    name: pt.name.clone(),
                    kind: pt.kind.clone(),
                    fields: pt.fields.clone(),
                    notes: pt.notes.clone(),
                    tags: pt.tags.clone(),
                    favorite: pt.favorite,
                    archived: pt.archived,
                    urls: pt.urls.clone(),
                    sections: pt.sections.clone(),
                    attachments: pt.attachments.clone(),
                },
                false,
            )
            .await?;
        Ok((rec, resp))
    }

    /// Attaches an existing [`PasskeyCredential`] to a user item (such as a
    /// `#Login` item), following a shared link if needed.
    pub async fn attach_passkey(
        &self,
        vault: &VaultRef,
        item_name_or_id: &str,
        cred: &PasskeyCredential,
    ) -> Result<ItemRecord> {
        let view = self.open_for_write(vault).await?;
        let cur = find_user_item(&view, item_name_or_id)?;
        if let Some((target_vault, id)) = trusted_link(&view, cur)? {
            let target_view = self.open_for_write(&target_vault).await?;
            let target_cur = linked_item(&target_view, &id)?;
            return self.attach_passkey_in(&target_view, target_cur, cred).await;
        }
        self.attach_passkey_in(&view, cur, cred).await
    }

    async fn attach_passkey_in(
        &self,
        view: &VaultView,
        cur: &ViewItem,
        cred: &PasskeyCredential,
    ) -> Result<ItemRecord> {
        let mut next = cur.plaintext.clone();
        passkey::attach_passkey(&mut next, cred)?;
        next.updated_at = self.clock.now();
        if !next.archived {
            let mut items = Self::item_data(view);
            items.insert(next.name.clone(), item_data_of(&next));
            self.evaluate_view_isolated(view, &items, &[next.name.as_str()])?;
        }
        self.write_version(view, &cur.record.item_id, &next).await
    }

    /// Detaches the passkey with `credential_id` from an existing item (such as
    /// `#Login`), preserving the rest of the item's fields and sections.
    pub async fn detach_passkey(
        &self,
        vault: &VaultRef,
        item_name_or_id: &str,
        credential_id: &[u8],
    ) -> Result<Option<PasskeyCredential>> {
        let view = self.open_for_write(vault).await?;
        let cur = find_user_item(&view, item_name_or_id)?;
        if let Some((target_vault, id)) = trusted_link(&view, cur)? {
            let target_view = self.open_for_write(&target_vault).await?;
            let target_cur = linked_item(&target_view, &id)?;
            return self
                .detach_passkey_in(&target_view, target_cur, credential_id)
                .await;
        }
        self.detach_passkey_in(&view, cur, credential_id).await
    }

    async fn detach_passkey_in(
        &self,
        view: &VaultView,
        cur: &ViewItem,
        credential_id: &[u8],
    ) -> Result<Option<PasskeyCredential>> {
        let mut next = cur.plaintext.clone();
        let detached = passkey::detach_passkey(&mut next, credential_id)?;
        if detached.is_some() {
            next.updated_at = self.clock.now();
            if !next.archived {
                let mut items = Self::item_data(view);
                items.insert(next.name.clone(), item_data_of(&next));
                self.evaluate_view_isolated(view, &items, &[next.name.as_str()])?;
            }
            self.write_version(view, &cur.record.item_id, &next).await?;
        }
        Ok(detached)
    }

    /// Lists all passkeys stored in `vault` (or across all readable vaults when
    /// `vault` is `None`), covering standalone `#Passkey` items, `#Login`-attached
    /// passkey sections, and shared item links.
    pub async fn list_passkeys(
        &self,
        vault: Option<&VaultRef>,
        cached: bool,
    ) -> Result<Vec<PasskeyEntry>> {
        let target_vaults = match resolve_passkey_target_vaults(&self.trust, vault, cached).await? {
            Some(v) => v,
            None => self.list_vaults().await?,
        };
        let mut out = Vec::new();
        for vref in &target_vaults {
            let view = match self.read_vault_if(vref, cached).await {
                Ok(v) => v,
                Err(_) if vault.is_none() => continue,
                Err(e) => return Err(e),
            };
            for item in view.items().into_values() {
                if item.plaintext.kind.as_str() == ItemType::LINK {
                    let Ok(Some((target_vault, id))) = trusted_link(&view, item) else {
                        continue;
                    };
                    let Ok(target_view) = self.read_vault_if(&target_vault, cached).await else {
                        continue;
                    };
                    let Ok(target_item) = linked_active_item(&target_view, &id) else {
                        continue;
                    };
                    if target_item.plaintext.has_passkey()
                        && let Ok(creds) = passkey::item_passkeys(&target_item.plaintext)
                    {
                        for credential in creds {
                            out.push(PasskeyEntry {
                                vault: vref.clone(),
                                target_vault: target_vault.clone(),
                                vault_name: view.name.clone(),
                                item_id: target_item.record.item_id.clone(),
                                item_name: item.plaintext.name.clone(),
                                item_kind: target_item.plaintext.kind.clone(),
                                attached: target_item.plaintext.kind.as_str()
                                    != item::PASSKEY_ITEM_TYPE,
                                needs_rotation: target_item.plaintext.needs_rotation,
                                credential,
                            });
                        }
                    }
                    continue;
                }
                if item.plaintext.has_passkey()
                    && let Ok(creds) = passkey::item_passkeys(&item.plaintext)
                {
                    for credential in creds {
                        out.push(PasskeyEntry {
                            vault: vref.clone(),
                            target_vault: vref.clone(),
                            vault_name: view.name.clone(),
                            item_id: item.record.item_id.clone(),
                            item_name: item.plaintext.name.clone(),
                            item_kind: item.plaintext.kind.clone(),
                            attached: item.plaintext.kind.as_str() != item::PASSKEY_ITEM_TYPE,
                            needs_rotation: item.plaintext.needs_rotation,
                            credential,
                        });
                    }
                }
            }
        }
        out.sort_by(|a, b| {
            (
                a.vault_name.to_lowercase(),
                a.item_name.to_lowercase(),
                &a.credential.rp_id,
                &a.credential.user_name,
                a.credential.credential_id.as_slice(),
            )
                .cmp(&(
                    b.vault_name.to_lowercase(),
                    b.item_name.to_lowercase(),
                    &b.credential.rp_id,
                    &b.credential.user_name,
                    b.credential.credential_id.as_slice(),
                ))
        });
        Ok(out)
    }

    /// Finds matching passkeys across `vault` (or all readable vaults) for
    /// `rp_id` and `allow_credentials`.
    pub async fn find_passkeys(
        &self,
        vault: Option<&VaultRef>,
        rp_id: &str,
        allow_credentials: &[Bytes],
        cached: bool,
    ) -> Result<Vec<PasskeyEntry>> {
        let entries = self.list_passkeys(vault, cached).await?;
        Ok(entries
            .into_iter()
            .filter(|e| {
                e.credential
                    .matches_rp_and_allow_list(rp_id, allow_credentials)
            })
            .collect())
    }

    fn select_matching_passkey(
        matches: Vec<PasskeyEntry>,
        rp_id: &str,
        allow_credentials: &[Bytes],
        item_filter: Option<&str>,
    ) -> Result<PasskeyEntry> {
        let filtered: Vec<PasskeyEntry> = matches
            .into_iter()
            .filter(|e| item_filter.is_none_or(|f| e.item_id == f || e.item_name == f))
            .collect();
        let chosen = if allow_credentials.is_empty() {
            filtered.into_iter().next()
        } else {
            let mut found = None;
            for allowed in allow_credentials {
                if let Some(m) = filtered
                    .iter()
                    .find(|e| e.credential.credential_id.as_slice() == allowed.as_slice())
                {
                    found = Some(m.clone());
                    break;
                }
            }
            found
        };
        chosen.ok_or_else(|| Error::NotFound(format!("no passkey found for rpId {rp_id}")))
    }

    /// Finds a matching passkey for `req`, signs a `WebAuthn` assertion, and
    /// increments + persists `signCount` when `increment_sign_count` is `true`
    /// and this account can write to the target vault.
    pub async fn get_passkey_assertion(
        &self,
        vault: Option<&VaultRef>,
        req: &PasskeyGetRequest,
        item_filter: Option<&str>,
        increment_sign_count: bool,
    ) -> Result<(PasskeyEntry, PasskeyAssertionResponse)> {
        passkey::validate_rp_and_origin(&req.rp_id, &req.origin)?;
        let matches = self
            .find_passkeys(vault, &req.rp_id, &req.allow_credentials, false)
            .await?;
        let mut entry = Self::select_matching_passkey(
            matches,
            &req.rp_id,
            &req.allow_credentials,
            item_filter,
        )?;

        if increment_sign_count {
            let target_view = self.open_for_write(&entry.target_vault).await?;
            let now = self.clock.now();
            let my_role = target_view.log.members().get(&self.me.did).copied();
            let expired = target_view
                .log
                .expiries()
                .get(&self.me.did)
                .is_some_and(|exp| *exp <= now);
            if my_role.is_some_and(Role::can_write) && !expired {
                let mut updated = entry.credential.clone();
                updated.sign_count = updated.sign_count.saturating_add(1);
                updated.updated_at = now;
                let resp = passkey::get_assertion(&updated, req)?;
                let cur = target_view.item_by_id(&entry.item_id)?;
                let mut next_pt = cur.plaintext.clone();
                passkey::replace_passkey(&mut next_pt, &updated)?;
                next_pt.updated_at = now;
                match self
                    .write_version(&target_view, &entry.item_id, &next_pt)
                    .await
                {
                    Ok(_) => {
                        entry.credential = updated;
                        return Ok((entry, resp));
                    }
                    Err(Error::Port { .. }) => {
                        // Offline: fall through and sign with the persisted signCount.
                    }
                    Err(e) => return Err(e),
                }
            }
        }

        let resp = passkey::get_assertion(&entry.credential, req)?;
        Ok((entry, resp))
    }

    /// Finds a matching passkey from cached/known vaults without blocking on
    /// network sync when cached snapshots are present, and signs a `WebAuthn`
    /// assertion immediately.
    pub async fn get_passkey_assertion_cached(
        &self,
        vault: Option<&VaultRef>,
        req: &PasskeyGetRequest,
        item_filter: Option<&str>,
    ) -> Result<(PasskeyEntry, PasskeyAssertionResponse)> {
        passkey::validate_rp_and_origin(&req.rp_id, &req.origin)?;
        let matches = self
            .find_passkeys(vault, &req.rp_id, &req.allow_credentials, true)
            .await?;
        let entry = Self::select_matching_passkey(
            matches,
            &req.rp_id,
            &req.allow_credentials,
            item_filter,
        )?;
        let resp = passkey::get_assertion(&entry.credential, req)?;
        Ok((entry, resp))
    }

    /// Deletes a standalone `#Passkey` item (or link) or detaches an attached
    /// passkey from a `#Login` item without deleting the login's password.
    pub async fn delete_passkey(
        &self,
        vault: &VaultRef,
        item_name_or_id: &str,
        credential_id: Option<&[u8]>,
    ) -> Result<()> {
        let view = self.open_for_write(vault).await?;
        let cur = find_user_item(&view, item_name_or_id)?;
        if let Some((target_vault, id)) = trusted_link(&view, cur)? {
            let target_view = self.open_for_write(&target_vault).await?;
            let target_cur = linked_item(&target_view, &id)?;
            if target_cur.plaintext.kind.as_str() == item::PASSKEY_ITEM_TYPE {
                if let Some(cid) = credential_id {
                    let cred = PasskeyCredential::from_item_plaintext(&target_cur.plaintext)?;
                    if cred.credential_id.as_slice() != cid {
                        return Err(Error::NotFound("matching passkey credential".into()));
                    }
                }
                return self.delete_item(vault, &cur.record.item_id).await;
            }
            return self
                .detach_passkey_matching(&target_view, target_cur, credential_id)
                .await;
        }
        if cur.plaintext.kind.as_str() == item::PASSKEY_ITEM_TYPE {
            if let Some(cid) = credential_id {
                let cred = PasskeyCredential::from_item_plaintext(&cur.plaintext)?;
                if cred.credential_id.as_slice() != cid {
                    return Err(Error::NotFound("matching passkey credential".into()));
                }
            }
            return self.delete_item(vault, &cur.record.item_id).await;
        }
        self.detach_passkey_matching(&view, cur, credential_id)
            .await
    }

    async fn detach_passkey_matching(
        &self,
        view: &VaultView,
        cur: &ViewItem,
        credential_id: Option<&[u8]>,
    ) -> Result<()> {
        let pks = passkey::item_passkeys(&cur.plaintext)?;
        let target_cid = match credential_id {
            Some(cid) => cid.to_vec(),
            None => match pks.len() {
                0 => {
                    return Err(Error::NotFound(format!(
                        "no passkey attached to {}",
                        cur.plaintext.name
                    )));
                }
                1 => pks[0].credential_id.as_slice().to_vec(),
                _ => {
                    return Err(Error::Protocol(format!(
                        "{} has multiple attached passkeys; specify credential id",
                        cur.plaintext.name
                    )));
                }
            },
        };
        if self
            .detach_passkey_in(view, cur, &target_cid)
            .await?
            .is_none()
        {
            return Err(Error::NotFound("matching attached passkey".into()));
        }
        Ok(())
    }

    async fn export_passkeys_cxf_inner(
        &self,
        vault: Option<&VaultRef>,
        cached: bool,
    ) -> Result<Zeroizing<String>> {
        let entries = self.list_passkeys(vault, cached).await?;
        let mut seen = BTreeSet::new();
        let mut creds = Vec::with_capacity(entries.len());
        for entry in &entries {
            if seen.insert(entry.credential.credential_id.as_slice().to_vec()) {
                creds.push(entry.credential.clone());
            }
        }
        let doc =
            passkey::export_cxf_for_account(&creds, &self.me.did, &self.me.did, self.clock.now())?;
        Ok(doc)
    }

    /// Why a passkey export of every vault may not hold every passkey: the
    /// vaults that cannot be read, and the items whose passkeys cannot.
    pub async fn passkeys_left_out(&self) -> Result<Vec<String>> {
        let mut left_out = Vec::new();
        for vref in self.list_vaults().await? {
            match self.open_vault(&vref).await {
                Err(why) => left_out.push(format!("{vref} could not be read: {why}")),
                Ok(view) => left_out.extend(
                    view.items()
                        .into_values()
                        .filter(|item| {
                            item.plaintext.has_passkey()
                                && passkey::item_passkeys(&item.plaintext).is_err()
                        })
                        .map(|item| {
                            format!(
                                "the passkeys of {:?} in {:?} could not be read",
                                item.plaintext.name, view.name
                            )
                        })
                        .chain(view.warnings.iter().map(|w| format!("{}: {w}", view.name))),
                ),
            }
        }
        Ok(left_out)
    }

    /// Exports passkey credentials from `vault` (or all readable vaults when
    /// `None`) as a FIDO Alliance CXF JSON document, syncing with the network
    /// after verifying [`ExportAuthorization`] for [`ExportFormat::FidoCxf`].
    pub async fn export_passkeys_cxf_authorized(
        &self,
        vault: Option<&VaultRef>,
        auth: &ExportAuthorization,
    ) -> Result<Zeroizing<String>> {
        self.export_passkeys_cxf_mode_authorized(vault, false, auth)
            .await
    }

    /// Exports passkey credentials as a FIDO Alliance CXF JSON document,
    /// reading from the local verified cache first when `cached` is `true`,
    /// after verifying [`ExportAuthorization`] for [`ExportFormat::FidoCxf`].
    pub async fn export_passkeys_cxf_mode_authorized(
        &self,
        vault: Option<&VaultRef>,
        cached: bool,
        auth: &ExportAuthorization,
    ) -> Result<Zeroizing<String>> {
        verify_export_authorization(auth, ExportFormat::FidoCxf, self.clock.now())?;
        self.export_passkeys_cxf_inner(vault, cached).await
    }

    /// The passkeys of every vault that can be read. Trashed items don't
    /// count: a passkey in the trash is not one Dern can sign in with.
    async fn stored_credentials(&self, cached: bool) -> Result<StoredCredentials> {
        let vaults = match resolve_passkey_target_vaults(&self.trust, None, cached).await? {
            Some(known) => known,
            None => self.list_vaults().await?,
        };
        let mut stored = StoredCredentials::new();
        for vref in &vaults {
            if let Ok(view) = self.read_vault_if(vref, cached).await {
                collect_stored(&mut stored, &view);
            }
        }
        Ok(stored)
    }

    /// For each of `creds`, whether Dern already has a passkey with its
    /// credential id in any vault it can read, and where. Reads the local
    /// verified cache first when `cached` is `true`.
    pub async fn find_stored_passkeys(
        &self,
        creds: &[&PasskeyCredential],
        cached: bool,
    ) -> Result<Vec<Option<StoredPasskey>>> {
        let stored = self.stored_credentials(cached).await?;
        Ok(creds
            .iter()
            .map(|cred| stored_match(&stored, cred))
            .collect())
    }

    /// Imports each passkey into the vault chosen for it, as a `#Passkey` item
    /// with a name nothing in that vault has, and says what became of each, in
    /// order. One that fails never stops the others.
    ///
    /// A passkey whose credential id is already in any vault is never written:
    /// Dern's copy can be newer, and anyone who knows a credential id could
    /// otherwise replace the stored key. So the same import can run again
    /// after a failure, and only adds what is missing. Fails as a whole only
    /// before anything is written.
    pub async fn import_passkeys(
        &self,
        placements: &[PasskeyPlacement],
    ) -> Result<Vec<PasskeyImportOutcome>> {
        let mut stored = self.stored_credentials(false).await?;
        let mut by_vault: Vec<(&VaultRef, Vec<usize>)> = Vec::new();
        for (index, placement) in placements.iter().enumerate() {
            match by_vault.iter_mut().find(|(v, _)| **v == placement.vault) {
                Some((_, indexes)) => indexes.push(index),
                None => by_vault.push((&placement.vault, vec![index])),
            }
        }
        let mut outcomes: Vec<Option<PasskeyImportOutcome>> = Vec::new();
        outcomes.resize_with(placements.len(), || None);
        for (vault, indexes) in by_vault {
            let view = match self.open_for_write(vault).await {
                Ok(view) => view,
                Err(e) => {
                    for index in indexes {
                        outcomes[index] = Some(PasskeyImportOutcome::NotSaved(e.to_string()));
                    }
                    continue;
                }
            };
            // The listing passes over a vault it can't read; this one it can.
            collect_stored(&mut stored, &view);
            let mut used_names = BTreeSet::new();
            let mut pending = Vec::new();
            for index in indexes {
                let cred = &placements[index].credential;
                if let Some(found) = stored_match(&stored, cred) {
                    outcomes[index] = Some(PasskeyImportOutcome::Stored(found));
                    continue;
                }
                let name = Self::unique_passkey_name(
                    &view,
                    &used_names,
                    &cred.default_item_name(),
                    &cred.credential_id_b64(),
                );
                used_names.insert(name.clone());
                // A second copy in the same transfer meets this one.
                stored.insert(
                    cred.credential_id.as_slice().to_vec(),
                    (view.name.clone(), name.clone(), cred.clone()),
                );
                pending.push((index, name));
            }
            if pending.is_empty() {
                continue;
            }
            let batch: Vec<BatchItem> = pending
                .iter()
                .map(|(index, name)| {
                    let source = placements[*index].credential.to_item_plaintext(Some(name));
                    let mut input = RichItemInput::new(source.name.clone(), source.kind.clone());
                    input.fields.clone_from(&source.fields);
                    input.urls.clone_from(&source.urls);
                    input.sections.clone_from(&source.sections);
                    BatchItem {
                        input,
                        source: Some(source),
                        attachments: Vec::new(),
                    }
                })
                .collect();
            let (results, mut stopped) = match self.import_items(vault, None, &batch).await {
                Ok(results) => (results, String::new()),
                Err(e) => (Vec::new(), e.to_string()),
            };
            let mut results = results.into_iter();
            for (index, item_name) in pending {
                let outcome = match results.next() {
                    Some(Ok(_)) => PasskeyImportOutcome::Saved { item_name },
                    Some(Err(e)) if concerns_one_entry(&e) => {
                        PasskeyImportOutcome::Refused(e.to_string())
                    }
                    Some(Err(e)) => {
                        stopped = e.to_string();
                        PasskeyImportOutcome::NotSaved(stopped.clone())
                    }
                    None => PasskeyImportOutcome::NotSaved(stopped.clone()),
                };
                if !matches!(outcome, PasskeyImportOutcome::Saved { .. }) {
                    // Another copy, for a later vault, may still be saved.
                    stored.remove(placements[index].credential.credential_id.as_slice());
                }
                outcomes[index] = Some(outcome);
            }
        }
        Ok(outcomes
            .into_iter()
            .map(|outcome| outcome.expect("every placement is in one vault's group"))
            .collect())
    }

    /// Imports passkey credentials from a FIDO Alliance CXF JSON document into
    /// `vault` as `#Passkey` items, returning the written item records.
    pub async fn import_passkeys_cxf(
        &self,
        vault: &VaultRef,
        cxf_json: &str,
    ) -> Result<Vec<ItemRecord>> {
        let creds = passkey::import_cxf(cxf_json)?;
        let view = self.open_for_write(vault).await?;
        let mut existing_by_cred: BTreeMap<Vec<u8>, (String, PasskeyCredential)> = BTreeMap::new();
        for item in view.items().into_values() {
            if item.plaintext.kind.as_str() == item::PASSKEY_ITEM_TYPE
                && let Ok(existing_cred) = PasskeyCredential::from_item_plaintext(&item.plaintext)
            {
                existing_by_cred.insert(
                    existing_cred.credential_id.as_slice().to_vec(),
                    (item.plaintext.name.clone(), existing_cred),
                );
            }
        }
        // Re-importing a credential updates its item, but only when it is the
        // same key for the same account: anyone who knows a credential ID
        // could otherwise replace the stored key and relying party. Refuse
        // before writing anything.
        for cred in &creds {
            if let Some((name, existing)) = existing_by_cred.get(cred.credential_id.as_slice())
                && !is_same_credential(existing, cred)
            {
                return Err(Error::Protocol(format!(
                    "imported passkey {} has the credential id of {name:?} but a different \
                     relying party, user or key",
                    cred.credential_id_b64()
                )));
            }
        }
        let mut used_names = BTreeSet::new();
        let mut records = Vec::with_capacity(creds.len());
        for cred in &creds {
            let item_name = if let Some((existing_name, _)) =
                existing_by_cred.get(cred.credential_id.as_slice())
            {
                existing_name.clone()
            } else {
                let desired = cred.default_item_name();
                let unique = Self::unique_passkey_name(
                    &view,
                    &used_names,
                    &desired,
                    &cred.credential_id_b64(),
                );
                used_names.insert(unique.clone());
                unique
            };
            let pt = cred.to_item_plaintext(Some(&item_name));
            let rec = self
                .put_rich_item(
                    vault,
                    RichItemInput {
                        name: pt.name.clone(),
                        kind: pt.kind.clone(),
                        fields: pt.fields.clone(),
                        notes: pt.notes.clone(),
                        tags: pt.tags.clone(),
                        favorite: pt.favorite,
                        archived: pt.archived,
                        urls: pt.urls.clone(),
                        sections: pt.sections.clone(),
                        attachments: pt.attachments.clone(),
                    },
                )
                .await?;
            records.push(rec);
        }
        Ok(records)
    }
}

/// Whether an imported credential is the stored one: same relying party,
/// user handle and key pair.
fn is_same_credential(existing: &PasskeyCredential, imported: &PasskeyCredential) -> bool {
    existing.rp_id == imported.rp_id
        && existing.user_handle == imported.user_handle
        && existing.public_key_cose == imported.public_key_cose
        && existing.private_key == imported.private_key
}
