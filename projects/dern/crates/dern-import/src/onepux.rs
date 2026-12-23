//! 1Password `.1pux` ZIP archive and CSV importers.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{Cursor, Read};

use base64::Engine as _;
use dern_core::encoding::Bytes;
use dern_core::item::{
    CustomField, CustomFieldKind, CustomSection, ItemPlaintext, ItemType, PASSKEY_ITEM_TYPE,
    PASSKEY_SECTION_TITLE, UrlBinding, UrlMatchMode,
};
use dern_core::passkey::{PasskeyCredential, PasskeyImport};
use serde::Deserialize;
use sha2::{Digest as _, Sha256};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};
use zip::ZipArchive;

use crate::error::{ImportError, Result};
use crate::model::{
    IMPORT_SOURCE_SECTION_TITLE, ImportBatch, ImportLimits, ImportSource, ImportWarning,
    ImportedAttachment, ImportedItem, WarningCode, set_import_source_id,
};
use crate::normalize::{
    normalize_card_number, normalize_db_scheme, normalize_expiry_mm_yy, normalize_http_url,
    normalize_iso_date, normalize_login_url, normalize_totp, parse_bool_flag, parse_tag_list,
    passes_luhn, preserve_url_binding, sanitize_item_name, sanitize_vault_name,
    unix_secs_to_iso_date,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PuxExportData {
    #[serde(default)]
    accounts: Vec<PuxAccount>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PuxAccount {
    #[serde(default)]
    attrs: PuxAccountAttrs,
    #[serde(default)]
    vaults: Vec<PuxVault>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PuxAccountAttrs {
    #[serde(default)]
    uuid: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    account_name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PuxVault {
    #[serde(default)]
    attrs: PuxVaultAttrs,
    #[serde(default)]
    items: Vec<PuxItem>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PuxVaultAttrs {
    #[serde(default)]
    uuid: String,
    #[serde(default)]
    name: String,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PuxItem {
    #[serde(default)]
    uuid: String,
    #[serde(default)]
    fav_index: i64,
    #[serde(default)]
    favorite: Option<bool>,
    #[serde(default)]
    created_at: u64,
    #[serde(default)]
    updated_at: u64,
    #[serde(default)]
    state: String,
    #[serde(default)]
    category_uuid: String,
    #[serde(default)]
    overview: PuxOverview,
    #[serde(default)]
    details: PuxDetails,
}

#[derive(Default, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PuxOverview {
    #[serde(default)]
    title: String,
    #[serde(default)]
    subtitle: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    urls: Vec<PuxUrl>,
    #[serde(default)]
    tags: Vec<String>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PuxUrl {
    #[serde(default)]
    label: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    mode: String,
}

#[derive(Default, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PuxDetails {
    #[serde(default)]
    login_fields: Vec<PuxLoginField>,
    #[serde(default)]
    notes_plain: Option<String>,
    #[serde(default)]
    sections: Vec<PuxSection>,
    #[serde(default)]
    password_history: Vec<PuxPasswordHistory>,
    #[serde(default)]
    document_attributes: Option<PuxFileRef>,
    /// Where "Password" items keep their password.
    #[serde(default)]
    password: Option<String>,
    /// Members this importer does not know, kept so that nothing in an
    /// export is silently dropped.
    #[serde(flatten)]
    other: BTreeMap<String, serde_json::Value>,
}

impl Drop for PuxDetails {
    fn drop(&mut self) {
        self.password.zeroize();
    }
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PuxLoginField {
    #[serde(default)]
    value: String,
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    field_type: String,
    #[serde(default)]
    designation: String,
}

impl Zeroize for PuxLoginField {
    fn zeroize(&mut self) {
        self.value.zeroize();
        self.id.zeroize();
        self.name.zeroize();
        self.field_type.zeroize();
        self.designation.zeroize();
    }
}

impl Drop for PuxLoginField {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for PuxLoginField {}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PuxPasswordHistory {
    #[serde(default)]
    value: String,
    #[serde(default)]
    time: u64,
}

impl Zeroize for PuxPasswordHistory {
    fn zeroize(&mut self) {
        self.value.zeroize();
        self.time.zeroize();
    }
}

impl Drop for PuxPasswordHistory {
    fn drop(&mut self) {
        self.zeroize();
    }
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PuxSection {
    #[serde(default)]
    title: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    fields: Vec<PuxSectionField>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PuxSectionField {
    #[serde(default)]
    title: String,
    #[serde(default)]
    id: String,
    #[serde(default)]
    value: serde_json::Value,
    #[serde(default)]
    guarded: bool,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PuxFileRef {
    #[serde(default)]
    file_name: String,
    #[serde(default)]
    document_id: String,
}

#[derive(Default, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PuxAddress {
    #[serde(default)]
    street: String,
    #[serde(default)]
    city: String,
    #[serde(default)]
    state: String,
    #[serde(default)]
    zip: String,
    #[serde(default)]
    country: String,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PuxPasskeyValue {
    #[serde(default)]
    credential_id: String,
    #[serde(default, alias = "privateKey")]
    key: String,
    #[serde(default, alias = "rpId")]
    relying_party: String,
    #[serde(default)]
    rp_name: Option<String>,
    #[serde(default)]
    user_handle: Option<String>,
    #[serde(default, alias = "userName")]
    username: String,
    #[serde(default)]
    user_display_name: Option<String>,
}

impl Zeroize for PuxPasskeyValue {
    fn zeroize(&mut self) {
        self.credential_id.zeroize();
        self.key.zeroize();
        self.relying_party.zeroize();
        self.rp_name.zeroize();
        self.user_handle.zeroize();
        self.username.zeroize();
        self.user_display_name.zeroize();
    }
}

impl Drop for PuxPasskeyValue {
    fn drop(&mut self) {
        self.zeroize();
    }
}

struct AttachmentStore {
    by_rel_path: HashMap<String, Zeroizing<Vec<u8>>>,
    by_doc_id: HashMap<String, (String, Zeroizing<Vec<u8>>)>,
    /// Paths under `files/` whose contents were over the size limit.
    oversized: BTreeSet<String>,
}

impl AttachmentStore {
    fn take_file(&mut self, doc_id: &str, filename: &str) -> Option<(String, Zeroizing<Vec<u8>>)> {
        let candidates = [
            format!("{doc_id}__{filename}"),
            format!("{doc_id}/{filename}"),
            filename.to_owned(),
            doc_id.to_owned(),
        ];
        for cand in candidates {
            if let Some(bytes) = self.by_rel_path.remove(&cand) {
                return Some((filename.to_owned(), bytes));
            }
        }
        if !doc_id.is_empty()
            && let Some((stored_name, bytes)) = self.by_doc_id.remove(doc_id)
        {
            let resolved = if filename.trim().is_empty() {
                stored_name
            } else {
                filename.to_owned()
            };
            return Some((resolved, bytes));
        }
        None
    }

    /// Whether the archive holds this file but it was too large to read.
    fn is_oversized(&self, doc_id: &str, filename: &str) -> bool {
        self.oversized.iter().any(|path| {
            path == filename
                || (!doc_id.is_empty()
                    && path
                        .strip_prefix(doc_id)
                        .is_some_and(|r| r.is_empty() || r.starts_with("__") || r.starts_with('/')))
        })
    }
}

impl Zeroize for AttachmentStore {
    fn zeroize(&mut self) {
        for (_, mut v) in self.by_rel_path.drain() {
            v.zeroize();
        }
        for (_, (mut name, mut v)) in self.by_doc_id.drain() {
            name.zeroize();
            v.zeroize();
        }
    }
}

impl Drop for AttachmentStore {
    fn drop(&mut self) {
        self.zeroize();
    }
}

/// Imports a 1Password `.1pux` ZIP archive using default security limits.
pub fn import_1pux(bytes: &[u8]) -> Result<ImportBatch> {
    import_1pux_with_limits(bytes, &ImportLimits::default())
}

/// Imports a 1Password `.1pux` ZIP archive enforcing `limits` against zip-slip and zip bombs.
pub fn import_1pux_with_limits(bytes: &[u8], limits: &ImportLimits) -> Result<ImportBatch> {
    let (raw_json, mut attachments) = read_pux_archive(bytes, limits)?;
    let parsed: PuxExportData = serde_json::from_slice(&raw_json)
        .map_err(|e| ImportError::malformed("1pux export.data", e))?;

    let mut batch = ImportBatch::new(ImportSource::OnePassword1Pux);
    let multi_account = parsed.accounts.len() > 1;

    for (account_index, account) in parsed.accounts.into_iter().enumerate() {
        let account_id = first_nonempty(&[
            &account.attrs.uuid,
            &account.attrs.account_name,
            &account.attrs.name,
        ])
        .map_or_else(|| format!("account-{account_index}"), ToOwned::to_owned);
        let acct_prefix = if multi_account {
            [&account.attrs.name, &account.attrs.account_name]
                .into_iter()
                .map(|label| strip_control_characters(label))
                .find(|label| !label.is_empty())
        } else {
            None
        };

        for vault in account.vaults {
            let base_vault = sanitize_vault_name(&vault.attrs.name);
            let vault_name = match &acct_prefix {
                Some(prefix) => format!("{prefix} / {base_vault}"),
                None => base_vault,
            };
            let vault_id = first_nonempty(&[&vault.attrs.uuid, &vault.attrs.name])
                .map_or_else(|| vault_name.clone(), ToOwned::to_owned);
            let source_prefix = format!("1pux:{account_id}:{vault_id}");
            convert_pux_vault(
                &mut batch,
                &vault_name,
                &source_prefix,
                &vault.items,
                &mut attachments,
            );
        }
    }
    Ok(batch)
}

/// Reads the export's `export.data` and files, within `limits`.
fn read_pux_archive(
    bytes: &[u8],
    limits: &ImportLimits,
) -> Result<(Zeroizing<Vec<u8>>, AttachmentStore)> {
    let mut archive = ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| ImportError::malformed("1pux archive", e))?;
    if archive.len() > limits.max_archive_entries {
        return Err(ImportError::security(
            "1pux archive",
            format!(
                "archive contains {} entries, exceeding limit {}",
                archive.len(),
                limits.max_archive_entries
            ),
        ));
    }

    let mut export_data: Option<Zeroizing<Vec<u8>>> = None;
    let mut attachments = AttachmentStore {
        by_rel_path: HashMap::new(),
        by_doc_id: HashMap::new(),
        oversized: BTreeSet::new(),
    };
    let mut total_decompressed = 0u64;

    for idx in 0..archive.len() {
        let mut entry = archive
            .by_index(idx)
            .map_err(|e| ImportError::malformed("1pux entry", e))?;
        let raw_name = entry
            .name()
            .map_err(|e| ImportError::malformed("1pux entry name", e))?
            .into_owned();
        validate_zip_entry_safety(&raw_name, &entry)?;
        if entry.is_dir() {
            continue;
        }
        let is_meta = matches!(raw_name.as_str(), "export.data" | "export.attributes");
        let entry_cap = if is_meta {
            limits.max_metadata_bytes
        } else {
            limits.max_attachment_bytes
        };
        let compressed_size = entry.compressed_size();
        let data = read_bounded_zip_entry(
            &raw_name,
            &mut entry,
            entry_cap,
            compressed_size,
            &mut total_decompressed,
            limits,
        )?;
        let Some(data) = data else {
            if is_meta {
                return Err(ImportError::security(
                    "zip entry size limit",
                    format!("entry {raw_name:?} exceeds {entry_cap} bytes"),
                ));
            }
            // One file too large for a vault must not keep everything else
            // out: the item that names it says it was left behind.
            if let Some(rel) = raw_name.strip_prefix("files/") {
                attachments.oversized.insert(rel.to_owned());
            }
            continue;
        };
        if raw_name == "export.data" {
            export_data = Some(data);
        } else if let Some(rel) = raw_name.strip_prefix("files/") {
            if let Some((doc_id, file_part)) = rel.split_once("__").or_else(|| rel.split_once('/'))
            {
                attachments
                    .by_doc_id
                    .insert(doc_id.to_owned(), (file_part.to_owned(), data.clone()));
            }
            attachments.by_rel_path.insert(rel.to_owned(), data);
        }
    }

    let raw_json =
        export_data.ok_or_else(|| ImportError::malformed("1pux archive", "missing export.data"))?;
    Ok((raw_json, attachments))
}

/// Converts one vault's items, recording each one's stable source identity
/// (`<source_prefix>:<item uuid>`).
fn convert_pux_vault(
    batch: &mut ImportBatch,
    vault_name: &str,
    source_prefix: &str,
    items: &[PuxItem],
    attachments: &mut AttachmentStore,
) {
    let mut seen_ids = BTreeSet::new();
    for (idx, item) in items.iter().enumerate() {
        let mut imported =
            convert_pux_item(vault_name, idx, item, attachments, &mut batch.warnings);
        let item_id = if item.uuid.trim().is_empty() {
            format!(
                "sha256-{}",
                short_digest(&[
                    &item.overview.title,
                    &item.category_uuid,
                    &item.created_at.to_string(),
                ])
            )
        } else {
            item.uuid.trim().to_owned()
        };
        let source_id = unique_source_id(&mut seen_ids, format!("{source_prefix}:{item_id}"));
        set_import_source_id(&mut imported.plaintext, &source_id);
        batch.push_item(imported);
    }
}

fn first_nonempty<'a>(candidates: &[&'a String]) -> Option<&'a str> {
    candidates.iter().map(|s| s.trim()).find(|s| !s.is_empty())
}

/// Removes control characters from an untrusted label and trims it, as
/// [`sanitize_vault_name`] does, but without its `Personal` fallback.
fn strip_control_characters(raw: &str) -> String {
    raw.chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .to_owned()
}

/// Hex SHA-256 prefix of NUL-separated `parts`, used as a stable, non-secret
/// identity when the source has no item identifier of its own.
fn short_digest(parts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update(part.as_bytes());
        hasher.update([0u8]);
    }
    dern_core::encoding::hex(&hasher.finalize()[..16])
}

/// Makes `base` unique within one source vault by numbering repeats.
fn unique_source_id(seen: &mut BTreeSet<String>, base: String) -> String {
    if seen.insert(base.clone()) {
        return base;
    }
    for n in 2u32.. {
        let candidate = format!("{base}#{n}");
        if seen.insert(candidate.clone()) {
            return candidate;
        }
    }
    unreachable!("infinite range")
}

fn validate_zip_entry_safety<R: Read>(name: &str, entry: &zip::read::ZipFile<'_, R>) -> Result<()> {
    if name.is_empty()
        || name.starts_with('/')
        || name.starts_with('\\')
        || name.contains('\\')
        || name.contains(':')
        || name.chars().any(|c| c.is_control() || c == '\0')
    {
        return Err(ImportError::security(
            "zip entry path",
            format!("unsafe archive entry path {name:?}"),
        ));
    }
    if name.split('/').any(|seg| seg == "..") || entry.enclosed_name().is_none() {
        return Err(ImportError::security(
            "zip-slip path traversal",
            format!("archive entry escapes root: {name:?}"),
        ));
    }
    if entry.is_symlink()
        || entry
            .unix_mode()
            .is_some_and(|m| (m & 0o170_000) == 0o120_000)
    {
        return Err(ImportError::security(
            "zip symlink",
            format!("symbolic link rejected in archive: {name:?}"),
        ));
    }
    Ok(())
}

/// Reads one entry, or returns `None` as soon as it exceeds `entry_cap`. What
/// was read counts towards the archive's total either way.
fn read_bounded_zip_entry<R: Read>(
    name: &str,
    entry: &mut R,
    entry_cap: usize,
    compressed_size: u64,
    total_decompressed: &mut u64,
    limits: &ImportLimits,
) -> Result<Option<Zeroizing<Vec<u8>>>> {
    let mut out = Zeroizing::new(Vec::new());
    let limit = (entry_cap as u64).saturating_add(1);
    let mut chunk = Zeroizing::new([0u8; 8192]);
    let mut limited = entry.take(limit);
    loop {
        let n = limited.read(&mut *chunk)?;
        if n == 0 {
            break;
        }
        *total_decompressed = total_decompressed
            .checked_add(n as u64)
            .filter(|&tot| tot <= limits.max_total_decompressed_bytes)
            .ok_or_else(|| {
                ImportError::security(
                    "zip bomb protection",
                    format!(
                        "archive total decompressed size exceeds {} bytes",
                        limits.max_total_decompressed_bytes
                    ),
                )
            })?;
        if out.len().saturating_add(n) > entry_cap {
            return Ok(None);
        }
        out.extend_from_slice(&chunk[..n]);
        if out.len() as u64 > limits.ratio_threshold_bytes {
            let ratio_exceeded = compressed_size == 0
                || (out.len() as u64) / compressed_size > limits.max_compression_ratio;
            if ratio_exceeded {
                return Err(ImportError::security(
                    "zip bomb compression ratio",
                    format!("entry {name:?} exceeded compression ratio limit"),
                ));
            }
        }
    }
    Ok(Some(out))
}

#[derive(Default)]
struct ExtractedPuxFields {
    login_username: Option<String>,
    login_password: Option<String>,
    /// The account the item signs in with, such as `GitHub`.
    sso_provider: Option<String>,
    totp: Option<String>,
    all_fields: BTreeMap<String, String>,
    sections: Vec<CustomSection>,
    passkeys: Vec<PasskeyCredential>,
    attachments: Vec<ImportedAttachment>,
    address: Option<PuxAddress>,
    ssh_private: Option<String>,
    ssh_public: Option<String>,
    login_extra: Vec<CustomField>,
}

#[allow(clippy::too_many_lines)] // Linear walk over every part of a 1Password item.
fn convert_pux_item(
    vault_name: &str,
    index: usize,
    item: &PuxItem,
    store: &mut AttachmentStore,
    warnings: &mut Vec<ImportWarning>,
) -> ImportedItem {
    let fallback_name = format!("1Password Item {}", index + 1);
    let name = sanitize_item_name(&item.overview.title, &fallback_name);
    let mut extracted = ExtractedPuxFields::default();

    for (field_index, lf) in item.details.login_fields.iter().enumerate() {
        let desig = lf.designation.trim().to_ascii_lowercase();
        let id = lf.id.trim().to_ascii_lowercase();
        let lname = lf.name.trim().to_ascii_lowercase();
        if lf.value.is_empty() {
            continue;
        }
        let is_username = desig == "username" || id == "username" || lname == "username";
        let is_password = desig == "password" || id == "password" || lname == "password";
        if is_username && extracted.login_username.is_none() {
            extracted.login_username = Some(lf.value.clone());
            continue;
        }
        if is_password && extracted.login_password.is_none() {
            extracted.login_password = Some(lf.value.clone());
            continue;
        }
        // Every other login form field ("memorable word", "customer number", a
        // second password, ...) is kept as a custom field.
        let label = first_nonempty(&[&lf.name, &lf.id, &lf.designation])
            .map_or_else(|| format!("Field {}", field_index + 1), ToOwned::to_owned);
        let kind = if is_password {
            CustomFieldKind::Concealed
        } else {
            match lf.field_type.trim() {
                "P" => CustomFieldKind::Concealed,
                "E" => CustomFieldKind::Email,
                "U" => CustomFieldKind::Url,
                _ => CustomFieldKind::Text,
            }
        };
        let key = normalize_lookup_key(&lf.name, &lf.id);
        if !key.is_empty() {
            extracted
                .all_fields
                .entry(key)
                .or_insert_with(|| lf.value.clone());
        }
        extracted.login_extra.push(CustomField {
            label,
            value: lf.value.clone(),
            kind,
        });
    }

    extract_pux_item_password(&item.details, &mut extracted);

    if let Some(doc_ref) = &item.details.document_attributes {
        let mut doc_fields = Vec::new();
        attach_pux_file(
            vault_name,
            &name,
            "Document",
            doc_ref,
            store,
            &mut extracted,
            &mut doc_fields,
            warnings,
        );
        if !doc_fields.is_empty() {
            extracted.sections.push(CustomSection {
                title: "Document".into(),
                fields: doc_fields,
            });
        }
    }

    for sec in &item.details.sections {
        extract_pux_section(vault_name, &name, sec, store, &mut extracted, warnings);
    }

    keep_unknown_pux_details(&item.details, &mut extracted);

    let kind = map_pux_category(
        &item.category_uuid,
        &extracted,
        item,
        warnings,
        vault_name,
        &name,
    );
    let mut pt = ItemPlaintext::new(name.clone(), kind.clone());
    pt.favorite = item.fav_index > 0 || item.favorite.unwrap_or(false);
    pt.archived = item.state.eq_ignore_ascii_case("archived");
    if item.state.eq_ignore_ascii_case("trashed") {
        pt.deleted_at = Some(item.updated_at.max(1));
    }
    pt.created_at = item.created_at;
    pt.updated_at = item.updated_at.max(item.created_at);
    pt.tags = item
        .overview
        .tags
        .iter()
        .map(|t| t.trim().to_owned())
        .filter(|t| !t.is_empty())
        .collect();
    pt.notes = item
        .details
        .notes_plain
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    pt.urls = collect_pux_urls(&item.overview);

    populate_cue_fields(vault_name, &name, item, &mut extracted, &mut pt, warnings);
    preserve_unmapped_pux_values(&mut extracted, &pt);
    pt.sections = extracted.sections;

    let mut imported = ImportedItem::new(vault_name, pt);
    imported.passkeys = extracted.passkeys;
    imported.attachments = extracted.attachments;

    for hist in &item.details.password_history {
        if !hist.value.is_empty() {
            imported
                .plaintext
                .past_passwords
                .push(dern_core::item::PastPassword {
                    time: hist.time,
                    value: hist.value.clone(),
                });
            let mut h_pt = ItemPlaintext::new(name.clone(), kind.clone());
            h_pt.fields.insert("password".into(), hist.value.clone());
            h_pt.updated_at = hist.time;
            imported.history.push(h_pt);
        }
    }
    imported
}

/// Takes the password stored on the item itself rather than in a login form
/// field. When a form field already gave a different one, both are kept.
fn extract_pux_item_password(details: &PuxDetails, out: &mut ExtractedPuxFields) {
    let Some(password) = details.password.as_ref().filter(|p| !p.is_empty()) else {
        return;
    };
    match &out.login_password {
        None => out.login_password = Some(password.clone()),
        Some(current) if current == password => {}
        Some(_) => out.login_extra.push(CustomField {
            label: "password".into(),
            value: password.clone(),
            kind: CustomFieldKind::Concealed,
        }),
    }
}

/// Keeps item details this importer does not know as concealed fields, since
/// any of them could be a secret.
fn keep_unknown_pux_details(details: &PuxDetails, out: &mut ExtractedPuxFields) {
    let fields: Vec<CustomField> = details
        .other
        .iter()
        .filter(|(_, value)| !json_is_empty(value))
        .filter_map(|(key, value)| {
            Some(CustomField {
                label: key.clone(),
                value: stringify_json(value)?,
                kind: CustomFieldKind::Concealed,
            })
        })
        .collect();
    if !fields.is_empty() {
        out.sections.push(CustomSection {
            title: "Other 1Password Data".into(),
            fields,
        });
    }
}

fn extract_pux_section(
    vault_name: &str,
    item_name: &str,
    sec: &PuxSection,
    store: &mut AttachmentStore,
    out: &mut ExtractedPuxFields,
    warnings: &mut Vec<ImportWarning>,
) {
    let mut title = if !sec.title.trim().is_empty() {
        sec.title.trim().to_owned()
    } else if !sec.name.trim().is_empty() {
        sec.name.trim().to_owned()
    } else {
        "Details".to_owned()
    };
    // These titles carry meaning in Dern; a 1Password section of the same name
    // must not be mistaken for an attached passkey or an import marker.
    if title == PASSKEY_SECTION_TITLE || title == IMPORT_SOURCE_SECTION_TITLE {
        title = format!("{title} (1Password)");
    }
    let mut custom_fields = Vec::new();

    for field in &sec.fields {
        extract_pux_field(
            vault_name,
            item_name,
            field,
            store,
            out,
            &mut custom_fields,
            warnings,
        );
    }

    if !custom_fields.is_empty() {
        out.sections.push(CustomSection {
            title,
            fields: custom_fields,
        });
    }
}

fn extract_pux_field(
    vault_name: &str,
    item_name: &str,
    field: &PuxSectionField,
    store: &mut AttachmentStore,
    out: &mut ExtractedPuxFields,
    custom_fields: &mut Vec<CustomField>,
    warnings: &mut Vec<ImportWarning>,
) {
    let label = first_nonempty(&[&field.title, &field.id])
        .map_or_else(|| synthesized_label(&field.value), ToOwned::to_owned);
    let key_norm = normalize_lookup_key(&field.id, &field.title);

    if extract_sso_provider(vault_name, item_name, field, &label, out, warnings) {
        return;
    }

    if let Some(obj) = field.value.as_object()
        && handle_pux_object_field(
            vault_name,
            item_name,
            &label,
            obj,
            store,
            out,
            custom_fields,
            warnings,
        )
    {
        return;
    }

    let extracted = extract_scalar_pux_value(&field.value, field.guarded)
        .or_else(|| fallback_pux_value(&field.value, field.guarded));
    if let Some((val, kind)) = extracted {
        if kind == CustomFieldKind::Totp && out.totp.is_none() {
            out.totp = normalize_totp(&val);
        }
        if !key_norm.is_empty() {
            out.all_fields
                .entry(key_norm)
                .or_insert_with(|| val.clone());
        }
        custom_fields.push(CustomField {
            label,
            value: val,
            kind,
        });
    }
}

/// Takes the account from a "sign in with" field. `false` leaves the field to
/// be kept as it is.
///
/// 1Password does not document the shape of `ssoLogin`, so one that names no
/// provider is kept and reported by its keys, which are not secret.
fn extract_sso_provider(
    vault_name: &str,
    item_name: &str,
    field: &PuxSectionField,
    label: &str,
    out: &mut ExtractedPuxFields,
    warnings: &mut Vec<ImportWarning>,
) -> bool {
    let sso = field.value.get("ssoLogin").filter(|v| !json_is_empty(v));
    let named = [&field.title, &field.id]
        .iter()
        .any(|l| normalize_lookup_key("", l) == "signinwith");
    let provider = match sso {
        Some(value) => sso_provider_name(value),
        None if named && !field.guarded => ["string", "menu"]
            .iter()
            .find_map(|key| field.value.get(key)?.as_str())
            .and_then(display_provider),
        None => return false,
    };
    let Some(provider) = provider else {
        if let Some(value) = sso {
            let keys: Vec<&str> = value
                .as_object()
                .map_or_default(|o| o.keys().map(String::as_str).collect());
            warnings.push(ImportWarning::new(
                Some(vault_name),
                Some(item_name),
                WarningCode::MalformedField,
                format!("sign-in field {label:?} names no provider this importer knows; kept as it is (keys: {keys:?})"),
            ));
        }
        return false;
    };
    if out.sso_provider.is_some() {
        return false;
    }
    out.sso_provider = Some(provider);
    // Anything besides the provider, such as a link to another item, is kept.
    !sso.and_then(serde_json::Value::as_object).is_some_and(|o| {
        o.iter()
            .any(|(key, v)| !SSO_PROVIDER_KEYS.contains(&key.as_str()) && !json_is_empty(v))
    })
}

/// Keys of an `ssoLogin` value that name the provider, best first.
const SSO_PROVIDER_KEYS: [&str; 3] = ["provider", "providerName", "name"];

fn sso_provider_name(value: &serde_json::Value) -> Option<String> {
    match value {
        serde_json::Value::String(s) => display_provider(s),
        serde_json::Value::Object(obj) => SSO_PROVIDER_KEYS
            .iter()
            .filter_map(|key| obj.get(*key))
            .find_map(sso_provider_name),
        _ => None,
    }
}

/// A provider's name as people write it: exports use identifiers such as
/// `github`. One not listed is kept as it is.
fn display_provider(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let known = [
        "Amazon",
        "Apple",
        "Atlassian",
        "Bitbucket",
        "Discord",
        "Facebook",
        "GitHub",
        "GitLab",
        "Google",
        "LinkedIn",
        "Microsoft",
        "Okta",
        "Slack",
        "Twitter",
    ];
    let name = known
        .into_iter()
        .find(|name| name.eq_ignore_ascii_case(raw))
        .unwrap_or(raw);
    (!name.is_empty()).then(|| name.to_owned())
}

/// The first web address of an item that may be matched for filling. The
/// primary `url` is matched in domain mode, so it never takes a URL the export
/// limited to "never".
fn primary_login_url(item: &PuxItem, pt: &ItemPlaintext) -> Option<String> {
    pt.urls
        .iter()
        .filter(|b| b.mode != UrlMatchMode::Never)
        .find_map(|b| normalize_login_url(&b.url))
        .or_else(|| {
            normalize_login_url(&item.overview.url).filter(|u| {
                !pt.urls
                    .iter()
                    .any(|b| b.mode == UrlMatchMode::Never && b.url == *u)
            })
        })
}

/// A label for a field with neither title nor id, from its value's type key.
fn synthesized_label(value: &serde_json::Value) -> String {
    let key = value
        .as_object()
        .and_then(|obj| obj.keys().next())
        .map_or("field", String::as_str);
    let mut chars = key.chars();
    chars.next().map_or_else(
        || "Field".to_owned(),
        |first| first.to_uppercase().chain(chars).collect(),
    )
}

/// Keeps a value whose shape [`extract_scalar_pux_value`] does not recognise
/// (object-form email, gender, string or fractional dates, future types) as
/// text, so nothing in the export is silently dropped.
fn fallback_pux_value(val: &serde_json::Value, guarded: bool) -> Option<(String, CustomFieldKind)> {
    let (key, inner) = match val {
        serde_json::Value::Object(obj) => {
            let (k, v) = obj.iter().find(|(_, v)| !json_is_empty(v))?;
            (k.as_str(), v)
        }
        other => ("", other),
    };
    if json_is_empty(inner) {
        return None;
    }
    let text = stringify_json(inner)?;
    let kind = if guarded {
        CustomFieldKind::Concealed
    } else {
        match key {
            "email" => CustomFieldKind::Email,
            "url" => CustomFieldKind::Url,
            "phone" => CustomFieldKind::Phone,
            "totp" => CustomFieldKind::Totp,
            "concealed" | "pwd" | "creditCardNumber" => CustomFieldKind::Concealed,
            "date" => {
                return Some(
                    normalize_iso_date(&text).map_or((text, CustomFieldKind::Text), |iso| {
                        (iso, CustomFieldKind::Date)
                    }),
                );
            }
            "address" => CustomFieldKind::Address,
            _ => CustomFieldKind::Text,
        }
    };
    Some((text, kind))
}

fn json_is_empty(v: &serde_json::Value) -> bool {
    match v {
        serde_json::Value::Null => true,
        serde_json::Value::String(s) => s.trim().is_empty(),
        serde_json::Value::Array(a) => a.iter().all(json_is_empty),
        serde_json::Value::Object(o) => o.values().all(json_is_empty),
        serde_json::Value::Bool(_) | serde_json::Value::Number(_) => false,
    }
}

/// Renders a JSON value as readable text: strings verbatim, an object's
/// address-like string member (`email_address`, `value`, ...) when it has one,
/// otherwise compact JSON.
fn stringify_json(v: &serde_json::Value) -> Option<String> {
    match v {
        serde_json::Value::Null => None,
        serde_json::Value::String(s) => Some(s.clone()),
        serde_json::Value::Bool(b) => Some(b.to_string()),
        serde_json::Value::Number(n) => Some(n.to_string()),
        serde_json::Value::Object(obj) => {
            for key in [
                "email_address",
                "emailAddress",
                "address",
                "value",
                "string",
            ] {
                if let Some(s) = obj.get(key).and_then(serde_json::Value::as_str)
                    && !s.trim().is_empty()
                {
                    return Some(s.to_owned());
                }
            }
            let strings: Vec<&str> = obj
                .values()
                .filter_map(serde_json::Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .collect();
            if strings.len() == 1 && obj.len() == 1 {
                return Some(strings[0].to_owned());
            }
            serde_json::to_string(v).ok()
        }
        serde_json::Value::Array(_) => serde_json::to_string(v).ok(),
    }
}

/// Keeps every extracted value the typed CUE mapping did not consume as a
/// custom field: extra login form fields, a username or password the item's
/// type has no slot for, and SSH keys on types other than `#SshKey`.
fn preserve_unmapped_pux_values(ext: &mut ExtractedPuxFields, pt: &ItemPlaintext) {
    let stored = |v: &str| pt.fields.values().any(|f| f == v);
    let mut kept = std::mem::take(&mut ext.login_extra);
    if let Some(u) = &ext.login_username
        && !stored(u)
    {
        kept.insert(
            0,
            CustomField {
                label: "username".into(),
                value: u.clone(),
                kind: CustomFieldKind::Text,
            },
        );
    }
    if let Some(p) = &ext.login_password
        && !stored(p)
    {
        kept.push(CustomField {
            label: "password".into(),
            value: p.clone(),
            kind: CustomFieldKind::Concealed,
        });
    }
    if let Some(provider) = &ext.sso_provider
        && !stored(provider)
    {
        kept.push(CustomField {
            label: "sign in with".into(),
            value: provider.clone(),
            kind: CustomFieldKind::Text,
        });
    }
    if !kept.is_empty() {
        ext.sections.insert(
            0,
            CustomSection {
                title: "Login Fields".into(),
                fields: kept,
            },
        );
    }

    let mut ssh = Vec::new();
    if let Some(private) = &ext.ssh_private
        && !stored(private)
    {
        ssh.push(CustomField {
            label: "privateKey".into(),
            value: private.clone(),
            kind: CustomFieldKind::Concealed,
        });
    }
    if let Some(public) = &ext.ssh_public
        && !stored(public)
    {
        ssh.push(CustomField {
            label: "publicKey".into(),
            value: public.clone(),
            kind: CustomFieldKind::Text,
        });
    }
    if !ssh.is_empty() {
        ext.sections.push(CustomSection {
            title: "SSH Key".into(),
            fields: ssh,
        });
    }
}

/// Attaches a referenced 1Password file, or, when its bytes are missing from
/// the archive or too large, warns and keeps a field naming the attachment.
#[allow(clippy::too_many_arguments)] // Mirrors `handle_pux_object_field`'s context.
fn attach_pux_file(
    vault_name: &str,
    item_name: &str,
    label: &str,
    fref: &PuxFileRef,
    store: &mut AttachmentStore,
    out: &mut ExtractedPuxFields,
    custom_fields: &mut Vec<CustomField>,
    warnings: &mut Vec<ImportWarning>,
) {
    let display_name = if fref.file_name.trim().is_empty() {
        "attachment".to_owned()
    } else {
        fref.file_name.trim().to_owned()
    };
    let note = if let Some((fname, data)) = store.take_file(&fref.document_id, &fref.file_name) {
        match ImportedAttachment::new(&fname, None, data) {
            Ok(att) => {
                out.attachments.push(att);
                return;
            }
            Err(e) => {
                warnings.push(ImportWarning::new(
                    Some(vault_name),
                    Some(item_name),
                    WarningCode::OversizedEntrySkipped,
                    format!("skipped attachment {fname:?}: {e}"),
                ));
                format!("{display_name} (not imported: too large)")
            }
        }
    } else if store.is_oversized(&fref.document_id, &fref.file_name) {
        warnings.push(ImportWarning::new(
            Some(vault_name),
            Some(item_name),
            WarningCode::OversizedEntrySkipped,
            format!("skipped attachment {display_name:?}: over the size limit for one file"),
        ));
        format!("{display_name} (not imported: too large)")
    } else {
        warnings.push(ImportWarning::new(
            Some(vault_name),
            Some(item_name),
            WarningCode::MalformedField,
            format!("attachment {display_name:?} is missing from the export archive"),
        ));
        format!("{display_name} (missing from export)")
    };
    custom_fields.push(CustomField {
        label: if label.trim().is_empty() {
            "Attachment".to_owned()
        } else {
            label.to_owned()
        },
        value: note,
        kind: CustomFieldKind::Text,
    });
}

#[allow(clippy::too_many_arguments)] // Handles distinct structured 1Password field object variants.
fn handle_pux_object_field(
    vault_name: &str,
    item_name: &str,
    label: &str,
    obj: &serde_json::Map<String, serde_json::Value>,
    store: &mut AttachmentStore,
    out: &mut ExtractedPuxFields,
    custom_fields: &mut Vec<CustomField>,
    warnings: &mut Vec<ImportWarning>,
) -> bool {
    if let Some(pk_val) = obj.get("passkey") {
        match serde_json::from_value::<PuxPasskeyValue>(pk_val.clone())
            .map_err(|e| ImportError::malformed("1pux passkey", e))
            .and_then(|pk| convert_pux_passkey(&pk))
        {
            Ok(cred) => out.passkeys.push(cred),
            Err(e) => {
                warnings.push(ImportWarning::new(
                    Some(vault_name),
                    Some(item_name),
                    WarningCode::MalformedField,
                    format!("kept unreadable passkey in {label:?} as a concealed field: {e}"),
                ));
                if let Ok(raw) = serde_json::to_string(pk_val) {
                    custom_fields.push(CustomField {
                        label: format!("{label} (unreadable passkey)"),
                        value: raw,
                        kind: CustomFieldKind::Concealed,
                    });
                }
            }
        }
        return true;
    }
    if let Some(file_val) = obj.get("file")
        && let Ok(fref) = serde_json::from_value::<PuxFileRef>(file_val.clone())
    {
        attach_pux_file(
            vault_name,
            item_name,
            label,
            &fref,
            store,
            out,
            custom_fields,
            warnings,
        );
        return true;
    }
    if let Some(ssh_val) = obj.get("sshKey") {
        if let Some(priv_key) = ssh_val
            .get("privateKey")
            .or_else(|| ssh_val.get("metadata").and_then(|m| m.get("privateKey")))
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
        {
            out.ssh_private = Some(priv_key.to_owned());
        }
        if let Some(pub_key) = ssh_val
            .get("metadata")
            .and_then(|m| m.get("publicKey"))
            .or_else(|| ssh_val.get("publicKey"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
        {
            out.ssh_public = Some(pub_key.to_owned());
        }
        return true;
    }
    if let Some(addr_val) = obj.get("address")
        && let Ok(addr) = serde_json::from_value::<PuxAddress>(addr_val.clone())
    {
        let summary = [
            addr.street.as_str(),
            addr.city.as_str(),
            addr.state.as_str(),
            addr.zip.as_str(),
            addr.country.as_str(),
        ]
        .into_iter()
        .filter(|s| !s.trim().is_empty())
        .collect::<Vec<_>>()
        .join(", ");
        out.address = Some(addr);
        if !summary.is_empty() {
            custom_fields.push(CustomField {
                label: label.to_owned(),
                value: summary,
                kind: CustomFieldKind::Address,
            });
        }
        return true;
    }
    false
}

fn extract_scalar_pux_value(
    val: &serde_json::Value,
    guarded: bool,
) -> Option<(String, CustomFieldKind)> {
    let obj = val.as_object()?;
    if let Some(s) = obj.get("totp").and_then(|v| v.as_str()) {
        return (!s.trim().is_empty()).then(|| (s.trim().to_owned(), CustomFieldKind::Totp));
    }
    if let Some(s) = obj.get("concealed").and_then(|v| v.as_str()) {
        return (!s.is_empty()).then(|| (s.to_owned(), CustomFieldKind::Concealed));
    }
    if let Some(s) = obj.get("url").and_then(|v| v.as_str()) {
        return (!s.trim().is_empty()).then(|| (s.trim().to_owned(), CustomFieldKind::Url));
    }
    if let Some(s) = obj.get("email").and_then(|v| v.as_str()) {
        return (!s.trim().is_empty()).then(|| (s.trim().to_owned(), CustomFieldKind::Email));
    }
    if let Some(s) = obj.get("phone").and_then(|v| v.as_str()) {
        return (!s.trim().is_empty()).then(|| (s.trim().to_owned(), CustomFieldKind::Phone));
    }
    if let Some(s) = obj.get("reference").and_then(|v| v.as_str()) {
        return (!s.trim().is_empty()).then(|| (s.trim().to_owned(), CustomFieldKind::Reference));
    }
    if let Some(d) = obj.get("date").and_then(serde_json::Value::as_i64) {
        return unix_secs_to_iso_date(d).map(|iso| (iso, CustomFieldKind::Date));
    }
    if let Some(my) = obj.get("monthYear").and_then(serde_json::Value::as_i64) {
        let formatted = normalize_expiry_mm_yy(&my.to_string()).unwrap_or_else(|| my.to_string());
        return Some((formatted, CustomFieldKind::MonthYear));
    }
    for key in [
        "string",
        "menu",
        "creditCardNumber",
        "creditCardType",
        "pwd",
    ] {
        if let Some(s) = obj.get(key).and_then(|v| v.as_str())
            && !s.is_empty()
        {
            let kind = if guarded || key == "creditCardNumber" || key == "pwd" {
                CustomFieldKind::Concealed
            } else {
                CustomFieldKind::Text
            };
            return Some((s.to_owned(), kind));
        }
    }
    None
}

fn convert_pux_passkey(pk: &PuxPasskeyValue) -> Result<PasskeyCredential> {
    let cred_id = decode_flexible_bytes(&pk.credential_id)?;
    let user_handle = match pk.user_handle.as_deref() {
        Some(uh) if !uh.trim().is_empty() => decode_flexible_bytes(uh)?,
        _ => Vec::new(),
    };
    let priv_bytes = Zeroizing::new(decode_flexible_bytes(&pk.key)?);
    let user_name = if pk.username.trim().is_empty() {
        "passkey-user".to_owned()
    } else {
        pk.username.trim().to_owned()
    };
    Ok(PasskeyCredential::from_import(&PasskeyImport {
        rp_id: pk.relying_party.trim().to_owned(),
        rp_name: pk.rp_name.clone(),
        credential_id: Bytes(cred_id),
        user_handle: Bytes(user_handle),
        user_name,
        user_display_name: pk.user_display_name.clone(),
        algorithm: None,
        private_key: Bytes(priv_bytes.to_vec()),
        sign_count: 0,
        created_at: 0,
        updated_at: 0,
        backup_eligible: true,
        backed_up: true,
    })?)
}

pub(crate) fn decode_flexible_bytes(raw: &str) -> Result<Vec<u8>> {
    let trimmed = raw.trim();
    if trimmed.starts_with("-----BEGIN ") {
        return Ok(trimmed.as_bytes().to_vec());
    }
    if let Ok(b) =
        base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(trimmed.trim_end_matches('='))
    {
        return Ok(b);
    }
    if let Ok(b) = base64::engine::general_purpose::STANDARD.decode(trimmed) {
        return Ok(b);
    }
    Err(ImportError::malformed(
        "base64 credential bytes",
        "invalid encoding",
    ))
}

fn normalize_lookup_key(id: &str, title: &str) -> String {
    let raw = if id.trim().is_empty() { title } else { id };
    raw.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn collect_pux_urls(overview: &PuxOverview) -> Vec<UrlBinding> {
    let mut out = Vec::new();
    for u in &overview.urls {
        let mode = match u.mode.trim().to_ascii_lowercase().as_str() {
            "exact" => UrlMatchMode::Exact,
            "host" => UrlMatchMode::Host,
            "startswith" | "starts_with" => UrlMatchMode::StartsWith,
            "never" => UrlMatchMode::Never,
            _ => UrlMatchMode::Domain,
        };
        if let Some(binding) = preserve_url_binding(&u.url, mode, Some(u.label.clone()))
            && !out.iter().any(|b: &UrlBinding| b.url == binding.url)
        {
            out.push(binding);
        }
    }
    if !overview.url.trim().is_empty()
        && let Some(binding) = preserve_url_binding(&overview.url, UrlMatchMode::Domain, None)
        && !out.iter().any(|b| b.url == binding.url)
    {
        out.push(binding);
    }
    out
}

fn map_pux_category(
    cat: &str,
    extracted: &ExtractedPuxFields,
    item: &PuxItem,
    warnings: &mut Vec<ImportWarning>,
    vault_name: &str,
    item_name: &str,
) -> ItemType {
    let type_name = match cat.trim() {
        "001" => {
            if extracted.login_password.is_none() && !extracted.passkeys.is_empty() {
                PASSKEY_ITEM_TYPE
            } else if extracted.sso_provider.is_some()
                && extracted.login_password.is_none()
                && !["password", "pass"]
                    .iter()
                    .any(|key| extracted.all_fields.contains_key(*key))
            {
                "#SsoLogin"
            } else {
                "#Login"
            }
        }
        "002" => "#CreditCard",
        "003" => "#Note",
        "004" => "#Identity",
        "005" => {
            if extracted.login_username.is_some() || !item.overview.url.trim().is_empty() {
                "#Login"
            } else {
                "#Secret"
            }
        }
        "006" | "104" | "108" => "#Document",
        "100" => "#SoftwareLicense",
        "101" => "#BankAccount",
        "102" => "#Database",
        "103" => "#DrivingLicence",
        "105" | "107" => "#Membership",
        "106" => "#Passport",
        "109" => "#WirelessRouter",
        "110" => "#Server",
        "111" => "#Login",
        "112" => "#ApiKey",
        "113" => "#MedicalRecord",
        "114" => "#SshKey",
        "115" => "#CryptoWallet",
        "116" if !extracted.passkeys.is_empty() => PASSKEY_ITEM_TYPE,
        "116" => {
            warnings.push(ImportWarning::new(
                Some(vault_name),
                Some(item_name),
                WarningCode::FallbackType,
                "passkey item has no readable passkey; kept its other fields",
            ));
            if extracted.login_password.is_some() {
                "#Login"
            } else {
                "#Note"
            }
        }
        other => {
            warnings.push(ImportWarning::new(
                Some(vault_name),
                Some(item_name),
                WarningCode::FallbackType,
                format!("unknown 1Password category {other:?} mapped to #Note"),
            ));
            "#Note"
        }
    };
    ItemType::parse(type_name).expect("core type name is valid")
}

#[allow(clippy::too_many_lines)] // Straightforward 1-to-1 field mapping across Dern's 21 core types.
fn populate_cue_fields(
    vault_name: &str,
    item_name: &str,
    item: &PuxItem,
    ext: &mut ExtractedPuxFields,
    pt: &mut ItemPlaintext,
    warnings: &mut Vec<ImportWarning>,
) {
    let get_any = |keys: &[&str]| -> Option<String> {
        for k in keys {
            if let Some(v) = ext.all_fields.get(*k)
                && !v.trim().is_empty()
            {
                return Some(v.clone());
            }
        }
        None
    };

    match pt.kind.as_str() {
        "#Login" => {
            if let Some(u) = ext
                .login_username
                .clone()
                .or_else(|| get_any(&["username", "email", "user"]))
            {
                pt.fields.insert("username".into(), u);
            }
            if let Some(p) = ext
                .login_password
                .clone()
                .or_else(|| get_any(&["password", "pass"]))
            {
                pt.fields.insert("password".into(), p);
            } else {
                warnings.push(ImportWarning::new(
                    Some(vault_name),
                    Some(item_name),
                    WarningCode::EmptySecret,
                    "login item has no password",
                ));
            }
            if let Some(u) = primary_login_url(item, pt) {
                pt.fields.insert("url".into(), u);
            }
            if let Some(t) = ext.totp.clone() {
                pt.fields.insert("totp".into(), t);
            }
        }
        "#SsoLogin" => {
            insert_opt(&mut pt.fields, "provider", ext.sso_provider.clone());
            insert_opt(
                &mut pt.fields,
                "username",
                ext.login_username
                    .clone()
                    .or_else(|| get_any(&["username", "email", "user"])),
            );
            let url = primary_login_url(item, pt);
            insert_opt(&mut pt.fields, "url", url);
        }
        "#Passkey" => {
            if let Some(cred) = ext.passkeys.first() {
                let converted = cred.to_item_plaintext(Some(item_name));
                pt.fields.clone_from(&converted.fields);
                if pt.urls.is_empty() {
                    pt.urls.clone_from(&converted.urls);
                }
                for sec in &converted.sections {
                    if !ext.sections.iter().any(|s| s.title == sec.title) {
                        ext.sections.push(sec.clone());
                    }
                }
            }
        }
        "#Secret" => {
            if let Some(v) = ext
                .login_password
                .clone()
                .or_else(|| get_any(&["password", "value", "secret"]))
            {
                pt.fields.insert("value".into(), v);
            }
        }
        "#Note" => {
            let text = pt.notes.clone().unwrap_or_else(|| item_name.to_owned());
            pt.fields.insert("text".into(), text);
        }
        "#CreditCard" => {
            if let Some(h) = get_any(&["cardholder", "holder", "nameoncard", "owner"]) {
                pt.fields.insert("holder".into(), h);
            } else if !item.overview.subtitle.trim().is_empty() {
                pt.fields
                    .insert("holder".into(), item.overview.subtitle.trim().to_owned());
            }
            if let Some(raw_num) = get_any(&["ccnum", "number", "cardnumber"])
                && let Some(num) = normalize_card_number(&raw_num)
            {
                if !passes_luhn(&num) {
                    warnings.push(ImportWarning::new(
                        Some(vault_name),
                        Some(item_name),
                        WarningCode::MalformedField,
                        "credit card number failed Luhn checksum",
                    ));
                }
                pt.fields.insert("number".into(), num);
            }
            if let Some(raw_exp) = get_any(&["expiry", "expiration", "exp"])
                && let Some(exp) = normalize_expiry_mm_yy(&raw_exp)
            {
                pt.fields.insert("expiry".into(), exp);
            }
            if let Some(cvc) = get_any(&["cvv", "cvc", "verificationnumber", "securitycode"]) {
                pt.fields.insert("cvc".into(), cvc);
            }
            if let Some(pin) = get_any(&["pin"]) {
                pt.fields.insert("pin".into(), pin);
            }
        }
        "#Identity" => {
            insert_opt(
                &mut pt.fields,
                "firstName",
                get_any(&["firstname", "first"]),
            );
            insert_opt(
                &mut pt.fields,
                "middleName",
                get_any(&["initial", "middlename", "middle"]),
            );
            insert_opt(
                &mut pt.fields,
                "lastName",
                get_any(&["lastname", "last", "surname"]),
            );
            insert_opt(&mut pt.fields, "username", get_any(&["username"]));
            insert_opt(&mut pt.fields, "email", get_any(&["email"]));
            insert_opt(
                &mut pt.fields,
                "phone",
                get_any(&["defphone", "homephone", "cellphone", "busphone", "phone"]),
            );
            if let Some(bd) = get_any(&["birthdate", "dob"]).and_then(|v| normalize_iso_date(&v)) {
                pt.fields.insert("birthDate".into(), bd);
            }
            insert_opt(
                &mut pt.fields,
                "company",
                get_any(&["company", "organization"]),
            );
            insert_opt(&mut pt.fields, "jobTitle", get_any(&["jobtitle"]));
            if let Some(addr) = &ext.address {
                insert_nonempty(&mut pt.fields, "street", &addr.street);
                insert_nonempty(&mut pt.fields, "city", &addr.city);
                insert_nonempty(&mut pt.fields, "region", &addr.state);
                insert_nonempty(&mut pt.fields, "postalCode", &addr.zip);
                insert_nonempty(&mut pt.fields, "country", &addr.country);
            }
            if let Some(w) = get_any(&["website"]).and_then(|u| normalize_http_url(&u)) {
                pt.fields.insert("website".into(), w);
            }
        }
        "#SshKey" => {
            if let Some(priv_k) = ext.ssh_private.clone().or_else(|| get_any(&["privatekey"])) {
                pt.fields.insert("privateKey".into(), priv_k);
            }
            if let Some(pub_k) = ext.ssh_public.clone().or_else(|| get_any(&["publickey"])) {
                pt.fields.insert("publicKey".into(), pub_k);
            }
            insert_opt(&mut pt.fields, "passphrase", get_any(&["passphrase"]));
        }
        "#Database" => {
            insert_opt(&mut pt.fields, "user", get_any(&["username", "user"]));
            insert_opt(&mut pt.fields, "password", get_any(&["password", "pass"]));
            insert_opt(
                &mut pt.fields,
                "host",
                get_any(&["hostname", "host", "server"]),
            );
            insert_opt(
                &mut pt.fields,
                "port",
                get_any(&["port"]).or_else(|| Some("5432".into())),
            );
            insert_opt(
                &mut pt.fields,
                "name",
                get_any(&["database", "dbname", "name"]).or_else(|| Some(item_name.to_owned())),
            );
            let scheme = get_any(&["type", "scheme", "databasetype"])
                .map_or("postgres", |s| normalize_db_scheme(&s));
            pt.fields.insert("scheme".into(), scheme.to_owned());
        }
        "#ApiKey" => {
            insert_opt(
                &mut pt.fields,
                "key",
                get_any(&["credential", "apikey", "key", "token"]),
            );
            insert_opt(
                &mut pt.fields,
                "secret",
                get_any(&["secret", "clientsecret"]),
            );
            insert_opt(
                &mut pt.fields,
                "service",
                get_any(&["service", "hostname", "provider"])
                    .or_else(|| normalize_login_url(&item.overview.url)),
            );
        }
        "#BankAccount" => {
            insert_opt(&mut pt.fields, "bankName", get_any(&["bankname", "bank"]));
            insert_opt(
                &mut pt.fields,
                "accountHolder",
                get_any(&["owner", "accountholder"]),
            );
            if let Some(ty) = get_any(&["accounttype", "type"]) {
                let lower = ty.to_ascii_lowercase();
                let mapped = if lower.contains("sav") {
                    "savings"
                } else if lower.contains("bus") {
                    "business"
                } else if lower.contains("check") {
                    "checking"
                } else {
                    "other"
                };
                pt.fields.insert("accountType".into(), mapped.into());
            }
            insert_opt(
                &mut pt.fields,
                "routingNumber",
                get_any(&["routingno", "routingnumber"]),
            );
            insert_opt(
                &mut pt.fields,
                "accountNumber",
                get_any(&["accountno", "accountnumber"]),
            );
            insert_opt(
                &mut pt.fields,
                "iban",
                get_any(&["iban"]).map(|s| s.replace(' ', "")),
            );
            insert_opt(
                &mut pt.fields,
                "swiftBic",
                get_any(&["swift", "swiftbic", "bic"]),
            );
            insert_opt(&mut pt.fields, "sortCode", get_any(&["sortcode"]));
            insert_opt(
                &mut pt.fields,
                "branchPhone",
                get_any(&["branchphone", "telephone"]),
            );
            insert_opt(&mut pt.fields, "pin", get_any(&["telephonepin", "pin"]));
        }
        "#SoftwareLicense" => {
            insert_opt(
                &mut pt.fields,
                "product",
                get_any(&["productname", "product"]).or_else(|| Some(item_name.to_owned())),
            );
            insert_opt(
                &mut pt.fields,
                "version",
                get_any(&["productversion", "version"]),
            );
            insert_opt(
                &mut pt.fields,
                "licenseKey",
                get_any(&["regcode", "licensekey", "key"]),
            );
            insert_opt(
                &mut pt.fields,
                "registeredTo",
                get_any(&["regname", "registeredto"]),
            );
            insert_opt(&mut pt.fields, "email", get_any(&["regemail", "email"]));
            insert_opt(&mut pt.fields, "company", get_any(&["company"]));
            if let Some(pd) =
                get_any(&["orderdate", "purchasedate"]).and_then(|s| normalize_iso_date(&s))
            {
                pt.fields.insert("purchaseDate".into(), pd);
            }
            if let Some(ex) =
                get_any(&["expirydate", "expires"]).and_then(|s| normalize_iso_date(&s))
            {
                pt.fields.insert("expires".into(), ex);
            }
            insert_opt(
                &mut pt.fields,
                "publisher",
                get_any(&["publishername", "publisher"]),
            );
            if let Some(w) = get_any(&["website"]).and_then(|u| normalize_http_url(&u)) {
                pt.fields.insert("website".into(), w);
            }
        }
        "#Server" => {
            insert_opt(
                &mut pt.fields,
                "host",
                get_any(&["url", "hostname", "host", "ipaddress"]),
            );
            insert_opt(&mut pt.fields, "port", get_any(&["port"]));
            insert_opt(
                &mut pt.fields,
                "username",
                get_any(&["username", "adminconsoleusername"]),
            );
            insert_opt(
                &mut pt.fields,
                "password",
                get_any(&["password", "adminconsolepassword"]),
            );
            if let Some(sk) = ext
                .ssh_private
                .clone()
                .or_else(|| get_any(&["sshkey", "privatekey"]))
            {
                pt.fields.insert("sshKey".into(), sk);
            }
            if let Some(au) =
                get_any(&["adminconsoleurl", "adminurl"]).and_then(|u| normalize_http_url(&u))
            {
                pt.fields.insert("adminUrl".into(), au);
            }
            insert_opt(
                &mut pt.fields,
                "hostingProvider",
                get_any(&["name", "hostingprovider"]),
            );
        }
        "#WirelessRouter" => {
            insert_opt(&mut pt.fields, "ssid", get_any(&["networkname", "ssid"]));
            insert_opt(
                &mut pt.fields,
                "password",
                get_any(&["wirelesspassword", "password"]),
            );
            if let Some(sec) = get_any(&["wirelesssecurity", "security"]) {
                let lower = sec.to_ascii_lowercase();
                let mapped = if lower.contains("wpa3") {
                    "wpa3"
                } else if lower.contains("wpa2") {
                    "wpa2"
                } else if lower.contains("wpa") {
                    "wpa"
                } else if lower.contains("wep") {
                    "wep"
                } else {
                    "open"
                };
                pt.fields.insert("security".into(), mapped.into());
            }
            if let Some(au) = get_any(&["server", "adminurl"]).and_then(|u| normalize_http_url(&u))
            {
                pt.fields.insert("adminUrl".into(), au);
            }
            insert_opt(
                &mut pt.fields,
                "adminUsername",
                get_any(&["username", "adminusername"]),
            );
            insert_opt(
                &mut pt.fields,
                "adminPassword",
                get_any(&["password", "adminpassword"]),
            );
            insert_opt(
                &mut pt.fields,
                "macAddress",
                get_any(&["airportid", "macaddress"]),
            );
            insert_opt(
                &mut pt.fields,
                "stationName",
                get_any(&["name", "stationname"]),
            );
        }
        "#Membership" => {
            insert_opt(
                &mut pt.fields,
                "organization",
                get_any(&["orgname", "organization", "companyname"])
                    .or_else(|| Some(item_name.to_owned())),
            );
            insert_opt(
                &mut pt.fields,
                "memberName",
                get_any(&["membername", "fullname"]),
            );
            insert_opt(
                &mut pt.fields,
                "memberId",
                get_any(&["membershipno", "memberid", "number"]),
            );
            insert_opt(&mut pt.fields, "pin", get_any(&["pin"]));
            if let Some(s) = get_any(&["membersince", "since"]).and_then(|v| normalize_iso_date(&v))
            {
                pt.fields.insert("since".into(), s);
            }
            if let Some(e) =
                get_any(&["expirydate", "expires"]).and_then(|v| normalize_iso_date(&v))
            {
                pt.fields.insert("expires".into(), e);
            }
            insert_opt(
                &mut pt.fields,
                "telephone",
                get_any(&["phone", "telephone"]),
            );
            if let Some(w) = get_any(&["website"]).and_then(|u| normalize_http_url(&u)) {
                pt.fields.insert("website".into(), w);
            }
        }
        "#Document" => {
            pt.fields.insert("title".into(), item_name.to_owned());
            if let Some(desc) = pt.notes.clone() {
                pt.fields.insert("description".into(), desc);
            }
            insert_opt(&mut pt.fields, "category", get_any(&["category"]));
            if let Some(iss) = get_any(&["issuedon", "issued"]).and_then(|v| normalize_iso_date(&v))
            {
                pt.fields.insert("issued".into(), iss);
            }
            if let Some(exp) =
                get_any(&["expirydate", "expires"]).and_then(|v| normalize_iso_date(&v))
            {
                pt.fields.insert("expires".into(), exp);
            }
            insert_opt(
                &mut pt.fields,
                "issuer",
                get_any(&["issuingauthority", "issuer"]),
            );
            insert_opt(
                &mut pt.fields,
                "reference",
                get_any(&["number", "reference"]),
            );
        }
        "#Passport" => {
            insert_opt(&mut pt.fields, "number", get_any(&["number"]));
            if let Some(c) = get_any(&["issuingcountry", "country"]) {
                pt.fields
                    .insert("country".into(), c.trim().to_ascii_uppercase());
            }
            insert_opt(&mut pt.fields, "surname", get_any(&["surname", "lastname"]));
            insert_opt(
                &mut pt.fields,
                "givenNames",
                get_any(&["fullname", "givennames", "firstname"]),
            );
            if let Some(d) =
                get_any(&["birthdate", "dateofbirth"]).and_then(|v| normalize_iso_date(&v))
            {
                pt.fields.insert("dateOfBirth".into(), d);
            }
            if let Some(d) = get_any(&["issuedate", "issued"]).and_then(|v| normalize_iso_date(&v))
            {
                pt.fields.insert("issued".into(), d);
            }
            if let Some(d) =
                get_any(&["expirydate", "expires"]).and_then(|v| normalize_iso_date(&v))
            {
                pt.fields.insert("expires".into(), d);
            }
        }
        "#DrivingLicence" => {
            insert_opt(&mut pt.fields, "number", get_any(&["number"]));
            if let Some(c) = get_any(&["country"]) {
                pt.fields
                    .insert("country".into(), c.trim().to_ascii_uppercase());
            }
            insert_opt(&mut pt.fields, "surname", get_any(&["surname", "lastname"]));
            insert_opt(
                &mut pt.fields,
                "givenNames",
                get_any(&["fullname", "givennames", "firstname"]),
            );
            if let Some(d) =
                get_any(&["expirydate", "expires"]).and_then(|v| normalize_iso_date(&v))
            {
                pt.fields.insert("expires".into(), d);
            }
            insert_opt(
                &mut pt.fields,
                "categories",
                get_any(&["class", "categories"]),
            );
        }
        "#MedicalRecord" => {
            insert_opt(
                &mut pt.fields,
                "patientName",
                get_any(&["patientname", "patient"]).or_else(|| Some(item_name.to_owned())),
            );
            if let Some(d) = get_any(&["date"]).and_then(|v| normalize_iso_date(&v)) {
                pt.fields.insert("date".into(), d);
            }
            insert_opt(
                &mut pt.fields,
                "provider",
                get_any(&["healthcareprofessional", "provider"]),
            );
            insert_opt(
                &mut pt.fields,
                "providerPhone",
                get_any(&["providerphone", "phone"]),
            );
            insert_opt(
                &mut pt.fields,
                "reason",
                get_any(&["reasonforvisit", "reason"]),
            );
            insert_opt(&mut pt.fields, "medication", get_any(&["medication"]));
            insert_opt(&mut pt.fields, "dosage", get_any(&["dosage"]));
            insert_opt(&mut pt.fields, "policyNumber", get_any(&["policynumber"]));
            insert_opt(&mut pt.fields, "groupNumber", get_any(&["groupnumber"]));
            insert_opt(&mut pt.fields, "bloodType", get_any(&["bloodtype"]));
            insert_opt(&mut pt.fields, "allergies", get_any(&["allergies"]));
        }
        "#CryptoWallet" => {
            insert_opt(
                &mut pt.fields,
                "walletName",
                get_any(&["walletname", "name"]).or_else(|| Some(item_name.to_owned())),
            );
            insert_opt(&mut pt.fields, "network", get_any(&["network"]));
            insert_opt(&mut pt.fields, "address", get_any(&["address"]));
            insert_opt(
                &mut pt.fields,
                "seedPhrase",
                get_any(&["seedphrase", "recoveryphrase", "mnemonic"]),
            );
            insert_opt(&mut pt.fields, "privateKey", get_any(&["privatekey"]));
            insert_opt(
                &mut pt.fields,
                "derivationPath",
                get_any(&["derivationpath"]),
            );
            insert_opt(&mut pt.fields, "pin", get_any(&["pin"]));
        }
        _ => {}
    }
}

fn insert_opt(map: &mut BTreeMap<String, String>, key: &str, val: Option<String>) {
    if let Some(v) = val
        && !v.is_empty()
    {
        map.insert(key.to_owned(), v);
    }
}

fn insert_nonempty(map: &mut BTreeMap<String, String>, key: &str, val: &str) {
    let trimmed = val.trim();
    if !trimmed.is_empty() {
        map.insert(key.to_owned(), trimmed.to_owned());
    }
}

/// Imports a 1Password CSV export (`Title,Url,Username,Password,OTPAuth,...`).
pub fn import_1password_csv(csv_data: &str) -> Result<ImportBatch> {
    let limits = ImportLimits::default();
    limits.check_metadata_len(csv_data.len(), "1Password CSV")?;
    let mut reader = csv::ReaderBuilder::new()
        .flexible(true)
        .from_reader(csv_data.as_bytes());
    let headers: Vec<String> = reader
        .headers()
        .map_err(|e| ImportError::malformed("1Password CSV headers", e))?
        .iter()
        .map(|h| h.trim().to_ascii_lowercase())
        .collect();

    let mut batch = ImportBatch::new(ImportSource::OnePasswordCsv);
    let mut seen_ids = BTreeSet::new();
    for (idx, record) in reader.records().enumerate() {
        limits.check_entry_count(idx + 1, "1Password CSV rows")?;
        let row = record.map_err(|e| ImportError::malformed("1Password CSV row", e))?;
        let mut item = parse_1password_csv_row(idx, &headers, &row)?;
        let base_id = format!(
            "1password-csv:{}",
            csv_row_identity(&headers, &row, &item.vault_name)
        );
        let source_id = unique_source_id(&mut seen_ids, base_id);
        set_import_source_id(&mut item.plaintext, &source_id);
        batch.push_item(item);
    }
    Ok(batch)
}

/// Stable identity of a CSV row from its identifying, non-secret columns
/// (vault, title, type, username, URL), hashed so it carries no plaintext.
fn csv_row_identity(headers: &[String], row: &csv::StringRecord, vault_name: &str) -> String {
    let col = |names: &[&str]| -> String {
        names
            .iter()
            .find_map(|target| {
                let pos = headers.iter().position(|h| h == target)?;
                row.get(pos).map(str::trim).filter(|v| !v.is_empty())
            })
            .unwrap_or_default()
            .to_owned()
    };
    short_digest(&[
        vault_name,
        &col(&["title", "name"]),
        &col(&["type", "category"]),
        &col(&["username", "user"]),
        &col(&["url", "website", "login_uri"]),
    ])
}

#[allow(clippy::too_many_lines)] // Column mapping plus preservation of unmapped columns.
fn parse_1password_csv_row(
    idx: usize,
    headers: &[String],
    row: &csv::StringRecord,
) -> Result<ImportedItem> {
    let get_col = |names: &[&str]| -> Option<String> {
        for target in names {
            if let Some(pos) = headers.iter().position(|h| h == target)
                && let Some(val) = row.get(pos)
                && !val.trim().is_empty()
            {
                return Some(val.trim().to_owned());
            }
        }
        None
    };

    let vault_name =
        get_col(&["vault"]).map_or_else(|| "Personal".to_owned(), |v| sanitize_vault_name(&v));
    let title =
        get_col(&["title", "name"]).unwrap_or_else(|| format!("1Password CSV Item {}", idx + 1));
    let name = sanitize_item_name(&title, &format!("Item {}", idx + 1));
    let raw_type = get_col(&["type", "category"]).unwrap_or_else(|| "login".into());
    let kind = match raw_type.to_ascii_lowercase().as_str() {
        "secure note" | "note" => ItemType::parse("#Note")?,
        "password" | "secret" => ItemType::parse("#Secret")?,
        "api credential" | "apikey" | "api key" => ItemType::parse("#ApiKey")?,
        "database" => ItemType::parse("#Database")?,
        "ssh key" => ItemType::parse("#SshKey")?,
        "server" => ItemType::parse("#Server")?,
        _ => ItemType::parse("#Login")?,
    };

    let mut pt = ItemPlaintext::new(name.clone(), kind.clone());
    let username = get_col(&["username", "user"]);
    let password = ["password", "pass"].into_iter().find_map(|label| {
        let index = headers.iter().position(|h| h == label)?;
        row.get(index).filter(|v| !v.is_empty()).map(str::to_owned)
    });
    let url_raw = get_col(&["url", "website", "login_uri"]);
    let totp_raw = get_col(&["otpauth", "one-time password", "totp"]);
    let notes = get_col(&["notes", "note"]);
    pt.notes.clone_from(&notes);
    pt.favorite = get_col(&["favorite", "fav"]).is_some_and(|v| parse_bool_flag(&v));
    pt.archived = get_col(&["archived"]).is_some_and(|v| parse_bool_flag(&v));
    if let Some(tags) = get_col(&["tags"]) {
        pt.tags = parse_tag_list(&tags);
    }

    if let Some(u) = &url_raw
        && let Some(binding) = preserve_url_binding(u, UrlMatchMode::Domain, None)
    {
        pt.urls.push(binding);
    }

    // Columns the item's type has no field for are kept as custom fields.
    let mut kept = Vec::new();
    let keep = |kept: &mut Vec<CustomField>, label: &str, value: String, kind| {
        kept.push(CustomField {
            label: label.to_owned(),
            value,
            kind,
        });
    };
    match kind.as_str() {
        "#Note" => {
            pt.fields
                .insert("text".into(), notes.unwrap_or_else(|| name.clone()));
            if let Some(u) = username {
                keep(&mut kept, "username", u, CustomFieldKind::Text);
            }
            if let Some(p) = password {
                keep(&mut kept, "password", p, CustomFieldKind::Concealed);
            }
            if let Some(t) = totp_raw {
                keep(&mut kept, "one-time password", t, CustomFieldKind::Totp);
            }
        }
        "#Secret" => {
            if let Some(p) = password {
                pt.fields.insert("value".into(), p);
            }
            if let Some(u) = username {
                keep(&mut kept, "username", u, CustomFieldKind::Text);
            }
            if let Some(t) = totp_raw {
                keep(&mut kept, "one-time password", t, CustomFieldKind::Totp);
            }
        }
        _ => {
            if let Some(u) = username {
                pt.fields.insert("username".into(), u);
            }
            if let Some(p) = password {
                pt.fields.insert("password".into(), p);
            }
            if let Some(u) = pt.urls.iter().find_map(|b| normalize_login_url(&b.url)) {
                pt.fields.insert("url".into(), u);
            }
            if let Some(raw) = totp_raw {
                match normalize_totp(&raw) {
                    Some(t) => {
                        pt.fields.insert("totp".into(), t);
                    }
                    None => keep(&mut kept, "one-time password", raw, CustomFieldKind::Totp),
                }
            }
        }
    }

    let mut extra = kept;
    extra.extend(extract_csv_extra_fields(headers, row));
    if !extra.is_empty() {
        pt.sections.push(CustomSection {
            title: "Imported Fields".into(),
            fields: extra,
        });
    }

    Ok(ImportedItem::new(vault_name, pt))
}

fn extract_csv_extra_fields(headers: &[String], row: &csv::StringRecord) -> Vec<CustomField> {
    const KNOWN: &[&str] = &[
        "vault",
        "title",
        "name",
        "type",
        "category",
        "username",
        "user",
        "password",
        "pass",
        "url",
        "website",
        "login_uri",
        "otpauth",
        "one-time password",
        "totp",
        "notes",
        "note",
        "favorite",
        "fav",
        "archived",
        "tags",
    ];
    headers
        .iter()
        .enumerate()
        .filter(|(_, h)| !KNOWN.contains(&h.as_str()))
        .filter_map(|(i, h)| {
            let v = row.get(i)?.trim();
            (!v.is_empty()).then(|| CustomField {
                label: h.clone(),
                value: v.to_owned(),
                // The CSV does not say which columns are secret.
                kind: CustomFieldKind::Concealed,
            })
        })
        .collect()
}
