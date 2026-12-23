//! Domain types for parsed import batches, attachments, passkeys, and warnings.

use std::collections::BTreeMap;
use std::fmt;

use dern_core::blob::MAX_BLOB_PLAINTEXT_BYTES;
use dern_core::engine::RichItemInput;
use dern_core::item::{
    CustomField, CustomFieldKind, CustomSection, ItemPlaintext, PASSKEY_ITEM_TYPE,
    PASSKEY_SECTION_TITLE,
};
use dern_core::passkey::{PasskeyCredential, attach_passkey};
use dern_core::schema::ConfigModule;
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::error::{ImportError, Result};
use crate::normalize::{guess_mime_type, sanitize_attachment_filename};

/// Title of the custom section recording which source item an imported item came from.
///
/// Re-running the same import matches existing items by this identity, so an
/// interrupted import converges instead of creating duplicates.
pub const IMPORT_SOURCE_SECTION_TITLE: &str = "Import Source";

/// Label of the field in [`IMPORT_SOURCE_SECTION_TITLE`] holding a stable source identity.
pub const IMPORT_SOURCE_FIELD_LABEL: &str = "sourceId";

/// Every stable source identity recorded on `pt` (several after merges).
pub fn import_source_ids(pt: &ItemPlaintext) -> impl Iterator<Item = &str> {
    pt.sections
        .iter()
        .filter(|s| s.title == IMPORT_SOURCE_SECTION_TITLE)
        .flat_map(|s| s.fields.iter())
        .filter(|f| f.label == IMPORT_SOURCE_FIELD_LABEL && !f.value.is_empty())
        .map(|f| f.value.as_str())
}

/// Records `id` as the stable source identity of `pt`, replacing any previous one.
pub fn set_import_source_id(pt: &mut ItemPlaintext, id: &str) {
    pt.sections
        .retain(|s| s.title != IMPORT_SOURCE_SECTION_TITLE);
    pt.sections.push(CustomSection {
        title: IMPORT_SOURCE_SECTION_TITLE.to_owned(),
        fields: vec![CustomField {
            label: IMPORT_SOURCE_FIELD_LABEL.to_owned(),
            value: id.to_owned(),
            kind: CustomFieldKind::Text,
        }],
    });
}

/// Base64url credential IDs of every passkey stored on `pt` (standalone or attached).
#[must_use]
pub fn stored_passkey_ids(pt: &ItemPlaintext) -> std::collections::BTreeSet<String> {
    let mut ids = std::collections::BTreeSet::new();
    if pt.kind.as_str() == PASSKEY_ITEM_TYPE {
        if let Some(id) = pt.fields.get("credentialId").filter(|v| !v.is_empty()) {
            ids.insert(id.clone());
        }
        return ids;
    }
    for sec in pt
        .sections
        .iter()
        .filter(|s| s.title == PASSKEY_SECTION_TITLE)
    {
        for f in sec.fields.iter().filter(|f| f.label == "credentialId") {
            if !f.value.is_empty() {
                ids.insert(f.value.clone());
            }
        }
    }
    ids
}

/// Origin format of an [`ImportBatch`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ImportSource {
    /// 1Password `.1pux` ZIP export.
    OnePassword1Pux,
    /// 1Password CSV export.
    OnePasswordCsv,
    /// Bitwarden or Vaultwarden JSON export.
    BitwardenJson,
    /// Bitwarden or Vaultwarden CSV export.
    BitwardenCsv,
    /// `KeePassXC` / `KeePass2` encrypted `.kdbx` v3 or v4 database.
    KeePassKdbx,
    /// Apple Passwords CSV export.
    ApplePasswordsCsv,
    /// Google Chrome CSV password export.
    ChromeCsv,
    /// Microsoft Edge CSV password export.
    EdgeCsv,
    /// Mozilla Firefox CSV password export.
    FirefoxCsv,
    /// Developer `.env` file.
    DotEnv,
    /// Developer JSON secret map.
    JsonSecrets,
    /// FIDO Alliance Credential Exchange Format (`CXF`) passkey batch.
    FidoCxf,
    /// Dern encrypted `.dern-backup` archive.
    DernBackup,
}

impl ImportSource {
    /// Returns `true` when the source file on disk is unencrypted plaintext.
    #[must_use]
    pub const fn is_plaintext_file(self) -> bool {
        !matches!(self, Self::KeePassKdbx | Self::DernBackup)
    }

    /// `true` for an export of another password manager or a browser, whose
    /// vaults the user should be asked to place, rather than developer
    /// secrets, passkeys or Dern's own backup.
    #[must_use]
    pub const fn is_password_manager(self) -> bool {
        match self {
            Self::OnePassword1Pux
            | Self::OnePasswordCsv
            | Self::BitwardenJson
            | Self::BitwardenCsv
            | Self::KeePassKdbx
            | Self::ApplePasswordsCsv
            | Self::ChromeCsv
            | Self::EdgeCsv
            | Self::FirefoxCsv => true,
            Self::DotEnv | Self::JsonSecrets | Self::FidoCxf | Self::DernBackup => false,
        }
    }

    /// Human-readable label for previews and warnings.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::OnePassword1Pux => "1Password (.1pux)",
            Self::OnePasswordCsv => "1Password (CSV)",
            Self::BitwardenJson => "Bitwarden / Vaultwarden (JSON)",
            Self::BitwardenCsv => "Bitwarden / Vaultwarden (CSV)",
            Self::KeePassKdbx => "KeePass (.kdbx)",
            Self::ApplePasswordsCsv => "Apple Passwords (CSV)",
            Self::ChromeCsv => "Chrome (CSV)",
            Self::EdgeCsv => "Edge (CSV)",
            Self::FirefoxCsv => "Firefox (CSV)",
            Self::DotEnv => ".env",
            Self::JsonSecrets => "JSON secrets",
            Self::FidoCxf => "FIDO CXF passkeys",
            Self::DernBackup => "Dern Backup (.dern-backup)",
        }
    }
}

impl fmt::Display for ImportSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// Largest `.dern-backup` archive written, and the largest restored by
/// default, so a backup that was written can always be restored.
///
/// Attachments are stored as base64, so this holds about 380 MiB of files.
pub const MAX_BACKUP_BYTES: usize = 512 * 1024 * 1024;

/// Security bounds enforced while parsing untrusted import archives and KDFs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImportLimits {
    /// Maximum number of entries allowed inside an archive.
    pub max_archive_entries: usize,
    /// Maximum size in bytes for structured metadata (`export.data`, XML, JSON, CSV).
    pub max_metadata_bytes: usize,
    /// Maximum plaintext bytes allowed for a single attachment.
    pub max_attachment_bytes: usize,
    /// Maximum total decompressed bytes across an entire archive.
    pub max_total_decompressed_bytes: u64,
    /// Maximum size in bytes of a `.dern-backup` archive.
    pub max_backup_bytes: usize,
    /// Maximum allowed decompressed-to-compressed ratio above `ratio_threshold_bytes`.
    pub max_compression_ratio: u64,
    /// Uncompressed entry size above which `max_compression_ratio` is enforced.
    pub ratio_threshold_bytes: u64,
    /// Maximum Argon2 memory cost in bytes accepted from an untrusted KDF header.
    pub max_kdf_memory_bytes: u64,
    /// Maximum Argon2 iteration count accepted from an untrusted KDF header.
    pub max_argon2_iterations: u64,
    /// Maximum Argon2 memory cost in bytes multiplied by the iteration count.
    ///
    /// The memory and iteration limits each allow a high value, but together
    /// they would let an untrusted header demand hours of key derivation
    /// before the key is checked, so their product has its own ceiling.
    pub max_argon2_memory_iteration_product: u64,
    /// Maximum AES-KDF transform rounds accepted from an untrusted header.
    pub max_aes_kdf_rounds: u64,
}

impl Default for ImportLimits {
    fn default() -> Self {
        Self {
            max_archive_entries: 10_000,
            max_metadata_bytes: 64 * 1024 * 1024,
            max_attachment_bytes: MAX_BLOB_PLAINTEXT_BYTES,
            max_total_decompressed_bytes: 256 * 1024 * 1024,
            max_backup_bytes: MAX_BACKUP_BYTES,
            max_compression_ratio: 100,
            ratio_threshold_bytes: 1024 * 1024,
            max_kdf_memory_bytes: 1024 * 1024 * 1024,
            max_argon2_iterations: 1_000,
            // 1 GiB for 8 passes, 256 MiB for 32, or 64 MiB for 128: several
            // times what KeePassXC tunes for a one-second unlock, while a
            // hostile header costs seconds of key derivation, not minutes.
            max_argon2_memory_iteration_product: 8 * 1024 * 1024 * 1024,
            max_aes_kdf_rounds: 10_000_000,
        }
    }
}

impl ImportLimits {
    /// Limits for a phone, where the import runs in the app's process.
    ///
    /// A phone can be killed for allocating the 1 GiB that
    /// [`ImportLimits::default`] allows an untrusted Argon2 header to ask
    /// for, so memory is capped at 256 MiB and memory times iterations at
    /// 4 GiB: 64 MiB for 64 passes still opens. A backup is held in memory
    /// several times over while it is restored, so it is capped at 64 MiB;
    /// the CLI and desktop app restore larger ones.
    #[must_use]
    pub fn mobile() -> Self {
        Self {
            max_backup_bytes: 64 * 1024 * 1024,
            max_kdf_memory_bytes: 256 * 1024 * 1024,
            max_argon2_memory_iteration_product: 4 * 1024 * 1024 * 1024,
            ..Self::default()
        }
    }

    pub(crate) fn check_metadata_len(
        &self,
        bytes: usize,
        what: &'static str,
    ) -> crate::error::Result<()> {
        if bytes > self.max_metadata_bytes {
            return Err(crate::error::ImportError::security(
                what,
                format!(
                    "size {bytes} exceeds limit of {} bytes",
                    self.max_metadata_bytes
                ),
            ));
        }
        Ok(())
    }

    pub(crate) fn check_entry_count(
        &self,
        count: usize,
        what: &'static str,
    ) -> crate::error::Result<()> {
        if count > self.max_archive_entries {
            return Err(crate::error::ImportError::security(
                what,
                format!(
                    "entry count {count} exceeds limit of {}",
                    self.max_archive_entries
                ),
            ));
        }
        Ok(())
    }
}

/// Classification of a non-fatal warning recorded during import parsing or preview.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WarningCode {
    /// A field value did not match expected format and was preserved or normalized.
    NormalizedField,
    /// A field or record could not be parsed cleanly and was skipped or preserved as text.
    MalformedField,
    /// An external feature (such as regex URL matching) has no direct equivalent.
    UnsupportedFeature,
    /// An attachment or item exceeded size limits and was omitted.
    OversizedEntrySkipped,
    /// An item category fell back to a generic Dern type such as `#Note` or `#Secret`.
    FallbackType,
    /// Duplicate item names or credentials appeared inside the same import source.
    DuplicateInBatch,
    /// A login item was missing a password or primary secret.
    EmptySecret,
    /// A vault being exported opened with a problem, so the copy may lack items.
    PossiblyIncomplete,
}

/// A non-fatal warning generated while importing or previewing items.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportWarning {
    /// Vault containing the affected item, if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vault_name: Option<String>,
    /// Item display name, if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_name: Option<String>,
    /// Machine-readable warning classification.
    pub code: WarningCode,
    /// Plain-language warning explanation.
    pub message: String,
}

impl ImportWarning {
    /// Creates a new warning record.
    #[must_use]
    pub fn new(
        vault_name: Option<impl Into<String>>,
        item_name: Option<impl Into<String>>,
        code: WarningCode,
        message: impl Into<String>,
    ) -> Self {
        Self {
            vault_name: vault_name.map(Into::into),
            item_name: item_name.map(Into::into),
            code,
            message: message.into(),
        }
    }
}

/// Decrypted binary attachment bytes ready for [`dern_core::engine::Engine::upload_attachment`].
#[derive(Clone, PartialEq, Eq)]
pub struct ImportedAttachment {
    /// Sanitized attachment filename (no directory separators or control bytes).
    pub filename: String,
    /// MIME media type (for example `application/pdf`).
    pub mime_type: String,
    /// Plaintext attachment bytes, wiped on drop.
    pub bytes: Zeroizing<Vec<u8>>,
}

impl ImportedAttachment {
    /// Builds a validated attachment, sanitizing `filename` and enforcing Dern's size cap.
    pub fn new(filename: &str, mime_type: Option<&str>, bytes: Zeroizing<Vec<u8>>) -> Result<Self> {
        if bytes.len() > MAX_BLOB_PLAINTEXT_BYTES {
            return Err(ImportError::security(
                "attachment",
                format!(
                    "attachment {:?} ({} bytes) exceeds 32 MiB limit",
                    filename,
                    bytes.len()
                ),
            ));
        }
        let clean_name = sanitize_attachment_filename(filename);
        let resolved_mime = mime_type
            .map(str::trim)
            .filter(|m| !m.is_empty() && m.len() <= 128 && !m.chars().any(char::is_control))
            .map_or_else(
                || guess_mime_type(&clean_name).to_owned(),
                ToOwned::to_owned,
            );
        Ok(Self {
            filename: clean_name,
            mime_type: resolved_mime,
            bytes,
        })
    }

    /// Plaintext byte length of this attachment.
    #[must_use]
    pub fn size_bytes(&self) -> u64 {
        self.bytes.len() as u64
    }
}

impl fmt::Debug for ImportedAttachment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImportedAttachment")
            .field("filename", &self.filename)
            .field("mime_type", &self.mime_type)
            .field("bytes_len", &self.bytes.len())
            .finish()
    }
}

impl Zeroize for ImportedAttachment {
    fn zeroize(&mut self) {
        self.filename.zeroize();
        self.mime_type.zeroize();
        self.bytes.zeroize();
    }
}

impl Drop for ImportedAttachment {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for ImportedAttachment {}

/// One parsed item ready for dry-run preview and import into a Dern vault.
#[derive(Clone, PartialEq, Eq)]
pub struct ImportedItem {
    /// Target vault display name.
    pub vault_name: String,
    /// Decrypted Dern item structure (CUE type, fields, URLs, sections, tags, notes).
    pub plaintext: ItemPlaintext,
    /// Passkey credentials parsed from this item (for `#Passkey` or `#Login` attachment).
    pub passkeys: Vec<PasskeyCredential>,
    /// Unencrypted attachment payloads ready for `Engine::upload_attachment`.
    pub attachments: Vec<ImportedAttachment>,
    /// Optional historical versions imported from the source (oldest first).
    pub history: Vec<ItemPlaintext>,
}

impl ImportedItem {
    /// Creates an empty imported item wrapper around `plaintext`.
    #[must_use]
    pub fn new(vault_name: impl Into<String>, plaintext: ItemPlaintext) -> Self {
        Self {
            vault_name: vault_name.into(),
            plaintext,
            passkeys: Vec::new(),
            attachments: Vec::new(),
            history: Vec::new(),
        }
    }

    /// The first stable source identity recorded on this item, if any.
    #[must_use]
    pub fn source_id(&self) -> Option<&str> {
        import_source_ids(&self.plaintext).next()
    }

    /// Number of distinct passkey credentials this item will hold once written.
    ///
    /// A standalone `#Passkey` item holds at most one; see [`Self::split_passkeys`].
    #[must_use]
    pub fn passkey_count(&self) -> usize {
        let mut ids = stored_passkey_ids(&self.plaintext);
        if self.plaintext.kind.as_str() == PASSKEY_ITEM_TYPE {
            if ids.is_empty()
                && let Some(first) = self.passkeys.first()
            {
                ids.insert(first.credential_id_b64());
            }
        } else {
            ids.extend(
                self.passkeys
                    .iter()
                    .map(PasskeyCredential::credential_id_b64),
            );
        }
        ids.len()
    }

    /// Splits a standalone `#Passkey` item carrying several credentials into one
    /// item per credential, named `"<name> (passkey 2)"` and so on, because a
    /// `#Passkey` item can hold only one. Other items are returned unchanged.
    #[must_use]
    pub fn split_passkeys(mut self) -> Vec<Self> {
        if self.plaintext.kind.as_str() != PASSKEY_ITEM_TYPE || self.passkeys.len() < 2 {
            return vec![self];
        }
        let extra: Vec<PasskeyCredential> = self.passkeys.drain(1..).collect();
        let source = self.source_id().map(ToOwned::to_owned);
        let mut out = Vec::with_capacity(extra.len() + 1);
        for (offset, cred) in extra.into_iter().enumerate() {
            let number = offset + 2;
            let name = format!("{} (passkey {number})", self.plaintext.name);
            let mut pt = cred.to_item_plaintext(Some(&name));
            pt.tags.clone_from(&self.plaintext.tags);
            pt.favorite = self.plaintext.favorite;
            pt.archived = self.plaintext.archived;
            pt.deleted_at = self.plaintext.deleted_at;
            pt.notes.clone_from(&self.plaintext.notes);
            if pt.created_at == 0 {
                pt.created_at = self.plaintext.created_at;
            }
            if pt.updated_at == 0 {
                pt.updated_at = self.plaintext.updated_at;
            }
            if let Some(id) = &source {
                set_import_source_id(&mut pt, &format!("{id}#passkey-{number}"));
            }
            let mut item = Self::new(self.vault_name.clone(), pt);
            item.passkeys.push(cred);
            out.push(item);
        }
        out.insert(0, self);
        out
    }

    /// Converts this item into a [`RichItemInput`] with any non-standalone passkeys attached.
    pub fn to_rich_item_input(&self) -> Result<RichItemInput> {
        let pt = self.with_attached_passkeys()?;
        Ok(RichItemInput {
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
        })
    }

    /// The plaintext as it will be written: [`Self::plaintext`] with every
    /// passkey not already present attached as a passkey section.
    pub fn with_attached_passkeys(&self) -> Result<ItemPlaintext> {
        let mut pt = self.plaintext.clone();
        if pt.kind.as_str() != PASSKEY_ITEM_TYPE {
            let mut present = stored_passkey_ids(&pt);
            for pk in &self.passkeys {
                if present.insert(pk.credential_id_b64()) {
                    attach_passkey(&mut pt, pk)?;
                }
            }
        }
        Ok(pt)
    }
}

impl fmt::Debug for ImportedItem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImportedItem")
            .field("vault_name", &self.vault_name)
            .field("name", &self.plaintext.name)
            .field("kind", &self.plaintext.kind)
            .field("field_count", &self.plaintext.fields.len())
            .field("url_count", &self.plaintext.urls.len())
            .field("section_count", &self.plaintext.sections.len())
            .field("passkey_count", &self.passkeys.len())
            .field("attachment_count", &self.attachments.len())
            .field("history_count", &self.history.len())
            .finish()
    }
}

impl Zeroize for ImportedItem {
    fn zeroize(&mut self) {
        self.vault_name.zeroize();
        self.plaintext.zeroize();
        while let Some(mut pk) = self.passkeys.pop() {
            pk.zeroize();
        }
        while let Some(mut att) = self.attachments.pop() {
            att.zeroize();
        }
        while let Some(mut hist) = self.history.pop() {
            hist.zeroize();
        }
    }
}

impl Drop for ImportedItem {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for ImportedItem {}

/// One vault group extracted from an import source or backup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedVault {
    /// Vault display name.
    pub name: String,
    /// Optional vault description.
    pub description: Option<String>,
    /// Optional CUE configuration module (preserved in `.dern-backup` archives).
    pub config: Option<ConfigModule>,
    /// Items belonging to this vault.
    pub items: Vec<ImportedItem>,
}

impl ImportedVault {
    /// Creates an empty vault entry.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            description: None,
            config: None,
            items: Vec::new(),
        }
    }
}

impl Zeroize for ImportedVault {
    fn zeroize(&mut self) {
        self.name.zeroize();
        self.description.zeroize();
        if let Some(mut cfg) = self.config.take() {
            while let Some((mut k, mut v)) = cfg.pop_first() {
                k.zeroize();
                v.zeroize();
            }
        }
        while let Some(mut item) = self.items.pop() {
            item.zeroize();
        }
    }
}

impl Drop for ImportedVault {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for ImportedVault {}

/// Complete parsed import batch produced by any importer or backup reader.
#[derive(Debug, Clone)]
pub struct ImportBatch {
    /// Format that produced this batch.
    pub source: ImportSource,
    /// Target vaults and their items.
    pub vaults: Vec<ImportedVault>,
    /// Non-fatal warnings encountered while parsing.
    pub warnings: Vec<ImportWarning>,
    vault_index: std::collections::HashMap<String, usize>,
}

impl PartialEq for ImportBatch {
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source
            && self.vaults == other.vaults
            && self.warnings == other.warnings
    }
}

impl Eq for ImportBatch {}

impl ImportBatch {
    /// Creates an empty batch for `source`.
    #[must_use]
    pub fn new(source: ImportSource) -> Self {
        Self {
            source,
            vaults: Vec::new(),
            warnings: Vec::new(),
            vault_index: std::collections::HashMap::new(),
        }
    }

    /// Total number of items across all vaults.
    #[must_use]
    pub fn total_items(&self) -> usize {
        self.vaults.iter().map(|v| v.items.len()).sum()
    }

    /// Total number of attachments across all items.
    #[must_use]
    pub fn total_attachments(&self) -> usize {
        self.vaults
            .iter()
            .flat_map(|v| v.items.iter())
            .map(|i| i.attachments.len())
            .sum()
    }

    /// Total plaintext attachment byte count across all items.
    #[must_use]
    pub fn total_attachment_bytes(&self) -> u64 {
        self.vaults
            .iter()
            .flat_map(|v| v.items.iter())
            .flat_map(|i| i.attachments.iter())
            .map(ImportedAttachment::size_bytes)
            .sum()
    }

    /// Total number of passkey credentials (standalone `#Passkey` items or attached passkeys).
    #[must_use]
    pub fn total_passkeys(&self) -> usize {
        self.vaults
            .iter()
            .flat_map(|v| v.items.iter())
            .map(ImportedItem::passkey_count)
            .sum()
    }

    /// Returns item counts grouped by CUE type (for example `"#Login" -> 4`).
    #[must_use]
    pub fn type_counts(&self) -> BTreeMap<String, usize> {
        let mut counts = BTreeMap::new();
        for item in self.vaults.iter().flat_map(|v| v.items.iter()) {
            *counts
                .entry(item.plaintext.kind.as_str().to_owned())
                .or_insert(0) += 1;
        }
        counts
    }

    /// Inserts an item into the named vault, creating the vault entry if needed.
    ///
    /// A standalone `#Passkey` item with several credentials becomes one item per credential.
    pub fn push_item(&mut self, item: ImportedItem) {
        for part in item.split_passkeys() {
            self.push_one(part);
        }
    }

    fn push_one(&mut self, item: ImportedItem) {
        let vault_name = if item.vault_name.trim().is_empty() {
            "Personal".to_owned()
        } else {
            item.vault_name.clone()
        };
        if let Some(&idx) = self.vault_index.get(&vault_name)
            && let Some(existing) = self.vaults.get_mut(idx)
            && existing.name == vault_name
        {
            existing.items.push(item);
        } else if let Some((idx, existing)) = self
            .vaults
            .iter_mut()
            .enumerate()
            .find(|(_, v)| v.name == vault_name)
        {
            self.vault_index.insert(vault_name, idx);
            existing.items.push(item);
        } else {
            let idx = self.vaults.len();
            let mut v = ImportedVault::new(vault_name.clone());
            v.items.push(item);
            self.vault_index.insert(vault_name, idx);
            self.vaults.push(v);
        }
    }
}

impl Zeroize for ImportBatch {
    fn zeroize(&mut self) {
        while let Some(mut vault) = self.vaults.pop() {
            vault.zeroize();
        }
        self.warnings.clear();
        self.vault_index.clear();
    }
}

impl Drop for ImportBatch {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for ImportBatch {}
