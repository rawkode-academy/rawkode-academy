//! Dry-run import preview, duplicate detection, and conflict resolution.

use std::collections::{BTreeMap, BTreeSet};

use dern_core::item::{
    AttachmentRef, CustomField, CustomFieldKind, CustomSection, ItemPlaintext, PASSKEY_ITEM_TYPE,
    PASSKEY_SECTION_TITLE, PastPassword, UrlBinding,
};
use dern_core::passkey::{attach_passkey, item_passkeys};
use dern_core::view::VaultView;
use dern_session::fields::{FieldSpecification, SSO_LOGIN_KIND, is_secret_field};
use serde::{Deserialize, Serialize};
use url::Url;
use zeroize::{Zeroize, ZeroizeOnDrop};

use crate::error::Result;
use crate::model::{
    IMPORT_SOURCE_SECTION_TITLE, ImportBatch, ImportSource, ImportWarning, ImportedAttachment,
    ImportedItem, ImportedVault, WarningCode, import_source_ids, stored_passkey_ids,
};

/// Prominent security reminder displayed when importing from plaintext exports.
pub const PLAINTEXT_CLEANUP_REMINDER: &str = "Security reminder: your source export file is \
    unencrypted plaintext on disk. Once you verify these items inside Dern, securely delete the \
    exported file and empty your system Trash.";

/// Security reminder displayed when importing from encrypted archives.
pub const ENCRYPTED_CLEANUP_REMINDER: &str = "Reminder: verify your imported vaults in Dern before \
    retiring or archiving the source encrypted file.";

/// How an import conflict against an existing vault item should be handled.
///
/// An item that an earlier import from another password manager wrote is not a
/// conflict with the same item in a later export.
/// Unless the policy is [`Self::Skip`] or [`Self::Overwrite`], it is updated in
/// place if its source changed since, and otherwise left as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DuplicatePolicy {
    /// Keep the existing vault item untouched and skip importing the duplicate.
    Skip,
    /// Merge onto the existing item: incoming non-empty field values win (a
    /// replaced password moves to the password history), and URLs, tags, notes,
    /// custom sections and passkeys are combined.
    Merge,
    /// Keep both items by renaming the imported copy (`"<name> (imported)"`).
    #[default]
    CreateConflictCopy,
    /// Replace the existing item with the imported item. Only an item with
    /// exactly the same name (or one recorded as imported from the same source
    /// item) is replaced; other matches get a conflict copy instead.
    Overwrite,
}

/// Lightweight summary of an existing vault item used for dry-run duplicate checks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExistingItemSummary {
    /// Display name of the vault holding this item.
    pub vault_name: String,
    /// Stable Dern item identifier.
    pub item_id: String,
    /// Existing item name.
    pub name: String,
    /// Existing CUE type (for example `"#Login"`).
    pub kind: String,
    /// Username if present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    /// URLs bound to this item.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub urls: Vec<String>,
    /// Passkey credential IDs stored on this item.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub passkey_credential_ids: Vec<Vec<u8>>,
    /// Whether the existing item already holds a TOTP secret.
    #[serde(default)]
    pub has_totp: bool,
    /// Last modification timestamp in Unix seconds.
    #[serde(default)]
    pub updated_at: u64,
    /// Stable source identities recorded by earlier imports.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_ids: Vec<String>,
}

impl ExistingItemSummary {
    /// Extracts dry-run summaries for all active and archived items in a verified [`VaultView`].
    #[must_use]
    pub fn from_vault_view(view: &VaultView) -> Vec<Self> {
        let mut out = Vec::new();
        for item in view.items().into_values().chain(view.archived_items()) {
            let mut urls: Vec<String> = item.plaintext.urls.iter().map(|b| b.url.clone()).collect();
            if let Some(u) = item.plaintext.fields.get("url")
                && !urls.contains(u)
            {
                urls.push(u.clone());
            }
            let passkey_credential_ids = item_passkeys(&item.plaintext).map_or_default(|creds| {
                creds
                    .into_iter()
                    .map(|c| c.credential_id.as_slice().to_vec())
                    .collect()
            });
            out.push(Self {
                vault_name: view.name.clone(),
                item_id: item.record.item_id.clone(),
                name: item.plaintext.name.clone(),
                kind: item.plaintext.kind.as_str().to_owned(),
                username: item
                    .plaintext
                    .fields
                    .get("username")
                    .or_else(|| item.plaintext.fields.get("userName"))
                    .cloned(),
                urls,
                passkey_credential_ids,
                has_totp: item.plaintext.has_totp(),
                updated_at: item.plaintext.updated_at,
                source_ids: import_source_ids(&item.plaintext)
                    .map(ToOwned::to_owned)
                    .collect(),
            });
        }
        out
    }
}

/// Why an imported item matched an existing vault item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ConflictReason {
    /// Another item with the same name already exists in the target vault.
    SameName,
    /// A passkey with the exact same `credentialId` already exists in the target vault.
    SameCredentialId,
    /// Another `#Login` item shares the same URL host and username.
    SameUrlAndUsername,
}

/// A detected conflict between an imported item and an existing vault item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportConflict {
    /// Target vault name.
    pub vault_name: String,
    /// Zero-based index of the item within the planned vault.
    pub item_index: usize,
    /// Imported item display name.
    pub imported_name: String,
    /// Imported CUE type.
    pub imported_kind: String,
    /// Matching existing item ID.
    pub existing_item_id: String,
    /// Matching existing item name.
    pub existing_name: String,
    /// Reason the conflict was flagged.
    pub reason: ConflictReason,
    /// Recommended resolution policy.
    pub suggested_policy: DuplicatePolicy,
}

/// Per-vault summary shown in an [`ImportPreview`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlannedVault {
    /// Vault display name.
    pub name: String,
    /// Number of items that will be placed into this vault.
    pub item_count: usize,
    /// Number of file attachments queued for upload.
    pub attachment_count: usize,
    /// Number of passkeys queued for creation/attachment.
    pub passkey_count: usize,
    /// Item count grouped by CUE type (`"#Login" -> 12`).
    pub type_counts: BTreeMap<String, usize>,
    /// Core CUE type names (without `#`) required in `types.cue`.
    pub required_core_types: Vec<String>,
}

/// Dry-run preview of an [`ImportBatch`] prior to writing to any vault.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportPreview {
    /// Origin format.
    pub source: ImportSource,
    /// Planned target vaults and per-vault statistics.
    pub planned_vaults: Vec<PlannedVault>,
    /// Total item count across all vaults.
    pub total_items: usize,
    /// Total attachment count across all vaults.
    pub total_attachments: usize,
    /// Total plaintext attachment bytes across all vaults.
    pub total_attachment_bytes: u64,
    /// Total passkeys across all vaults.
    pub total_passkeys: usize,
    /// Item counts by Dern CUE type across all vaults.
    pub type_breakdown: BTreeMap<String, usize>,
    /// Potential duplicates/conflicts detected against existing vault items.
    pub conflicts: Vec<ImportConflict>,
    /// Items an earlier run of this import already wrote (matched by source identity).
    #[serde(default)]
    pub previously_imported: usize,
    /// Non-fatal warnings generated during parsing or preview checks.
    pub warnings: Vec<ImportWarning>,
    /// Security guidance (including plaintext file cleanup reminder when applicable).
    pub security_reminder: String,
}

/// Generates a dry-run [`ImportPreview`] comparing `batch` against `existing` vault items.
#[must_use]
pub fn build_preview(batch: &ImportBatch, existing: &[ExistingItemSummary]) -> ImportPreview {
    let mut planned_vaults = Vec::with_capacity(batch.vaults.len());
    let mut conflicts = Vec::new();
    let mut previously_imported = 0usize;
    let mut warnings = batch.warnings.clone();

    for vault in &batch.vaults {
        let mut type_counts: BTreeMap<String, usize> = BTreeMap::new();
        let mut core_types = BTreeSet::new();
        let mut att_count = 0usize;
        let mut pk_count = 0usize;
        let mut seen_names = BTreeSet::new();

        for (idx, item) in vault.items.iter().enumerate() {
            let kind = item.plaintext.kind.as_str().to_owned();
            *type_counts.entry(kind.clone()).or_insert(0) += 1;
            if let Some(def) = item.plaintext.kind.definition() {
                core_types.insert(def.to_owned());
            }
            att_count += item.attachments.len();
            pk_count += item.passkey_count();

            let name_key = item.plaintext.name.to_ascii_lowercase();
            if !seen_names.insert(name_key) {
                warnings.push(ImportWarning::new(
                    Some(&vault.name),
                    Some(&item.plaintext.name),
                    WarningCode::DuplicateInBatch,
                    format!(
                        "multiple items named {:?} appear in vault {:?}",
                        item.plaintext.name, vault.name
                    ),
                ));
            }

            if item.source_id().is_some_and(|sid| {
                existing.iter().any(|ex| {
                    ex.vault_name.eq_ignore_ascii_case(&item.vault_name)
                        && ex.source_ids.iter().any(|id| id == sid)
                })
            }) {
                previously_imported += 1;
            } else if let Some(conflict) = find_conflict_for_item(idx, item, existing) {
                conflicts.push(conflict);
            }
        }

        planned_vaults.push(PlannedVault {
            name: vault.name.clone(),
            item_count: vault.items.len(),
            attachment_count: att_count,
            passkey_count: pk_count,
            type_counts,
            required_core_types: core_types.into_iter().collect(),
        });
    }

    let security_reminder = if batch.source.is_plaintext_file() {
        PLAINTEXT_CLEANUP_REMINDER.to_owned()
    } else {
        ENCRYPTED_CLEANUP_REMINDER.to_owned()
    };

    ImportPreview {
        source: batch.source,
        planned_vaults,
        total_items: batch.total_items(),
        total_attachments: batch.total_attachments(),
        total_attachment_bytes: batch.total_attachment_bytes(),
        total_passkeys: batch.total_passkeys(),
        type_breakdown: batch.type_counts(),
        conflicts,
        previously_imported,
        warnings,
        security_reminder,
    }
}

fn find_conflict_for_item(
    idx: usize,
    item: &ImportedItem,
    existing: &[ExistingItemSummary],
) -> Option<ImportConflict> {
    let (pos, reason) = find_conflict_index(item, existing)?;
    let ex = &existing[pos];
    Some(ImportConflict {
        vault_name: item.vault_name.clone(),
        item_index: idx,
        imported_name: item.plaintext.name.clone(),
        imported_kind: item.plaintext.kind.as_str().to_owned(),
        existing_item_id: ex.item_id.clone(),
        existing_name: ex.name.clone(),
        reason,
        suggested_policy: match reason {
            ConflictReason::SameCredentialId => DuplicatePolicy::Skip,
            ConflictReason::SameName | ConflictReason::SameUrlAndUsername => {
                DuplicatePolicy::CreateConflictCopy
            }
        },
    })
}

/// Index into `existing` of the item `item` collides with, and why.
fn find_conflict_index(
    item: &ImportedItem,
    existing: &[ExistingItemSummary],
) -> Option<(usize, ConflictReason)> {
    let vault_matches =
        |ex: &ExistingItemSummary| ex.vault_name.eq_ignore_ascii_case(&item.vault_name);

    // 1. Check exact passkey credential ID collisions.
    for pk in &item.passkeys {
        if let Some(pos) = existing.iter().position(|ex| {
            vault_matches(ex)
                && ex
                    .passkey_credential_ids
                    .iter()
                    .any(|cid| cid.as_slice() == pk.credential_id.as_slice())
        }) {
            return Some((pos, ConflictReason::SameCredentialId));
        }
    }

    // 2. Check exact case-insensitive item name collision in the same vault.
    if let Some(pos) = existing
        .iter()
        .position(|ex| vault_matches(ex) && ex.name.eq_ignore_ascii_case(&item.plaintext.name))
    {
        return Some((pos, ConflictReason::SameName));
    }

    // 3. Check same host + same username on #Login items.
    if item.plaintext.kind.as_str() == "#Login"
        && let Some(imp_user) = item
            .plaintext
            .fields
            .get("username")
            .map(String::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        let imp_hosts = extract_hosts(&item.plaintext);
        if !imp_hosts.is_empty()
            && let Some(pos) = existing.iter().position(|ex| {
                vault_matches(ex)
                    && ex.kind == "#Login"
                    && ex
                        .username
                        .as_deref()
                        .is_some_and(|u| u.trim().eq_ignore_ascii_case(imp_user))
                    && ex
                        .urls
                        .iter()
                        .any(|u| extract_host_str(u).is_some_and(|h| imp_hosts.contains(&h)))
            })
        {
            return Some((pos, ConflictReason::SameUrlAndUsername));
        }
    }

    None
}

fn extract_hosts(pt: &ItemPlaintext) -> BTreeSet<String> {
    let mut hosts = BTreeSet::new();
    for b in &pt.urls {
        if let Some(h) = extract_host_str(&b.url) {
            hosts.insert(h);
        }
    }
    if let Some(u) = pt.fields.get("url")
        && let Some(h) = extract_host_str(u)
    {
        hosts.insert(h);
    }
    hosts
}

fn extract_host_str(raw: &str) -> Option<String> {
    Url::parse(raw)
        .ok()
        .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
}

/// Resolution outcome for one item after applying [`DuplicatePolicy`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolutionAction {
    /// Create a brand-new item.
    Create,
    /// Skip importing this item.
    Skip,
    /// Update an existing item with merged data.
    Merge,
    /// Import under a disambiguated copy name alongside the existing item.
    CreateConflictCopy,
    /// Replace the existing item in place.
    Overwrite,
    /// An earlier run of this import already wrote this item with the same
    /// content and attachments; nothing to write.
    Unchanged,
}

/// Result of resolving conflicts across an [`ImportBatch`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedBatch {
    /// Vaults containing items ready to write (with skipped items removed and
    /// merged/copy names applied). Each item's `attachments` holds only the
    /// files still to upload.
    pub vaults: Vec<ImportedVault>,
    /// Per-item action breakdown `(vault_name, item_name, action)`.
    pub actions: Vec<(String, String, ResolutionAction)>,
}

impl Zeroize for ResolvedBatch {
    fn zeroize(&mut self) {
        while let Some(mut v) = self.vaults.pop() {
            v.zeroize();
        }
        self.actions.clear();
    }
}

impl Drop for ResolvedBatch {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for ResolvedBatch {}

/// Per-vault resolution state.
struct VaultResolver<'a> {
    vault_name: &'a str,
    existing_items: &'a [(String, ItemPlaintext)],
    /// Whether items imported before are updated in place. A backup is not: it
    /// restores what it holds.
    updates_imported: bool,
    taken_names: BTreeSet<String>,
    /// Existing item index -> slot in `items` already writing onto it.
    claimed: BTreeMap<usize, usize>,
    items: Vec<ImportedItem>,
    actions: Vec<(String, String, ResolutionAction)>,
}

impl VaultResolver<'_> {
    fn record(&mut self, name: &str, action: ResolutionAction) {
        self.actions
            .push((self.vault_name.to_owned(), name.to_owned(), action));
    }

    fn create(&mut self, mut item: ImportedItem) {
        if !self
            .taken_names
            .insert(item.plaintext.name.to_ascii_lowercase())
        {
            item.plaintext.name = disambiguate_name(&item.plaintext.name, &mut self.taken_names);
        }
        self.record(&item.plaintext.name.clone(), ResolutionAction::Create);
        self.items.push(item);
    }

    fn conflict_copy(&mut self, mut item: ImportedItem) {
        item.plaintext.name = disambiguate_name(&item.plaintext.name, &mut self.taken_names);
        self.record(
            &item.plaintext.name.clone(),
            ResolutionAction::CreateConflictCopy,
        );
        self.items.push(item);
    }

    /// Applies `policy` to `item` colliding with existing item `target`.
    /// `may_replace` is `true` only for an exact name match or a recorded
    /// source identity match, the only cases where in-place replacement is safe.
    fn resolve_against(
        &mut self,
        item: ImportedItem,
        target: usize,
        policy: DuplicatePolicy,
        may_replace: bool,
    ) -> Result<()> {
        let existing = &self.existing_items[target].1;
        match policy {
            DuplicatePolicy::Skip => {
                self.record(&item.plaintext.name, ResolutionAction::Skip);
            }
            DuplicatePolicy::CreateConflictCopy => self.conflict_copy(item),
            DuplicatePolicy::Overwrite => {
                if !may_replace || self.claimed.contains_key(&target) {
                    // Never silently replace an unrelated item, and never let a
                    // second batch item replace what the first just wrote.
                    self.conflict_copy(item);
                    return Ok(());
                }
                let mut copy = item;
                copy.plaintext.name.clone_from(&existing.name);
                let (kept, upload) = split_attachments(&existing.attachments, &copy.attachments);
                copy.plaintext.attachments = kept;
                copy.attachments = upload;
                self.record(&copy.plaintext.name.clone(), ResolutionAction::Overwrite);
                self.claimed.insert(target, self.items.len());
                self.items.push(copy);
            }
            DuplicatePolicy::Merge => {
                let slot = self.claimed.get(&target).copied();
                let base = slot.map_or(existing, |i| &self.items[i].plaintext);
                if !mergeable(base, &item) {
                    self.conflict_copy(item);
                    return Ok(());
                }
                let merged_pt = merge_item_plaintexts(base, &item.plaintext, &item.passkeys)?;
                // Upload only files neither stored on the target nor already queued.
                let queued = slot.map_or(&[][..], |i| self.items[i].attachments.as_slice());
                let upload: Vec<ImportedAttachment> =
                    split_attachments(&base.attachments, &item.attachments)
                        .1
                        .into_iter()
                        .filter(|a| {
                            !queued.iter().any(|q| {
                                q.filename == a.filename && q.size_bytes() == a.size_bytes()
                            })
                        })
                        .collect();
                let name = existing.name.clone();
                if let Some(i) = slot {
                    let queued_item = &mut self.items[i];
                    queued_item.plaintext = merged_pt;
                    queued_item.attachments.extend(upload);
                    for pk in &item.passkeys {
                        if !queued_item
                            .passkeys
                            .iter()
                            .any(|p| p.credential_id == pk.credential_id)
                        {
                            queued_item.passkeys.push(pk.clone());
                        }
                    }
                } else {
                    if content_matches(existing, &merged_pt) && upload.is_empty() {
                        self.record(&name, ResolutionAction::Unchanged);
                        return Ok(());
                    }
                    let mut merged = item;
                    merged.plaintext = merged_pt;
                    merged.attachments = upload;
                    self.claimed.insert(target, self.items.len());
                    self.items.push(merged);
                }
                self.record(&name, ResolutionAction::Merge);
            }
        }
        Ok(())
    }

    /// Handles an item an earlier run recorded under the same source identity.
    /// Returns the item back when no such item exists.
    fn resolve_previously_imported(
        &mut self,
        item: ImportedItem,
        policy: DuplicatePolicy,
    ) -> Result<Option<ImportedItem>> {
        let Some(source) = item.source_id().map(ToOwned::to_owned) else {
            return Ok(Some(item));
        };
        let matches: Vec<usize> = self
            .existing_items
            .iter()
            .enumerate()
            .filter(|(_, (vn, pt))| {
                vn.eq_ignore_ascii_case(self.vault_name)
                    && import_source_ids(pt).any(|id| id == source)
            })
            .map(|(i, _)| i)
            .collect();
        let Some(&first) = matches.first() else {
            return Ok(Some(item));
        };
        let prepared = item.with_attached_passkeys()?;
        let unchanged = matches.iter().any(|&i| {
            let ex = &self.existing_items[i].1;
            !self.claimed.contains_key(&i)
                && content_matches(ex, &prepared)
                && split_attachments(&ex.attachments, &item.attachments)
                    .1
                    .is_empty()
        });
        if unchanged {
            self.record(&item.plaintext.name, ResolutionAction::Unchanged);
            return Ok(None);
        }
        let updates = matches!(
            policy,
            DuplicatePolicy::Merge | DuplicatePolicy::CreateConflictCopy
        );
        if updates && self.updates_imported {
            self.update_imported(item, &prepared, first)?;
        } else {
            self.resolve_against(item, first, policy, true)?;
        }
        Ok(None)
    }

    /// Updates existing item `target`, which an earlier run imported from the
    /// same source item. `prepared` is `item` with its passkeys attached.
    ///
    /// Every write in Dern stamps the item with the current time, so a source
    /// item that is not newer has not changed since it was imported: what
    /// differs was edited in Dern, and stays. Only a missing attachment is
    /// added then, and a login that needs no password gets its proper type.
    /// A source without times counts as changed.
    fn update_imported(
        &mut self,
        item: ImportedItem,
        prepared: &ItemPlaintext,
        target: usize,
    ) -> Result<()> {
        if self.claimed.contains_key(&target) {
            return self.resolve_against(item, target, DuplicatePolicy::Merge, true);
        }
        let existing = &self.existing_items[target].1;
        if item.plaintext.deleted_at.is_some() {
            // In the source's trash since, but still in use here.
            self.record(&existing.name.clone(), ResolutionAction::Unchanged);
            return Ok(());
        }
        let changed =
            item.plaintext.updated_at == 0 || item.plaintext.updated_at > existing.updated_at;
        let is_passkey = |pt: &ItemPlaintext| pt.kind.as_str() == PASSKEY_ITEM_TYPE;
        let retype = existing.kind != prepared.kind
            && !is_passkey(existing)
            && !is_passkey(prepared)
            && (changed || was_passwordless_login(existing, prepared));
        let mut updated = item;
        let plaintext = if retype {
            retyped(existing, prepared, changed)
        } else if !changed {
            updated.passkeys.clear();
            existing.clone()
        } else if mergeable(existing, &updated) {
            let mut merged = merge_item_plaintexts(
                &without_replaced_values(existing, prepared),
                &updated.plaintext,
                &updated.passkeys,
            )?;
            merged.archived = updated.plaintext.archived;
            merged
        } else {
            self.conflict_copy(updated);
            return Ok(());
        };
        updated.attachments = split_attachments(&existing.attachments, &updated.attachments).1;
        let name = existing.name.clone();
        if content_matches(existing, &plaintext) && updated.attachments.is_empty() {
            self.record(&name, ResolutionAction::Unchanged);
            return Ok(());
        }
        updated.plaintext = plaintext;
        self.claimed.insert(target, self.items.len());
        self.items.push(updated);
        self.record(&name, ResolutionAction::Merge);
        Ok(())
    }
}

/// Whether `existing` is what an importer that did not know `#SsoLogin` made
/// of `incoming`: a login without a password, or a note.
fn was_passwordless_login(existing: &ItemPlaintext, incoming: &ItemPlaintext) -> bool {
    incoming.kind.as_str() == SSO_LOGIN_KIND
        && match existing.kind.as_str() {
            "#Login" => existing.fields.get("password").is_none_or(String::is_empty),
            "#Note" => true,
            _ => false,
        }
}

/// `existing` without the notes and custom fields that `incoming` has a newer
/// value for, so that a merge replaces them instead of keeping both.
fn without_replaced_values(existing: &ItemPlaintext, incoming: &ItemPlaintext) -> ItemPlaintext {
    let mut base = existing.clone();
    if incoming.notes.is_some() {
        base.notes = None;
    }
    for section in base
        .sections
        .iter_mut()
        .filter(|s| s.title != PASSKEY_SECTION_TITLE && s.title != IMPORT_SOURCE_SECTION_TITLE)
    {
        if let Some(newer) = incoming.sections.iter().find(|s| s.title == section.title) {
            section
                .fields
                .retain(|f| !newer.fields.iter().any(|n| n.label == f.label));
        }
    }
    base
}

/// `incoming` in place of `existing`, which has another type, with everything
/// that only `existing` has kept. `prefer_incoming` decides whose notes and
/// custom field values win.
fn retyped(
    existing: &ItemPlaintext,
    incoming: &ItemPlaintext,
    prefer_incoming: bool,
) -> ItemPlaintext {
    let mut out = incoming.clone();
    out.name.clone_from(&existing.name);
    out.created_at = existing.created_at;
    out.favorite |= existing.favorite;
    out.attachments.clone_from(&existing.attachments);
    if !prefer_incoming {
        out.archived = existing.archived;
        out.deleted_at = existing.deleted_at;
    }
    if existing.notes.is_some() && (!prefer_incoming || out.notes.is_none()) {
        out.notes.clone_from(&existing.notes);
    }
    for tag in &existing.tags {
        if !out.tags.contains(tag) {
            out.tags.push(tag.clone());
        }
    }
    for binding in &existing.urls {
        if !out.urls.iter().any(|b| b.url == binding.url) {
            out.urls.push(binding.clone());
        }
    }
    for past in &existing.past_passwords {
        if !out.past_passwords.iter().any(|p| p.value == past.value) {
            out.past_passwords.push(past.clone());
        }
    }

    // The raw provider an earlier importer kept is now a field.
    let provider = out
        .fields
        .get("provider")
        .filter(|_| out.kind.as_str() == SSO_LOGIN_KIND)
        .map(|p| p.to_ascii_lowercase());
    let superseded = |f: &CustomField| {
        f.label.eq_ignore_ascii_case("sign in with")
            && provider
                .as_ref()
                .is_some_and(|p| f.value.to_ascii_lowercase().contains(p))
    };
    for section in &existing.sections {
        if section.title == PASSKEY_SECTION_TITLE || section.title == IMPORT_SOURCE_SECTION_TITLE {
            if !out.sections.contains(section) {
                out.sections.push(section.clone());
            }
            continue;
        }
        for field in &section.fields {
            if !superseded(field) && out.fields.get(&field.label) != Some(&field.value) {
                keep_field(&mut out, &section.title, field, prefer_incoming);
            }
        }
    }

    // Typed values the new type has no place for.
    for (key, value) in &existing.fields {
        let kept = value.is_empty()
            || out.fields.values().any(|v| v == value)
            || out.notes.as_ref() == Some(value)
            || (key == "text" && *value == existing.name)
            || out
                .sections
                .iter()
                .flat_map(|s| &s.fields)
                .any(|f| f.value == *value);
        if !kept {
            let kind = existing.kind.as_str();
            let secret = is_secret_field(kind, key, FieldSpecification::Unknown);
            let field = CustomField {
                label: key.clone(),
                value: value.clone(),
                kind: if secret {
                    CustomFieldKind::Concealed
                } else {
                    CustomFieldKind::Text
                },
            };
            let title = format!("{} Details", kind.trim_start_matches('#'));
            keep_field(&mut out, &title, &field, false);
        }
    }
    out
}

/// Adds `field` to the section `title` of `out`. If the section has a field
/// with its label, that one stays if `keep_current`, else `field` replaces it.
fn keep_field(out: &mut ItemPlaintext, title: &str, field: &CustomField, keep_current: bool) {
    let Some(section) = out.sections.iter_mut().find(|s| s.title == title) else {
        out.sections.push(CustomSection {
            title: title.to_owned(),
            fields: vec![field.clone()],
        });
        return;
    };
    match section.fields.iter_mut().find(|f| f.label == field.label) {
        Some(_) if keep_current => {}
        Some(current) => *current = field.clone(),
        None => section.fields.push(field.clone()),
    }
}

/// Whether `incoming` may be merged onto `base`: same type, and for standalone
/// passkeys the same credential (a merge would otherwise replace a passkey).
fn mergeable(base: &ItemPlaintext, incoming: &ImportedItem) -> bool {
    if base.kind != incoming.plaintext.kind {
        return false;
    }
    if base.kind.as_str() == PASSKEY_ITEM_TYPE {
        let ours = stored_passkey_ids(base);
        let theirs = stored_passkey_ids(&incoming.plaintext);
        return ours.is_empty() || theirs.is_empty() || ours == theirs;
    }
    true
}

/// Splits `incoming` attachments into references already stored on the target
/// (same filename and size, kept as-is) and files still to upload.
fn split_attachments(
    stored: &[AttachmentRef],
    incoming: &[ImportedAttachment],
) -> (Vec<AttachmentRef>, Vec<ImportedAttachment>) {
    let mut kept = Vec::new();
    let mut upload = Vec::new();
    for att in incoming {
        match stored
            .iter()
            .find(|r| r.filename == att.filename && r.size_bytes == att.size_bytes())
        {
            Some(r) if !kept.contains(r) => kept.push(r.clone()),
            Some(_) => {}
            None => upload.push(att.clone()),
        }
    }
    (kept, upload)
}

/// Whether writing `candidate` over `existing` would change nothing a user can see.
fn content_matches(existing: &ItemPlaintext, candidate: &ItemPlaintext) -> bool {
    existing.kind == candidate.kind
        && existing.fields == candidate.fields
        && existing.notes == candidate.notes
        && existing.tags == candidate.tags
        && existing.favorite == candidate.favorite
        && existing.archived == candidate.archived
        && existing.urls == candidate.urls
        && existing.sections == candidate.sections
        && existing.deleted_at.is_some() == candidate.deleted_at.is_some()
        && candidate
            .past_passwords
            .iter()
            .all(|p| existing.past_passwords.iter().any(|e| e.value == p.value))
}

/// Resolves conflicts in `batch` against `existing_items` (`(vault_name, ItemPlaintext)`),
/// returning a new batch with `Skip`, `Merge`, `CreateConflictCopy`, or `Overwrite` applied.
///
/// Items carrying a source identity (see [`crate::model::IMPORT_SOURCE_SECTION_TITLE`])
/// that an earlier run already wrote unchanged resolve to
/// [`ResolutionAction::Unchanged`], so re-running an interrupted import converges.
/// Several batch items matching one existing item are merged cumulatively
/// (`Merge`) or become conflict copies (`Overwrite`), never last-write-wins.
pub fn resolve_import_batch(
    batch: &ImportBatch,
    existing_items: &[(String, ItemPlaintext)],
    default_policy: DuplicatePolicy,
    per_item_overrides: &BTreeMap<(String, String), DuplicatePolicy>,
) -> Result<ResolvedBatch> {
    let summaries = summarize_existing_items(existing_items);

    let mut resolved_vaults = Vec::with_capacity(batch.vaults.len());
    let mut actions = Vec::new();

    for vault in &batch.vaults {
        let mut resolver = VaultResolver {
            vault_name: &vault.name,
            existing_items,
            updates_imported: batch.source.is_password_manager(),
            taken_names: existing_items
                .iter()
                .filter(|(vn, _)| vn.eq_ignore_ascii_case(&vault.name))
                .map(|(_, pt)| pt.name.to_ascii_lowercase())
                .collect(),
            claimed: BTreeMap::new(),
            items: Vec::new(),
            actions: Vec::new(),
        };

        for item in vault.items.iter().flat_map(|i| i.clone().split_passkeys()) {
            let policy = per_item_overrides
                .get(&(vault.name.clone(), item.plaintext.name.clone()))
                .copied()
                .unwrap_or(default_policy);
            let Some(item) = resolver.resolve_previously_imported(item, policy)? else {
                continue;
            };
            match find_conflict_index(&item, &summaries) {
                None => resolver.create(item),
                Some((target, reason)) => {
                    let exact_name = reason == ConflictReason::SameName
                        && existing_items[target].1.name == item.plaintext.name;
                    resolver.resolve_against(item, target, policy, exact_name)?;
                }
            }
        }

        actions.append(&mut resolver.actions);
        let items = std::mem::take(&mut resolver.items);
        if !items.is_empty() {
            resolved_vaults.push(ImportedVault {
                name: vault.name.clone(),
                description: vault.description.clone(),
                config: vault.config.clone(),
                items,
            });
        }
    }

    Ok(ResolvedBatch {
        vaults: resolved_vaults,
        actions,
    })
}

fn summarize_existing_items(
    existing_items: &[(String, ItemPlaintext)],
) -> Vec<ExistingItemSummary> {
    existing_items
        .iter()
        .enumerate()
        .map(|(i, (v, pt))| {
            let mut urls: Vec<String> = pt.urls.iter().map(|b| b.url.clone()).collect();
            if let Some(u) = pt.fields.get("url")
                && !urls.contains(u)
            {
                urls.push(u.clone());
            }
            let passkey_credential_ids = item_passkeys(pt).map_or_default(|c| {
                c.into_iter()
                    .map(|p| p.credential_id.as_slice().to_vec())
                    .collect()
            });
            ExistingItemSummary {
                vault_name: v.clone(),
                item_id: format!("existing-{i}"),
                name: pt.name.clone(),
                kind: pt.kind.as_str().to_owned(),
                username: pt
                    .fields
                    .get("username")
                    .or_else(|| pt.fields.get("userName"))
                    .cloned(),
                urls,
                passkey_credential_ids,
                has_totp: pt.has_totp(),
                updated_at: pt.updated_at,
                source_ids: import_source_ids(pt).map(ToOwned::to_owned).collect(),
            }
        })
        .collect()
}

fn disambiguate_name(base: &str, taken_lower: &mut BTreeSet<String>) -> String {
    let first = format!("{base} (imported)");
    if taken_lower.insert(first.to_ascii_lowercase()) {
        return first;
    }
    for n in 2u32.. {
        let cand = format!("{base} (imported {n})");
        if taken_lower.insert(cand.to_ascii_lowercase()) {
            return cand;
        }
    }
    unreachable!("infinite range")
}

/// Merges `incoming` onto `existing`.
///
/// Incoming non-empty field values win, so a newer export replaces stale
/// values; a replaced password is kept in the password history. URLs, tags,
/// notes, custom sections and passkeys are combined without duplicates.
pub fn merge_item_plaintexts(
    existing: &ItemPlaintext,
    incoming: &ItemPlaintext,
    incoming_passkeys: &[dern_core::passkey::PasskeyCredential],
) -> Result<ItemPlaintext> {
    let mut merged = existing.clone();
    merged.favorite = existing.favorite || incoming.favorite;
    for past in &incoming.past_passwords {
        if !merged.past_passwords.iter().any(|p| p.value == past.value) {
            merged.past_passwords.push(past.clone());
        }
    }

    for tag in &incoming.tags {
        if !merged.tags.iter().any(|t| t == tag) {
            merged.tags.push(tag.clone());
        }
    }
    for binding in &incoming.urls {
        if !merged
            .urls
            .iter()
            .any(|b: &UrlBinding| b.url == binding.url)
        {
            merged.urls.push(binding.clone());
        }
    }
    for (k, v) in &incoming.fields {
        if v.is_empty() {
            continue;
        }
        if let Some(cur) = merged.fields.get(k) {
            if cur == v {
                continue;
            }
            if k == "password"
                && !cur.is_empty()
                && !merged.past_passwords.iter().any(|p| p.value == *cur)
            {
                let retired = PastPassword {
                    time: existing.updated_at,
                    value: cur.clone(),
                };
                merged.past_passwords.push(retired);
            }
        }
        merged.fields.insert(k.clone(), v.clone());
    }
    match (&existing.notes, &incoming.notes) {
        (None, Some(n)) => merged.notes = Some(n.clone()),
        (Some(cur), Some(inc)) if !inc.trim().is_empty() && !cur.contains(inc.trim()) => {
            merged.notes = Some(format!("{cur}\n\n{inc}"));
        }
        _ => {}
    }
    for sec in &incoming.sections {
        // Passkey sections are merged credential by credential below.
        if sec.title == PASSKEY_SECTION_TITLE {
            continue;
        }
        if let Some(ex_sec) = merged.sections.iter_mut().find(|s| s.title == sec.title) {
            for f in &sec.fields {
                if !ex_sec
                    .fields
                    .iter()
                    .any(|ef| ef.label == f.label && ef.value == f.value)
                {
                    ex_sec.fields.push(f.clone());
                }
            }
        } else {
            merged.sections.push(sec.clone());
        }
    }
    if merged.kind.as_str() != PASSKEY_ITEM_TYPE {
        let mut present = stored_passkey_ids(&merged);
        let mut credentials = incoming_passkeys.to_vec();
        if incoming.kind.as_str() != PASSKEY_ITEM_TYPE {
            credentials.extend(item_passkeys(incoming).unwrap_or_default());
        }
        for pk in &credentials {
            if present.insert(pk.credential_id_b64()) {
                attach_passkey(&mut merged, pk)?;
            }
        }
    }
    Ok(merged)
}
