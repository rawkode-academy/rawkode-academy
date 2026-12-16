//! FIDO Alliance Credential Exchange Format (`CXF`) passkey batch importer.

use dern_core::passkey::import_cxf;

use crate::error::Result;
use crate::model::{ImportBatch, ImportSource, ImportedItem};
use crate::normalize::sanitize_vault_name;

/// Imports a batch of passkeys from a FIDO CXF JSON document, delegating
/// validation and `COSE_Key` reconstruction to [`dern_core::passkey::import_cxf`].
pub fn import_cxf_batch(cxf_json: &str, vault_name: &str) -> Result<ImportBatch> {
    let limits = crate::model::ImportLimits::default();
    limits.check_metadata_len(cxf_json.len(), "FIDO CXF JSON")?;
    let vault = sanitize_vault_name(vault_name);
    let credentials = import_cxf(cxf_json)?;
    limits.check_entry_count(credentials.len(), "FIDO CXF credentials")?;
    let mut batch = ImportBatch::new(ImportSource::FidoCxf);
    for cred in credentials {
        let pt = cred.to_item_plaintext(None);
        let mut item = ImportedItem::new(vault.clone(), pt);
        item.passkeys.push(cred);
        batch.push_item(item);
    }
    Ok(batch)
}
