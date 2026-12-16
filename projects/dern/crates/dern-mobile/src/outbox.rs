//! Offline write outbox and concurrent-edit conflict resolution.

use std::collections::BTreeMap;

use dern_core::encoding::hex;
use dern_core::engine::{ItemConflict, RichItemInput as CoreRichItemInput};
use dern_core::item::ItemPlaintext;
use dern_core::ports::{OfflineWriteOp, PendingWrite};
use dern_core::vault::VaultRef;
use dern_core::view::ViewItem;
use zeroize::Zeroizing;

use crate::items::{EditedItem, restore_stored_passkey_keys, to_core_rich};
use crate::{DernClient, DernError, ItemField, Result, RichItemInput};

/// Summary of one queued offline mutation in the encrypted outbox.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PendingWriteSummary {
    /// Outbox write identifier.
    pub id: String,
    /// Target vault `at:space/...` reference.
    pub vault: String,
    /// Vault display name.
    pub vault_name: String,
    /// Target item identifier.
    pub item_id: String,
    /// Best-effort display name of the item.
    pub item_name: String,
    /// Operation: `upsert`, `trash`, `restore`, `delete`, or `purge`.
    pub op_kind: String,
    /// Item version observed locally when queued (`None` for a new item).
    pub base_version: Option<u64>,
    /// Unix timestamp in seconds when queued.
    pub created_at: u64,
    /// Optimistic-concurrency conflict reason if flush collided.
    pub conflict: Option<String>,
}

/// One outbox conflict returned when flushing queued mutations.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct OutboxConflictEntry {
    /// Outbox write identifier.
    pub write_id: String,
    /// Target vault reference.
    pub vault: String,
    /// Target item identifier.
    pub item_id: String,
    /// Item display name.
    pub item_name: String,
    /// Human-readable conflict description.
    pub reason: String,
}

/// Summary returned by [`DernClient::flush_outbox`].
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct OutboxFlushSummary {
    /// Number of queued writes flushed cleanly.
    pub synced_count: u32,
    /// Number of writes that hit optimistic-concurrency conflicts.
    pub conflict_count: u32,
    /// Number of writes deferred because the PDS could not be reached.
    pub deferred_count: u32,
    /// Details of conflicting writes retained in the outbox.
    pub conflicts: Vec<OutboxConflictEntry>,
    /// Reasons for deferred writes.
    pub deferred_reasons: Vec<String>,
}

/// One competing concurrent branch of an item in a vault.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ConflictBranch {
    /// Hex-encoded SHA-256 record digest identifying this branch.
    pub digest_hex: String,
    /// Record version.
    pub version: u64,
    /// Author DID.
    pub author_did: String,
    /// Author device ID.
    pub author_device: String,
    /// Last modification timestamp in Unix seconds.
    pub updated_at: u64,
    /// Item name on this branch.
    pub name: String,
    /// Fields on this branch.
    pub fields: Vec<ItemField>,
    /// Notes on this branch.
    pub notes: Option<String>,
    /// Whether this branch is currently selected as the deterministic winner.
    pub is_winner: bool,
}

/// An item in a vault that has competing concurrent versions at the same height.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct VaultConflictEntry {
    /// Vault `at:space/...` reference.
    pub vault: String,
    /// Conflicting item identifier.
    pub item_id: String,
    /// Winning item display name.
    pub item_name: String,
    /// Winner followed by competing branches.
    pub branches: Vec<ConflictBranch>,
}

#[uniffi::export(async_runtime = "tokio")]
impl DernClient {
    /// Queues an item mutation in the encrypted offline outbox for `vault`.
    pub async fn queue_offline_write(
        &self,
        vault: String,
        item_id: Option<String>,
        op_kind: String,
        item: Option<RichItemInput>,
    ) -> Result<PendingWriteSummary> {
        let engine = self.engine().await?;
        let vref = VaultRef::parse(&vault)?;
        if op_kind == "save" {
            let _save = self.draft_saves.lock().await;
            // New drafts never wait for network I/O. Only an edit to an
            // already publishing draft must wait for its acknowledgement.
            let publication = self.publishing.try_lock().ok();
            let mut input = to_core_rich(item.ok_or_else(|| DernError::new("missing item"))?)?;
            // stage_item replaces the item this id names, or else the item
            // with this name; restore the passkey keys from that one.
            let name = input.name.clone();
            let edited = item_id
                .as_deref()
                .map_or(EditedItem::Name(&name), EditedItem::Id);
            restore_stored_passkey_keys(&engine, &vref, edited, &mut input).await;
            let entry = engine
                .stage_item(
                    &vref,
                    input,
                    item_id.as_deref(),
                    false,
                    publication.is_some(),
                )
                .await?;
            return Ok(summarize_write(&entry, vault, None));
        }
        let op = match op_kind.trim().to_ascii_lowercase().as_str() {
            "upsert" => {
                let rich = item.ok_or_else(|| {
                    DernError::new("upsert offline write requires an item payload")
                })?;
                let mut core = to_core_rich(rich)?;
                // An upsert with an id replaces that item in place; without
                // one it creates a new item, which has no stored keys.
                if let Some(ref existing_id) = item_id {
                    restore_stored_passkey_keys(
                        &engine,
                        &vref,
                        EditedItem::Id(existing_id),
                        &mut core,
                    )
                    .await;
                }
                let mut pt = ItemPlaintext::new(core.name, core.kind);
                pt.fields = core.fields;
                pt.notes = core.notes;
                pt.tags = core.tags;
                pt.favorite = core.favorite;
                pt.archived = core.archived;
                pt.urls = core.urls;
                pt.sections = core.sections;
                if let Some(ref existing_id) = item_id
                    && let Ok(Some(cached)) = engine.open_cached(&vref).await
                    && let Some(existing) = cached.latest.get(existing_id)
                {
                    pt.attachments = existing.plaintext.attachments.clone();
                }
                OfflineWriteOp::Upsert(pt)
            }
            "trash" => OfflineWriteOp::Trash,
            "restore" => OfflineWriteOp::Restore,
            "delete" => OfflineWriteOp::Delete,
            "purge" => OfflineWriteOp::Purge,
            other => {
                return Err(DernError::new(format!(
                    "unknown offline write op {other:?}"
                )));
            }
        };
        let entry = engine
            .queue_offline_write(&vref, item_id.as_deref(), op)
            .await?;
        let vault_name = engine
            .open_cached(&vref)
            .await
            .ok()
            .flatten()
            .map_or_else(|| vref.to_string(), |v| v.name);
        Ok(summarize_write(&entry, vault_name, None))
    }

    /// Lists unsynced offline mutations in the encrypted outbox.
    pub async fn pending_writes(&self, vault: Option<String>) -> Result<Vec<PendingWriteSummary>> {
        let engine = self.engine().await?;
        let filter = vault.as_deref().map(VaultRef::parse).transpose()?;
        let writes = engine.pending_writes(filter.as_ref()).await?;
        let mut views = BTreeMap::new();
        for w in &writes {
            if !views.contains_key(&w.vault)
                && let Ok(Some(v)) = engine.open_cached(&w.vault).await
            {
                views.insert(w.vault.clone(), v);
            }
        }
        Ok(writes
            .iter()
            .map(|w| {
                let v = views.get(&w.vault);
                let vname = v.map_or_else(|| w.vault.to_string(), |view| view.name.clone());
                let cached_name = v
                    .and_then(|view| view.latest.get(&w.item_id))
                    .map(|item| item.plaintext.name.clone());
                summarize_write(w, vname, cached_name)
            })
            .collect())
    }

    /// Flushes queued offline mutations against the PDS using optimistic
    /// concurrency (`swapRecord` preconditions).
    pub async fn flush_outbox(&self, vault: Option<String>) -> Result<OutboxFlushSummary> {
        let _publisher = self.publishing.lock().await;
        let engine = self.engine().await?;
        let filter = vault.as_deref().map(VaultRef::parse).transpose()?;
        let pending_before = engine.pending_writes(filter.as_ref()).await?;
        let report = engine.flush_outbox(filter.as_ref()).await?;
        let mut by_id: BTreeMap<String, &PendingWrite> = BTreeMap::new();
        for p in &pending_before {
            by_id.insert(p.id.clone(), p);
        }
        let conflicts = report
            .conflicts
            .iter()
            .map(|c| {
                let pw = by_id.get(&c.write_id);
                let vault_str = pw.map_or_else(String::new, |p| p.vault.to_string());
                let item_name = pw
                    .and_then(|p| match &p.op {
                        OfflineWriteOp::Upsert(pt) => Some(pt.name.clone()),
                        _ => None,
                    })
                    .unwrap_or_else(|| c.item_id.clone());
                OutboxConflictEntry {
                    write_id: c.write_id.clone(),
                    vault: vault_str,
                    item_id: c.item_id.clone(),
                    item_name,
                    reason: c.reason.clone(),
                }
            })
            .collect::<Vec<_>>();
        Ok(OutboxFlushSummary {
            synced_count: u32::try_from(report.synced.len()).unwrap_or(u32::MAX),
            conflict_count: u32::try_from(conflicts.len()).unwrap_or(u32::MAX),
            deferred_count: u32::try_from(report.deferred.len()).unwrap_or(u32::MAX),
            conflicts,
            deferred_reasons: report.deferred.into_iter().map(|(_, r)| r).collect(),
        })
    }

    /// Discards a queued offline mutation from the outbox without syncing it.
    pub async fn drop_pending_write(&self, write_id: String) -> Result<()> {
        let _publisher = self.publishing.lock().await;
        let engine = self.engine().await?;
        engine.trust().drop_pending_write(&write_id).await?;
        Ok(())
    }

    /// Resolves a conflicting outbox entry by either applying the local change
    /// on top of the latest remote version (`keep_local = true`) or discarding
    /// the local write in favour of the remote item (`keep_local = false`).
    pub async fn resolve_outbox_conflict(&self, write_id: String, keep_local: bool) -> Result<()> {
        let _publisher = self.publishing.lock().await;
        let engine = self.engine().await?;
        let writes = engine.pending_writes(None).await?;
        let entry = writes
            .into_iter()
            .find(|w| w.id == write_id)
            .ok_or_else(|| DernError::new(format!("pending write {write_id} not found")))?;
        if !keep_local {
            let _ = engine.open_vault(&entry.vault).await;
            engine.trust().drop_pending_write(&write_id).await?;
            return Ok(());
        }
        let view = engine.open_vault(&entry.vault).await?;
        match &entry.op {
            OfflineWriteOp::Upsert(pt) => {
                let mut input = CoreRichItemInput {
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
                };
                if let Some(cur) = view.latest.get(&entry.item_id) {
                    if input.attachments.is_empty() {
                        input.attachments = cur.plaintext.attachments.clone();
                    }
                    engine
                        .resolve_conflict(&entry.vault, &entry.item_id, input)
                        .await?;
                } else {
                    engine.put_rich_item(&entry.vault, input).await?;
                }
            }
            OfflineWriteOp::Trash => {
                engine.trash_item(&entry.vault, &entry.item_id).await?;
            }
            OfflineWriteOp::Restore => {
                engine
                    .restore_trashed_item(&entry.vault, &entry.item_id)
                    .await?;
            }
            OfflineWriteOp::Delete => {
                if let Some(cur) = view.latest.get(&entry.item_id) {
                    engine
                        .delete_item(&entry.vault, &cur.plaintext.name)
                        .await?;
                }
            }
            OfflineWriteOp::Purge => {
                engine
                    .purge_trashed_item(&entry.vault, &entry.item_id)
                    .await?;
            }
        }
        engine.trust().drop_pending_write(&write_id).await?;
        Ok(())
    }

    /// Lists multi-writer competing branches for items in `vault`.
    pub async fn vault_conflicts(&self, vault: String) -> Result<Vec<VaultConflictEntry>> {
        let started = self.lock_generation.start();
        let res = async {
            let engine = self.engine().await?;
            let vref = VaultRef::parse(&vault)?;
            let conflicts = engine.list_conflicts(&vref).await?;
            Ok(conflicts
                .iter()
                .map(|c| summarize_vault_conflict(&vref, c))
                .collect())
        }
        .await;
        self.release(started, res).await
    }

    /// Resolves a vault item's concurrent conflict by promoting the branch
    /// identified by `branch_digest_hex`.
    pub async fn resolve_vault_conflict(
        &self,
        vault: String,
        item_id: String,
        branch_digest_hex: String,
    ) -> Result<()> {
        let engine = self.engine().await?;
        let vref = VaultRef::parse(&vault)?;
        let digest = decode_hex_32(&branch_digest_hex)?;
        engine
            .resolve_conflict_with_branch(&vref, &item_id, digest)
            .await?;
        Ok(())
    }
}

fn op_kind_str(op: &OfflineWriteOp) -> &'static str {
    match op {
        OfflineWriteOp::Upsert(_) => "upsert",
        OfflineWriteOp::Trash => "trash",
        OfflineWriteOp::Restore => "restore",
        OfflineWriteOp::Delete => "delete",
        OfflineWriteOp::Purge => "purge",
    }
}

fn summarize_write(
    entry: &PendingWrite,
    vault_name: String,
    cached_name: Option<String>,
) -> PendingWriteSummary {
    let item_name = match &entry.op {
        OfflineWriteOp::Upsert(pt) => pt.name.clone(),
        _ => cached_name.unwrap_or_else(|| entry.item_id.clone()),
    };
    PendingWriteSummary {
        id: entry.id.clone(),
        vault: entry.vault.to_string(),
        vault_name,
        item_id: entry.item_id.clone(),
        item_name,
        op_kind: op_kind_str(&entry.op).to_owned(),
        base_version: entry.base_version,
        created_at: entry.created_at,
        conflict: entry.conflict.clone(),
    }
}

fn branch_of(v: &ViewItem, is_winner: bool) -> ConflictBranch {
    ConflictBranch {
        digest_hex: hex(&v.record.digest()),
        version: v.record.version,
        author_did: v.record.author.did.clone(),
        author_device: v.record.author.device.to_string(),
        updated_at: v.plaintext.updated_at,
        name: v.plaintext.name.clone(),
        fields: v
            .plaintext
            .fields
            .iter()
            .filter(|(k, _)| !dern_session::fields::is_unrevealable(v.plaintext.kind.as_str(), k))
            .map(|(k, val)| ItemField {
                key: k.clone(),
                value: val.clone(),
                derived: false,
            })
            .collect(),
        notes: v.plaintext.notes.clone(),
        is_winner,
    }
}

fn summarize_vault_conflict(vault: &VaultRef, conflict: &ItemConflict) -> VaultConflictEntry {
    let mut branches = Vec::with_capacity(1 + conflict.branches.len());
    branches.push(branch_of(&conflict.winner, true));
    for b in &conflict.branches {
        branches.push(branch_of(b, false));
    }
    VaultConflictEntry {
        vault: vault.to_string(),
        item_id: conflict.item_id.clone(),
        item_name: conflict.winner.plaintext.name.clone(),
        branches,
    }
}

fn decode_hex_32(raw: &str) -> Result<[u8; 32]> {
    let trimmed = Zeroizing::new(raw.trim().to_ascii_lowercase());
    if trimmed.len() != 64 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(DernError::new("expected a 64-character hex branch digest"));
    }
    let mut out = [0u8; 32];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = u8::from_str_radix(&trimmed[i * 2..i * 2 + 2], 16)
            .map_err(|e| DernError::new(format!("invalid hex digest: {e}")))?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dern_core::encoding::Bytes;
    use dern_core::item::{ItemPlaintext, ItemType};
    use dern_core::keys::DeviceKeys;
    use dern_core::records::{AuthorRef, ItemRecord};

    #[test]
    fn branch_of_strips_unrevealable_passkey_private_key() {
        let mut pt = ItemPlaintext::new("site", ItemType::parse("#Passkey").unwrap());
        pt.fields
            .insert("privateKey".into(), "pkcs8-secret-material".into());
        pt.fields.insert("rpId".into(), "example.com".into());
        let dev = DeviceKeys::generate();
        let vi = ViewItem {
            record: ItemRecord {
                ty: "academy.rawkode.dern.item".into(),
                vault: "at:space/did:plc:alice/academy.rawkode.dern.vault/v1".into(),
                item_id: "item-1".into(),
                version: 1,
                prev: None,
                created_at: None,
                author: AuthorRef {
                    did: "did:plc:alice".into(),
                    device: dev.id(),
                },
                epoch: 0,
                nonce: Bytes(vec![0; 24]),
                ct: Bytes(Vec::new()),
                sig: Bytes(Vec::new()),
            },
            plaintext: pt,
        };
        let branch = branch_of(&vi, true);
        assert_eq!(branch.fields.len(), 1);
        assert_eq!(branch.fields[0].key, "rpId");
    }
}
