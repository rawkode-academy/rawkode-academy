//! High-level `Engine` helpers to execute resolved imports and collect/restore
//! `.dern-backup` archives including encrypted file attachments and passkeys.

use std::collections::BTreeMap;

use dern_core::engine::Engine;
use dern_core::item::ItemPlaintext;
use dern_core::passkey::item_passkeys;
use dern_core::ports::{Clock, Network, SpacePolicy, TrustStore};
use dern_core::vault::VaultRef;

use crate::backup::{BackupHeader, BackupOptions, export_backup, import_backup};
use crate::error::{ImportError, Result};
use crate::model::{
    ImportBatch, ImportSource, ImportWarning, ImportedAttachment, ImportedItem, ImportedVault,
    WarningCode,
};
use crate::preview::{DuplicatePolicy, ResolutionAction, resolve_import_batch};

/// Options controlling how an [`ImportBatch`] is written into an [`Engine`].
#[derive(Debug, Clone)]
pub struct ApplyOptions {
    /// Explicitly approved existing destination for a single source vault.
    pub destination: Option<VaultRef>,
    /// Allow other members to receive this import at the approved reference.
    pub allow_shared: bool,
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
            destination: None,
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
    /// Number of items merged onto existing items.
    pub merged_items: usize,
    /// Number of attachments encrypted and uploaded via `Engine::upload_attachment`.
    pub uploaded_attachments: usize,
    /// Number of passkey credentials written (`#Passkey` or attached to `#Login`).
    pub imported_passkeys: usize,
    /// Non-fatal warnings encountered while applying items.
    pub warnings: Vec<ImportWarning>,
}

#[derive(Default)]
struct Destinations {
    vaults: BTreeMap<String, (VaultRef, [u8; 32])>,
    configured: std::collections::BTreeSet<VaultRef>,
    items: Vec<(String, ItemPlaintext)>,
}

async fn preflight<N: Network, T: TrustStore, C: Clock>(
    engine: &Engine<N, T, C>,
    batch: &ImportBatch,
    options: &ApplyOptions,
) -> Result<Destinations> {
    let mut targets = Destinations::default();
    let names: std::collections::BTreeSet<_> = batch
        .vaults
        .iter()
        .map(|v| v.name.to_ascii_lowercase())
        .collect();
    if names.len() != batch.vaults.len() || (options.destination.is_some() && names.len() != 1) {
        return Err(ImportError::security(
            "vault destination",
            "ambiguous source vault names or multiple sources for one target",
        ));
    }
    let destinations = match &options.destination {
        Some(v) => vec![v.clone()],
        None => engine.list_vaults().await?,
    };
    for vref in destinations {
        let view = engine.open_for_write(&vref).await?;
        let name = view.name.to_ascii_lowercase();
        if !names.contains(&name) {
            if options.destination.is_some() {
                return Err(ImportError::security(
                    "vault destination",
                    "name differs from the approved reference",
                ));
            }
            continue;
        }
        let own = vref.authority() == engine.identity().did;
        let shared = !own || view.log.members().len() != 1;
        if view.vault != vref
            || !view.revocation_alerts.is_empty()
            || !view.expired_grants.is_empty()
            || (shared && !(options.allow_shared && options.destination.is_some()))
            || (options.destination.is_none() && vref.skey() != dern_core::engine::PERSONAL_SKEY)
            || targets
                .vaults
                .insert(name, (vref.clone(), view.log.head().digest()))
                .is_some()
        {
            return Err(ImportError::security(
                "vault destination",
                "confirm an exact vault reference and any sharing, or resolve outstanding revocations",
            ));
        }
        if Engine::<N, T, C>::config_of(&view).is_some() {
            targets.configured.insert(vref.clone());
        }
        for item in view.items().into_values().chain(view.archived_items()) {
            targets
                .items
                .push((view.name.clone(), item.plaintext.clone()));
        }
    }

    Ok(targets)
}

/// Applies `batch` into `engine`, creating missing vaults, resolving duplicates,
/// writing rich items, attaching passkeys, and uploading encrypted attachments.
pub async fn apply_import<N: Network, T: TrustStore, C: Clock>(
    engine: &Engine<N, T, C>,
    batch: &ImportBatch,
    options: &ApplyOptions,
) -> Result<ApplyReport> {
    let targets = preflight(engine, batch, options).await?;
    let resolved = resolve_import_batch(
        batch,
        &targets.items,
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
        let (vref, head) = if let Some(existing) = targets.vaults.get(&vault_key) {
            existing.clone()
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
            (created, view.log.head().digest())
        };

        if let Some(cfg) = &vault.config
            && !targets.configured.contains(&vref)
        {
            engine.import_config(&vref, cfg.clone(), head).await?;
        }

        for item in &vault.items {
            let rich = item.to_rich_item_input()?;
            let item_name = rich.name.clone();
            match engine.import_item(&vref, rich, head, &item.plaintext).await {
                Ok(record) => {
                    report.written_items += 1;
                    report.imported_passkeys +=
                        if item.plaintext.kind.as_str() == "#Passkey" && item.passkeys.is_empty() {
                            1
                        } else {
                            item.passkeys.len()
                        };
                    for att in &item.attachments {
                        engine
                            .attach_imported_file(
                                &record,
                                head,
                                &att.filename,
                                &att.mime_type,
                                &att.bytes,
                            )
                            .await?;
                        report.uploaded_attachments += 1;
                    }
                }
                Err(dern_core::Error::Protocol(reason))
                    if options.continue_on_item_error && reason.starts_with("CUE:") =>
                {
                    report.warnings.push(ImportWarning::new(
                        Some(&vault.name),
                        Some(&item_name),
                        WarningCode::MalformedField,
                        "skipped item rejected by vault schema",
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
    collect_selected(engine, engine.list_vaults().await?).await
}

/// Collect exactly one vault by reference, without opening unrelated vaults.
pub async fn collect_vault_batch<N: Network, T: TrustStore, C: Clock>(
    engine: &Engine<N, T, C>,
    target: &VaultRef,
) -> Result<ImportBatch> {
    collect_selected(engine, vec![target.clone()]).await
}

async fn collect_selected<N: Network, T: TrustStore, C: Clock>(
    engine: &Engine<N, T, C>,
    selected: Vec<VaultRef>,
) -> Result<ImportBatch> {
    let mut batch = ImportBatch::new(ImportSource::DernBackup);
    for vref in selected {
        let view = engine.open_vault(&vref).await?;
        if view.vault != vref {
            return Err(ImportError::security(
                "backup",
                "unexpected vault reference",
            ));
        }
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
