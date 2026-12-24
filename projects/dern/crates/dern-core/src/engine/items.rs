//! Item CRUD, CUE schema evaluation, encrypted file attachments, offline outbox,
//! search/autofill index queries, vault compaction, environment extraction, and
//! single-item sharing.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;

use zeroize::Zeroizing;

use super::{CONFIG_ITEM, Engine};
use crate::blob::{self, BLOB_CHUNK_PAYLOAD_MAX, BlobContext};
use crate::crypto::SymmetricKey;
use crate::encoding::Bytes;
use crate::item::{
    self, AttachmentRef, CustomSection, ItemPlaintext, ItemType, SealItem, UrlBinding, UrlMatchMode,
};
use crate::membership::Role;
use crate::nsid;
use crate::ports::{
    Clock, IndexedItemMeta, ItemIndexFilter, Network, OfflineWriteOp, OutboxStore, PendingWrite,
    RecordPrecondition, RotationStore, SpacePolicy, TravelStore, TrustStore, VaultCacheStore,
};
use crate::records::{BlobRecord, ItemRecord, RawRecord};
use crate::schema::{self, ConfigModule, Evaluated, Evaluator, ItemData, PassThrough};
use crate::vault::VaultRef;
use crate::view::{self, VaultView, ViewItem};
use crate::{Error, Result};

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
    /// Its id in that vault.
    pub item_id: String,
    /// The decrypted item.
    pub plaintext: ItemPlaintext,
    /// The item unified with its type, derived fields included.
    pub value: serde_json::Value,
    /// Version of the item.
    pub version: u64,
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

/// Full 1Password-class item fields and metadata for [`Engine::put_rich_item`].
#[derive(Debug, Clone)]
pub struct RichItemInput {
    /// Item name.
    pub name: String,
    /// Item type (e.g. `#Login`, `#Passkey`, `#CreditCard`).
    pub kind: ItemType,
    /// CUE-validated schema fields.
    pub fields: BTreeMap<String, String>,
    /// Free-text notes.
    pub notes: Option<String>,
    /// User-defined tags.
    pub tags: Vec<String>,
    /// Favourite flag.
    pub favorite: bool,
    /// Archived flag.
    pub archived: bool,
    /// Website URLs and app URIs with autofill match rules.
    pub urls: Vec<UrlBinding>,
    /// Custom sections and fields stored alongside CUE `fields`.
    pub sections: Vec<CustomSection>,
    /// Encrypted file attachment references.
    pub attachments: Vec<AttachmentRef>,
}

impl RichItemInput {
    /// Creates an empty rich item input with default metadata.
    #[must_use]
    pub fn new(name: impl Into<String>, kind: ItemType) -> Self {
        Self {
            name: name.into(),
            kind,
            fields: BTreeMap::new(),
            notes: None,
            tags: Vec::new(),
            favorite: false,
            archived: false,
            urls: Vec::new(),
            sections: Vec::new(),
            attachments: Vec::new(),
        }
    }
}

impl From<ItemInput> for RichItemInput {
    fn from(input: ItemInput) -> Self {
        Self {
            name: input.name,
            kind: input.kind,
            fields: input.fields,
            notes: input.notes,
            tags: Vec::new(),
            favorite: false,
            archived: false,
            urls: Vec::new(),
            sections: Vec::new(),
            attachments: Vec::new(),
        }
    }
}

/// Summary of records pruned by [`Engine::compact_vault`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CompactionReport {
    /// Superseded old-epoch envelopes deleted from own repo.
    pub deleted_envelopes: usize,
    /// Superseded old-epoch item versions deleted from own repo.
    pub deleted_item_versions: usize,
    /// Versions of items deleted longer ago than the retention period.
    pub purged_deleted_versions: usize,
    /// Orphaned blob metadata records deleted from own repo.
    pub deleted_blobs: usize,
    /// Writers' tombstones rewritten as this owner's, so their retention
    /// period runs from now by this device's clock.
    pub adopted_tombstones: usize,
}

/// Competing concurrent branches detected for one item in [`VaultView::conflicts`].
#[derive(Debug, Clone)]
pub struct ItemConflict {
    /// Conflicting item identifier.
    pub item_id: String,
    /// Deterministically chosen winning version currently shown in `latest`.
    pub winner: ViewItem,
    /// Competing concurrent branches at the winning height.
    pub branches: Vec<ViewItem>,
}

/// One outbox write that collided with a remote concurrent edit on flush.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboxConflict {
    /// Queued write identifier.
    pub write_id: String,
    /// Target item identifier.
    pub item_id: String,
    /// Human-readable conflict reason.
    pub reason: String,
}

/// Result of [`Engine::flush_outbox`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OutboxFlushReport {
    /// Outbox write ids flushed and marked synced.
    pub synced: Vec<String>,
    /// Writes that collided with newer remote versions and were kept in the outbox.
    pub conflicts: Vec<OutboxConflict>,
    /// Writes deferred due to temporary network/transport unreachability.
    pub deferred: Vec<(String, String)>,
}

/// Queries the local encrypted item index using only [`TravelStore`] and
/// [`VaultCacheStore`].
async fn query_items_in<S: TravelStore + VaultCacheStore>(
    trust: &S,
    filter: &ItemIndexFilter,
) -> Result<Vec<IndexedItemMeta>> {
    let travel = trust.travel_state().await?;
    if let Some(ref v) = filter.vault {
        travel.require_vault_accessible(v)?;
    }
    let mut items = trust.query_item_index(filter).await?;
    if travel.enabled {
        items.retain(|m| travel.is_vault_accessible(&m.vault));
    }
    Ok(items)
}

/// Searches the local encrypted item index using only [`TravelStore`] and
/// [`VaultCacheStore`].
async fn search_items_in<S: TravelStore + VaultCacheStore>(
    trust: &S,
    vault: Option<&VaultRef>,
    query: &str,
    include_archived: bool,
    include_trashed: bool,
) -> Result<Vec<IndexedItemMeta>> {
    let travel = trust.travel_state().await?;
    if let Some(v) = vault {
        travel.require_vault_accessible(v)?;
    }
    let mut items = trust
        .search_item_index(vault, query, include_archived, include_trashed)
        .await?;
    if travel.enabled {
        items.retain(|m| travel.is_vault_accessible(&m.vault));
    }
    Ok(items)
}

/// Enqueues a write in the local outbox using only [`OutboxStore`].
async fn enqueue_outbox_write_in<S: OutboxStore>(trust: &S, entry: &PendingWrite) -> Result<()> {
    trust.enqueue_write(entry).await
}

/// Reads pending outbox writes using only [`TravelStore`] and [`OutboxStore`].
async fn pending_writes_in<S: TravelStore + OutboxStore>(
    trust: &S,
    vault: Option<&VaultRef>,
) -> Result<Vec<PendingWrite>> {
    let travel = trust.travel_state().await?;
    if let Some(v) = vault {
        travel.require_vault_accessible(v)?;
    }
    let mut entries = trust.pending_writes(vault).await?;
    if travel.enabled {
        entries.retain(|w| travel.is_vault_accessible(&w.vault));
    }
    Ok(entries)
}

/// Checks whether a rotation is pending for `vault` using only [`RotationStore`].
async fn has_pending_rotation<S: RotationStore>(trust: &S, vault: &VaultRef) -> Result<bool> {
    Ok(trust.pending_rotation(vault).await?.is_some())
}

/// One item for [`Engine::import_items`].
#[derive(Debug, Clone)]
pub struct BatchItem {
    /// The item to create or replace by name.
    pub input: RichItemInput,
    /// The source item it came from, whose past passwords and timestamps
    /// carry over, as in [`Engine::import_item`].
    pub source: Option<ItemPlaintext>,
    /// Files to encrypt, upload and attach to the item.
    pub attachments: Vec<BatchAttachment>,
}

/// A file to attach in [`Engine::import_items`].
#[derive(Clone)]
pub struct BatchAttachment {
    /// File name shown to the user.
    pub filename: String,
    /// MIME type.
    pub mime_type: String,
    /// Plaintext file contents, wiped on drop.
    pub data: Zeroizing<Vec<u8>>,
}

impl std::fmt::Debug for BatchAttachment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BatchAttachment")
            .field("filename", &self.filename)
            .field("mime_type", &self.mime_type)
            .field("size", &self.data.len())
            .finish()
    }
}

/// What [`Engine::import_items`] wrote for one item.
#[derive(Debug, Clone)]
pub struct BatchWrite {
    /// The item version written, already holding `attachments`.
    pub record: ItemRecord,
    /// The attachments uploaded for it, in the order given.
    pub attachments: Vec<AttachmentRef>,
}

impl<N: Network, T: TrustStore, C: Clock> Engine<N, T, C> {
    // ─── Items ──────────────────────────────────────────────────────────────

    pub(super) fn require_item_writer(&self, view: &VaultView) -> Result<()> {
        let now = self.clock.now();
        let my_role = view.log.members().get(&self.me.did).copied();
        if !my_role.is_some_and(Role::can_write) {
            return Err(Error::NotAuthorized(format!(
                "{} may not write to this vault",
                self.me.did
            )));
        }
        if let Some(exp) = view.log.expiries().get(&self.me.did)
            && *exp <= now
        {
            return Err(Error::NotAuthorized(format!(
                "{}'s grant expired at {exp}",
                self.me.did
            )));
        }
        Ok(())
    }

    /// Writes `plaintext` as the next version of `item_id`. See
    /// [`Self::write_version_synced`].
    pub(super) async fn write_version(
        &self,
        view: &VaultView,
        item_id: &str,
        plaintext: &ItemPlaintext,
    ) -> Result<ItemRecord> {
        Ok(self
            .write_version_synced(view, item_id, plaintext, true)
            .await?
            .0)
    }

    /// Like [`Self::write_version`], but for a write that settles the
    /// item's conflict: the user chose what the new version holds, so it may
    /// supersede every competing branch.
    pub(super) async fn write_version_resolving(
        &self,
        view: &VaultView,
        item_id: &str,
        plaintext: &ItemPlaintext,
    ) -> Result<ItemRecord> {
        Ok(self
            .write_version_with(view, item_id, plaintext, true, Branches::Supersede)
            .await?
            .0)
    }

    /// Refuses an ordinary write to an item with unresolved branches.
    /// Internal items (the account index, contacts) are rewritten whole by
    /// Dern itself and have no branch for a user to pick, so they are left
    /// to the deterministic winner.
    fn refuse_unresolved_conflict(
        view: &VaultView,
        item_id: &str,
        plaintext: &ItemPlaintext,
    ) -> Result<()> {
        let branches = view.item_conflicts(item_id).len();
        if branches == 0 || plaintext.kind.is_internal() {
            return Ok(());
        }
        Err(Error::UnresolvedConflict {
            item_id: item_id.to_owned(),
            branches,
        })
    }

    /// Writes `plaintext` as the next version of `item_id` on top of the
    /// newest version in `view`.
    ///
    /// The write is create-only: another device of this account that wrote
    /// the same version first is never replaced (which would leave that
    /// device refusing the vault as a rollback). Instead the vault is synced
    /// again and `plaintext` is written as the version after the one that
    /// won, so the other write stays in the item's history and this one is
    /// the latest (last writer wins). This repeats at most
    /// [`MAX_WRITE_CONFLICT_RETRIES`] times. Returns the written record and,
    /// if the vault had to be synced again, the fresh view it was written
    /// on. With `index` false the local item index is left for the caller
    /// to refresh.
    ///
    /// The write is refused with [`Error::UnresolvedConflict`] while the
    /// item has competing branches from concurrent writers, in `view` or in
    /// a view synced for a retry: building on the winner would bury them.
    pub(super) async fn write_version_synced(
        &self,
        view: &VaultView,
        item_id: &str,
        plaintext: &ItemPlaintext,
        index: bool,
    ) -> Result<(ItemRecord, Option<VaultView>)> {
        self.write_version_with(view, item_id, plaintext, index, Branches::Refuse)
            .await
    }

    /// Seals `plaintext` as the version of `item_id` after the newest in
    /// `view`, or as version `free` if the ones between are taken.
    fn seal_next(
        &self,
        view: &VaultView,
        item_id: &str,
        plaintext: &ItemPlaintext,
        free: Option<u64>,
    ) -> Result<ItemRecord> {
        let (version, prev) = match view.latest.get(item_id) {
            Some(cur) => (
                free.map_or_else(|| next_version(cur.record.version), Ok)?,
                Some(cur.record.digest()),
            ),
            None => (1, None),
        };
        item::seal(
            &SealItem {
                vault: &view.vault,
                item_id,
                epoch: view.epoch(),
                key: view.current_key()?,
                version,
                prev,
                created_at: Some(self.clock.now()),
                author: &self.author(),
            },
            self.me.device.signer(),
            plaintext,
        )
    }

    async fn write_version_with(
        &self,
        view: &VaultView,
        item_id: &str,
        plaintext: &ItemPlaintext,
        index: bool,
        branches: Branches,
    ) -> Result<(ItemRecord, Option<VaultView>)> {
        let mut fresh: Option<VaultView> = None;
        let mut conflicts = 0usize;
        let mut free = None;
        loop {
            let current = fresh.as_ref().unwrap_or(view);
            self.require_item_writer(current)?;
            if branches == Branches::Refuse {
                Self::refuse_unresolved_conflict(current, item_id, plaintext)?;
            }
            let rec = self.seal_next(current, item_id, plaintext, free.take())?;
            let raw = Self::record(nsid::ITEM, ItemRecord::rkey_for(item_id, rec.version), &rec);
            match self
                .put_record_if_match(&current.vault, &raw, RecordPrecondition::MustNotExist)
                .await
            {
                Ok(_) => {
                    if index {
                        // A batch checks once, after its last write.
                        if self.membership_moved_on(current).await {
                            return self.confirm_after_rotation(current, rec).await;
                        }
                        self.update_item_index_after_write(current, &rec, plaintext)
                            .await?;
                    }
                    return Ok((rec, fresh));
                }
                Err(
                    e @ Error::Port {
                        port: "conflict", ..
                    },
                ) => {
                    conflicts += 1;
                    if conflicts > MAX_WRITE_CONFLICT_RETRIES {
                        return Err(e);
                    }
                    let synced = self.open_for_write(&current.vault).await?;
                    // A retried request can land and then report a conflict
                    // on its own record: that write is done.
                    if synced
                        .latest
                        .get(item_id)
                        .is_some_and(|i| i.record.digest() == rec.digest())
                    {
                        if index {
                            self.update_item_index_after_write(&synced, &rec, plaintext)
                                .await?;
                        }
                        return Ok((rec, Some(synced)));
                    }
                    if let Some(cur) = synced.latest.get(item_id) {
                        let own = self.own_records(&synced.vault).await?;
                        Self::refuse_edit_under_rotation(&synced, &own, cur)?;
                        free = self.version_past_abandoned(&synced, &own, cur).await?;
                    }
                    fresh = Some(synced);
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// The membership changed while `written` was being saved on top of
    /// `view`. If the key was rotated too, the version may have missed the new
    /// epoch; opening the vault writes it again under the new key. Returns
    /// the version that now holds the edit, and the view it was found in.
    async fn confirm_after_rotation(
        &self,
        view: &VaultView,
        written: ItemRecord,
    ) -> Result<(ItemRecord, Option<VaultView>)> {
        let synced = match self.open_for_write(&view.vault).await {
            Ok(synced) => synced,
            // The version is saved, and the next sync restores it if need be.
            Err(Error::Port { .. }) => return Ok((written, None)),
            Err(e) => return Err(e),
        };
        let digest = written.digest();
        let holds_edit = |v: &&ViewItem| {
            v.record.epoch == synced.epoch()
                && (v.record.digest() == digest
                    || v.record
                        .prev
                        .as_ref()
                        .is_some_and(|prev| prev.as_slice() == digest.as_slice()))
        };
        let found = synced
            .item_versions(&written.item_id)
            .iter()
            .find(holds_edit)
            .map(|v| v.record.clone());
        match found {
            Some(record) => Ok((record, Some(synced))),
            None => Err(Error::port(
                "conflict",
                "the vault's key was rotated while this was being saved; it is in the item's \
                 history, so check the item and save again",
            )),
        }
    }

    pub(super) async fn update_item_index_after_write(
        &self,
        view: &VaultView,
        rec: &ItemRecord,
        plaintext: &ItemPlaintext,
    ) -> Result<()> {
        if plaintext.kind.is_internal() {
            return Ok(());
        }
        if plaintext.deleted {
            return self
                .trust
                .remove_item_index(&view.vault, &rec.item_id)
                .await;
        }
        let mut entries: Vec<IndexedItemMeta> = view
            .latest
            .values()
            .filter(|i| {
                i.record.item_id != rec.item_id
                    && !i.plaintext.deleted
                    && !i.plaintext.kind.is_internal()
            })
            .map(|i| indexed_meta_for(&view.vault, &i.record, &i.plaintext))
            .collect();
        entries.push(indexed_meta_for(&view.vault, rec, plaintext));
        self.trust.upsert_item_index(&view.vault, &entries).await
    }

    /// Items handed to the evaluator: live, user-visible items.
    pub(super) fn item_data(view: &VaultView) -> BTreeMap<String, ItemData> {
        view.items()
            .into_iter()
            .filter(|(_, i)| !i.plaintext.kind.is_internal())
            .map(|(name, i)| (name.to_owned(), item_data_of(&i.plaintext)))
            .collect()
    }

    fn owner_item_names(view: &VaultView) -> BTreeSet<String> {
        view.items()
            .into_iter()
            .filter(|(_, i)| !i.plaintext.kind.is_internal() && view.is_owner_authored(i))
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

    pub(super) fn evaluate_view_isolated(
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
        self.put_config_checked(vault, module, base, None).await
    }

    /// Install a new config only under the membership approved for import.
    pub async fn import_config(
        &self,
        vault: &VaultRef,
        module: ConfigModule,
        head: [u8; 32],
    ) -> Result<u64> {
        self.put_config_checked(vault, module, None, Some(head))
            .await
    }

    async fn put_config_checked(
        &self,
        vault: &VaultRef,
        module: ConfigModule,
        base: Option<u64>,
        head: Option<[u8; 32]>,
    ) -> Result<u64> {
        schema::validate_module(&module)?;
        let view = self.open_for_write(vault).await?;
        if head.is_some_and(|digest| digest != view.log.head().digest()) {
            return Err(Error::NotAuthorized(
                "membership changed during import".into(),
            ));
        }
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
        let existing_cfg = view.config_item();
        let item_id = if view.latest.contains_key(item::CONFIG_ITEM_ID) {
            item::CONFIG_ITEM_ID.to_owned()
        } else if let Some(existing) = existing_cfg {
            existing.record.item_id.clone()
        } else {
            item::CONFIG_ITEM_ID.to_owned()
        };
        let now = self.clock.now();
        let mut plaintext = ItemPlaintext::new(CONFIG_ITEM, ItemType::internal(ItemType::CONFIG));
        plaintext.fields = module;
        plaintext.created_at = existing_cfg.map_or(now, |c| {
            if c.plaintext.created_at == 0 {
                now
            } else {
                c.plaintext.created_at
            }
        });
        plaintext.updated_at = now;
        Ok(self
            .write_version(&view, &item_id, &plaintext)
            .await?
            .version)
    }

    /// Creates or updates an item by name, validating it against the vault's
    /// config. Writing to a shared item's link writes to the shared copy.
    /// Existing rich metadata (tags, favourite/archived flags, URLs, sections,
    /// attachments) is preserved when updating via [`ItemInput`].
    pub async fn put_item(&self, vault: &VaultRef, input: ItemInput) -> Result<ItemRecord> {
        if input.name.starts_with('.') || input.kind.is_internal() {
            return Err(Error::Protocol(
                "item names starting with '.' and dern.* types are reserved".into(),
            ));
        }
        let view = self.open_for_write(vault).await?;
        if let Some(link) = view.items().get(input.name.as_str())
            && let Some((target, id)) = trusted_link(&view, link)?
        {
            let view = self.open_for_write(&target).await?;
            let mut input = input;
            input
                .name
                .clone_from(&linked_item(&view, &id)?.plaintext.name);
            return self.put_item_in(&view, input.into(), true).await;
        }
        self.put_item_in(&view, input.into(), true).await
    }

    /// Create a login without replacing an existing item or following a shared link.
    /// Check the name in the same fresh snapshot used to authorize the write.
    pub async fn create_login(&self, vault: &VaultRef, input: ItemInput) -> Result<ItemRecord> {
        if input.name.trim().is_empty()
            || input.name.starts_with('.')
            || input.kind.as_str() != "#Login"
        {
            return Err(Error::Protocol("invalid new login".into()));
        }
        let view = self.open_for_write(vault).await?;
        if find_active_or_archived_by_name(&view, &input.name).is_some() {
            return Err(Error::Protocol(
                "Choose a different name for the new login.".into(),
            ));
        }
        self.put_item_in(&view, input.into(), false).await
    }

    /// Creates or updates a full 1Password-class item by name, setting all
    /// rich metadata (`tags`, `favorite`, `archived`, `urls`, `sections`,
    /// `attachments`) and validating against the vault's config.
    pub async fn put_rich_item(
        &self,
        vault: &VaultRef,
        input: RichItemInput,
    ) -> Result<ItemRecord> {
        self.write_rich_item(vault, input, false).await
    }

    /// Update editor fields without re-fetching the vault to preserve attachments.
    pub async fn edit_rich_item(
        &self,
        vault: &VaultRef,
        input: RichItemInput,
    ) -> Result<ItemRecord> {
        self.write_rich_item(vault, input, true).await
    }

    /// Creates an item. Unlike [`Self::put_rich_item`], which replaces the
    /// item that has the name, a name already in use by an active or archived
    /// item is refused with [`Error::NameTaken`].
    pub async fn create_rich_item(
        &self,
        vault: &VaultRef,
        input: RichItemInput,
    ) -> Result<ItemRecord> {
        if input.name.starts_with('.') || input.kind.is_internal() {
            return Err(Error::Protocol("reserved item name or type".into()));
        }
        let view = self.open_for_write(vault).await?;
        if find_active_or_archived_by_name(&view, &input.name).is_some() {
            return Err(Error::NameTaken(input.name));
        }
        self.put_item_in(&view, input, false).await
    }

    /// Edits the item `item_id` in place. The vault is synced first and `edit` builds the new content
    /// from the item as it is then, so an editor that never saw some of it
    /// (masked secrets, attachments, passkeys) can carry it over.
    ///
    /// `version` is the version the edit was made from; a newer one is not
    /// overwritten but refused with [`Error::ItemChanged`]. The item keeps its
    /// id, and so its history and attachments, when `edit` renames it; a new
    /// name already in use is refused with [`Error::NameTaken`].
    pub async fn update_rich_item<F>(
        &self,
        vault: &VaultRef,
        item_id: &str,
        version: u64,
        edit: F,
    ) -> Result<ItemRecord>
    where
        F: FnOnce(&ItemPlaintext) -> Result<RichItemInput> + Send,
    {
        let view = self.open_for_write(vault).await?;
        let cur = view.item_by_id(item_id)?;
        if cur.plaintext.kind.is_internal() {
            return Err(Error::Protocol("reserved item name or type".into()));
        }
        if cur.plaintext.deleted || cur.plaintext.is_trashed() {
            return Err(Error::Protocol("cannot update a trashed item".into()));
        }
        if cur.record.version != version {
            return Err(Error::ItemChanged(cur.plaintext.name.clone()));
        }
        let input = edit(&cur.plaintext)?;
        if input.name.starts_with('.') || input.kind.is_internal() {
            return Err(Error::Protocol("reserved item name or type".into()));
        }
        if find_active_or_archived_by_name(&view, &input.name)
            .is_some_and(|other| other.record.item_id != item_id)
        {
            return Err(Error::NameTaken(input.name));
        }
        let plaintext = self.prepare_version(&view, Some(cur), input, false, None)?;
        self.write_version(&view, item_id, &plaintext).await
    }

    async fn write_rich_item(
        &self,
        vault: &VaultRef,
        mut input: RichItemInput,
        preserve_files: bool,
    ) -> Result<ItemRecord> {
        if input.name.starts_with('.') || input.kind.is_internal() {
            return Err(Error::Protocol("reserved item name or type".into()));
        }
        let mut view = self.open_for_write(vault).await?;
        if let Some(link) = view.items().get(input.name.as_str())
            && let Some((target, id)) = trusted_link(&view, link)?
        {
            view = self.open_for_write(&target).await?;
            input
                .name
                .clone_from(&linked_item(&view, &id)?.plaintext.name);
        }
        if preserve_files
            && let Some(existing) = find_active_or_archived_by_name(&view, &input.name)
        {
            input
                .attachments
                .clone_from(&existing.plaintext.attachments);
        }
        self.put_item_in(&view, input, false).await
    }

    /// Writes only into the named vault. Imports must never follow shared links.
    pub async fn import_item(
        &self,
        vault: &VaultRef,
        input: RichItemInput,
        head: [u8; 32],
        source: &ItemPlaintext,
    ) -> Result<ItemRecord> {
        self.put_rich_item_direct(vault, input, Some(head), Some(source))
            .await
    }

    async fn put_rich_item_direct(
        &self,
        vault: &VaultRef,
        input: RichItemInput,
        head: Option<[u8; 32]>,
        source: Option<&ItemPlaintext>,
    ) -> Result<ItemRecord> {
        if input.name.starts_with('.') || input.kind.is_internal() {
            return Err(Error::Protocol("reserved import name or type".into()));
        }
        let view = self.open_for_write(vault).await?;
        if head.is_some_and(|digest| digest != view.log.head().digest()) {
            return Err(Error::NotAuthorized(
                "membership changed during import".into(),
            ));
        }
        if find_active_or_archived_by_name(&view, &input.name)
            .is_some_and(|i| i.plaintext.kind.as_str() == ItemType::LINK)
        {
            return Err(Error::Protocol("links do not chain".into()));
        }
        self.put_item_with_metadata(&view, input, false, source)
            .await
    }

    /// Writes many items into one vault, for imports.
    ///
    /// Like [`Self::import_item`] for each entry, in order: names starting
    /// with `.` and internal types are refused and links are never followed.
    /// Instead of a sync, an evaluation and a request per item, the vault is
    /// synced once (and again every 100 items or 60 seconds, so a membership
    /// change or key rotation made meanwhile is noticed), and items are
    /// validated against the vault's config and created in atomic batches.
    /// If another device wrote one of the same versions first, the whole
    /// batch is refused, so the vault is synced again and that batch is
    /// written item by item on top of it. An entry's attachments are
    /// encrypted and uploaded (blob record first, as
    /// [`Self::attach_imported_file`] does) and land in the item's single
    /// new version.
    ///
    /// When `head` is given, the import stops with [`Error::NotAuthorized`]
    /// if the vault's membership log is not at `head`, checked on the first
    /// sync and on every later one.
    ///
    /// Returns one result per entry attempted, in order. An entry the vault
    /// refuses ([`Error::Protocol`], [`Error::Malformed`] or [`Error::UnresolvedConflict`], such as a
    /// schema violation) gets its error and the import goes on. Any other
    /// error (network, authorization, rollback) is recorded for the first
    /// entry it affects and ends the import, so the result can be shorter
    /// than `items`. A lost reply can hide a batch that did land, so that
    /// entry and up to 99 after it may have been written: a caller that
    /// resumes must check for them by name or source identity first.
    pub async fn import_items(
        &self,
        vault: &VaultRef,
        head: Option<[u8; 32]>,
        items: &[BatchItem],
    ) -> Result<Vec<Result<BatchWrite>>> {
        let mut view = self.open_for_write(vault).await?;
        Self::require_head(&view, head)?;
        self.require_item_writer(&view)?;
        let mut synced_at = self.clock.now();
        let mut since_sync = 0usize;
        let mut results = Vec::with_capacity(items.len());
        while results.len() < items.len() {
            // A long import syncs now and then, so a membership change or key
            // rotation made meanwhile is noticed before more is written
            // under the old state.
            if since_sync >= BATCH_SYNC_EVERY_ITEMS
                || self.clock.now().saturating_sub(synced_at) >= BATCH_SYNC_EVERY_SECS
            {
                match self.open_for_write(vault).await.and_then(|fresh| {
                    Self::require_head(&fresh, head)?;
                    Ok(fresh)
                }) {
                    Ok(fresh) => view = fresh,
                    Err(e) => {
                        results.push(Err(e));
                        break;
                    }
                }
                synced_at = self.clock.now();
                since_sync = 0;
            }
            let rest = &items[results.len()..];
            let chunk = &rest[..batch_len(rest, BATCH_SYNC_EVERY_ITEMS - since_sync)];
            let written = self.import_chunk(&mut view, head, chunk).await;
            since_sync += written.len();
            let halt = written.last().is_some_and(ends_import);
            results.extend(written);
            if halt {
                break;
            }
        }
        if results.iter().any(Result::is_ok) {
            if self.membership_moved_on(&view).await
                && let Ok(synced) = self.open_for_write(vault).await
            {
                view = synced;
            }
            self.sync_item_index_from_view(&view).await?;
        }
        Ok(results)
    }

    fn require_head(view: &VaultView, head: Option<[u8; 32]>) -> Result<()> {
        if head.is_some_and(|digest| digest != view.log.head().digest()) {
            return Err(Error::NotAuthorized(
                "membership changed during import".into(),
            ));
        }
        Ok(())
    }

    /// Writes `chunk`, whose names are all different, in as few requests as
    /// fit. `view` ends up holding what was written and nothing else. Always
    /// returns at least one result; one that [`ends_import`] is the last.
    pub(super) async fn import_chunk(
        &self,
        view: &mut VaultView,
        head: Option<[u8; 32]>,
        chunk: &[BatchItem],
    ) -> Vec<Result<BatchWrite>> {
        // Nothing in a batch is stored before all of it is, so checking the
        // vault as it will be afterwards is enough. If that fails, each
        // entry is checked by itself to find the ones to refuse.
        let checked = self.validate_chunk(view, chunk).is_ok();
        let mut results = Vec::with_capacity(chunk.len());
        let mut pending: Vec<SealedWrite> = Vec::new();
        let mut size = 0usize;
        for entry in chunk {
            // An entry checked by itself is checked with the ones before it,
            // so those have to be in the view.
            let next = if checked {
                self.prepare_batch_entry(view, entry, true).await
            } else {
                self.prepare_batch_entry(&with_pending(view, &pending), entry, false)
                    .await
            };
            let next = match next {
                Ok(next) => next,
                Err(e) => {
                    let refused = Err(e);
                    let halt = ends_import(&refused);
                    // Entries are reported in order, so the ones waiting go first.
                    if !self.flush(view, head, &mut pending, &mut results).await {
                        return results;
                    }
                    size = 0;
                    results.push(refused);
                    if halt {
                        return results;
                    }
                    continue;
                }
            };
            if !pending.is_empty() && size + next.size > MAX_BATCH_BYTES {
                if !self.flush(view, head, &mut pending, &mut results).await {
                    return results;
                }
                size = 0;
            }
            size += next.size;
            pending.push(next);
        }
        self.flush(view, head, &mut pending, &mut results).await;
        results
    }

    /// Checks the vault as it will be once all of `chunk` is written.
    fn validate_chunk(&self, view: &VaultView, chunk: &[BatchItem]) -> Result<()> {
        let mut active = Self::item_data(view);
        let mut archived = BTreeMap::new();
        for BatchItem { input, .. } in chunk {
            let data = ItemData {
                kind: input.kind.clone(),
                fields: input.fields.clone(),
            };
            if input.archived {
                active.remove(&input.name);
                archived.insert(input.name.clone(), data);
            } else {
                active.insert(input.name.clone(), data);
            }
        }
        for items in [active, archived] {
            let names: Vec<&str> = chunk
                .iter()
                .map(|e| e.input.name.as_str())
                .filter(|n| items.contains_key(*n))
                .collect();
            if !names.is_empty() {
                self.evaluate_view_isolated(view, &items, &names)?;
            }
        }
        Ok(())
    }

    /// Uploads an entry's attachments and seals its next version, without
    /// writing it. `checked` skips the config check, for an entry that
    /// [`Self::validate_chunk`] accepted.
    async fn prepare_batch_entry(
        &self,
        view: &VaultView,
        entry: &BatchItem,
        checked: bool,
    ) -> Result<SealedWrite> {
        let input = entry.input.clone();
        if input.name.starts_with('.') || input.kind.is_internal() {
            return Err(Error::Protocol("reserved import name or type".into()));
        }
        let existing = find_active_or_archived_by_name(view, &input.name);
        if existing.is_some_and(|i| i.plaintext.kind.as_str() == ItemType::LINK) {
            return Err(Error::Protocol("links do not chain".into()));
        }
        for att in &entry.attachments {
            item::validate_attachment_meta(&att.filename, &att.mime_type)?;
        }
        if !checked {
            self.validate_input(view, existing, &input)?;
        }
        let item_id = existing.map_or_else(item::new_item_id, |i| i.record.item_id.clone());
        let mut plaintext = self.next_plaintext(existing, input, false, entry.source.as_ref());
        self.require_item_writer(view)?;
        Self::refuse_unresolved_conflict(view, &item_id, &plaintext)?;
        let mut attachments = Vec::with_capacity(entry.attachments.len());
        for att in &entry.attachments {
            attachments.push(
                self.upload_blob_record(view, &item_id, &att.filename, &att.mime_type, &att.data)
                    .await?,
            );
        }
        plaintext.attachments.extend(attachments.iter().cloned());
        let record = self.seal_next(view, &item_id, &plaintext, None)?;
        let raw = Self::record(
            nsid::ITEM,
            ItemRecord::rkey_for(&item_id, record.version),
            &record,
        );
        let size = serde_json::to_vec(&raw.value)
            .map_err(|e| Error::malformed("item record", e))?
            .len()
            + BATCH_WRITE_OVERHEAD;
        Ok(SealedWrite {
            item: ViewItem { record, plaintext },
            attachments,
            raw,
            size,
        })
    }

    /// Writes `pending` and adds its results. Returns false if the import
    /// has to end, with the error as the last result.
    async fn flush(
        &self,
        view: &mut VaultView,
        head: Option<[u8; 32]>,
        pending: &mut Vec<SealedWrite>,
        results: &mut Vec<Result<BatchWrite>>,
    ) -> bool {
        let pending = std::mem::take(pending);
        if pending.is_empty() {
            return true;
        }
        let raws: Vec<RawRecord> = pending.iter().map(|p| p.raw.clone()).collect();
        match self.create_records(&view.vault, &raws).await {
            Ok(()) => {
                for write in pending {
                    add_to_view(view, write.item.clone());
                    results.push(Ok(write.done()));
                }
                true
            }
            Err(Error::Port {
                port: "conflict", ..
            }) => self.flush_one_by_one(view, head, pending, results).await,
            Err(e) => {
                results.push(Err(e));
                false
            }
        }
    }

    /// Writes a batch that was refused because a version in it exists,
    /// each item on top of what the vault holds now.
    async fn flush_one_by_one(
        &self,
        view: &mut VaultView,
        head: Option<[u8; 32]>,
        pending: Vec<SealedWrite>,
        results: &mut Vec<Result<BatchWrite>>,
    ) -> bool {
        match self.open_for_write(&view.vault).await.and_then(|fresh| {
            Self::require_head(&fresh, head)?;
            Ok(fresh)
        }) {
            Ok(fresh) => *view = fresh,
            Err(e) => {
                results.push(Err(e));
                return false;
            }
        }
        for mut write in pending {
            let item_id = write.item.record.item_id.clone();
            // A retried request can land and then report a conflict on its
            // own records: that write is done.
            let landed = view
                .latest
                .get(&item_id)
                .is_some_and(|i| i.record.digest() == write.item.record.digest());
            if !landed {
                let outcome = self
                    .write_version_synced(view, &item_id, &write.item.plaintext, false)
                    .await
                    .and_then(|(record, fresh)| {
                        if let Some(fresh) = fresh {
                            Self::require_head(&fresh, head)?;
                            *view = fresh;
                        }
                        Ok(record)
                    });
                match outcome {
                    Ok(record) => write.item.record = record,
                    Err(e) => {
                        let failed = Err(e);
                        let halt = ends_import(&failed);
                        results.push(failed);
                        if halt {
                            return false;
                        }
                        continue;
                    }
                }
                add_to_view(view, write.item.clone());
            }
            results.push(Ok(write.done()));
        }
        true
    }

    pub(super) async fn put_item_in(
        &self,
        view: &VaultView,
        input: RichItemInput,
        preserve_meta: bool,
    ) -> Result<ItemRecord> {
        self.put_item_with_metadata(view, input, preserve_meta, None)
            .await
    }

    async fn put_item_with_metadata(
        &self,
        view: &VaultView,
        input: RichItemInput,
        preserve_meta: bool,
        source: Option<&ItemPlaintext>,
    ) -> Result<ItemRecord> {
        let (item_id, plaintext) = self.prepare_item(view, input, preserve_meta, source)?;
        self.write_version(view, &item_id, &plaintext).await
    }

    fn prepare_item(
        &self,
        view: &VaultView,
        input: RichItemInput,
        preserve_meta: bool,
        source: Option<&ItemPlaintext>,
    ) -> Result<(String, ItemPlaintext)> {
        let existing = find_active_or_archived_by_name(view, &input.name);
        let item_id = existing.map_or_else(item::new_item_id, |i| i.record.item_id.clone());
        let plaintext = self.prepare_version(view, existing, input, preserve_meta, source)?;
        Ok((item_id, plaintext))
    }

    /// Builds and validates the next content of `existing`, or of a new item.
    fn prepare_version(
        &self,
        view: &VaultView,
        existing: Option<&ViewItem>,
        input: RichItemInput,
        preserve_meta: bool,
        source: Option<&ItemPlaintext>,
    ) -> Result<ItemPlaintext> {
        self.validate_input(view, existing, &input)?;
        Ok(self.next_plaintext(existing, input, preserve_meta, source))
    }

    /// Checks `input` against the vault's config as the next content of
    /// `existing`, or as a new item.
    fn validate_input(
        &self,
        view: &VaultView,
        existing: Option<&ViewItem>,
        input: &RichItemInput,
    ) -> Result<()> {
        let mut items = Self::item_data(view);
        if let Some(renamed) = existing.filter(|e| e.plaintext.name != input.name) {
            items.remove(&renamed.plaintext.name);
        }
        if input.archived {
            let mut probe = BTreeMap::new();
            probe.insert(
                input.name.clone(),
                ItemData {
                    kind: input.kind.clone(),
                    fields: input.fields.clone(),
                },
            );
            self.evaluate_view_isolated(view, &probe, &[input.name.as_str()])?;
        } else {
            items.insert(
                input.name.clone(),
                ItemData {
                    kind: input.kind.clone(),
                    fields: input.fields.clone(),
                },
            );
            self.evaluate_view_isolated(view, &items, &[input.name.as_str()])?;
        }
        Ok(())
    }

    /// The next content of `existing`, or of a new item, unvalidated.
    fn next_plaintext(
        &self,
        existing: Option<&ViewItem>,
        input: RichItemInput,
        preserve_meta: bool,
        source: Option<&ItemPlaintext>,
    ) -> ItemPlaintext {
        let now = self.clock.now();
        let mut plaintext = ItemPlaintext::new(input.name, input.kind);
        plaintext.fields = input.fields;
        plaintext.notes = input.notes;
        if let Some(previous) = existing {
            plaintext
                .past_passwords
                .clone_from(&previous.plaintext.past_passwords);
        }
        for entry in source.into_iter().flat_map(|s| &s.past_passwords) {
            if !plaintext.past_passwords.contains(entry) {
                plaintext.past_passwords.push(entry.clone());
            }
        }
        plaintext.deleted_at = source.and_then(|s| s.deleted_at);
        let created = source
            .map(|s| s.created_at)
            .filter(|t| (1..=now).contains(t))
            .unwrap_or(now);
        plaintext.created_at = existing.map_or(created, |e| {
            if e.plaintext.created_at == 0 {
                now
            } else {
                e.plaintext.created_at
            }
        });
        plaintext.updated_at = now;
        if preserve_meta && let Some(prev) = existing {
            plaintext.tags.clone_from(&prev.plaintext.tags);
            plaintext.favorite = prev.plaintext.favorite;
            plaintext.archived = prev.plaintext.archived;
            plaintext.urls.clone_from(&prev.plaintext.urls);
            plaintext.sections.clone_from(&prev.plaintext.sections);
            plaintext
                .attachments
                .clone_from(&prev.plaintext.attachments);
        } else {
            plaintext.tags = input.tags;
            plaintext.favorite = input.favorite;
            plaintext.archived = input.archived;
            plaintext.urls = input.urls;
            plaintext.sections = input.sections;
            plaintext.attachments = input.attachments;
        }
        plaintext
    }

    /// Reads an active item by name or id, following a shared link, evaluated
    /// against its config.
    pub async fn get_item(&self, vault: &VaultRef, name_or_id: &str) -> Result<ResolvedItem> {
        let view = self.open_vault(vault).await?;
        let item = find_active_item(&view, name_or_id)?;
        if let Some((target, id)) = trusted_link(&view, item)? {
            let view = self.open_vault(&target).await?;
            return self.resolve(&view, linked_active_item(&view, &id)?);
        }
        self.resolve(&view, item)
    }

    /// The vault and item id the link `name_or_id` in `vault` points to, active
    /// or archived: `None` if that item is not a link. Fails for a link that may not be
    /// followed, one not written by an owner of `vault` into a vault that
    /// owner is the authority of.
    pub async fn trusted_link_target(
        &self,
        vault: &VaultRef,
        name_or_id: &str,
    ) -> Result<Option<(VaultRef, String)>> {
        let view = self.open_vault(vault).await?;
        trusted_link(&view, find_user_item(&view, name_or_id)?)
    }

    /// Reads an item as [`Engine::get_item`] does, but from the copy this
    /// device holds when it has one: see [`Engine::read_vault`].
    pub async fn read_item(&self, vault: &VaultRef, name_or_id: &str) -> Result<ResolvedItem> {
        let view = self.read_vault(vault).await?;
        let item = find_active_item(&view, name_or_id)?;
        if let Some((target, id)) = trusted_link(&view, item)? {
            let view = self.read_vault(&target).await?;
            return self.resolve(&view, linked_active_item(&view, &id)?);
        }
        self.resolve(&view, item)
    }

    /// Resolve an item for mobile display, including encrypted local edits.
    pub async fn local_item(&self, vault: &VaultRef, name_or_id: &str) -> Result<ResolvedItem> {
        let view = self.local_items(vault).await?;
        let item = find_active_item(&view, name_or_id)?;
        if let Some((target, id)) = trusted_link(&view, item)? {
            let view = self.local_items(&target).await?;
            return self.resolve(&view, linked_active_item(&view, &id)?);
        }
        self.resolve(&view, item)
    }

    fn resolve(&self, view: &VaultView, item: &ViewItem) -> Result<ResolvedItem> {
        let name = item.plaintext.name.as_str();
        let mut items = Self::item_data(view);
        // Another item may show under this name: evaluate this one.
        items.insert(name.to_owned(), item_data_of(&item.plaintext));
        let (evaluated, _warnings) = self.evaluate_view_isolated(view, &items, &[name])?;
        Ok(ResolvedItem {
            vault: view.vault.clone(),
            item_id: item.record.item_id.clone(),
            value: evaluated.items.get(name).cloned().unwrap_or_default(),
            plaintext: item.plaintext.clone(),
            version: item.record.version,
        })
    }

    /// Deletes an item immediately by writing a tombstone version. Deleting a
    /// link removes only the link.
    pub async fn delete_item(&self, vault: &VaultRef, name_or_id: &str) -> Result<()> {
        let view = self.open_for_write(vault).await?;
        let cur = find_active_item(&view, name_or_id)?;
        let mut tomb = cur.plaintext.clone();
        tomb.deleted = true;
        tomb.deleted_at = None;
        tomb.updated_at = self.clock.now();
        tomb.fields.clear();
        tomb.notes = None;
        tomb.tags.clear();
        tomb.urls.clear();
        tomb.sections.clear();
        tomb.attachments.clear();
        self.write_version(&view, &cur.record.item_id, &tomb)
            .await
            .map(|_| ())
    }

    /// Moves an active or archived item to Trash (`deleted_at = Some(now)`),
    /// keeping its payload intact for restore.
    pub async fn trash_item(&self, vault: &VaultRef, name_or_id: &str) -> Result<ItemRecord> {
        let view = self.open_for_write(vault).await?;
        let cur = find_user_item(&view, name_or_id)?;
        if cur.plaintext.deleted || cur.plaintext.is_trashed() {
            return Err(Error::Protocol(format!(
                "{} is already trashed or deleted",
                cur.plaintext.name
            )));
        }
        let now = self.clock.now();
        let mut trashed = cur.plaintext.clone();
        trashed.deleted = false;
        trashed.deleted_at = Some(now);
        trashed.updated_at = now;
        self.write_version(&view, &cur.record.item_id, &trashed)
            .await
    }

    /// Restores a soft-deleted item from Trash back to active (or archived) state.
    pub async fn restore_trashed_item(
        &self,
        vault: &VaultRef,
        name_or_id: &str,
    ) -> Result<ItemRecord> {
        let view = self.open_for_write(vault).await?;
        let cur = find_trashed_item(&view, name_or_id)?;
        let mut restored = cur.plaintext.clone();
        restored.deleted = false;
        restored.deleted_at = None;
        restored.updated_at = self.clock.now();
        if !restored.kind.is_internal() {
            let mut items = Self::item_data(&view);
            items.insert(restored.name.clone(), item_data_of(&restored));
            self.evaluate_view_isolated(&view, &items, &[restored.name.as_str()])?;
        }
        self.write_version(&view, &cur.record.item_id, &restored)
            .await
    }

    /// Permanently purges a trashed item into a tombstone and deletes any
    /// own-repo blob metadata records associated with its attachments.
    pub async fn purge_trashed_item(
        &self,
        vault: &VaultRef,
        name_or_id: &str,
    ) -> Result<ItemRecord> {
        let view = self.open_for_write(vault).await?;
        let cur = find_trashed_item(&view, name_or_id)?;
        let blob_ids: Vec<String> = cur
            .plaintext
            .attachments
            .iter()
            .map(|a| a.blob_id.clone())
            .collect();
        let mut tomb = cur.plaintext.clone();
        tomb.deleted = true;
        tomb.deleted_at = None;
        tomb.updated_at = self.clock.now();
        tomb.fields.clear();
        tomb.notes = None;
        tomb.tags.clear();
        tomb.urls.clear();
        tomb.sections.clear();
        tomb.attachments.clear();
        let rec = self
            .write_version(&view, &cur.record.item_id, &tomb)
            .await?;
        for blob_id in blob_ids {
            let _ = self.delete_record(vault, nsid::BLOB, &blob_id).await;
        }
        Ok(rec)
    }

    /// Sets or clears an item's `favorite` flag.
    pub async fn set_item_favorite(
        &self,
        vault: &VaultRef,
        name_or_id: &str,
        favorite: bool,
    ) -> Result<ItemRecord> {
        let view = self.open_for_write(vault).await?;
        let cur = find_user_item(&view, name_or_id)?;
        if cur.plaintext.deleted || cur.plaintext.is_trashed() {
            return Err(Error::Protocol("cannot update a trashed item".into()));
        }
        let mut next = cur.plaintext.clone();
        next.favorite = favorite;
        next.updated_at = self.clock.now();
        self.write_version(&view, &cur.record.item_id, &next).await
    }

    /// Sets or clears an item's `archived` flag.
    pub async fn set_item_archived(
        &self,
        vault: &VaultRef,
        name_or_id: &str,
        archived: bool,
    ) -> Result<ItemRecord> {
        let view = self.open_for_write(vault).await?;
        let cur = find_user_item(&view, name_or_id)?;
        if cur.plaintext.deleted || cur.plaintext.is_trashed() {
            return Err(Error::Protocol("cannot archive a trashed item".into()));
        }
        let mut next = cur.plaintext.clone();
        next.archived = archived;
        next.updated_at = self.clock.now();
        self.write_version(&view, &cur.record.item_id, &next).await
    }

    /// Returns all verified historical versions of an item (oldest first),
    /// following a shared link if needed.
    pub async fn item_history(&self, vault: &VaultRef, name_or_id: &str) -> Result<Vec<ViewItem>> {
        let view = self.open_vault(vault).await?;
        let cur = find_any_item(&view, name_or_id)?;
        if let Some((target, id)) = trusted_link(&view, cur)? {
            let target_view = self.open_vault(&target).await?;
            let target_cur = linked_item(&target_view, &id)?;
            return Ok(target_view
                .item_versions(&target_cur.record.item_id)
                .to_vec());
        }
        Ok(view.item_versions(&cur.record.item_id).to_vec())
    }

    /// Restores an item to a verified historical version by appending a new
    /// version with its contents (never rewriting history).
    pub async fn restore_version(
        &self,
        vault: &VaultRef,
        name_or_id: &str,
        version: u64,
    ) -> Result<ItemRecord> {
        let view = self.open_for_write(vault).await?;
        let cur = find_any_item(&view, name_or_id)?;
        if let Some((target, id)) = trusted_link(&view, cur)? {
            let target_view = self.open_for_write(&target).await?;
            let target_cur = linked_item(&target_view, &id)?;
            return self
                .restore_version_in(&target_view, &target_cur.record.item_id, version)
                .await;
        }
        self.restore_version_in(&view, &cur.record.item_id, version)
            .await
    }

    async fn restore_version_in(
        &self,
        view: &VaultView,
        item_id: &str,
        version: u64,
    ) -> Result<ItemRecord> {
        let target = view
            .item_versions(item_id)
            .iter()
            .find(|v| v.record.version == version)
            .ok_or_else(|| Error::NotFound(format!("item {item_id} version {version}")))?;
        if target.plaintext.kind.is_internal() {
            return Err(Error::Protocol("cannot restore internal records".into()));
        }
        let mut restored = target.plaintext.clone();
        restored.deleted = false;
        restored.deleted_at = None;
        restored.updated_at = self.clock.now();
        if !restored.archived {
            let mut items = Self::item_data(view);
            items.insert(restored.name.clone(), item_data_of(&restored));
            self.evaluate_view_isolated(view, &items, &[restored.name.as_str()])?;
        }
        self.write_version(view, item_id, &restored).await
    }

    /// Lists items in `vault` that have competing concurrent branches at their
    /// winning version height.
    pub async fn list_conflicts(&self, vault: &VaultRef) -> Result<Vec<ItemConflict>> {
        let view = self.open_vault(vault).await?;
        let mut out = Vec::new();
        for (item_id, branches) in &view.conflicts {
            if branches.is_empty() {
                continue;
            }
            if let Some(winner) = view.latest.get(item_id) {
                out.push(ItemConflict {
                    item_id: item_id.clone(),
                    winner: winner.clone(),
                    branches: branches.clone(),
                });
            }
        }
        Ok(out)
    }

    /// Resolves a conflicting item by writing a new version (`winner + 1`)
    /// containing `chosen`.
    pub async fn resolve_conflict(
        &self,
        vault: &VaultRef,
        item_id: &str,
        chosen: RichItemInput,
    ) -> Result<ItemRecord> {
        if chosen.name.starts_with('.') || chosen.kind.is_internal() {
            return Err(Error::Protocol(
                "item names starting with '.' and dern.* types are reserved".into(),
            ));
        }
        let view = self.open_for_write(vault).await?;
        let cur = view.item_by_id(item_id)?;
        let mut items = Self::item_data(&view);
        if !chosen.archived {
            items.insert(
                chosen.name.clone(),
                ItemData {
                    kind: chosen.kind.clone(),
                    fields: chosen.fields.clone(),
                },
            );
            self.evaluate_view_isolated(&view, &items, &[chosen.name.as_str()])?;
        }
        let now = self.clock.now();
        let mut plaintext = ItemPlaintext::new(chosen.name, chosen.kind);
        plaintext.fields = chosen.fields;
        plaintext.notes = chosen.notes;
        plaintext.tags = chosen.tags;
        plaintext.favorite = chosen.favorite;
        plaintext.archived = chosen.archived;
        plaintext.urls = chosen.urls;
        plaintext.sections = chosen.sections;
        plaintext.attachments = chosen.attachments;
        plaintext.created_at = if cur.plaintext.created_at == 0 {
            now
        } else {
            cur.plaintext.created_at
        };
        plaintext.updated_at = now;
        self.write_version_resolving(&view, item_id, &plaintext)
            .await
    }

    /// Resolves a conflicting item by choosing one of the existing competing
    /// branches (identified by `branch_digest`) or the current winner.
    pub async fn resolve_conflict_with_branch(
        &self,
        vault: &VaultRef,
        item_id: &str,
        branch_digest: [u8; 32],
    ) -> Result<ItemRecord> {
        let view = self.open_for_write(vault).await?;
        let winner = view.item_by_id(item_id)?;
        let chosen = if winner.record.digest() == branch_digest {
            winner
        } else {
            view.item_conflicts(item_id)
                .iter()
                .find(|b| b.record.digest() == branch_digest)
                .ok_or_else(|| Error::NotFound(format!("conflict branch for item {item_id}")))?
        };
        let pt = &chosen.plaintext;
        let input = RichItemInput {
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
        drop(view);
        self.resolve_conflict(vault, item_id, input).await
    }

    // ─── Encrypted File Attachments ─────────────────────────────────────────

    /// Encrypts `data` into 64 KiB padded `XChaCha20-Poly1305` chunks under a
    /// fresh 256-bit key, uploads it to the PDS blob store, writes a signed
    /// `academy.rawkode.dern.blob` record, and appends the [`AttachmentRef`]
    /// to the item's encrypted plaintext.
    pub async fn upload_attachment(
        &self,
        vault: &VaultRef,
        item_name_or_id: &str,
        filename: &str,
        mime_type: &str,
        data: &[u8],
    ) -> Result<AttachmentRef> {
        item::validate_attachment_meta(filename, mime_type)?;
        let view = self.open_for_write(vault).await?;
        let cur = find_user_item(&view, item_name_or_id)?;
        if let Some((target_vault, id)) = trusted_link(&view, cur)? {
            let target_view = self.open_for_write(&target_vault).await?;
            let target_cur = linked_item(&target_view, &id)?;
            return self
                .upload_attachment_in(&target_view, target_cur, filename, mime_type, data)
                .await;
        }
        self.upload_attachment_in(&view, cur, filename, mime_type, data)
            .await
    }

    /// Attach only to the exact imported item, never to a shared link or
    /// another item with a matching display name.
    pub async fn attach_imported_file(
        &self,
        record: &ItemRecord,
        head: [u8; 32],
        filename: &str,
        mime_type: &str,
        data: &[u8],
    ) -> Result<AttachmentRef> {
        item::validate_attachment_meta(filename, mime_type)?;
        let vault = VaultRef::parse(&record.vault)?;
        let view = self.open_for_write(&vault).await?;
        if head != view.log.head().digest() {
            return Err(Error::NotAuthorized(
                "membership changed during import".into(),
            ));
        }
        let cur = view
            .latest
            .get(&record.item_id)
            .filter(|i| {
                !i.plaintext.deleted
                    && !i.plaintext.kind.is_internal()
                    && i.record.epoch == record.epoch
            })
            .ok_or_else(|| Error::Protocol("import target changed".into()))?;
        self.upload_attachment_in(&view, cur, filename, mime_type, data)
            .await
    }

    async fn upload_attachment_in(
        &self,
        view: &VaultView,
        cur: &ViewItem,
        filename: &str,
        mime_type: &str,
        data: &[u8],
    ) -> Result<AttachmentRef> {
        let item_id = &cur.record.item_id;
        let att = self
            .upload_blob_record(view, item_id, filename, mime_type, data)
            .await?;
        let now = self.clock.now();
        let mut next = cur.plaintext.clone();
        next.attachments.push(att.clone());
        next.updated_at = now;
        if next.created_at == 0 {
            next.created_at = now;
        }
        self.write_version(view, item_id, &next).await?;
        Ok(att)
    }

    /// Encrypts `data`, uploads it, and writes its signed blob record for
    /// `item_id`, returning the reference to add to the item's plaintext.
    async fn upload_blob_record(
        &self,
        view: &VaultView,
        item_id: &str,
        filename: &str,
        mime_type: &str,
        data: &[u8],
    ) -> Result<AttachmentRef> {
        self.require_item_writer(view)?;
        let now = self.clock.now();
        let blob_id = item::new_item_id();
        let ctx = BlobContext {
            vault: view.vault.as_str(),
            item_id,
            blob_id: &blob_id,
        };
        let encrypted = blob::encrypt_blob_chunks(&ctx, &mut Cursor::new(data))?;
        let uploaded = self
            .net
            .upload_blob(&view.vault, &encrypted.ciphertext)
            .await?;
        if uploaded.sha256 != encrypted.sha256_ciphertext {
            return Err(Error::Protocol("uploaded blob SHA-256 mismatch".into()));
        }
        let mut blob_rec = BlobRecord {
            ty: crate::records::types::BLOB.into(),
            vault: view.vault.as_str().into(),
            item_id: item_id.to_owned(),
            blob_id: blob_id.clone(),
            cid: uploaded.cid,
            blob: uploaded.blob_ref,
            chunk_size: BLOB_CHUNK_PAYLOAD_MAX as u64,
            chunk_count: encrypted.chunk_count,
            ciphertext_size: encrypted.ciphertext.len() as u64,
            sha256_ciphertext: Bytes::from(encrypted.sha256_ciphertext),
            created_at: now,
            author: self.author(),
            sig: Bytes::default(),
        };
        blob_rec.sig = self
            .me
            .device
            .signer()
            .sign(blob_rec.transcript().as_bytes());
        self.put_record(
            &view.vault,
            &Self::record(nsid::BLOB, blob_id.clone(), &blob_rec),
        )
        .await?;
        Ok(AttachmentRef {
            blob_id,
            filename: filename.to_owned(),
            mime_type: mime_type.to_owned(),
            size_bytes: encrypted.size_bytes,
            sha256_ciphertext: Bytes::from(encrypted.sha256_ciphertext),
            blob_key: Bytes::from(*encrypted.blob_key.expose()),
        })
    }

    /// Downloads, verifies (record signature + SHA-256 + chunk Poly1305 AEAD
    /// + domain AAD), and decrypts an item's attachment.
    pub async fn download_attachment(
        &self,
        vault: &VaultRef,
        item_name_or_id: &str,
        blob_id: &str,
    ) -> Result<(AttachmentRef, Zeroizing<Vec<u8>>)> {
        let view = self.open_vault(vault).await?;
        let cur = find_any_item(&view, item_name_or_id)?;
        if let Some((target_vault, id)) = trusted_link(&view, cur)? {
            let target_view = self.open_vault(&target_vault).await?;
            let target_cur = linked_item(&target_view, &id)?;
            return self
                .download_attachment_in(&target_view, target_cur, blob_id)
                .await;
        }
        self.download_attachment_in(&view, cur, blob_id).await
    }

    async fn download_attachment_in(
        &self,
        view: &VaultView,
        cur: &ViewItem,
        blob_id: &str,
    ) -> Result<(AttachmentRef, Zeroizing<Vec<u8>>)> {
        let att = cur
            .plaintext
            .attachments
            .iter()
            .find(|a| a.blob_id == blob_id)
            .cloned()
            .ok_or_else(|| Error::NotFound(format!("attachment {blob_id}")))?;
        // View verification already left out every item version whose
        // attachment metadata fails item::validate_attachment_meta, so the
        // reference is not refused again here and an export never fails on
        // it. Any caller that turns the filename into a local path must
        // still sanitise it there.
        let expected_sha = att.sha256_ciphertext.to_array::<32>("sha256_ciphertext")?;
        let key_bytes = Zeroizing::new(att.blob_key.to_array::<32>("blob_key")?);
        let snapshot = match self.trust.cached_snapshot(&view.vault).await? {
            Some(s) => s,
            None => self.net.snapshot(&view.vault, None).await?,
        };
        // Any member can publish a blob record under this rkey in their own
        // repo, and a forged one can match every field of the reference while
        // pointing at a blob that does not decrypt. Try each candidate through
        // to a decrypted plaintext, moving on to the next one when any step
        // fails, so a decoy cannot block the genuine record.
        let mut last_error = Error::NotFound(format!("blob record {blob_id}"));
        // Collected first: the iterator's closures are not `Send` across the
        // awaits below in every caller.
        let mut candidates: Vec<(&str, &RawRecord)> = snapshot
            .repos
            .iter()
            .flat_map(|repo| {
                repo.records
                    .iter()
                    .filter(|raw| raw.collection == nsid::BLOB && raw.rkey == blob_id)
                    .map(|raw| (repo.did.as_str(), raw))
            })
            .collect();
        // The item's own author most likely uploaded the attachment: try that
        // repo first.
        candidates.sort_by_key(|(repo_did, _)| *repo_did != cur.record.author.did);
        let ctx = BlobContext {
            vault: view.vault.as_str(),
            item_id: &cur.record.item_id,
            blob_id,
        };
        for (repo_did, raw) in candidates {
            let rec = match self
                .verified_blob_record(view, cur, blob_id, &expected_sha, repo_did, raw)
                .await
            {
                Ok(rec) => rec,
                Err(e) => {
                    last_error = e;
                    continue;
                }
            };
            let ciphertext = match self
                .net
                .get_blob(&view.vault, &rec.author.did, &rec.cid, Some(expected_sha))
                .await
            {
                Ok(ciphertext) => ciphertext,
                Err(e) => {
                    last_error = e;
                    continue;
                }
            };
            match blob::decrypt_blob_chunks(
                &ctx,
                &SymmetricKey::from_bytes(*key_bytes),
                &expected_sha,
                &ciphertext,
            ) {
                Ok(plain) => return Ok((att, plain)),
                Err(e) => last_error = e,
            }
        }
        Err(last_error)
    }

    /// Parses and verifies one candidate blob record for an attachment of
    /// `cur`: stored in its author's repo, bound to this vault, item and
    /// blob, holding the expected ciphertext digest and signed by a
    /// certified device of its author.
    async fn verified_blob_record(
        &self,
        view: &VaultView,
        cur: &ViewItem,
        blob_id: &str,
        expected_sha: &[u8; 32],
        repo_did: &str,
        raw: &RawRecord,
    ) -> Result<BlobRecord> {
        let rec: BlobRecord = raw.parse()?;
        if rec.author.did != repo_did
            || rec.vault != view.vault.as_str()
            || rec.item_id != cur.record.item_id
            || rec.blob_id != blob_id
        {
            return Err(Error::Protocol("blob record context mismatch".into()));
        }
        if rec.sha256_ciphertext.as_slice() != expected_sha.as_slice() {
            return Err(Error::Decrypt("blob record sha256 mismatch"));
        }
        let account = match self.verified_account(&rec.author.did).await {
            Ok(a) => a,
            Err(e @ Error::Port { .. }) => self.cached_account(&rec.author.did).await?.ok_or(e)?,
            Err(e) => return Err(e),
        };
        let device = account
            .any_device(&rec.author.device)
            .ok_or_else(|| Error::NotFound(format!("device {}", rec.author.device)))?;
        rec.verify(&device.public.sign)?;
        Ok(rec)
    }

    /// Removes an attachment reference from an item and deletes the
    /// `academy.rawkode.dern.blob` record when owned by this account.
    pub async fn delete_attachment(
        &self,
        vault: &VaultRef,
        item_name_or_id: &str,
        blob_id: &str,
    ) -> Result<ItemRecord> {
        let view = self.open_for_write(vault).await?;
        let cur = find_user_item(&view, item_name_or_id)?;
        if let Some((target_vault, id)) = trusted_link(&view, cur)? {
            let target_view = self.open_for_write(&target_vault).await?;
            let target_cur = linked_item(&target_view, &id)?;
            return self
                .delete_attachment_in(&target_view, target_cur, blob_id)
                .await;
        }
        self.delete_attachment_in(&view, cur, blob_id).await
    }

    async fn delete_attachment_in(
        &self,
        view: &VaultView,
        cur: &ViewItem,
        blob_id: &str,
    ) -> Result<ItemRecord> {
        let mut next = cur.plaintext.clone();
        let before = next.attachments.len();
        next.attachments.retain(|a| a.blob_id != blob_id);
        if next.attachments.len() == before {
            return Err(Error::NotFound(format!("attachment {blob_id}")));
        }
        next.updated_at = self.clock.now();
        let rec = self.write_version(view, &cur.record.item_id, &next).await?;
        let _ = self.delete_record(&view.vault, nsid::BLOB, blob_id).await;
        Ok(rec)
    }

    // ─── Offline Outbox, Search Index & Compaction ──────────────────────────

    /// Queues an item in the encrypted outbox without waiting for the network.
    ///
    /// `edited` is the id of the item the edit replaces and the version it
    /// was made from; a newer one is not overwritten but refused with
    /// [`Error::ItemChanged`]. Without it the write creates an item. A name
    /// another item has is refused with [`Error::NameTaken`]. An edit of an
    /// item whose last edit is still queued replaces that one, unless
    /// `replace_pending` is `false`: the caller must not replace a draft that
    /// is being published.
    pub async fn stage_item(
        &self,
        vault: &VaultRef,
        mut input: RichItemInput,
        edited: Option<(&str, u64)>,
        replace_pending: bool,
    ) -> Result<PendingWrite> {
        if input.name.trim().is_empty() || input.name.starts_with('.') || input.kind.is_internal() {
            return Err(Error::Protocol("invalid draft name or type".into()));
        }
        self.require_confirmed_authority(vault).await?;
        let view = self.read_vault(vault).await?;
        self.require_item_writer(&view)?;
        if !view.revocation_alerts.is_empty()
            || !view.expired_grants.is_empty()
            || has_pending_rotation(&self.trust, vault).await?
        {
            return Err(Error::NotAuthorized(
                "vault requires rotation before saving".into(),
            ));
        }
        let writes = self.pending_writes(Some(vault)).await?;
        let is_edited = |id: &str| edited.is_some_and(|(edited, _)| edited == id);
        let taken = find_active_or_archived_by_name(&view, &input.name)
            .is_some_and(|i| !is_edited(&i.record.item_id))
            || writes.iter().any(|w| {
                !is_edited(&w.item_id)
                    && matches!(&w.op, OfflineWriteOp::Upsert(pt) if pt.name == input.name)
            });
        if taken {
            return Err(Error::NameTaken(input.name));
        }
        let existing = edited
            .and_then(|(id, _)| view.latest.get(id))
            .filter(|i| !i.plaintext.deleted && !i.plaintext.is_trashed());
        let pending = writes.into_iter().find(|w| is_edited(&w.item_id));
        if existing.is_some_and(|i| i.plaintext.kind.is_internal()) {
            return Err(Error::Protocol(
                "edit shared links in their source vault".into(),
            ));
        }
        if let Some((_, version)) = edited
            && shown_version(existing, pending.as_ref())? != Some(version)
        {
            return Err(Error::ItemChanged(input.name));
        }
        if let Some(cur) = existing {
            input.attachments.clone_from(&cur.plaintext.attachments);
        }
        let pt = self.prepare_version(&view, existing, input, false, None)?;
        let write = if let Some(mut w) = pending {
            if !replace_pending
                || w.conflict.is_some()
                || !matches!(w.op, OfflineWriteOp::Upsert(_))
                || w.base_digest != existing.map(|e| e.record.digest())
            {
                return Err(Error::Protocol(
                    "Finish syncing or resolve the pending change before editing this item.".into(),
                ));
            }
            w.op = OfflineWriteOp::Upsert(pt);
            w
        } else {
            PendingWrite {
                id: format!("w-{}", item::new_item_id()),
                vault: vault.clone(),
                item_id: existing.map_or_else(item::new_item_id, |e| e.record.item_id.clone()),
                base_version: existing.map(|e| e.record.version),
                base_digest: existing.map(|e| e.record.digest()),
                created_at: self.clock.now(),
                synced: false,
                conflict: None,
                op: OfflineWriteOp::Upsert(pt),
            }
        };
        self.trust.enqueue_write(&write).await?;
        Ok(write)
    }

    /// Local display only. Drafts never enter verified history, sync cursors,
    /// high-water marks or the snapshot used for write authorization.
    pub async fn local_items(&self, vault: &VaultRef) -> Result<VaultView> {
        let mut view = self.read_vault(vault).await?;
        for w in self.pending_writes(Some(vault)).await? {
            let OfflineWriteOp::Upsert(pt) = &w.op else {
                continue;
            };
            if w.conflict.is_some()
                || pt.kind.is_internal()
                || pt.name.starts_with('.')
                || view.latest.get(&w.item_id).map(|e| e.record.digest()) != w.base_digest
                || find_active_or_archived_by_name(&view, &pt.name)
                    .is_some_and(|e| e.record.item_id != w.item_id)
            {
                continue;
            }
            let record = item::seal(
                &SealItem {
                    vault,
                    item_id: &w.item_id,
                    epoch: view.epoch(),
                    key: view.current_key()?,
                    version: next_version(w.base_version.unwrap_or(0))?,
                    prev: w.base_digest,
                    created_at: Some(w.created_at),
                    author: &self.author(),
                },
                self.me.device.signer(),
                pt,
            )?;
            view.latest.insert(
                w.item_id.clone(),
                ViewItem {
                    record,
                    plaintext: pt.clone(),
                },
            );
        }
        Ok(view)
    }

    /// Mobile search includes unacknowledged edits without mutating the verified index.
    pub async fn local_search(&self, query: &str) -> Result<Vec<IndexedItemMeta>> {
        let mut hits = self.search_items(None, query, false, false).await?;
        let writes = self.pending_writes(None).await?;
        if writes.is_empty() {
            return Ok(hits);
        }
        let needle = query.trim().to_lowercase();
        for vault in writes.iter().map(|w| &w.vault).collect::<BTreeSet<_>>() {
            let view = self.local_items(vault).await?;
            for w in writes.iter().filter(|w| w.vault == *vault) {
                let Some(i) = view.latest.get(&w.item_id) else {
                    continue;
                };
                if !matches!(&w.op, OfflineWriteOp::Upsert(pt) if *pt == i.plaintext) {
                    continue;
                }
                hits.retain(|m| m.vault != *vault || m.item_id != w.item_id);
                let m = indexed_meta_for(vault, &i.record, &i.plaintext);
                if !m.archived
                    && !m.trashed
                    && !i.plaintext.deleted
                    && (m.name.to_lowercase().contains(&needle)
                        || m.kind.as_str().to_lowercase().contains(&needle)
                        || m.username
                            .as_deref()
                            .is_some_and(|u| u.to_lowercase().contains(&needle))
                        || m.tags
                            .iter()
                            .chain(&m.urls)
                            .any(|x| x.to_lowercase().contains(&needle)))
                {
                    hits.push(m);
                }
            }
        }
        hits.sort_by_cached_key(|m| (!m.favorite, m.name.to_lowercase(), m.item_id.clone()));
        Ok(hits)
    }

    /// Queues an item mutation locally in the encrypted outbox when offline (or
    /// preparing an optimistic batch), capturing local `base_version` and
    /// `base_digest` if the item exists in cache.
    pub async fn queue_offline_write(
        &self,
        vault: &VaultRef,
        item_id: Option<&str>,
        op: OfflineWriteOp,
    ) -> Result<PendingWrite> {
        self.require_travel_accessible(vault).await?;
        self.require_confirmed_authority(vault).await?;
        if let OfflineWriteOp::Upsert(ref pt) = op
            && (pt.name.starts_with('.') || pt.kind.is_internal())
        {
            return Err(Error::Protocol(
                "item names starting with '.' and dern.* types are reserved".into(),
            ));
        }
        let cached_view = self.open_cached(vault).await?;
        let target_id = match item_id {
            Some(id) => id.to_owned(),
            None => item::new_item_id(),
        };
        let (base_version, base_digest) = cached_view
            .as_ref()
            .and_then(|v| v.latest.get(&target_id))
            .map_or((None, None), |cur| {
                (Some(cur.record.version), Some(cur.record.digest()))
            });
        let entry = PendingWrite {
            id: format!("w-{}", item::new_item_id()),
            vault: vault.clone(),
            item_id: target_id,
            op,
            base_version,
            base_digest,
            created_at: self.clock.now(),
            synced: false,
            conflict: None,
        };
        enqueue_outbox_write_in(&self.trust, &entry).await?;
        Ok(entry)
    }

    /// Returns all unsynced offline mutations in the outbox (optionally
    /// restricted to `vault`).
    pub async fn pending_writes(&self, vault: Option<&VaultRef>) -> Result<Vec<PendingWrite>> {
        pending_writes_in(&self.trust, vault).await
    }

    /// Flushes queued offline mutations against live vaults using optimistic
    /// concurrency (`base_version`/`base_digest` + `swapRecord` preconditions).
    /// Conflicting writes are flagged and retained in the outbox so user data
    /// is never silently overwritten.
    #[allow(clippy::too_many_lines)]
    pub async fn flush_outbox(&self, vault: Option<&VaultRef>) -> Result<OutboxFlushReport> {
        let travel = self.trust.travel_state().await?;
        if let Some(v) = vault {
            travel.require_vault_accessible(v)?;
        }
        let entries = self.pending_writes(vault).await?;
        let mut report = OutboxFlushReport::default();
        for mut entry in entries {
            if let Some(ref reason) = entry.conflict {
                report.conflicts.push(OutboxConflict {
                    write_id: entry.id.clone(),
                    item_id: entry.item_id.clone(),
                    reason: reason.clone(),
                });
                continue;
            }
            let view = match self.open_for_write(&entry.vault).await {
                Ok(v) => v,
                Err(e @ Error::Port { .. }) => {
                    report.deferred.push((entry.id.clone(), e.to_string()));
                    continue;
                }
                Err(e) => return Err(e),
            };
            self.require_item_writer(&view)?;
            let current = view.latest.get(&entry.item_id);
            // A previous request may have committed before the reply was lost.
            if let (Some(cur), OfflineWriteOp::Upsert(pt)) = (current, &entry.op)
                && cur.record.author == self.author()
                && cur.record.version == next_version(entry.base_version.unwrap_or(0))?
                && cur.plaintext == *pt
            {
                self.trust.mark_write_synced(&entry.id).await?;
                report.synced.push(entry.id.clone());
                continue;
            }
            let conflict_reason = match (entry.base_version, entry.base_digest, current) {
                (None, _, Some(cur)) => Some(format!(
                    "item {} already exists remotely at v{}",
                    entry.item_id, cur.record.version
                )),
                (Some(bv), bd, Some(cur))
                    if cur.record.version != bv || bd.is_some_and(|d| d != cur.record.digest()) =>
                {
                    Some(format!(
                        "concurrent remote update on {} (queued on v{}, remote at v{})",
                        entry.item_id, bv, cur.record.version
                    ))
                }
                (Some(bv), _, None) => Some(format!(
                    "item {} no longer exists remotely (queued on v{bv})",
                    entry.item_id
                )),
                // Writing on top of the winner would bury the other
                // branches (S28): keep the draft until the user picks one.
                (_, _, Some(cur))
                    if !cur.plaintext.kind.is_internal()
                        && !view.item_conflicts(&entry.item_id).is_empty() =>
                {
                    Some(format!(
                        "{} has unresolved conflicting versions; resolve them first",
                        entry.item_id
                    ))
                }
                _ if matches!(&entry.op, OfflineWriteOp::Upsert(pt) if find_active_or_archived_by_name(&view,&pt.name).is_some_and(|i| i.record.item_id != entry.item_id)) => {
                    Some("A different item now has this name.".into())
                }
                _ => None,
            };
            if let Some(reason) = conflict_reason {
                entry.conflict = Some(reason.clone());
                self.trust.enqueue_write(&entry).await?;
                report.conflicts.push(OutboxConflict {
                    write_id: entry.id.clone(),
                    item_id: entry.item_id.clone(),
                    reason,
                });
                continue;
            }
            let now = self.clock.now();
            let plaintext = match &entry.op {
                OfflineWriteOp::Upsert(pt) => {
                    let mut next = pt.clone();
                    next.created_at = current.map_or(
                        if next.created_at == 0 {
                            entry.created_at
                        } else {
                            next.created_at
                        },
                        |c| {
                            if c.plaintext.created_at == 0 {
                                now
                            } else {
                                c.plaintext.created_at
                            }
                        },
                    );
                    if next.updated_at == 0 {
                        next.updated_at = now;
                    }
                    if !next.archived && !next.deleted {
                        let mut items = Self::item_data(&view);
                        items.insert(next.name.clone(), item_data_of(&next));
                        self.evaluate_view_isolated(&view, &items, &[next.name.as_str()])?;
                    }
                    next
                }
                OfflineWriteOp::Trash => {
                    let cur = current.ok_or_else(|| {
                        Error::NotFound(format!("item {} to trash", entry.item_id))
                    })?;
                    let mut next = cur.plaintext.clone();
                    next.deleted = false;
                    next.deleted_at = Some(entry.created_at);
                    next.updated_at = now;
                    next
                }
                OfflineWriteOp::Restore => {
                    let cur = current.ok_or_else(|| {
                        Error::NotFound(format!("item {} to restore", entry.item_id))
                    })?;
                    let mut next = cur.plaintext.clone();
                    next.deleted = false;
                    next.deleted_at = None;
                    next.updated_at = now;
                    if !next.archived && !next.kind.is_internal() {
                        let mut items = Self::item_data(&view);
                        items.insert(next.name.clone(), item_data_of(&next));
                        self.evaluate_view_isolated(&view, &items, &[next.name.as_str()])?;
                    }
                    next
                }
                OfflineWriteOp::Delete => {
                    let cur = current.ok_or_else(|| {
                        Error::NotFound(format!("item {} to delete", entry.item_id))
                    })?;
                    let mut next = cur.plaintext.clone();
                    next.deleted = true;
                    next.deleted_at = None;
                    next.updated_at = now;
                    next.fields.clear();
                    next.notes = None;
                    next.tags.clear();
                    next.urls.clear();
                    next.sections.clear();
                    next.attachments.clear();
                    next
                }
                OfflineWriteOp::Purge => {
                    let cur = current.ok_or_else(|| {
                        Error::NotFound(format!("item {} to purge", entry.item_id))
                    })?;
                    let mut next = cur.plaintext.clone();
                    next.deleted = true;
                    next.deleted_at = None;
                    next.updated_at = now;
                    next.fields.clear();
                    next.notes = None;
                    next.tags.clear();
                    next.urls.clear();
                    next.sections.clear();
                    next.attachments.clear();
                    next
                }
            };
            let (version, prev) = match current {
                Some(cur) => (next_version(cur.record.version)?, Some(cur.record.digest())),
                None => (1, None),
            };
            let rec = item::seal(
                &SealItem {
                    vault: &view.vault,
                    item_id: &entry.item_id,
                    epoch: view.epoch(),
                    key: view.current_key()?,
                    version,
                    prev,
                    created_at: Some(now),
                    author: &self.author(),
                },
                self.me.device.signer(),
                &plaintext,
            )?;
            let raw = Self::record(
                nsid::ITEM,
                ItemRecord::rkey_for(&entry.item_id, version),
                &rec,
            );
            // Keep the old verified view + outbox readable through the upload.
            // Retire a draft only once the verified cache contains its record.
            match self
                .net
                .put_record_if_match(&entry.vault, &raw, RecordPrecondition::MustNotExist)
                .await
            {
                Ok(_) => {
                    let confirmed = self.open_for_write(&entry.vault).await;
                    match confirmed {
                        Ok(v)
                            if v.latest.get(&entry.item_id).is_some_and(|i| {
                                // Or written again under a new key.
                                i.record.digest() == rec.digest()
                                    || i.record.prev.as_ref().is_some_and(|prev| {
                                        prev.as_slice() == rec.digest().as_slice()
                                    })
                            }) => {}
                        Ok(_) | Err(Error::Port { .. }) => {
                            report
                                .deferred
                                .push((entry.id.clone(), "Awaiting verified sync".into()));
                            continue;
                        }
                        Err(e) => return Err(e),
                    }
                    self.trust.mark_write_synced(&entry.id).await?;
                    report.synced.push(entry.id.clone());
                }
                Err(Error::Port {
                    port: "conflict",
                    detail,
                }) => {
                    entry.conflict = Some(detail.clone());
                    self.trust.enqueue_write(&entry).await?;
                    report.conflicts.push(OutboxConflict {
                        write_id: entry.id.clone(),
                        item_id: entry.item_id.clone(),
                        reason: detail,
                    });
                }
                Err(e @ Error::Port { .. }) => {
                    report.deferred.push((entry.id.clone(), e.to_string()));
                }
                Err(e) => return Err(e),
            }
        }
        Ok(report)
    }

    /// Queries the fast encrypted local item index with structured filters.
    pub async fn query_items(&self, filter: &ItemIndexFilter) -> Result<Vec<IndexedItemMeta>> {
        query_items_in(&self.trust, filter).await
    }

    /// Searches the fast encrypted local item index by case-insensitive substring.
    pub async fn search_items(
        &self,
        vault: Option<&VaultRef>,
        query: &str,
        include_archived: bool,
        include_trashed: bool,
    ) -> Result<Vec<IndexedItemMeta>> {
        search_items_in(&self.trust, vault, query, include_archived, include_trashed).await
    }

    /// Authority-only compaction of superseded old-epoch records and of the
    /// versions under a tombstone older than `retention_secs`. The tombstone
    /// itself is kept. Only an owner's tombstone counts
    /// as expired, since a tombstone's age comes from its author's clock;
    /// a writer's tombstone over this owner's versions is adopted instead.
    /// Never prunes `MetaRecord` logs, signed recovery sets, or chains still
    /// referenced by non-owner items.
    #[allow(clippy::too_many_lines)]
    pub async fn compact_vault(
        &self,
        vault: &VaultRef,
        retention_secs: u64,
    ) -> Result<CompactionReport> {
        let view = self.open_for_write(vault).await?;
        self.require_authority_owner(&view)?;
        if has_pending_rotation(&self.trust, vault).await? {
            return Err(Error::Protocol(
                "cannot compact vault while a key rotation is pending".into(),
            ));
        }
        let snapshot = self
            .trust
            .cached_snapshot(vault)
            .await?
            .ok_or_else(|| Error::NotFound("cached snapshot".into()))?;
        let Some(own_repo) = snapshot.repos.iter().find(|r| r.did == self.me.did) else {
            return Ok(CompactionReport::default());
        };
        let current_epoch = view.epoch();
        let cutoff = self.clock.now().saturating_sub(retention_secs);

        let safe_owner_anchored: BTreeSet<&str> = view
            .latest
            .iter()
            .filter(|(_, cur)| {
                cur.record.epoch == current_epoch
                    && view
                        .log
                        .role_during(&cur.record.author.did, cur.record.epoch)
                        == Some(Role::Owner)
            })
            .map(|(id, _)| id.as_str())
            .collect();

        // A tombstone's age comes from its author's own clock, so only an
        // owner's tombstone is trusted to have passed the retention period.
        // A writer's tombstone becomes an owner's when a rotation re-encrypts
        // it or when compaction adopts it below. `deleted_at` marks an item
        // in Trash, which is not deleted, and every client clears it when
        // writing a tombstone, so it is ignored here.
        let expired_tombstones: BTreeSet<&str> = view
            .latest
            .iter()
            .filter(|(_, cur)| {
                cur.plaintext.deleted
                    && !cur.plaintext.kind.is_internal()
                    && view
                        .log
                        .role_during(&cur.record.author.did, cur.record.epoch)
                        == Some(Role::Owner)
                    && cur.record.created_at.unwrap_or(cur.plaintext.updated_at) <= cutoff
            })
            .map(|(id, _)| id.as_str())
            .collect();

        // A blob stays while any version that history keeps refers to it, so
        // restoring a version within retention still finds its attachments.
        // A blob's upload time says nothing about when it stopped being used.
        let live_blobs: BTreeSet<&str> = view
            .history
            .iter()
            .filter(|(id, _)| !expired_tombstones.contains(id.as_str()))
            .flat_map(|(_, versions)| versions)
            .filter(|i| !i.plaintext.deleted)
            .flat_map(|i| i.plaintext.attachments.iter().map(|a| a.blob_id.as_str()))
            .collect();

        let mut to_delete: Vec<(String, String, CompactionKind)> = Vec::new();
        for raw in &own_repo.records {
            match raw.collection.as_str() {
                nsid::ENVELOPE => {
                    if let Ok(env) = raw.parse::<crate::records::EnvelopeRecord>()
                        && env.epoch < current_epoch
                    {
                        to_delete.push((
                            raw.collection.clone(),
                            raw.rkey.clone(),
                            CompactionKind::Envelope,
                        ));
                    }
                }
                nsid::ITEM => {
                    if let Ok(rec) = raw.parse::<ItemRecord>() {
                        if expired_tombstones.contains(rec.item_id.as_str()) {
                            // The tombstone itself stays: without it, a copy
                            // of an older version in another member's repo
                            // would bring the item back, and other devices
                            // could not tell the item from a withheld one.
                            if view
                                .latest
                                .get(&rec.item_id)
                                .is_some_and(|cur| cur.record.digest() == rec.digest())
                            {
                                continue;
                            }
                            to_delete.push((
                                raw.collection.clone(),
                                raw.rkey.clone(),
                                CompactionKind::Tombstone,
                            ));
                        } else if rec.epoch < current_epoch
                            && safe_owner_anchored.contains(rec.item_id.as_str())
                        {
                            to_delete.push((
                                raw.collection.clone(),
                                raw.rkey.clone(),
                                CompactionKind::OldItemVersion,
                            ));
                        }
                    }
                }
                nsid::BLOB => {
                    if let Ok(blob_rec) = raw.parse::<BlobRecord>()
                        && !live_blobs.contains(blob_rec.blob_id.as_str())
                        && blob_rec.created_at <= cutoff
                    {
                        to_delete.push((
                            raw.collection.clone(),
                            raw.rkey.clone(),
                            CompactionKind::Blob,
                        ));
                    }
                }
                _ => {}
            }
        }

        let mut report = CompactionReport::default();
        for (collection, rkey, kind) in to_delete {
            self.delete_record(vault, &collection, &rkey).await?;
            match kind {
                CompactionKind::Envelope => report.deleted_envelopes += 1,
                CompactionKind::OldItemVersion => report.deleted_item_versions += 1,
                CompactionKind::Tombstone => report.purged_deleted_versions += 1,
                CompactionKind::Blob => report.deleted_blobs += 1,
            }
        }

        // A writer's tombstone over versions this owner holds is rewritten as
        // this owner's, so a later compaction can purge those versions once
        // the retention period has passed by this device's clock.
        let own_items: BTreeSet<String> = own_repo
            .records
            .iter()
            .filter(|raw| raw.collection == nsid::ITEM)
            .filter_map(|raw| raw.parse::<ItemRecord>().ok())
            .map(|rec| rec.item_id)
            .collect();
        let writer_tombstones: Vec<(String, ItemPlaintext)> = view
            .latest
            .iter()
            .filter(|(id, cur)| {
                cur.plaintext.deleted
                    && !cur.plaintext.kind.is_internal()
                    && cur.record.epoch == current_epoch
                    && view
                        .log
                        .role_during(&cur.record.author.did, cur.record.epoch)
                        != Some(Role::Owner)
                    && own_items.contains(id.as_str())
            })
            .map(|(id, cur)| (id.clone(), cur.plaintext.clone()))
            .collect();
        for (id, mut tomb) in writer_tombstones {
            tomb.deleted_at = None;
            tomb.updated_at = self.clock.now();
            self.write_version(&view, &id, &tomb).await?;
            report.adopted_tombstones += 1;
        }
        Ok(report)
    }

    pub(super) fn env_from_view(&self, view: &VaultView) -> Result<BTreeMap<String, String>> {
        let (evaluated, _warnings) =
            self.evaluate_view_isolated(view, &Self::item_data(view), &[])?;
        let env = if let Some(env) = evaluated.env {
            env
        } else {
            view.items()
                .values()
                .filter(|i| i.plaintext.kind.as_str() == ItemType::ENV)
                .filter(|i| view.is_owner_authored(i))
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
        name_or_id: &str,
        did: &str,
        role: Role,
        expires_at: Option<u64>,
    ) -> Result<VaultRef> {
        let view = self.open_for_write(vault).await?;
        let item = find_active_item(&view, name_or_id)?;
        let name = item.plaintext.name.as_str();
        if let Some((target, _)) = trusted_link(&view, item)? {
            self.share(&target, did, role, expires_at).await?;
            return Ok(target);
        }
        if item.plaintext.kind.is_internal() {
            return Err(Error::Protocol(format!("{name} cannot be shared")));
        }
        let mut downloaded_attachments = Vec::with_capacity(item.plaintext.attachments.len());
        for att in &item.plaintext.attachments {
            let (meta, bytes) = self
                .download_attachment_in(&view, item, &att.blob_id)
                .await?;
            downloaded_attachments.push((meta, bytes));
        }
        let share = self
            .create_vault(&format!("{}/{name}", view.name), SpacePolicy::Members, None)
            .await?;
        if let Some(cfg) = Self::config_of(&view) {
            self.put_config(&share, cfg.module, None).await?;
        }
        let plaintext = item.plaintext.clone();
        let shared = self
            .put_rich_item(
                &share,
                RichItemInput {
                    name: plaintext.name.clone(),
                    kind: plaintext.kind.clone(),
                    fields: plaintext.fields.clone(),
                    notes: plaintext.notes.clone(),
                    tags: plaintext.tags.clone(),
                    favorite: plaintext.favorite,
                    archived: plaintext.archived,
                    urls: plaintext.urls.clone(),
                    sections: plaintext.sections.clone(),
                    attachments: Vec::new(),
                },
            )
            .await?;
        for (meta, bytes) in downloaded_attachments {
            self.upload_attachment(
                &share,
                &shared.item_id,
                &meta.filename,
                &meta.mime_type,
                &bytes,
            )
            .await?;
        }
        self.share(&share, did, role, expires_at).await?;
        let now = self.clock.now();
        let mut link = ItemPlaintext::new(name, ItemType::internal(ItemType::LINK));
        link.fields = BTreeMap::from([
            ("vault".to_owned(), share.as_str().to_owned()),
            ("itemId".to_owned(), shared.item_id),
        ]);
        link.created_at = if plaintext.created_at == 0 {
            now
        } else {
            plaintext.created_at
        };
        link.updated_at = now;
        self.write_version(&view, &item.record.item_id, &link)
            .await?;
        Ok(share)
    }
}

/// The version [`Engine::local_items`] shows of an item: the one its queued
/// edit will get, or else the vault's own. `None` for an item that is gone.
fn shown_version(
    existing: Option<&ViewItem>,
    pending: Option<&PendingWrite>,
) -> Result<Option<u64>> {
    let drafted = pending.filter(|w| {
        w.conflict.is_none()
            && matches!(w.op, OfflineWriteOp::Upsert(_))
            && w.base_digest == existing.map(|e| e.record.digest())
    });
    match drafted {
        Some(w) => next_version(w.base_version.unwrap_or(0)).map(Some),
        None => Ok(existing.map(|e| e.record.version)),
    }
}

/// If `item` is a link to a shared item, its vault and item id. The id stays
/// the same when either item is renamed.
fn link_target(item: &ItemPlaintext) -> Option<(VaultRef, String)> {
    if item.kind.as_str() != ItemType::LINK {
        return None;
    }
    let vault = VaultRef::parse(item.fields.get("vault")?).ok()?;
    Some((vault, item.fields.get("itemId")?.clone()))
}

/// A link's target, if `item` is a link that may be followed: written by an
/// owner of this vault, pointing into a vault that owner is the authority of.
/// Anyone else's link would let a writer redirect reads and writes of an item
/// into a vault they control.
pub(super) fn trusted_link(
    view: &VaultView,
    item: &ViewItem,
) -> Result<Option<(VaultRef, String)>> {
    let Some((target, id)) = link_target(&item.plaintext) else {
        if item.plaintext.kind.as_str() == ItemType::LINK {
            return Err(Error::malformed("link", "missing vault or item id"));
        }
        return Ok(None);
    };
    let author = &item.record.author.did;
    if !view.is_owner_authored(item) || target.authority() != author {
        return Err(Error::NotAuthorized(format!(
            "link {} was not written by the owner of its target",
            item.plaintext.name
        )));
    }
    Ok(Some((target, id)))
}

/// The item `id` that a trusted link points to in its target vault `view`.
pub(super) fn linked_item<'a>(view: &'a VaultView, id: &str) -> Result<&'a ViewItem> {
    let item = view.item_by_id(id)?;
    if item.plaintext.deleted {
        return Err(Error::NotFound(format!("item id {id}")));
    }
    if item.plaintext.kind.is_internal() {
        return Err(Error::Protocol("links do not chain".into()));
    }
    Ok(item)
}

/// [`linked_item`], leaving out one that is archived or in the trash.
pub(super) fn linked_active_item<'a>(view: &'a VaultView, id: &str) -> Result<&'a ViewItem> {
    let item = linked_item(view, id)?;
    if item.plaintext.archived || item.plaintext.is_trashed() {
        return Err(Error::NotFound(format!("item {}", item.plaintext.name)));
    }
    Ok(item)
}

/// The version after `v`, refusing to grow past [`view::MAX_VERSION`].
/// How many times a create-only item write syncs again and retries after
/// finding its version already written by another device.
pub(super) const MAX_WRITE_CONFLICT_RETRIES: usize = 4;

/// What a write does about an item's competing branches.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Branches {
    /// Refuse the write while any branch is unresolved.
    Refuse,
    /// Write on top of the winner, superseding every branch: the user chose.
    Supersede,
}

/// [`Engine::import_items`] syncs again after this many items...
const BATCH_SYNC_EVERY_ITEMS: usize = 100;
/// ...or after this many seconds, whichever comes first.
const BATCH_SYNC_EVERY_SECS: u64 = 60;
/// Most bytes of records in one batch. A PDS takes a body of up to 1 MB.
const MAX_BATCH_BYTES: usize = 750_000;
/// Room for what surrounds each record in the request.
const BATCH_WRITE_OVERHEAD: usize = 256;
const _: () = assert!(BATCH_SYNC_EVERY_ITEMS <= crate::ports::MAX_BATCH_WRITES);

/// An item version sealed for [`Engine::import_items`] and not yet written.
struct SealedWrite {
    item: ViewItem,
    attachments: Vec<AttachmentRef>,
    raw: RawRecord,
    /// Bytes it takes in the request.
    size: usize,
}

impl SealedWrite {
    fn done(self) -> BatchWrite {
        BatchWrite {
            record: self.item.record,
            attachments: self.attachments,
        }
    }
}

/// How many of the first `max` entries can share a batch: a name that
/// repeats starts a new one, as it builds on the earlier write.
fn batch_len(items: &[BatchItem], max: usize) -> usize {
    let mut names = BTreeSet::new();
    items
        .iter()
        .take(max)
        .take_while(|e| names.insert(e.input.name.as_str()))
        .count()
}

/// Whether a result stops [`Engine::import_items`], rather than being about
/// the one entry.
fn ends_import(result: &Result<BatchWrite>) -> bool {
    result.as_ref().is_err_and(|e| !concerns_one_entry(e))
}

/// Whether an error of [`Engine::import_items`] is about its one entry, so
/// the import goes on.
pub(super) fn concerns_one_entry(error: &Error) -> bool {
    matches!(
        error,
        Error::Protocol(_) | Error::Malformed { .. } | Error::UnresolvedConflict { .. }
    )
}

/// Records a write in `view`, so later ones build on it without a sync.
fn add_to_view(view: &mut VaultView, written: ViewItem) {
    let item_id = written.record.item_id.clone();
    view.history
        .entry(item_id.clone())
        .or_default()
        .push(written.clone());
    view.conflicts.remove(&item_id);
    view.latest.insert(item_id, written);
}

/// `view` as it will be once `pending` is written.
fn with_pending(view: &VaultView, pending: &[SealedWrite]) -> VaultView {
    let mut view = view.clone();
    for write in pending {
        add_to_view(&mut view, write.item.clone());
    }
    view
}

pub(super) fn next_version(v: u64) -> Result<u64> {
    v.checked_add(1)
        .filter(|n| *n <= view::MAX_VERSION)
        .ok_or_else(|| Error::Protocol("item version limit reached".into()))
}

#[derive(Clone, Copy)]
enum CompactionKind {
    Envelope,
    OldItemVersion,
    Tombstone,
    Blob,
}

pub(super) fn item_data_of(pt: &ItemPlaintext) -> ItemData {
    ItemData {
        kind: pt.kind.clone(),
        fields: pt.fields.clone(),
    }
}

fn indexed_urls(pt: &ItemPlaintext) -> Vec<String> {
    let mut out = Vec::new();
    for binding in &pt.urls {
        if binding.mode != UrlMatchMode::Never && !binding.url.trim().is_empty() {
            out.push(binding.url.clone());
        }
    }
    if let Some(u) = pt.fields.get("url").filter(|s| !s.trim().is_empty())
        && !out.iter().any(|existing| existing == u)
    {
        out.push(u.clone());
    }
    out
}

pub(super) fn indexed_meta_for(
    vault: &VaultRef,
    rec: &ItemRecord,
    pt: &ItemPlaintext,
) -> IndexedItemMeta {
    IndexedItemMeta {
        vault: vault.clone(),
        item_id: rec.item_id.clone(),
        name: pt.name.clone(),
        kind: pt.kind.clone(),
        tags: pt.tags.clone(),
        urls: indexed_urls(pt),
        favorite: pt.favorite,
        archived: pt.archived,
        trashed: pt.is_trashed(),
        has_totp: pt.has_totp(),
        username: pt.username().map(ToOwned::to_owned),
        card_ending: pt.card_ending(),
        updated_at: pt.updated_at.max(rec.created_at.unwrap_or(0)),
    }
}

pub(super) fn find_active_or_archived_by_name<'a>(
    view: &'a VaultView,
    name: &str,
) -> Option<&'a ViewItem> {
    if let Some(&active) = view.items().get(name) {
        return Some(active);
    }
    view.archived_items()
        .into_iter()
        .find(|i| i.plaintext.name == name)
}

/// The active item with this name or this id. Names can repeat, in items two
/// devices made at once, so an id must find its own item and never the one
/// that shows under the same name.
fn find_active_item<'a>(view: &'a VaultView, name_or_id: &str) -> Result<&'a ViewItem> {
    let by_name = view.items().get(name_or_id).copied();
    let by_id = view.latest.get(name_or_id).filter(|item| {
        item.plaintext.is_active()
            && (!item.plaintext.kind.is_internal()
                || item.plaintext.kind.as_str() == ItemType::LINK)
    });
    match (by_name, by_id) {
        (Some(named), Some(item)) if named.record.item_id != item.record.item_id => {
            Err(Error::Protocol(format!(
                "{name_or_id} is the name of one item and the id of another"
            )))
        }
        (Some(item), _) | (None, Some(item)) => Ok(item),
        (None, None) => Err(Error::NotFound(format!("item {name_or_id}"))),
    }
}

pub(super) fn find_user_item<'a>(view: &'a VaultView, name_or_id: &str) -> Result<&'a ViewItem> {
    if let Some(&active) = view.items().get(name_or_id) {
        return Ok(active);
    }
    if let Some(arch) = view
        .archived_items()
        .into_iter()
        .find(|i| i.plaintext.name == name_or_id)
    {
        return Ok(arch);
    }
    if let Some(by_id) = view
        .latest
        .get(name_or_id)
        .filter(|i| !i.plaintext.deleted && !i.plaintext.kind.is_internal())
    {
        return Ok(by_id);
    }
    Err(Error::NotFound(format!("item {name_or_id}")))
}

fn find_trashed_item<'a>(view: &'a VaultView, name_or_id: &str) -> Result<&'a ViewItem> {
    if let Some(by_id) = view
        .latest
        .get(name_or_id)
        .filter(|i| i.plaintext.is_trashed() && !i.plaintext.kind.is_internal())
    {
        return Ok(by_id);
    }
    view.trashed_items()
        .into_iter()
        .find(|i| i.plaintext.name == name_or_id)
        .ok_or_else(|| Error::NotFound(format!("trashed item {name_or_id}")))
}

fn find_any_item<'a>(view: &'a VaultView, name_or_id: &str) -> Result<&'a ViewItem> {
    if let Some(&active) = view.items().get(name_or_id) {
        return Ok(active);
    }
    if let Some(by_id) = view
        .latest
        .get(name_or_id)
        .filter(|i| !i.plaintext.kind.is_internal())
    {
        return Ok(by_id);
    }
    view.latest
        .values()
        .find(|i| !i.plaintext.kind.is_internal() && i.plaintext.name == name_or_id)
        .ok_or_else(|| Error::NotFound(format!("item {name_or_id}")))
}
