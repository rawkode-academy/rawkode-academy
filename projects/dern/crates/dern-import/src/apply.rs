//! High-level `Engine` helpers to execute resolved imports and collect/restore
//! `.dern-backup` archives including encrypted file attachments and passkeys.

use std::collections::BTreeMap;

use dern_core::engine::Engine;
use dern_core::item::ItemPlaintext;
use dern_core::passkey::item_passkeys;
use dern_core::ports::{Clock, Network, SpacePolicy, TrustStore};
use dern_core::vault::VaultRef;

use crate::backup::{BackupHeader, BackupOptions, export_backup, import_backup};
use crate::error::Result;
use crate::model::{
    ImportBatch, ImportSource, ImportWarning, ImportedAttachment, ImportedItem, ImportedVault,
    WarningCode,
};
use crate::preview::{DuplicatePolicy, ResolutionAction, resolve_import_batch};

/// Options controlling how an [`ImportBatch`] is written into an [`Engine`].
#[derive(Debug, Clone)]
pub struct ApplyOptions {
    /// Default policy when an imported item matches an existing item.
    pub duplicate_policy: DuplicatePolicy,
    /// Optional per-item overrides keyed by `(vault_name, item_name)`.
    pub per_item_overrides: BTreeMap<(String, String), DuplicatePolicy>,
    /// Space policy used when creating brand-new vaults (`Personal` or `Members`).
    pub new_vault_policy: SpacePolicy,
    /// When `true`, items rejected by a vault's CUE schema are recorded as warnings
    /// in [`ApplyReport::warnings`] instead of aborting the batch.
    pub continue_on_item_error: bool,
}

impl Default for ApplyOptions {
    fn default() -> Self {
        Self {
            duplicate_policy: DuplicatePolicy::Merge,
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
    /// Number of items merged onto existing items.
    pub merged_items: usize,
    /// Number of attachments encrypted and uploaded via `Engine::upload_attachment`.
    pub uploaded_attachments: usize,
    /// Number of passkey credentials written (`#Passkey` or attached to `#Login`).
    pub imported_passkeys: usize,
    /// Non-fatal warnings encountered while applying items.
    pub warnings: Vec<ImportWarning>,
}

/// Applies `batch` into `engine`, creating missing vaults, resolving duplicates,
/// writing rich items, attaching passkeys, and uploading encrypted attachments.
pub async fn apply_import<N: Network, T: TrustStore, C: Clock>(
    engine: &Engine<N, T, C>,
    batch: &ImportBatch,
    options: &ApplyOptions,
) -> Result<ApplyReport> {
    let mut existing_vaults: BTreeMap<String, VaultRef> = BTreeMap::new();
    let mut existing_configs: BTreeMap<VaultRef, u64> = BTreeMap::new();
    let mut existing_items: Vec<(String, ItemPlaintext)> = Vec::new();

    for vref in engine.list_vaults().await? {
        if let Ok(view) = engine.open_vault(&vref).await {
            existing_vaults.insert(view.name.to_ascii_lowercase(), vref.clone());
            if let Some(cfg) = Engine::<N, T, C>::config_of(&view) {
                existing_configs.insert(vref.clone(), cfg.version);
            }
            for item in view.items().into_values().chain(view.archived_items()) {
                existing_items.push((view.name.clone(), item.plaintext.clone()));
            }
        }
    }

    let resolved = resolve_import_batch(
        batch,
        &existing_items,
        options.duplicate_policy,
        &options.per_item_overrides,
    )?;

    let mut report = ApplyReport {
        warnings: batch.warnings.clone(),
        ..ApplyReport::default()
    };
    for (_, _, action) in &resolved.actions {
        match action {
            ResolutionAction::Skip => report.skipped_items += 1,
            ResolutionAction::Merge => report.merged_items += 1,
            ResolutionAction::Create
            | ResolutionAction::CreateConflictCopy
            | ResolutionAction::Overwrite => {}
        }
    }

    for vault in &resolved.vaults {
        let vault_key = vault.name.to_ascii_lowercase();
        let vref = if let Some(existing) = existing_vaults.get(&vault_key) {
            existing.clone()
        } else {
            let created = engine
                .create_vault(&vault.name, options.new_vault_policy, None)
                .await?;
            existing_vaults.insert(vault_key, created.clone());
            report
                .created_vaults
                .push((vault.name.clone(), created.clone()));
            created
        };

        if let Some(cfg) = &vault.config
            && !existing_configs.contains_key(&vref)
        {
            let ver = engine.put_config(&vref, cfg.clone(), None).await?;
            existing_configs.insert(vref.clone(), ver);
        }

        for item in &vault.items {
            let rich = item.to_rich_item_input()?;
            let item_name = rich.name.clone();
            let was_trashed = item.plaintext.is_trashed();
            match engine.put_rich_item(&vref, rich).await {
                Ok(_) => {
                    report.written_items += 1;
                    report.imported_passkeys +=
                        if item.plaintext.kind.as_str() == "#Passkey" && item.passkeys.is_empty() {
                            1
                        } else {
                            item.passkeys.len()
                        };
                    for att in &item.attachments {
                        engine
                            .upload_attachment(
                                &vref,
                                &item_name,
                                &att.filename,
                                &att.mime_type,
                                &att.bytes,
                            )
                            .await?;
                        report.uploaded_attachments += 1;
                    }
                    if was_trashed {
                        engine.trash_item(&vref, &item_name).await?;
                    }
                }
                Err(e) if options.continue_on_item_error => {
                    report.warnings.push(ImportWarning::new(
                        Some(&vault.name),
                        Some(&item_name),
                        WarningCode::MalformedField,
                        format!("skipped item rejected by vault schema: {e}"),
                    ));
                }
                Err(e) => return Err(e.into()),
            }
        }
    }

    Ok(report)
}

/// Collects all readable vaults, CUE configs, rich items, passkeys, and decrypted
/// attachments from `engine` into an [`ImportBatch`] ready for `.dern-backup` export.
pub async fn collect_engine_batch<N: Network, T: TrustStore, C: Clock>(
    engine: &Engine<N, T, C>,
) -> Result<ImportBatch> {
    let mut batch = ImportBatch::new(ImportSource::DernBackup);
    for vref in engine.list_vaults().await? {
        let Ok(view) = engine.open_vault(&vref).await else {
            continue;
        };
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
            if pt.has_passkey()
                && let Ok(creds) = item_passkeys(pt)
            {
                imported.passkeys = creds;
            }
            for att_ref in att_refs {
                let (meta, bytes) = engine
                    .download_attachment(&vref, &view_item.record.item_id, &att_ref.blob_id)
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
    }
    Ok(batch)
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
