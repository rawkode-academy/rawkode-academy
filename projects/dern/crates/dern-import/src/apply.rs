//! High-level `Engine` helpers to execute resolved imports and collect/restore
//! `.dern-backup` archives including encrypted file attachments and passkeys.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use dern_core::engine::{BatchAttachment, BatchItem, Engine};
use dern_core::item::ItemPlaintext;
use dern_core::passkey::item_passkeys;
use dern_core::ports::{Clock, Network, SpacePolicy, TrustStore};
use dern_core::schema::ItemData;
use dern_core::vault::VaultRef;
use dern_core::view::VaultView;

use crate::backup::{BackupHeader, BackupOptions, export_backup, import_backup};
use crate::error::{ImportError, Result};
use crate::fallback::{as_note, falls_back_to_notes};
use crate::model::{
    ImportBatch, ImportSource, ImportWarning, ImportedAttachment, ImportedItem, ImportedVault,
    WarningCode, import_source_ids, stored_passkey_ids,
};
use crate::preview::{DuplicatePolicy, ResolutionAction, ResolvedBatch, resolve_import_batch};

/// Options controlling how an [`ImportBatch`] is written into an [`Engine`].
#[derive(Debug, Clone)]
pub struct ApplyOptions {
    /// Explicitly approved existing destination for a single source vault.
    pub destination: Option<VaultRef>,
    /// Explicitly approved existing destinations keyed by source vault name,
    /// for imports with several source vaults. Each destination's name must
    /// match its source vault's name (callers rename the source vault first).
    pub destinations: BTreeMap<String, VaultRef>,
    /// Allow other members to receive this import at the approved reference.
    pub allow_shared: bool,
    /// Default policy when an imported item matches an existing item.
    pub duplicate_policy: DuplicatePolicy,
    /// Optional per-item overrides keyed by `(vault_name, item_name)`.
    pub per_item_overrides: BTreeMap<(String, String), DuplicatePolicy>,
    /// Space policy used when creating brand-new vaults (`Personal` or `Members`).
    pub new_vault_policy: SpacePolicy,
    /// When `true`, items rejected by a vault's CUE schema are recorded as warnings
    /// in [`ApplyReport::warnings`] instead of aborting the batch. Either way the
    /// rejections are found before anything is written.
    pub continue_on_item_error: bool,
}

impl Default for ApplyOptions {
    fn default() -> Self {
        Self {
            destination: None,
            destinations: BTreeMap::new(),
            allow_shared: false,
            duplicate_policy: DuplicatePolicy::CreateConflictCopy,
            per_item_overrides: BTreeMap::new(),
            new_vault_policy: SpacePolicy::Personal,
            continue_on_item_error: false,
        }
    }
}

/// Summary of items, vaults, attachments, and passkeys written into an [`Engine`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ApplyReport {
    /// Vault references created during this import.
    pub created_vaults: Vec<(String, VaultRef)>,
    /// Number of items created or updated.
    pub written_items: usize,
    /// Number of items skipped by [`DuplicatePolicy::Skip`].
    pub skipped_items: usize,
    /// Number of items an earlier run of this import already wrote unchanged.
    pub unchanged_items: usize,
    /// Number of items merged onto existing items.
    pub merged_items: usize,
    /// Number of attachments encrypted and uploaded via `Engine::upload_attachment`.
    pub uploaded_attachments: usize,
    /// Number of passkey credentials newly written (`#Passkey` or attached to `#Login`).
    pub imported_passkeys: usize,
    /// Non-fatal warnings encountered while applying items.
    pub warnings: Vec<ImportWarning>,
}

/// What an import would do, computed without writing anything.
#[derive(Debug)]
pub struct ImportPlan {
    /// Items to write per destination, with conflicts resolved.
    pub resolved: ResolvedBatch,
    /// Items the destination vaults' CUE types would reject, one warning each.
    pub rejected: Vec<ImportWarning>,
    /// Items those types would refuse as they are, which are imported as
    /// notes with every value kept, one warning each.
    pub converted: Vec<ImportWarning>,
    /// Existing vaults that will receive items, by source vault name.
    pub destinations: Vec<(String, VaultRef)>,
}

struct Target {
    vref: VaultRef,
    head: [u8; 32],
    configured: bool,
    view: VaultView,
}

#[derive(Default)]
struct Destinations {
    /// Keyed by lower-cased source vault name.
    vaults: BTreeMap<String, Target>,
    /// Existing items, tagged with the source vault name they will receive.
    items: Vec<(String, ItemPlaintext)>,
}

fn refuse(detail: &str) -> ImportError {
    ImportError::security("vault destination", detail)
}

const CONFIRM: &str =
    "confirm an exact vault reference and any sharing, or resolve outstanding revocations";

/// Whether an existing, own, unshared, non-personal vault can receive
/// `source` without an explicit destination: it has exactly the source
/// vault's name and is either empty or holds items an earlier run of this
/// import wrote (so a re-run reuses the vault it created).
fn reusable_vault(view: &VaultView, source: &ImportedVault) -> bool {
    if view.name != source.name {
        return false;
    }
    let empty = !view
        .items()
        .into_values()
        .chain(view.archived_items())
        .any(|i| !i.plaintext.kind.is_internal());
    empty || last_import(view, source).is_some()
}

/// When the latest item in `view` that an import of `source` wrote was last
/// written, or `None` if it has none.
pub(crate) fn last_import(view: &VaultView, source: &ImportedVault) -> Option<u64> {
    let base = |id: &str| id.split('#').next().unwrap_or(id).to_owned();
    let ours: BTreeSet<String> = source
        .items
        .iter()
        .flat_map(|i| import_source_ids(&i.plaintext))
        .map(base)
        .collect();
    view.items()
        .into_values()
        .chain(view.archived_items())
        .filter(|i| import_source_ids(&i.plaintext).any(|id| ours.contains(&base(id))))
        .map(|i| i.plaintext.updated_at)
        .max()
}

async fn preflight<N: Network, T: TrustStore, C: Clock>(
    engine: &Engine<N, T, C>,
    batch: &ImportBatch,
    options: &ApplyOptions,
) -> Result<Destinations> {
    let mut targets = Destinations::default();
    let names: BTreeMap<String, &ImportedVault> = batch
        .vaults
        .iter()
        .map(|v| (v.name.to_ascii_lowercase(), v))
        .collect();
    if names.len() != batch.vaults.len() || (options.destination.is_some() && names.len() != 1) {
        return Err(ImportError::security(
            "vault destination",
            "ambiguous source vault names or multiple sources for one target",
        ));
    }

    let mut explicit: BTreeMap<String, VaultRef> = BTreeMap::new();
    if let Some(v) = &options.destination {
        explicit.extend(names.keys().map(|k| (k.clone(), v.clone())));
    }
    for (source, vref) in &options.destinations {
        let key = source.to_ascii_lowercase();
        if !names.contains_key(&key) {
            return Err(refuse(
                "a destination names a vault that is not in the import",
            ));
        }
        if explicit.insert(key, vref.clone()).is_some() {
            return Err(refuse("a source vault has more than one destination"));
        }
    }

    for (key, vref) in &explicit {
        let view = engine.open_for_write(vref).await?;
        if !view.name.eq_ignore_ascii_case(key) {
            return Err(refuse("name differs from the approved reference"));
        }
        let own = vref.authority() == engine.identity().did;
        let shared = !own || view.log.members().len() != 1;
        if view.vault != *vref
            || !view.revocation_alerts.is_empty()
            || !view.expired_grants.is_empty()
            || (shared && !options.allow_shared)
        {
            return Err(refuse(CONFIRM));
        }
        add_target::<N, T, C>(&mut targets, key, names[key], vref.clone(), view);
    }

    if names.len() > explicit.len() {
        for vref in engine.list_vaults().await? {
            if explicit.values().any(|v| *v == vref) {
                continue;
            }
            let own = vref.authority() == engine.identity().did;
            let view = match engine.open_for_write(&vref).await {
                Ok(view) => view,
                // Another account's vault never receives items unless it was
                // named as the destination, so one that its owner deleted, or
                // whose host is down, does not stop the import.
                Err(_) if !own => continue,
                Err(e) => return Err(e.into()),
            };
            let key = view.name.to_ascii_lowercase();
            let Some(source) = names.get(&key).filter(|_| !explicit.contains_key(&key)) else {
                continue;
            };
            let shared = !own || view.log.members().len() != 1;
            if view.vault != vref
                || !view.revocation_alerts.is_empty()
                || !view.expired_grants.is_empty()
                || shared
                || (vref.skey() != dern_core::engine::PERSONAL_SKEY
                    && !reusable_vault(&view, source))
                || targets.vaults.contains_key(&key)
            {
                return Err(refuse(CONFIRM));
            }
            add_target::<N, T, C>(&mut targets, &key, source, vref, view);
        }
    }

    Ok(targets)
}

fn add_target<N: Network, T: TrustStore, C: Clock>(
    targets: &mut Destinations,
    key: &str,
    source: &ImportedVault,
    vref: VaultRef,
    view: VaultView,
) {
    for item in view.items().into_values().chain(view.archived_items()) {
        targets
            .items
            .push((source.name.clone(), item.plaintext.clone()));
    }
    let configured = Engine::<N, T, C>::config_of(&view).is_some();
    targets.vaults.insert(
        key.to_owned(),
        Target {
            head: view.log.head().digest(),
            vref,
            configured,
            view,
        },
    );
}

fn item_data(plaintext: &ItemPlaintext) -> ItemData {
    ItemData {
        kind: plaintext.kind.clone(),
        fields: plaintext.fields.clone(),
    }
}

/// Turns the items that a destination vault's types refuse into notes.
///
/// This happens before duplicates are resolved, so that a re-run compares
/// the same notes with the ones an earlier run wrote. Names are not settled
/// until then either, so items are checked under placeholder names.
fn convert_refused_items<'a, N: Network, T: TrustStore, C: Clock>(
    engine: &Engine<N, T, C>,
    batch: &'a ImportBatch,
    targets: &Destinations,
) -> Result<(Cow<'a, ImportBatch>, Vec<ImportWarning>)> {
    let mut batch = Cow::Borrowed(batch);
    let mut converted = Vec::new();
    if !falls_back_to_notes(batch.source) {
        return Ok((batch, converted));
    }
    for index in 0..batch.vaults.len() {
        let vault = &batch.vaults[index];
        let Some(target) = targets.vaults.get(&vault.name.to_ascii_lowercase()) else {
            continue;
        };
        let placeholder = |i: usize| format!("dern-import-candidate-{i}");
        let candidates = vault
            .items
            .iter()
            .enumerate()
            .map(|(i, item)| (placeholder(i), item_data(&item.plaintext)))
            .collect();
        let refused = engine.import_rejections(Some(&target.view), None, &candidates)?;
        if refused.is_empty() {
            continue;
        }
        let notes: BTreeMap<usize, ItemPlaintext> = vault
            .items
            .iter()
            .enumerate()
            .filter(|(i, _)| refused.contains(&placeholder(*i)))
            .filter_map(|(i, item)| Some((i, as_note(&item.plaintext)?)))
            .collect();
        // A vault without a note type keeps refusing them as what they are.
        let candidates = notes
            .iter()
            .map(|(i, note)| (placeholder(*i), item_data(note)))
            .collect();
        let refused = engine.import_rejections(Some(&target.view), None, &candidates)?;
        for (i, note) in notes {
            if refused.contains(&placeholder(i)) {
                continue;
            }
            let item = &mut batch.to_mut().vaults[index].items[i];
            converted.push(ImportWarning::new(
                Some(&item.vault_name),
                Some(&note.name),
                WarningCode::FallbackType,
                format!(
                    "does not fit the vault's {} type; imported as a note with every value kept",
                    item.plaintext.kind
                ),
            ));
            item.plaintext = note;
        }
    }
    Ok((batch, converted))
}

/// Takes out of `batch` the items that an earlier import wrote and that are in
/// the destination's trash now, unless the source has a newer one in use.
/// Returns what happened to them: nothing. Trashed items take no part in
/// duplicate matching, so each run would otherwise write them again.
fn leave_in_trash(
    batch: &mut Cow<'_, ImportBatch>,
    targets: &Destinations,
) -> Vec<(String, String, ResolutionAction)> {
    let mut left = Vec::new();
    if !batch.source.is_password_manager() {
        return left;
    }
    for index in 0..batch.vaults.len() {
        let Some(target) = targets
            .vaults
            .get(&batch.vaults[index].name.to_ascii_lowercase())
        else {
            continue;
        };
        let trashed: BTreeMap<&str, u64> = target
            .view
            .trashed_items()
            .into_iter()
            .flat_map(|i| import_source_ids(&i.plaintext).map(|id| (id, i.plaintext.updated_at)))
            .collect();
        let in_use: BTreeSet<&str> = target
            .view
            .items()
            .into_values()
            .chain(target.view.archived_items())
            .flat_map(|i| import_source_ids(&i.plaintext))
            .collect();
        let stays = |item: &ImportedItem| {
            item.source_id().is_some_and(|id| {
                !in_use.contains(id)
                    && trashed.get(id).is_some_and(|written| {
                        item.plaintext.deleted_at.is_some() || item.plaintext.updated_at <= *written
                    })
            })
        };
        if !batch.vaults[index].items.iter().any(stays) {
            continue;
        }
        let vault = &mut batch.to_mut().vaults[index];
        let name = vault.name.clone();
        vault.items.retain(|item| {
            let stay = stays(item);
            if stay {
                left.push((
                    name.clone(),
                    item.plaintext.name.clone(),
                    ResolutionAction::Unchanged,
                ));
            }
            !stay
        });
    }
    left
}

/// Resolves `batch` against its destinations and checks every item to write
/// against the destination vaults' CUE types, without writing anything.
async fn plan<N: Network, T: TrustStore, C: Clock>(
    engine: &Engine<N, T, C>,
    batch: &ImportBatch,
    options: &ApplyOptions,
) -> Result<(Destinations, ImportPlan)> {
    let targets = preflight(engine, batch, options).await?;
    let (mut batch, converted) = convert_refused_items(engine, batch, &targets)?;
    let in_trash = leave_in_trash(&mut batch, &targets);
    let mut resolved = resolve_import_batch(
        &batch,
        &targets.items,
        options.duplicate_policy,
        &options.per_item_overrides,
    )?;

    resolved.actions.extend(in_trash);

    let mut rejected = Vec::new();
    for vault in &mut resolved.vaults {
        let target = targets.vaults.get(&vault.name.to_ascii_lowercase());
        let mut candidates = BTreeMap::new();
        for item in &vault.items {
            candidates.insert(item.plaintext.name.clone(), item_data(&item.plaintext));
        }
        let bad = engine.import_rejections(
            target.map(|t| &t.view),
            vault.config.as_ref(),
            &candidates,
        )?;
        if bad.is_empty() {
            continue;
        }
        for item in vault
            .items
            .iter()
            .filter(|i| bad.contains(&i.plaintext.name))
        {
            rejected.push(ImportWarning::new(
                Some(&vault.name),
                Some(&item.plaintext.name),
                WarningCode::MalformedField,
                format!(
                    "rejected by the destination vault's {} type; not imported",
                    item.plaintext.kind
                ),
            ));
        }
        vault.items.retain(|i| !bad.contains(&i.plaintext.name));
        let vault_name = vault.name.clone();
        resolved
            .actions
            .retain(|(v, n, _)| !(*v == vault_name && bad.contains(n)));
    }
    resolved.vaults.retain(|v| !v.items.is_empty());

    let destinations = batch
        .vaults
        .iter()
        .filter_map(|v| {
            targets
                .vaults
                .get(&v.name.to_ascii_lowercase())
                .map(|t| (v.name.clone(), t.vref.clone()))
        })
        .collect();
    Ok((
        targets,
        ImportPlan {
            resolved,
            rejected,
            converted,
            destinations,
        },
    ))
}

/// Computes what [`apply_import`] would do: the resolved items, the items the
/// destination vaults' CUE types would reject or turn into notes, and the
/// existing destinations.
/// Writes nothing.
pub async fn plan_import<N: Network, T: TrustStore, C: Clock>(
    engine: &Engine<N, T, C>,
    batch: &ImportBatch,
    options: &ApplyOptions,
) -> Result<ImportPlan> {
    Ok(plan(engine, batch, options).await?.1)
}

/// Applies `batch` into `engine`, creating missing vaults, resolving duplicates,
/// writing rich items, attaching passkeys, and uploading encrypted attachments.
///
/// Every item is checked against the destination vaults' CUE types before the
/// first write. An item from another password manager that its type refuses is
/// imported as a note with every value kept; any other rejection aborts with
/// [`ImportError::SchemaRejected`] unless
/// [`ApplyOptions::continue_on_item_error`] is set. Re-running an interrupted
/// import converges: items recorded with the same source identity are not
/// written again, and vaults created by the earlier run are reused.
pub async fn apply_import<N: Network, T: TrustStore, C: Clock>(
    engine: &Engine<N, T, C>,
    batch: &ImportBatch,
    options: &ApplyOptions,
) -> Result<ApplyReport> {
    apply_import_with(engine, batch, options, &mut |_| Ok(())).await
}

/// [`apply_import`] with `before_write` called with each item's position
/// before it is written (a test seam to interrupt an import part-way).
async fn apply_import_with<N: Network, T: TrustStore, C: Clock>(
    engine: &Engine<N, T, C>,
    batch: &ImportBatch,
    options: &ApplyOptions,
    before_write: &mut (dyn FnMut(usize) -> Result<()> + Send),
) -> Result<ApplyReport> {
    let (targets, plan) = plan(engine, batch, options).await?;
    if !plan.rejected.is_empty() && !options.continue_on_item_error {
        return Err(ImportError::SchemaRejected(plan.rejected));
    }

    let mut report = ApplyReport {
        warnings: batch.warnings.clone(),
        ..ApplyReport::default()
    };
    report.warnings.extend(plan.converted.iter().cloned());
    report.warnings.extend(plan.rejected.iter().cloned());
    for (_, _, action) in &plan.resolved.actions {
        match action {
            ResolutionAction::Skip => report.skipped_items += 1,
            ResolutionAction::Unchanged => report.unchanged_items += 1,
            ResolutionAction::Merge => report.merged_items += 1,
            ResolutionAction::Create
            | ResolutionAction::CreateConflictCopy
            | ResolutionAction::Overwrite => {}
        }
    }

    let mut position = 0usize;
    for vault in &plan.resolved.vaults {
        let vault_key = vault.name.to_ascii_lowercase();
        let (vref, head, configured) = if let Some(t) = targets.vaults.get(&vault_key) {
            (t.vref.clone(), t.head, t.configured)
        } else {
            let created = engine
                .create_vault(&vault.name, options.new_vault_policy, None)
                .await?;
            let view = engine.open_for_write(&created).await?;
            if created.authority() != engine.identity().did
                || view.log.members().len() != 1
                || view.name != vault.name
            {
                return Err(ImportError::security(
                    "new vault",
                    "unexpected owner, name or membership",
                ));
            }
            report
                .created_vaults
                .push((vault.name.clone(), created.clone()));
            (created, view.log.head().digest(), false)
        };

        if let Some(cfg) = &vault.config
            && !configured
        {
            engine.import_config(&vref, cfg.clone(), head).await?;
        }

        let before: BTreeMap<&str, BTreeSet<String>> = targets
            .items
            .iter()
            .filter(|(vn, _)| vn.eq_ignore_ascii_case(&vault.name))
            .map(|(_, pt)| (pt.name.as_str(), stored_passkey_ids(pt)))
            .collect();

        // One sync for the whole vault instead of one per item. Items are
        // gathered until the end or until `before_write` refuses one; what
        // was gathered is still written, so an interrupted run leaves exactly
        // the items before the interruption.
        let mut batch = Vec::with_capacity(vault.items.len());
        let mut pending = Vec::with_capacity(vault.items.len());
        let mut interrupted = None;
        for item in &vault.items {
            if let Err(e) = before_write(position) {
                interrupted = Some(e);
                break;
            }
            position += 1;
            pending.push(stored_passkey_ids(&item.with_attached_passkeys()?));
            batch.push(BatchItem {
                input: item.to_rich_item_input()?,
                source: Some(item.plaintext.clone()),
                attachments: item
                    .attachments
                    .iter()
                    .map(|att| BatchAttachment {
                        filename: att.filename.clone(),
                        mime_type: att.mime_type.clone(),
                        data: att.bytes.clone(),
                    })
                    .collect(),
            });
        }

        if !batch.is_empty() {
            let results = engine.import_items(&vref, Some(head), &batch).await?;
            record_batch_results(
                &mut report,
                &vault.name,
                &before,
                &batch,
                &pending,
                results,
                options,
            )?;
        }
        if let Some(e) = interrupted {
            return Err(e);
        }
    }

    Ok(report)
}

/// Adds the outcome of one [`Engine::import_items`] batch to `report`. A
/// batch that stops early ends with the error that stopped it, which is
/// returned here.
fn record_batch_results(
    report: &mut ApplyReport,
    vault_name: &str,
    before: &BTreeMap<&str, BTreeSet<String>>,
    batch: &[BatchItem],
    pending: &[BTreeSet<String>],
    results: Vec<dern_core::Result<dern_core::engine::BatchWrite>>,
    options: &ApplyOptions,
) -> Result<()> {
    for ((entry, written_ids), result) in batch.iter().zip(pending).zip(results) {
        let item_name = entry.input.name.as_str();
        match result {
            Ok(write) => {
                report.written_items += 1;
                report.uploaded_attachments += write.attachments.len();
                let previous = before.get(item_name);
                report.imported_passkeys += written_ids
                    .iter()
                    .filter(|id| previous.is_none_or(|p| !p.contains(*id)))
                    .count();
            }
            Err(dern_core::Error::Protocol(reason))
                if options.continue_on_item_error && reason.starts_with("CUE:") =>
            {
                report.warnings.push(ImportWarning::new(
                    Some(vault_name),
                    Some(item_name),
                    WarningCode::MalformedField,
                    "skipped item rejected by vault schema",
                ));
            }
            Err(e) if report.written_items > 0 => {
                return Err(ImportError::Interrupted {
                    written: report.written_items,
                    source: e,
                });
            }
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

/// Collects all readable vaults, CUE configs, rich items, passkeys, and decrypted
/// attachments from `engine` into an [`ImportBatch`] ready for `.dern-backup` export.
///
/// A vault of another account that cannot be read, because its owner deleted it
/// for example, is left out with a warning, so that it cannot keep this
/// account from backing up its own. An unreadable vault of its own is an error.
pub async fn collect_engine_batch<N: Network, T: TrustStore, C: Clock>(
    engine: &Engine<N, T, C>,
) -> Result<ImportBatch> {
    let mut batch = ImportBatch::new(ImportSource::DernBackup);
    for vref in engine.list_vaults().await? {
        match collect_vault(engine, &vref, &mut batch).await {
            Err(e) if vref.authority() != engine.identity().did => {
                batch.warnings.push(ImportWarning::new(
                    Some(vref.as_str()),
                    None::<String>,
                    WarningCode::PossiblyIncomplete,
                    format!("left out this vault of another account: {e}"),
                ));
            }
            other => other?,
        }
    }
    Ok(batch)
}

/// Collect exactly one vault by reference, without opening unrelated vaults.
pub async fn collect_vault_batch<N: Network, T: TrustStore, C: Clock>(
    engine: &Engine<N, T, C>,
    target: &VaultRef,
) -> Result<ImportBatch> {
    let mut batch = ImportBatch::new(ImportSource::DernBackup);
    collect_vault(engine, target, &mut batch).await?;
    Ok(batch)
}

/// Adds one vault to `batch`, whole or, on an error, not at all.
async fn collect_vault<N: Network, T: TrustStore, C: Clock>(
    engine: &Engine<N, T, C>,
    vref: &VaultRef,
    batch: &mut ImportBatch,
) -> Result<()> {
    let view = engine.open_vault(vref).await?;
    if view.vault != *vref {
        return Err(ImportError::security(
            "backup",
            "unexpected vault reference",
        ));
    }
    // The caller must learn that an export may lack items: a missing one
    // cannot be told from one that never existed once the copy is restored.
    batch.warnings.extend(view.warnings.iter().map(|w| {
        ImportWarning::new(
            Some(view.name.as_str()),
            None::<String>,
            WarningCode::PossiblyIncomplete,
            w.as_str(),
        )
    }));
    let mut vault = ImportedVault::new(view.name.clone());
    vault.config = Engine::<N, T, C>::config_of(&view).map(|c| c.module);

    for view_item in view.latest.values() {
        let pt = &view_item.plaintext;
        if pt.deleted || pt.kind.is_internal() {
            continue;
        }
        let mut clean_pt = pt.clone();
        let att_refs = std::mem::take(&mut clean_pt.attachments);
        let mut imported = ImportedItem::new(view.name.clone(), clean_pt);
        if pt.has_passkey() {
            imported.passkeys = item_passkeys(pt)?;
        }
        for att_ref in att_refs {
            let (meta, bytes) = engine
                .download_attachment(vref, &view_item.record.item_id, &att_ref.blob_id)
                .await?;
            imported.attachments.push(ImportedAttachment::new(
                &meta.filename,
                Some(&meta.mime_type),
                bytes,
            )?);
        }
        vault.items.push(imported);
    }
    batch.vaults.push(vault);
    Ok(())
}

/// Exports the entire readable state of `engine` (vaults, configs, rich items,
/// passkeys, and encrypted attachments) into a sealed `.dern-backup` archive.
pub async fn export_engine_backup<N: Network, T: TrustStore, C: Clock>(
    engine: &Engine<N, T, C>,
    backup_password: &str,
    options: &BackupOptions,
) -> Result<Vec<u8>> {
    let batch = collect_engine_batch(engine).await?;
    export_backup(&batch, backup_password, options)
}

/// Decrypts a `.dern-backup` archive and restores its vaults, configs, items,
/// passkeys, and attachments into `engine`.
pub async fn restore_engine_backup<N: Network, T: TrustStore, C: Clock>(
    engine: &Engine<N, T, C>,
    backup_bytes: &[u8],
    backup_password: &str,
    options: &ApplyOptions,
) -> Result<(BackupHeader, ApplyReport)> {
    let (header, batch) = import_backup(backup_bytes, backup_password)?;
    let report = apply_import(engine, &batch, options).await?;
    Ok((header, report))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use dern_core::engine::Engine;
    use dern_core::ports::SystemClock;
    use dern_core::ports::memory::{MemoryClient, MemoryNetwork, MemoryTrust};
    use zeroize::Zeroizing;

    use super::{ApplyOptions, apply_import, apply_import_with};
    use crate::error::ImportError;
    use crate::model::{ImportBatch, ImportedAttachment};
    use crate::onepux::import_1password_csv;
    use crate::preview::DuplicatePolicy;

    type TestEngine = Engine<MemoryClient, MemoryTrust, SystemClock>;

    async fn engine(net: &MemoryNetwork) -> TestEngine {
        Engine::test_account(
            net.client("did:plc:alice", "alice.test"),
            MemoryTrust::default(),
            SystemClock,
            "workstation",
        )
        .await
        .unwrap()
        .0
    }

    fn batch() -> ImportBatch {
        let mut batch = import_1password_csv(
            "Title,Url,Username,Password,Vault,Type\n\
             GitHub,https://github.com,alice,gh-pw,Personal,Login\n\
             GitLab,https://gitlab.com,alice,gl-pw,Personal,Login\n\
             Bank,https://bank.example,alice,bank-pw,Personal,Login\n\
             Deploy Key,,,deploy-secret,Work,Password\n\
             Jira,https://jira.example,alice,jira-pw,Work,Login\n\
             Wiki,https://wiki.example,alice,wiki-pw,Work,Login\n",
        )
        .unwrap();
        let wiki = batch.vaults[1].items.last_mut().unwrap();
        wiki.attachments.push(
            ImportedAttachment::new(
                "runbook.txt",
                None,
                Zeroizing::new(b"synthetic runbook".to_vec()),
            )
            .unwrap(),
        );
        batch
    }

    /// Every vault's items: name -> (type, fields, sections, attachment names).
    async fn snapshot(
        engine: &TestEngine,
    ) -> BTreeMap<String, BTreeMap<String, (String, String, String, Vec<String>)>> {
        let mut out = BTreeMap::new();
        for vref in engine.list_vaults().await.unwrap() {
            let view = engine.open_vault(&vref).await.unwrap();
            let items = view
                .items()
                .into_iter()
                .filter(|(_, i)| !i.plaintext.kind.is_internal())
                .map(|(name, i)| {
                    let pt = &i.plaintext;
                    (
                        name.to_owned(),
                        (
                            pt.kind.as_str().to_owned(),
                            format!("{:?}", pt.fields),
                            format!("{:?}", pt.sections),
                            pt.attachments.iter().map(|a| a.filename.clone()).collect(),
                        ),
                    )
                })
                .collect();
            out.insert(view.name.clone(), items);
        }
        out
    }

    #[tokio::test]
    async fn interrupted_import_resumes_to_the_same_result_without_duplicates() {
        let options = ApplyOptions {
            duplicate_policy: DuplicatePolicy::CreateConflictCopy,
            ..ApplyOptions::default()
        };

        let clean_net = MemoryNetwork::new();
        let clean = engine(&clean_net).await;
        let report = apply_import(&clean, &batch(), &options).await.unwrap();
        assert_eq!(report.written_items, 6);
        let expected = snapshot(&clean).await;

        for fail_at in [1usize, 4, 5] {
            let net = MemoryNetwork::new();
            let resumed = engine(&net).await;
            let err = apply_import_with(&resumed, &batch(), &options, &mut |position| {
                if position == fail_at {
                    Err(ImportError::Unsupported("injected write failure".into()))
                } else {
                    Ok(())
                }
            })
            .await
            .unwrap_err();
            assert!(matches!(err, ImportError::Unsupported(_)));

            // The re-run reuses the vault the first run created and writes
            // only what is missing.
            let rerun = apply_import(&resumed, &batch(), &options).await.unwrap();
            assert_eq!(rerun.unchanged_items, fail_at);
            assert_eq!(rerun.written_items, 6 - fail_at);
            assert!(rerun.created_vaults.len() <= 1);
            let got = snapshot(&resumed).await;
            assert_eq!(got, expected, "resume after failing at item {fail_at}");
            assert!(
                got.values()
                    .flat_map(|items| items.keys())
                    .all(|name| !name.contains("(imported"))
            );

            // A third run has nothing left to do.
            let again = apply_import(&resumed, &batch(), &options).await.unwrap();
            assert_eq!(again.written_items, 0);
            assert_eq!(again.unchanged_items, 6);
            assert_eq!(again.uploaded_attachments, 0);
            assert_eq!(snapshot(&resumed).await, expected);
        }
    }

    #[tokio::test]
    async fn rerun_uploads_attachments_missing_after_an_interrupted_write() {
        let options = ApplyOptions::default();
        let net = MemoryNetwork::new();
        let engine = engine(&net).await;
        let mut first = batch();
        // Simulate a run that stopped after writing the item but before its file.
        let wiki = first.vaults[1].items.last_mut().unwrap();
        let file = wiki.attachments.pop().unwrap();
        apply_import(&engine, &first, &options).await.unwrap();
        drop(file);

        let rerun = apply_import(&engine, &batch(), &options).await.unwrap();
        assert_eq!(rerun.written_items, 1);
        assert_eq!(rerun.uploaded_attachments, 1);
        assert_eq!(rerun.unchanged_items, 5);
        let again = apply_import(&engine, &batch(), &options).await.unwrap();
        assert_eq!(again.unchanged_items, 6);
        assert_eq!(again.uploaded_attachments, 0);
    }

    #[tokio::test]
    async fn several_source_vaults_map_to_explicit_destinations() {
        let net = MemoryNetwork::new();
        let engine = engine(&net).await;
        let work = engine
            .create_vault("Work", dern_core::ports::SpacePolicy::Personal, None)
            .await
            .unwrap();
        let personal = engine
            .list_vaults()
            .await
            .unwrap()
            .into_iter()
            .find(|v| v.skey() == dern_core::engine::PERSONAL_SKEY)
            .unwrap();
        // A non-empty, hand-made "Work" vault is not reused without approval.
        engine
            .put_rich_item(
                &work,
                dern_core::engine::RichItemInput {
                    name: "Mine".into(),
                    kind: dern_core::item::ItemType::parse("#Secret").unwrap(),
                    fields: BTreeMap::from([("value".into(), "x".into())]),
                    notes: None,
                    tags: Vec::new(),
                    favorite: false,
                    archived: false,
                    urls: Vec::new(),
                    sections: Vec::new(),
                    attachments: Vec::new(),
                },
            )
            .await
            .unwrap();
        assert!(matches!(
            apply_import(&engine, &batch(), &ApplyOptions::default()).await,
            Err(ImportError::Security { .. })
        ));

        let options = ApplyOptions {
            destinations: BTreeMap::from([
                ("Personal".to_owned(), personal.clone()),
                ("Work".to_owned(), work.clone()),
            ]),
            ..ApplyOptions::default()
        };
        let report = apply_import(&engine, &batch(), &options).await.unwrap();
        assert_eq!(report.created_vaults, Vec::new());
        assert_eq!(report.written_items, 6);
        assert_eq!(engine.open_vault(&work).await.unwrap().items().len(), 4);

        let unknown = ApplyOptions {
            destinations: BTreeMap::from([("Nope".to_owned(), work)]),
            ..ApplyOptions::default()
        };
        assert!(matches!(
            apply_import(&engine, &batch(), &unknown).await,
            Err(ImportError::Security { .. })
        ));
    }
}
