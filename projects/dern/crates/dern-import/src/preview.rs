//! Dry-run import preview, duplicate detection, and conflict resolution.

use std::collections::{BTreeMap, BTreeSet};

use dern_core::item::{ItemPlaintext, PASSKEY_ITEM_TYPE, UrlBinding};
use dern_core::passkey::{attach_passkey, item_passkeys};
use dern_core::view::VaultView;
use serde::{Deserialize, Serialize};
use url::Url;
use zeroize::{Zeroize, ZeroizeOnDrop};

use crate::error::Result;
use crate::model::{
    ImportBatch, ImportSource, ImportWarning, ImportedItem, ImportedVault, WarningCode,
};

/// Prominent security reminder displayed when importing from plaintext exports.
pub const PLAINTEXT_CLEANUP_REMINDER: &str = "Security reminder: your source export file is \
    unencrypted plaintext on disk. Once you verify these items inside Dern, securely delete the \
    exported file and empty your system Trash.";

/// Security reminder displayed when importing from encrypted archives.
pub const ENCRYPTED_CLEANUP_REMINDER: &str = "Reminder: verify your imported vaults in Dern before \
    retiring or archiving the source encrypted file.";

/// How an import conflict against an existing vault item should be handled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DuplicatePolicy {
    /// Keep the existing vault item untouched and skip importing the duplicate.
    Skip,
    /// Merge non-conflicting URLs, tags, TOTP, custom sections, passkeys, and empty fields.
    Merge,
    /// Keep both items by renaming the imported copy (`"<name> (imported)"`).
    #[default]
    CreateConflictCopy,
    /// Replace the existing item with the imported item.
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
            let passkey_credential_ids = item_passkeys(&item.plaintext)
                .map(|creds| {
                    creds
                        .into_iter()
                        .map(|c| c.credential_id.as_slice().to_vec())
                        .collect()
                })
                .unwrap_or_default();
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
            pk_count +=
                if item.plaintext.kind.as_str() == PASSKEY_ITEM_TYPE && item.passkeys.is_empty() {
                    1
                } else {
                    item.passkeys.len()
                };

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

            if let Some(conflict) = find_conflict_for_item(idx, item, existing) {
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
        warnings,
        security_reminder,
    }
}

fn find_conflict_for_item(
    idx: usize,
    item: &ImportedItem,
    existing: &[ExistingItemSummary],
) -> Option<ImportConflict> {
    let vault_matches =
        |ex: &ExistingItemSummary| ex.vault_name.eq_ignore_ascii_case(&item.vault_name);

    // 1. Check exact passkey credential ID collisions.
    for pk in &item.passkeys {
        if let Some(ex) = existing.iter().find(|ex| {
            vault_matches(ex)
                && ex
                    .passkey_credential_ids
                    .iter()
                    .any(|cid| cid.as_slice() == pk.credential_id.as_slice())
        }) {
            return Some(ImportConflict {
                vault_name: item.vault_name.clone(),
                item_index: idx,
                imported_name: item.plaintext.name.clone(),
                imported_kind: item.plaintext.kind.as_str().to_owned(),
                existing_item_id: ex.item_id.clone(),
                existing_name: ex.name.clone(),
                reason: ConflictReason::SameCredentialId,
                suggested_policy: DuplicatePolicy::Skip,
            });
        }
    }

    // 2. Check exact case-insensitive item name collision in the same vault.
    if let Some(ex) = existing
        .iter()
        .find(|ex| vault_matches(ex) && ex.name.eq_ignore_ascii_case(&item.plaintext.name))
    {
        let suggested = if ex.kind == item.plaintext.kind.as_str() && ex.kind == "#Login" {
            DuplicatePolicy::Merge
        } else {
            DuplicatePolicy::CreateConflictCopy
        };
        return Some(ImportConflict {
            vault_name: item.vault_name.clone(),
            item_index: idx,
            imported_name: item.plaintext.name.clone(),
            imported_kind: item.plaintext.kind.as_str().to_owned(),
            existing_item_id: ex.item_id.clone(),
            existing_name: ex.name.clone(),
            reason: ConflictReason::SameName,
            suggested_policy: suggested,
        });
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
            && let Some(ex) = existing.iter().find(|ex| {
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
            return Some(ImportConflict {
                vault_name: item.vault_name.clone(),
                item_index: idx,
                imported_name: item.plaintext.name.clone(),
                imported_kind: item.plaintext.kind.as_str().to_owned(),
                existing_item_id: ex.item_id.clone(),
                existing_name: ex.name.clone(),
                reason: ConflictReason::SameUrlAndUsername,
                suggested_policy: DuplicatePolicy::Merge,
            });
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
    /// Update an existing item with non-destructive merged data.
    Merge,
    /// Import under a disambiguated copy name alongside the existing item.
    CreateConflictCopy,
    /// Replace the existing item in place.
    Overwrite,
}

/// Result of resolving conflicts across an [`ImportBatch`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedBatch {
    /// Vaults containing items ready to write (with skipped items removed and merged/copy names applied).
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

/// Resolves conflicts in `batch` against `existing_items` (`(vault_name, ItemPlaintext)`),
/// returning a new batch with `Skip`, `Merge`, `CreateConflictCopy`, or `Overwrite` applied.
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
        let mut taken_names: BTreeSet<String> = existing_items
            .iter()
            .filter(|(vn, _)| vn.eq_ignore_ascii_case(&vault.name))
            .map(|(_, pt)| pt.name.to_ascii_lowercase())
            .collect();

        let mut next_vault = ImportedVault {
            name: vault.name.clone(),
            description: vault.description.clone(),
            config: vault.config.clone(),
            items: Vec::new(),
        };

        for (idx, item) in vault.items.iter().enumerate() {
            let conflict = find_conflict_for_item(idx, item, &summaries);
            let Some(conflict) = conflict else {
                let mut copy = item.clone();
                if !taken_names.insert(copy.plaintext.name.to_ascii_lowercase()) {
                    copy.plaintext.name = disambiguate_name(&copy.plaintext.name, &mut taken_names);
                }
                actions.push((
                    vault.name.clone(),
                    copy.plaintext.name.clone(),
                    ResolutionAction::Create,
                ));
                next_vault.items.push(copy);
                continue;
            };

            let policy = per_item_overrides
                .get(&(vault.name.clone(), item.plaintext.name.clone()))
                .copied()
                .unwrap_or(default_policy);

            match policy {
                DuplicatePolicy::Skip => {
                    actions.push((
                        vault.name.clone(),
                        item.plaintext.name.clone(),
                        ResolutionAction::Skip,
                    ));
                }
                DuplicatePolicy::Overwrite => {
                    let mut copy = item.clone();
                    copy.plaintext.name.clone_from(&conflict.existing_name);
                    actions.push((
                        vault.name.clone(),
                        copy.plaintext.name.clone(),
                        ResolutionAction::Overwrite,
                    ));
                    next_vault.items.push(copy);
                }
                DuplicatePolicy::CreateConflictCopy => {
                    let mut copy = item.clone();
                    copy.plaintext.name = disambiguate_name(&item.plaintext.name, &mut taken_names);
                    actions.push((
                        vault.name.clone(),
                        copy.plaintext.name.clone(),
                        ResolutionAction::CreateConflictCopy,
                    ));
                    next_vault.items.push(copy);
                }
                DuplicatePolicy::Merge => {
                    let existing_pt = existing_items
                        .iter()
                        .find(|(vn, pt)| {
                            vn.eq_ignore_ascii_case(&vault.name)
                                && pt.name == conflict.existing_name
                        })
                        .map(|(_, pt)| pt);
                    let mut merged = item.clone();
                    if let Some(ex) = existing_pt {
                        merged.plaintext =
                            merge_item_plaintexts(ex, &item.plaintext, &item.passkeys)?;
                    }
                    actions.push((
                        vault.name.clone(),
                        merged.plaintext.name.clone(),
                        ResolutionAction::Merge,
                    ));
                    next_vault.items.push(merged);
                }
            }
        }

        if !next_vault.items.is_empty() {
            resolved_vaults.push(next_vault);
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
            let passkey_credential_ids = item_passkeys(pt)
                .map(|c| {
                    c.into_iter()
                        .map(|p| p.credential_id.as_slice().to_vec())
                        .collect()
                })
                .unwrap_or_default();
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

/// Non-destructively merges `incoming` onto `existing`, keeping existing secrets intact
/// while filling missing fields, URLs, tags, TOTP, custom sections, and passkeys.
pub fn merge_item_plaintexts(
    existing: &ItemPlaintext,
    incoming: &ItemPlaintext,
    incoming_passkeys: &[dern_core::passkey::PasskeyCredential],
) -> Result<ItemPlaintext> {
    let mut merged = existing.clone();
    merged.favorite = existing.favorite || incoming.favorite;
    for past in &incoming.past_passwords {
        if !merged.past_passwords.contains(past) {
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
        if !v.is_empty() && merged.fields.get(k).is_none_or(|cur| cur.trim().is_empty()) {
            merged.fields.insert(k.clone(), v.clone());
        }
    }
    match (&existing.notes, &incoming.notes) {
        (None, Some(n)) => merged.notes = Some(n.clone()),
        (Some(cur), Some(inc)) if !inc.trim().is_empty() && !cur.contains(inc.trim()) => {
            merged.notes = Some(format!("{cur}\n\n{inc}"));
        }
        _ => {}
    }
    for sec in &incoming.sections {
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
        let existing_cids: Vec<Vec<u8>> = item_passkeys(&merged)
            .map(|pks| {
                pks.into_iter()
                    .map(|p| p.credential_id.as_slice().to_vec())
                    .collect()
            })
            .unwrap_or_default();
        for pk in incoming_passkeys {
            if !existing_cids
                .iter()
                .any(|cid| cid.as_slice() == pk.credential_id.as_slice())
            {
                attach_passkey(&mut merged, pk)?;
            }
        }
    }
    Ok(merged)
}
