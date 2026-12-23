//! Migration importers, dry-run preview/deduplication, and encrypted
//! `.dern-backup` archive support for Dern.
//!
//! Supported import sources:
//! - 1Password `.1pux` ZIP archives and CSV exports
//! - Bitwarden / Vaultwarden JSON and CSV exports
//! - `KeePassXC` / `KeePass2` encrypted `.kdbx` v3 and v4 databases
//! - Apple Passwords, Chrome, Edge, and Firefox CSV exports
//! - Developer `.env` and JSON secret files
//! - FIDO Credential Exchange Format (`CXF`) passkey batches

#![forbid(unsafe_code)]

pub mod apply;
pub mod backup;
pub mod bitwarden;
pub mod csv_browsers;
pub mod cxf;
pub mod destination;
pub mod dotenv;
pub mod error;
mod fallback;
pub mod kdbx;
pub mod model;
mod normalize;
pub mod onepux;
pub mod preview;

pub use apply::{
    ApplyOptions, ApplyReport, ImportPlan, apply_import, collect_engine_batch, collect_vault_batch,
    export_engine_backup, plan_import, restore_engine_backup,
};
pub use backup::{
    BackupHeader, BackupOptions, PLAINTEXT_EXPORT_WARNING, PlaintextCsvMode, PlaintextExport,
    PlaintextExportFormat, ReauthConfirmation, export_backup, export_plaintext_csv,
    export_plaintext_csv_authorized, export_plaintext_json, export_plaintext_json_authorized,
    import_backup, import_backup_with_limits, inspect_backup_header,
};
pub use bitwarden::{import_bitwarden_csv, import_bitwarden_json};
pub use csv_browsers::{
    import_apple_passwords_csv, import_browser_csv, import_chrome_csv, import_edge_csv,
    import_firefox_csv,
};
pub use cxf::import_cxf_batch;
pub use destination::{
    ImportDestination, can_receive_import, free_vault_name, previous_destination, route_import,
};
pub use dotenv::{DotEnvMode, import_dotenv, import_json_secrets};
pub use error::{ImportError, Result};
pub use kdbx::{KdbxCredentials, import_kdbx, import_kdbx_with_limits};
pub use model::{
    IMPORT_SOURCE_FIELD_LABEL, IMPORT_SOURCE_SECTION_TITLE, ImportBatch, ImportLimits,
    ImportSource, ImportWarning, ImportedAttachment, ImportedItem, ImportedVault, MAX_BACKUP_BYTES,
    WarningCode, import_source_ids,
};
pub use onepux::{import_1password_csv, import_1pux, import_1pux_with_limits};
pub use preview::{
    ConflictReason, DuplicatePolicy, ENCRYPTED_CLEANUP_REMINDER, ExistingItemSummary,
    ImportConflict, ImportPreview, PLAINTEXT_CLEANUP_REMINDER, PlannedVault, ResolutionAction,
    ResolvedBatch, build_preview, merge_item_plaintexts, resolve_import_batch,
};
