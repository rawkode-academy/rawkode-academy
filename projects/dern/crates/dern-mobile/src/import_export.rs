//! Migration import, dry-run preview, encrypted `.dern-backup` archives, and
//! re-authentication-gated plaintext export for mobile apps.

use std::collections::BTreeMap;

use dern_core::export_auth::{ExportAuthorization, ExportFormat};
use dern_core::passkey::item_passkeys;
use dern_core::ports::{Clock as _, SpacePolicy, SystemClock};
use dern_core::vault::VaultRef;
use dern_core::view::VaultView;
use dern_import::{
    ApplyOptions, BackupOptions, DotEnvMode, DuplicatePolicy, ExistingItemSummary, ImportBatch,
    ImportDestination, ImportLimits, ImportSource, ImportedAttachment, ImportedItem, ImportedVault,
    KdbxCredentials, PlaintextCsvMode, apply_import as apply_batch, build_preview,
    can_receive_import, export_backup, export_plaintext_csv_authorized,
    export_plaintext_json_authorized, import_1password_csv, import_1pux_with_limits,
    import_apple_passwords_csv, import_backup_with_limits, import_bitwarden_csv,
    import_bitwarden_json, import_browser_csv, import_chrome_csv, import_cxf_batch, import_dotenv,
    import_edge_csv, import_firefox_csv, import_json_secrets, import_kdbx_with_limits,
    inspect_backup_header, previous_destination, route_import,
};
use zeroize::{Zeroize as _, Zeroizing};

use crate::{DernClient, DernError, MobileEngine, Protection, ReauthTicket, Result};

/// Supported migration and backup input formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ImportSourceFormat {
    /// 1Password `.1pux` ZIP archive.
    OnePassword1Pux,
    /// 1Password CSV export.
    OnePasswordCsv,
    /// Bitwarden / Vaultwarden JSON export.
    BitwardenJson,
    /// Bitwarden / Vaultwarden CSV export.
    BitwardenCsv,
    /// `KeePassXC` / `KeePass2` encrypted `.kdbx` v3 or v4 database.
    KeePassKdbx,
    /// Apple Passwords CSV export.
    ApplePasswordsCsv,
    /// Google Chrome CSV export.
    ChromeCsv,
    /// Microsoft Edge CSV export.
    EdgeCsv,
    /// Mozilla Firefox CSV export.
    FirefoxCsv,
    /// Auto-detected browser CSV dialect (Apple Passwords, Chrome, Edge, or Firefox).
    BrowserAutoCsv,
    /// Developer `.env` file.
    DotEnv,
    /// Developer JSON secret map.
    JsonSecrets,
    /// FIDO Alliance Credential Exchange Format (`CXF`) passkey batch.
    FidoCxf,
    /// Dern encrypted `.dern-backup` archive.
    DernBackup,
}

/// Policy applied when an imported item matches an existing vault item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ImportDuplicatePolicy {
    /// Leave the existing vault item untouched and skip the duplicate.
    Skip,
    /// Non-destructively merge missing fields, URLs, tags, TOTP, sections, and passkeys.
    Merge,
    /// Import under a disambiguated copy name alongside the existing item.
    CreateConflictCopy,
    /// Replace the existing item in place.
    Overwrite,
}

impl From<ImportDuplicatePolicy> for DuplicatePolicy {
    fn from(value: ImportDuplicatePolicy) -> Self {
        match value {
            ImportDuplicatePolicy::Skip => Self::Skip,
            ImportDuplicatePolicy::Merge => Self::Merge,
            ImportDuplicatePolicy::CreateConflictCopy => Self::CreateConflictCopy,
            ImportDuplicatePolicy::Overwrite => Self::Overwrite,
        }
    }
}

impl From<DuplicatePolicy> for ImportDuplicatePolicy {
    fn from(value: DuplicatePolicy) -> Self {
        match value {
            DuplicatePolicy::Skip => Self::Skip,
            DuplicatePolicy::Merge => Self::Merge,
            DuplicatePolicy::CreateConflictCopy => Self::CreateConflictCopy,
            DuplicatePolicy::Overwrite => Self::Overwrite,
        }
    }
}

/// Item count for a single CUE type inside an import preview.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ImportTypeCount {
    /// CUE item type, such as `#Login`.
    pub kind: String,
    /// Number of items of this type.
    pub count: u32,
}

/// Planned destination vault summary inside [`ImportPreviewInfo`].
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PlannedImportVaultInfo {
    /// Vault display name.
    pub name: String,
    /// Items destined for this vault.
    pub item_count: u32,
    /// File attachments queued for encrypted upload.
    pub attachment_count: u32,
    /// Passkeys queued for import.
    pub passkey_count: u32,
    /// Item count grouped by CUE type.
    pub type_counts: Vec<ImportTypeCount>,
}

/// A vault found in an import file.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ImportSourceVaultInfo {
    /// Its name in the file.
    pub name: String,
    /// Items in it.
    pub item_count: u32,
    /// Reference of the vault an earlier import of it went into. Choosing
    /// that one again updates the items.
    pub previous_vault: Option<String>,
}

/// An existing vault that an import can go into.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ImportTargetVaultInfo {
    /// Full `at:space/...` reference.
    pub reference: String,
    /// Display name.
    pub name: String,
}

/// Where the user wants one vault of the import file to go.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ImportDestinationChoice {
    /// The vault's name in the file, from [`ImportPreviewInfo::source_vaults`].
    pub source_vault: String,
    /// The reference of the existing vault to use, from
    /// [`ImportPreviewInfo::target_vaults`], or `None` for a new vault.
    pub existing_vault: Option<String>,
}

/// A potential duplicate detected during dry-run import preview.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ImportConflictInfo {
    /// Target vault name.
    pub vault_name: String,
    /// Zero-based index within the planned vault.
    pub item_index: u32,
    /// Imported item name.
    pub imported_name: String,
    /// Imported CUE item type.
    pub imported_kind: String,
    /// Matching existing item identifier.
    pub existing_item_id: String,
    /// Matching existing item name.
    pub existing_name: String,
    /// Why the conflict was flagged (`sameName`, `sameCredentialId`, or `sameUrlAndUsername`).
    pub reason: String,
    /// Recommended resolution policy.
    pub suggested_policy: ImportDuplicatePolicy,
}

/// A non-fatal warning produced while parsing or applying an import.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ImportWarningInfo {
    /// Affected vault name, if known.
    pub vault_name: Option<String>,
    /// Affected item name, if known.
    pub item_name: Option<String>,
    /// Machine-readable warning classification.
    pub code: String,
    /// Plain-language warning explanation.
    pub message: String,
}

/// Dry-run preview of an import file prior to mutating any vault.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ImportPreviewInfo {
    /// Machine-readable source identifier.
    pub source: String,
    /// Human-readable source label.
    pub source_label: String,
    /// `true` when the input file is unencrypted plaintext.
    pub is_plaintext_source: bool,
    /// `true` when the user should choose a destination for each of
    /// `source_vaults`: the file is another password manager's export.
    pub asks_destination: bool,
    /// The vaults in the file, before any destination is applied.
    pub source_vaults: Vec<ImportSourceVaultInfo>,
    /// The existing vaults the import can go into: this account's own, not
    /// shared with anyone.
    pub target_vaults: Vec<ImportTargetVaultInfo>,
    /// Planned vaults and item counts.
    pub planned_vaults: Vec<PlannedImportVaultInfo>,
    /// Total item count across all vaults.
    pub total_items: u32,
    /// Total attachment count across all vaults.
    pub total_attachments: u32,
    /// Total plaintext attachment bytes across all vaults.
    pub total_attachment_bytes: u64,
    /// Total passkeys across all vaults.
    pub total_passkeys: u32,
    /// Item counts grouped by CUE type across all vaults.
    pub type_breakdown: Vec<ImportTypeCount>,
    /// Potential duplicates detected against existing vault items.
    pub conflicts: Vec<ImportConflictInfo>,
    /// Non-fatal warnings recorded during parsing or preview checks.
    pub warnings: Vec<ImportWarningInfo>,
    /// Security guidance, including cleanup advice for plaintext exports.
    pub security_reminder: String,
}

/// Summary of vaults, items, attachments, and passkeys written during import.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ImportApplyResult {
    /// Names of newly created vaults.
    pub created_vaults: Vec<String>,
    /// Number of items created or updated.
    pub written_items: u32,
    /// Number of duplicates skipped.
    pub skipped_items: u32,
    /// Number of items merged onto existing items.
    pub merged_items: u32,
    /// Number of file attachments uploaded.
    pub uploaded_attachments: u32,
    /// Number of passkeys imported.
    pub imported_passkeys: u32,
    /// Non-fatal warnings encountered while applying items.
    pub warnings: Vec<ImportWarningInfo>,
}

/// Authenticated unencrypted header metadata of a `.dern-backup` archive.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DernBackupHeaderInfo {
    /// Format identifier (`"dern-backup"`).
    pub format: String,
    /// Archive format version.
    pub version: u16,
    /// Creation timestamp in Unix seconds.
    pub created_at: u64,
    /// Owning account DID, if recorded.
    pub account_did: Option<String>,
    /// KDF identifier (`"argon2id-v19"`).
    pub kdf: String,
    /// AEAD cipher identifier (`"xchacha20-poly1305"`).
    pub cipher: String,
}

/// A new `.dern-backup` and what it may lack.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct DernBackupExport {
    /// The encrypted archive.
    pub contents: Vec<u8>,
    /// Why the backup may be missing items, or hold old ones; empty if
    /// every vault was read in full. Show these to the user.
    pub warnings: Vec<String>,
}

impl std::fmt::Debug for DernBackupExport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DernBackupExport")
            .field("contents", &format_args!("{} bytes", self.contents.len()))
            .field("warnings", &self.warnings.len())
            .finish()
    }
}

/// Output of an explicit re-authentication-gated plaintext export.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PlaintextExportResult {
    /// Export format (`csv` or `json`).
    pub format: String,
    /// Serialized plaintext payload.
    pub contents: String,
    /// Prominent warning to show the user.
    pub security_warning: String,
}

/// Reads the authenticated header of a `.dern-backup` archive without running
/// `Argon2id` or unlocking the client.
#[uniffi::export]
#[allow(clippy::needless_pass_by_value)] // UniFFI passes byte buffers by value.
pub fn inspect_dern_backup(backup_bytes: Vec<u8>) -> Result<DernBackupHeaderInfo> {
    let header = inspect_backup_header(&backup_bytes).map_err(map_import_error)?;
    Ok(DernBackupHeaderInfo {
        format: header.format,
        version: header.version,
        created_at: header.created_at,
        account_did: header.account_did,
        kdf: header.kdf,
        cipher: header.cipher,
    })
}

#[uniffi::export(async_runtime = "tokio")]
impl DernClient {
    /// Parses an import payload in memory and builds a dry-run preview against
    /// existing vaults without mutating any vault records. `destinations`
    /// says where each source vault goes; if empty, each goes to the vault
    /// of its name.
    #[uniffi::method(default(destinations = []))]
    pub async fn preview_import(
        &self,
        data: Vec<u8>,
        source: ImportSourceFormat,
        password: Option<String>,
        keyfile_bytes: Option<Vec<u8>>,
        default_vault_name: Option<String>,
        destinations: Vec<ImportDestinationChoice>,
    ) -> Result<ImportPreviewInfo> {
        let engine = self.engine().await?;
        let mut batch =
            parse_import_async(data, source, password, keyfile_bytes, default_vault_name).await?;
        let views = readable_vaults(&engine).await?;
        let did = &engine.identity().did;
        let source_vaults = batch
            .vaults
            .iter()
            .map(|v| ImportSourceVaultInfo {
                name: v.name.clone(),
                item_count: sat_u32(v.items.len()),
                previous_vault: previous_destination(v, &views, did)
                    .map(|p| p.vault.as_str().to_owned()),
            })
            .collect();
        let target_vaults = views
            .iter()
            .filter(|v| can_receive_import(v, did))
            .map(|v| ImportTargetVaultInfo {
                reference: v.vault.to_string(),
                name: v.name.clone(),
            })
            .collect();
        route(&mut batch, &views, did, destinations)?;
        let existing: Vec<_> = views
            .iter()
            .flat_map(ExistingItemSummary::from_vault_view)
            .collect();
        let preview = build_preview(&batch, &existing);
        Ok(ImportPreviewInfo {
            source: source_code(preview.source).to_owned(),
            source_label: preview.source.label().to_owned(),
            is_plaintext_source: preview.source.is_plaintext_file(),
            asks_destination: preview.source.is_password_manager(),
            source_vaults,
            target_vaults,
            planned_vaults: preview
                .planned_vaults
                .into_iter()
                .map(|v| PlannedImportVaultInfo {
                    name: v.name,
                    item_count: sat_u32(v.item_count),
                    attachment_count: sat_u32(v.attachment_count),
                    passkey_count: sat_u32(v.passkey_count),
                    type_counts: convert_type_counts(v.type_counts),
                })
                .collect(),
            total_items: sat_u32(preview.total_items),
            total_attachments: sat_u32(preview.total_attachments),
            total_attachment_bytes: preview.total_attachment_bytes,
            total_passkeys: sat_u32(preview.total_passkeys),
            type_breakdown: convert_type_counts(preview.type_breakdown),
            conflicts: preview
                .conflicts
                .into_iter()
                .map(|c| ImportConflictInfo {
                    vault_name: c.vault_name,
                    item_index: sat_u32(c.item_index),
                    imported_name: c.imported_name,
                    imported_kind: c.imported_kind,
                    existing_item_id: c.existing_item_id,
                    existing_name: c.existing_name,
                    reason: conflict_reason_code(c.reason).to_owned(),
                    suggested_policy: c.suggested_policy.into(),
                })
                .collect(),
            warnings: preview.warnings.into_iter().map(convert_warning).collect(),
            security_reminder: preview.security_reminder,
        })
    }

    /// Parses an import payload in memory and applies it into Dern vaults,
    /// creating missing vaults and uploading passkeys and encrypted attachments.
    /// Pass the `destinations` that were previewed.
    #[uniffi::method(default(destinations = []))]
    #[allow(clippy::too_many_arguments)] // UniFFI flat parameter list for Swift/Kotlin ergonomics.
    pub async fn apply_import(
        &self,
        data: Vec<u8>,
        source: ImportSourceFormat,
        password: Option<String>,
        keyfile_bytes: Option<Vec<u8>>,
        default_vault_name: Option<String>,
        duplicate_policy: ImportDuplicatePolicy,
        shared_new_vaults: bool,
        continue_on_item_error: bool,
        destinations: Vec<ImportDestinationChoice>,
    ) -> Result<ImportApplyResult> {
        let engine = self.engine().await?;
        let mut batch =
            parse_import_async(data, source, password, keyfile_bytes, default_vault_name).await?;
        let destinations = if destinations.is_empty() {
            BTreeMap::new()
        } else {
            let views = readable_vaults(&engine).await?;
            route(&mut batch, &views, &engine.identity().did, destinations)?
        };
        let options = ApplyOptions {
            destination: None,
            destinations,
            allow_shared: false,
            duplicate_policy: duplicate_policy.into(),
            per_item_overrides: BTreeMap::new(),
            new_vault_policy: if shared_new_vaults {
                SpacePolicy::Members
            } else {
                SpacePolicy::Personal
            },
            continue_on_item_error,
        };
        let report = apply_batch(&engine, &batch, &options)
            .await
            .map_err(map_import_error)?;
        Ok(convert_apply_report(report))
    }

    /// Exports all readable vaults, configs, items, passkeys, and decrypted
    /// attachments into a password-encrypted `.dern-backup` byte archive.
    ///
    /// Whoever asks for the backup also chooses its password, so it carries
    /// the same secrets as a plaintext or CXF export. It needs the same fresh
    /// re-authentication: `protection` must open the local keyring.
    pub async fn export_dern_backup(
        &self,
        protection: Protection,
        backup_password: String,
    ) -> Result<DernBackupExport> {
        let protection = Zeroizing::new(protection);
        self.dern_backup_authorized_by(backup_password, self.reauthenticate(&protection))
            .await
    }

    /// [`Self::export_dern_backup`] authorised by `reauth`, an
    /// [`crate::ReauthScope::Export`] ticket, instead of the unlock secret.
    pub async fn export_dern_backup_with_reauth(
        &self,
        reauth: ReauthTicket,
        backup_password: String,
    ) -> Result<DernBackupExport> {
        self.dern_backup_authorized_by(
            backup_password,
            self.redeem_reauth(&reauth, dern_session::reauth::ReauthScope::Export),
        )
        .await
    }

    /// Decrypts a `.dern-backup` archive and restores its vaults, configs,
    /// items, passkeys, and attachments into the active account.
    pub async fn restore_dern_backup(
        &self,
        backup_bytes: Vec<u8>,
        backup_password: String,
        duplicate_policy: ImportDuplicatePolicy,
        shared_new_vaults: bool,
        continue_on_item_error: bool,
    ) -> Result<ImportApplyResult> {
        self.apply_import(
            backup_bytes,
            ImportSourceFormat::DernBackup,
            Some(backup_password),
            None,
            None,
            duplicate_policy,
            shared_new_vaults,
            continue_on_item_error,
            vec![],
        )
        .await
    }

    /// Exports all readable items as unencrypted `csv` or `json`, requiring
    /// fresh local keyring re-authentication (`protection`) and explicit
    /// plaintext risk acknowledgement.
    ///
    /// CSV cells that a spreadsheet would run as a formula get a leading
    /// single quote unless `exact_csv` is set; pass `true` only when the
    /// person asks for exact values to migrate to another password manager.
    /// `exact_csv` is ignored for `json`.
    #[uniffi::method(default(exact_csv = false))]
    pub async fn export_plaintext_reauth(
        &self,
        format: String,
        protection: Protection,
        acknowledged_risk: bool,
        exact_csv: bool,
    ) -> Result<PlaintextExportResult> {
        let export_format = plaintext_format(&format)?;
        self.export_plaintext_authorized_by(
            export_format,
            exact_csv,
            self.authorize_export(export_format, protection, acknowledged_risk),
        )
        .await
    }

    /// [`Self::export_plaintext_reauth`] authorised by `reauth`, an
    /// [`crate::ReauthScope::Export`] ticket whose challenge recorded the
    /// user's risk acknowledgement ([`Self::begin_reauth`] with
    /// `acknowledged_risk`), instead of the unlock secret and a separate
    /// acknowledgement flag. A ticket without the acknowledgement is
    /// refused and spent.
    #[uniffi::method(default(exact_csv = false))]
    pub async fn export_plaintext_with_reauth(
        &self,
        format: String,
        reauth: ReauthTicket,
        exact_csv: bool,
    ) -> Result<PlaintextExportResult> {
        let export_format = plaintext_format(&format)?;
        self.export_plaintext_authorized_by(
            export_format,
            exact_csv,
            self.authorize_export_with_reauth(export_format, &reauth),
        )
        .await
    }
}

fn plaintext_format(format: &str) -> Result<ExportFormat> {
    match format.trim().to_ascii_lowercase().as_str() {
        "csv" => Ok(ExportFormat::PlaintextCsv),
        "json" => Ok(ExportFormat::PlaintextJson),
        other => Err(DernError::new(format!(
            "unsupported plaintext export format {other:?}: use csv or json"
        ))),
    }
}

impl DernClient {
    /// Builds a `.dern-backup` once `authorize` succeeds, under the lock
    /// generation guard.
    async fn dern_backup_authorized_by(
        &self,
        backup_password: String,
        authorize: impl std::future::Future<Output = Result<std::sync::Arc<crate::MobileEngine>>>,
    ) -> Result<DernBackupExport> {
        let backup_password = Zeroizing::new(backup_password);
        let started = self.lock_generation.start();
        let backup = async {
            let engine = authorize.await?;
            let batch = collect_mobile_engine_batch(&engine).await?;
            let warnings = completeness_warnings(&batch);
            let options = BackupOptions {
                account_did: Some(engine.identity().did.clone()),
                created_at: SystemClock.now(),
                ..BackupOptions::default()
            };
            let contents = tokio::task::spawn_blocking(move || {
                let mut batch = batch;
                let backup = export_backup(&batch, &backup_password, &options);
                batch.zeroize();
                backup
            })
            .await
            .map_err(|e| DernError::new(format!("backup task failed: {e}")))?
            .map_err(map_import_error)?;
            Ok(DernBackupExport { contents, warnings })
        }
        .await;
        self.release(started, backup).await
    }

    /// Exports every readable item as plaintext once `authorize` returns
    /// the export authorisation, under the lock generation guard.
    async fn export_plaintext_authorized_by(
        &self,
        export_format: ExportFormat,
        exact_csv: bool,
        authorize: impl std::future::Future<
            Output = Result<(
                ExportAuthorization,
                u64,
                std::sync::Arc<crate::MobileEngine>,
            )>,
        >,
    ) -> Result<PlaintextExportResult> {
        let started = self.lock_generation.start();
        let exported = async {
            let (auth, now, engine) = authorize.await?;
            let mut batch = collect_mobile_engine_batch(&engine).await?;
            let warnings = completeness_warnings(&batch);
            let exported = match export_format {
                // Spreadsheet-safe unless the caller explicitly asks for
                // exact values; the warning says which and why.
                ExportFormat::PlaintextCsv => export_plaintext_csv_authorized(
                    &batch,
                    &auth,
                    now,
                    PlaintextCsvMode::from_exact(exact_csv),
                ),
                ExportFormat::PlaintextJson => export_plaintext_json_authorized(&batch, &auth, now),
                _ => unreachable!(),
            };
            batch.zeroize();
            Ok((exported.map_err(map_import_error)?, warnings))
        }
        .await;
        // Copied out of its wiped buffer only once no lock ran meanwhile.
        let (exported, warnings) = self.release(started, exported).await?;
        let mut security_warning = exported.security_warning.clone();
        if !warnings.is_empty() {
            security_warning.push_str(" This export may be missing items: ");
            security_warning.push_str(&warnings.join("; "));
            security_warning.push('.');
        }
        Ok(PlaintextExportResult {
            format: match exported.format {
                dern_import::PlaintextExportFormat::Csv => "csv".to_owned(),
                dern_import::PlaintextExportFormat::Json => "json".to_owned(),
            },
            contents: (*exported.contents).clone(),
            security_warning,
        })
    }
}

fn possibly_incomplete(vault: &str, message: &str) -> dern_import::ImportWarning {
    dern_import::ImportWarning::new(
        Some(vault),
        None::<String>,
        dern_import::WarningCode::PossiblyIncomplete,
        message,
    )
}

/// Why `batch` may lack items, as text for the user.
fn completeness_warnings(batch: &ImportBatch) -> Vec<String> {
    batch
        .warnings
        .iter()
        .map(|w| match &w.vault_name {
            Some(vault) => format!("{vault}: {}", w.message),
            None => w.message.clone(),
        })
        .collect()
}

async fn collect_mobile_engine_batch(engine: &MobileEngine) -> Result<ImportBatch> {
    let mut batch = ImportBatch::new(ImportSource::DernBackup);
    // Vaults this device has never opened belong in the export too, so ask
    // the server rather than going by what is cached.
    let vaults = match engine.list_vaults().await {
        Ok(vaults) => vaults,
        Err(e) => {
            batch.warnings.push(dern_import::ImportWarning::new(
                None::<String>,
                None::<String>,
                dern_import::WarningCode::PossiblyIncomplete,
                format!("the server could not list your vaults, so only the ones already on this device are here: {e}"),
            ));
            engine.trust().known_vaults().await?
        }
    };
    for vref in vaults {
        let view = match engine.open_vault(&vref).await {
            Ok(v) => v,
            Err(e) => {
                let view = match engine.read_vault(&vref).await {
                    Ok(view) => view,
                    // Another account's vault, deleted by its owner for
                    // example, must not keep this account from backing up.
                    Err(_) if vref.authority() != engine.identity().did => {
                        batch.warnings.push(possibly_incomplete(
                            vref.as_str(),
                            &format!("left out this vault of another account: {e}"),
                        ));
                        continue;
                    }
                    Err(e) => return Err(e.into()),
                };
                batch.warnings.push(possibly_incomplete(
                    &view.name,
                    &format!("could not be synced, so this is the copy on this device: {e}"),
                ));
                view
            }
        };
        batch.warnings.extend(
            view.warnings
                .iter()
                .map(|w| possibly_incomplete(&view.name, w)),
        );
        let mut vault = ImportedVault::new(view.name.clone());
        vault.config = MobileEngine::config_of(&view).map(|c| c.module);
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
                let attachment =
                    ImportedAttachment::new(&meta.filename, Some(&meta.mime_type), bytes)
                        .map_err(map_import_error)?;
                imported.attachments.push(attachment);
            }
            vault.items.push(imported);
        }
        batch.vaults.push(vault);
    }
    Ok(batch)
}

async fn parse_import_async(
    data: Vec<u8>,
    source: ImportSourceFormat,
    password: Option<String>,
    keyfile_bytes: Option<Vec<u8>>,
    default_vault_name: Option<String>,
) -> Result<ImportBatch> {
    let data = Zeroizing::new(data);
    let password = password.map(Zeroizing::new);
    let keyfile_bytes = keyfile_bytes.map(Zeroizing::new);
    tokio::task::spawn_blocking(move || {
        parse_import_sync(
            &data,
            source,
            password.as_deref().map(String::as_str),
            keyfile_bytes.as_deref().map(Vec::as_slice),
            default_vault_name.as_deref(),
        )
    })
    .await
    .map_err(|e| DernError::new(format!("import parser task failed: {e}")))?
}

fn parse_import_sync(
    data: &[u8],
    source: ImportSourceFormat,
    password: Option<&str>,
    keyfile_bytes: Option<&[u8]>,
    default_vault_name: Option<&str>,
) -> Result<ImportBatch> {
    let vault_name = default_vault_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Personal");
    let limits = ImportLimits::mobile();
    if matches!(source, ImportSourceFormat::DernBackup) && data.len() > limits.max_backup_bytes {
        return Err(DernError::new(format!(
            "this backup is over {} MiB, too large to restore on a phone; restore it with the \
             desktop app or the command line",
            limits.max_backup_bytes / (1024 * 1024)
        )));
    }
    if data.len() > limits.max_metadata_bytes {
        return Err(DernError::new(format!(
            "import file exceeds maximum size of {} bytes",
            limits.max_metadata_bytes
        )));
    }
    let utf8 = || -> Result<&str> {
        std::str::from_utf8(data)
            .map_err(|_| DernError::new("import file must be valid UTF-8 text"))
    };

    let batch = match source {
        ImportSourceFormat::OnePassword1Pux => import_1pux_with_limits(data, &limits),
        ImportSourceFormat::OnePasswordCsv => import_1password_csv(utf8()?),
        ImportSourceFormat::BitwardenJson => import_bitwarden_json(utf8()?),
        ImportSourceFormat::BitwardenCsv => import_bitwarden_csv(utf8()?),
        ImportSourceFormat::KeePassKdbx => {
            let creds = KdbxCredentials {
                password: password.filter(|p| !p.is_empty()),
                keyfile: keyfile_bytes.filter(|k| !k.is_empty()),
            };
            if creds.password.is_none() && creds.keyfile.is_none() {
                return Err(DernError::new(
                    "enter a master password or attach a keyfile to unlock the .kdbx database",
                ));
            }
            import_kdbx_with_limits(data, &creds, &limits)
        }
        ImportSourceFormat::ApplePasswordsCsv => import_apple_passwords_csv(utf8()?),
        ImportSourceFormat::ChromeCsv => import_chrome_csv(utf8()?),
        ImportSourceFormat::EdgeCsv => import_edge_csv(utf8()?),
        ImportSourceFormat::FirefoxCsv => import_firefox_csv(utf8()?),
        ImportSourceFormat::BrowserAutoCsv => import_browser_csv(utf8()?),
        ImportSourceFormat::DotEnv => {
            import_dotenv(utf8()?, vault_name, "Environment", DotEnvMode::SmartSplit)
        }
        ImportSourceFormat::JsonSecrets => import_json_secrets(utf8()?, vault_name, "Secrets"),
        ImportSourceFormat::FidoCxf => import_cxf_batch(utf8()?, vault_name),
        ImportSourceFormat::DernBackup => {
            let pw = password.filter(|p| !p.is_empty()).ok_or_else(|| {
                DernError::new("enter the backup password to unlock .dern-backup")
            })?;
            let (_, batch) =
                import_backup_with_limits(data, pw, &limits).map_err(map_import_error)?;
            return Ok(batch);
        }
    };
    batch.map_err(map_import_error)
}

async fn readable_vaults(engine: &MobileEngine) -> Result<Vec<VaultView>> {
    let mut views = Vec::new();
    for vref in crate::items::known_or_listed_vaults(engine).await? {
        if let Ok(view) = engine.read_vault(&vref).await {
            views.push(view);
        }
    }
    Ok(views)
}

/// Sends the vaults of `batch` where `choices` says, or leaves them as they
/// are without any. Returns the existing destinations.
fn route(
    batch: &mut ImportBatch,
    views: &[VaultView],
    did: &str,
    choices: Vec<ImportDestinationChoice>,
) -> Result<BTreeMap<String, VaultRef>> {
    if choices.is_empty() {
        return Ok(BTreeMap::new());
    }
    let mut destinations = BTreeMap::new();
    for choice in choices {
        let to = match choice.existing_vault {
            Some(reference) => ImportDestination::Existing(VaultRef::parse(&reference)?),
            None => ImportDestination::NewVault(None),
        };
        destinations.insert(choice.source_vault, to);
    }
    route_import(batch, views, did, &destinations).map_err(map_import_error)
}

fn sat_u32(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

fn convert_type_counts(counts: BTreeMap<String, usize>) -> Vec<ImportTypeCount> {
    counts
        .into_iter()
        .map(|(kind, count)| ImportTypeCount {
            kind,
            count: sat_u32(count),
        })
        .collect()
}

fn convert_warning(w: dern_import::ImportWarning) -> ImportWarningInfo {
    ImportWarningInfo {
        vault_name: w.vault_name,
        item_name: w.item_name,
        code: warning_code_str(w.code).to_owned(),
        message: w.message,
    }
}

fn convert_apply_report(r: dern_import::ApplyReport) -> ImportApplyResult {
    ImportApplyResult {
        created_vaults: r.created_vaults.into_iter().map(|(name, _)| name).collect(),
        written_items: sat_u32(r.written_items),
        skipped_items: sat_u32(r.skipped_items),
        merged_items: sat_u32(r.merged_items),
        uploaded_attachments: sat_u32(r.uploaded_attachments),
        imported_passkeys: sat_u32(r.imported_passkeys),
        warnings: r.warnings.into_iter().map(convert_warning).collect(),
    }
}

const fn source_code(source: ImportSource) -> &'static str {
    match source {
        ImportSource::OnePassword1Pux => "onePassword1Pux",
        ImportSource::OnePasswordCsv => "onePasswordCsv",
        ImportSource::BitwardenJson => "bitwardenJson",
        ImportSource::BitwardenCsv => "bitwardenCsv",
        ImportSource::KeePassKdbx => "keePassKdbx",
        ImportSource::ApplePasswordsCsv => "applePasswordsCsv",
        ImportSource::ChromeCsv => "chromeCsv",
        ImportSource::EdgeCsv => "edgeCsv",
        ImportSource::FirefoxCsv => "firefoxCsv",
        ImportSource::DotEnv => "dotEnv",
        ImportSource::JsonSecrets => "jsonSecrets",
        ImportSource::FidoCxf => "fidoCxf",
        ImportSource::DernBackup => "dernBackup",
    }
}

const fn conflict_reason_code(reason: dern_import::ConflictReason) -> &'static str {
    match reason {
        dern_import::ConflictReason::SameName => "sameName",
        dern_import::ConflictReason::SameCredentialId => "sameCredentialId",
        dern_import::ConflictReason::SameUrlAndUsername => "sameUrlAndUsername",
    }
}

const fn warning_code_str(code: dern_import::WarningCode) -> &'static str {
    match code {
        dern_import::WarningCode::NormalizedField => "normalizedField",
        dern_import::WarningCode::MalformedField => "malformedField",
        dern_import::WarningCode::UnsupportedFeature => "unsupportedFeature",
        dern_import::WarningCode::OversizedEntrySkipped => "oversizedEntrySkipped",
        dern_import::WarningCode::FallbackType => "fallbackType",
        dern_import::WarningCode::DuplicateInBatch => "duplicateInBatch",
        dern_import::WarningCode::EmptySecret => "emptySecret",
        dern_import::WarningCode::PossiblyIncomplete => "possiblyIncomplete",
    }
}

fn map_import_error(err: dern_import::ImportError) -> DernError {
    match err {
        dern_import::ImportError::Core(core_err) => core_err.into(),
        other => DernError::new(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dern_core::crypto::VerifyingKey;
    use dern_core::device::{DeviceEvent, DeviceState};
    use dern_core::engine::{Engine, ItemInput};
    use dern_core::fsm::StateMachine as _;
    use dern_core::item::ItemType;
    use dern_core::keys::{DeviceKind, LocalIdentity};
    use dern_core::ports::VaultTransport as _;
    use dern_core::ports::memory::MemoryNetwork;
    use dern_store::{AccountProfile, SessionConfig};

    use crate::Protection;

    #[tokio::test]
    #[allow(clippy::too_many_lines)] // full round-trip: import preview/apply + encrypted backup inspect/restore + reauth plaintext gate
    async fn import_preview_apply_backup_and_reauth_plaintext_work() {
        let dir = tempfile::tempdir().unwrap();
        let mem = MemoryNetwork::new();
        let did = "did:plc:aliceimportaaaaaaaaaaaaa";
        let mem_client = mem.client(did, "alice.test");
        let (mem_engine, _) = Engine::test_account(
            mem_client,
            dern_core::ports::memory::MemoryTrust::default(),
            SystemClock,
            "iphone",
        )
        .await
        .unwrap();
        let device = mem_engine.identity().device.clone();

        let personal = dern_core::vault::VaultRef::parse(&format!(
            "at:space/{did}/{}/{}",
            dern_core::nsid::VAULT_SPACE,
            dern_core::engine::PERSONAL_SKEY
        ))
        .unwrap();
        mem_engine
            .put_item(
                &personal,
                ItemInput {
                    name: "Existing Service".into(),
                    kind: ItemType::parse("#Login").unwrap(),
                    fields: BTreeMap::from([
                        ("username".into(), "alice".into()),
                        ("password".into(), "old-password-value-1".into()),
                        ("url".into(), "https://service.example".into()),
                    ]),
                    notes: None,
                },
            )
            .await
            .unwrap();
        // A vault member can plant a spreadsheet formula in any cell.
        mem_engine
            .put_item(
                &personal,
                ItemInput {
                    name: "Planted Formula".into(),
                    kind: ItemType::parse("#Login").unwrap(),
                    fields: BTreeMap::from([
                        ("username".into(), "@SUM(1+1)".into()),
                        ("password".into(), "planted-password-value".into()),
                    ]),
                    notes: Some("=HYPERLINK(\"https://evil.example/\")".into()),
                },
            )
            .await
            .unwrap();
        let _ = mem_engine.open_vault(&personal).await.unwrap();
        let snap = mem
            .client(did, "alice.test")
            .snapshot(&personal, None)
            .await
            .unwrap();
        let recs = mem.identity_commit(did).records;
        let root_vk = VerifyingKey::from_bytes(&recs.root.as_ref().unwrap().root_key).unwrap();

        let client = DernClient::new(dir.path().to_string_lossy().into_owned());
        let prot = Protection::Passphrase {
            passphrase: "pass".into(),
        };
        let mut contents = client.keyring(&prot).unwrap().load().unwrap();
        let state = DeviceState::Fresh
            .handle(DeviceEvent::InitAccount {
                did: did.into(),
                device: device.id(),
            })
            .unwrap()
            .0;
        let id = LocalIdentity {
            did: did.into(),
            device,
            kind: DeviceKind::Full,
            name: "iphone".into(),
            account: None,
        };
        let session = SessionConfig {
            pds: "https://pds.example".into(),
            identifier: "alice.test".into(),
            password: String::new(),
            plc: crate::PLC.into(),
            oauth: Some(dern_store::OAuthSession {
                did: did.into(),
                pds: "https://pds.example".into(),
                issuer: "https://pds.example".into(),
                token_endpoint: "https://pds.example/oauth/token".into(),
                revocation_endpoint: None,
                client_id: "http://localhost".into(),
                dpop_key: "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE".into(),
                refresh_token: "rt-1".into(),
                access_token: None,
                expires_at: None,
            }),
        };
        contents
            .add_profile(AccountProfile::new(
                "Personal",
                did,
                Some(id),
                state,
                Some(session),
            ))
            .unwrap();
        contents.switch_profile(did).unwrap();
        {
            let store = client.store(&contents).await.unwrap();
            store.pin_root(did, &root_vk).await.unwrap();
            store
                .commit_identity(did, &mem.identity_commit(did))
                .await
                .unwrap();
            store.remember_vault(&personal).await.unwrap();
            store.cache_snapshot(&snap).await.unwrap();
        }
        client.keyring(&prot).unwrap().save(&contents).unwrap();
        client.unlock(prot).await.unwrap();

        let csv_bytes = b"Title,URL,Username,Password,Notes,OTPAuth\n\
            Existing Service,https://service.example,alice,new-password-value,note,\n\
            GitHub,https://github.com,alice,super-secret-gh-pass,gh,otpauth://totp/GitHub:alice?secret=JBSWY3DPEHPK3PXP\n";

        let preview = client
            .preview_import(
                csv_bytes.to_vec(),
                ImportSourceFormat::ApplePasswordsCsv,
                None,
                None,
                None,
                Vec::new(),
            )
            .await
            .unwrap();
        assert_eq!(preview.total_items, 2);
        assert!(preview.is_plaintext_source);
        assert_eq!(preview.conflicts.len(), 1);
        assert_eq!(preview.conflicts[0].existing_name, "Existing Service");

        // The app asks where the items go; the dry run follows the answer.
        assert!(preview.asks_destination);
        assert_eq!(preview.source_vaults.len(), 1);
        assert_eq!(preview.source_vaults[0].item_count, 2);
        assert_eq!(preview.target_vaults.len(), 1);
        for (existing_vault, conflicts) in [
            (Some(preview.target_vaults[0].reference.clone()), 1),
            (None, 0),
        ] {
            let chosen = client
                .preview_import(
                    csv_bytes.to_vec(),
                    ImportSourceFormat::ApplePasswordsCsv,
                    None,
                    None,
                    None,
                    vec![ImportDestinationChoice {
                        source_vault: preview.source_vaults[0].name.clone(),
                        existing_vault,
                    }],
                )
                .await
                .unwrap();
            assert_eq!(chosen.conflicts.len(), conflicts);
        }

        // Exporting a backup needs the current unlock secret: the holder of
        // an unlocked phone picks the backup password, so a wrong secret or
        // a device key for a passphrase-sealed keyring is refused.
        assert!(
            client
                .export_dern_backup(
                    Protection::Passphrase {
                        passphrase: "wrong-pass".into(),
                    },
                    "attacker-backup-pass".into(),
                )
                .await
                .is_err()
        );
        assert!(
            client
                .export_dern_backup(
                    Protection::DeviceKey { key: vec![9; 32] },
                    "attacker-backup-pass".into(),
                )
                .await
                .is_err()
        );

        // Export encrypted .dern-backup from cached Personal vault.
        let backup = client
            .export_dern_backup(
                Protection::Passphrase {
                    passphrase: "pass".into(),
                },
                "strong-backup-pass".into(),
            )
            .await
            .unwrap();
        let header = inspect_dern_backup(backup.contents.clone()).unwrap();
        assert_eq!(header.format, "dern-backup");
        assert_eq!(header.account_did.as_deref(), Some(did));
        // This client cannot reach its server, so the backup holds only what
        // the device had cached, and has to say so.
        assert!(
            backup
                .warnings
                .iter()
                .any(|w| w.contains("could not list your vaults")),
            "{:?}",
            backup.warnings
        );
        assert!(
            backup
                .warnings
                .iter()
                .any(|w| w.starts_with("Personal: offline, using cached copy")),
            "{:?}",
            backup.warnings
        );

        // Plaintext export requires both real keyring reauthentication and risk acknowledgement.
        assert!(
            client
                .export_plaintext_reauth(
                    "csv".into(),
                    Protection::Passphrase {
                        passphrase: "wrong-pass".into(),
                    },
                    true,
                    false,
                )
                .await
                .is_err()
        );
        assert!(
            client
                .export_plaintext_reauth(
                    "csv".into(),
                    Protection::DeviceKey { key: vec![7; 32] },
                    true,
                    false,
                )
                .await
                .is_err()
        );
        assert!(
            client
                .export_plaintext_reauth(
                    "csv".into(),
                    Protection::Passphrase {
                        passphrase: "pass".into(),
                    },
                    false,
                    false,
                )
                .await
                .is_err()
        );
        let csv_export = client
            .export_plaintext_reauth(
                "csv".into(),
                Protection::Passphrase {
                    passphrase: "pass".into(),
                },
                true,
                false,
            )
            .await
            .unwrap();
        assert!(csv_export.contents.contains("Existing Service"));
        assert!(csv_export.security_warning.contains("WARNING"));
        // The default CSV neutralises formulas a vault member planted.
        assert!(csv_export.contents.contains("'@SUM(1+1)"));
        assert!(
            csv_export
                .contents
                .contains("'=HYPERLINK(\"\"https://evil.example/\"\")")
        );
        assert!(csv_export.security_warning.contains("single quote"));

        // Exact values only on explicit request, with a warning not to open
        // the file in a spreadsheet.
        let exact_export = client
            .export_plaintext_reauth(
                "csv".into(),
                Protection::Passphrase {
                    passphrase: "pass".into(),
                },
                true,
                true,
            )
            .await
            .unwrap();
        assert!(exact_export.contents.contains(",@SUM(1+1),"));
        assert!(!exact_export.contents.contains("'@SUM(1+1)"));
        assert!(
            exact_export
                .security_warning
                .contains("Do not open it in a spreadsheet")
        );

        let json_export = client
            .export_plaintext_reauth(
                "json".into(),
                Protection::Passphrase {
                    passphrase: "pass".into(),
                },
                true,
                false,
            )
            .await
            .unwrap();
        assert_eq!(json_export.format, "json");
        assert!(json_export.contents.contains("Existing Service"));

        // Rekey to DeviceKey and verify DeviceKey re-authentication gate.
        let device_key = Protection::DeviceKey { key: vec![9; 32] };
        client
            .change_protection(
                Protection::Passphrase {
                    passphrase: "pass".into(),
                },
                device_key.clone(),
            )
            .await
            .unwrap();
        assert!(
            client
                .export_plaintext_reauth(
                    "csv".into(),
                    Protection::DeviceKey { key: vec![8; 32] },
                    true,
                    false,
                )
                .await
                .is_err()
        );
        assert!(
            client
                .export_plaintext_reauth(
                    "csv".into(),
                    Protection::Passphrase {
                        passphrase: "pass".into(),
                    },
                    true,
                    false,
                )
                .await
                .is_err()
        );
        assert!(
            client
                .export_plaintext_reauth("csv".into(), device_key.clone(), false, false)
                .await
                .is_err()
        );
        let dk_export = client
            .export_plaintext_reauth("csv".into(), device_key, true, false)
            .await
            .unwrap();
        assert!(dk_export.contents.contains("Existing Service"));

        // Verify MemoryNetwork engine apply + restore_engine_backup directly.
        let report = apply_batch(
            &mem_engine,
            &import_apple_passwords_csv(std::str::from_utf8(csv_bytes).unwrap()).unwrap(),
            &ApplyOptions::default(),
        )
        .await
        .unwrap();
        assert_eq!(report.written_items, 2);
        assert_eq!(report.merged_items, 0);

        // Wrong backup password is refused cleanly.
        assert!(
            client
                .restore_dern_backup(
                    backup.contents,
                    "wrong-backup-pass".into(),
                    ImportDuplicatePolicy::Merge,
                    false,
                    false,
                )
                .await
                .is_err()
        );
    }
}
