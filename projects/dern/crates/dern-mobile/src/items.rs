//! Creating, editing and deleting items, history, trash/archive, attachments,
//! and what the editor needs to offer.

use std::collections::{BTreeMap, BTreeSet};

use dern_core::engine::{ItemInput as CoreItemInput, RichItemInput as CoreRichItemInput};
use dern_core::item::{
    CustomField, CustomFieldKind, CustomSection, ItemPlaintext, ItemType, PASSKEY_ITEM_TYPE,
    PASSKEY_SECTION_TITLE, UrlBinding, UrlMatchMode,
};
use dern_core::vault::VaultRef;
use dern_core::view::{VaultView, ViewItem};
use futures_util::future::join_all;
use rand::Rng as _;
use rand::rngs::OsRng;

use crate::{
    DernClient, DernError, ItemDetail, ItemField, ItemSummary, MobileEngine, Result,
    summary_of_view_item,
};

/// The shortest and longest passwords [`DernClient::generate_password`]
/// makes.
const PASSWORD_LENGTHS: std::ops::RangeInclusive<u32> = 8..=128;

const LOWER: &str = "abcdefghijkmnopqrstuvwxyz";
const UPPER: &str = "ABCDEFGHJKLMNPQRSTUVWXYZ";
const DIGITS: &str = "23456789";
const SYMBOLS: &str = "!#$%&()*+,-./:;<=>?@[]^_{|}~";

/// The field that holds a passkey's private key, in a `#Passkey` item and in
/// a passkey section attached to another item. The app never receives it:
/// the raw key leaves the device only through the re-authenticated CXF
/// export, and saving an edited item puts the stored key back.
const PASSKEY_PRIVATE_KEY_FIELD: &str = "privateKey";

/// The field that tells passkeys apart.
const PASSKEY_CREDENTIAL_FIELD: &str = "credentialId";

/// Whether `key` is the private key field of an item of type `kind`.
pub(crate) fn is_passkey_private_key(kind: &str, key: &str) -> bool {
    kind == PASSKEY_ITEM_TYPE && key == PASSKEY_PRIVATE_KEY_FIELD
}

/// Whether `label` in a section titled `title` is a passkey's private key.
pub(crate) fn is_passkey_section_private_key(title: &str, label: &str) -> bool {
    title == PASSKEY_SECTION_TITLE && label == PASSKEY_PRIVATE_KEY_FIELD
}

/// The `credentialId` of a passkey section, which tells passkeys apart.
fn passkey_section_credential(section: &CustomSection) -> Option<&str> {
    (section.title == PASSKEY_SECTION_TITLE)
        .then(|| {
            section
                .fields
                .iter()
                .find(|f| f.label == PASSKEY_CREDENTIAL_FIELD)
                .map(|f| f.value.as_str())
        })
        .flatten()
}

/// Puts back the passkey private keys that [`ItemDetail`] leaves out, from
/// the stored version of the item, so saving an edited passkey keeps a key
/// the app never saw. A key the input does give is kept as given, and a key
/// goes back only into the passkey it belongs to: the same `credentialId`.
fn restore_passkey_private_keys(
    existing: Option<&dern_core::item::ItemPlaintext>,
    kind: &ItemType,
    fields: &mut BTreeMap<String, String>,
    sections: &mut [CustomSection],
) {
    let Some(existing) = existing else {
        return;
    };
    if kind.as_str() == PASSKEY_ITEM_TYPE
        && existing.kind.as_str() == PASSKEY_ITEM_TYPE
        && !fields.contains_key(PASSKEY_PRIVATE_KEY_FIELD)
        && fields.get(PASSKEY_CREDENTIAL_FIELD) == existing.fields.get(PASSKEY_CREDENTIAL_FIELD)
        && let Some(key) = existing.fields.get(PASSKEY_PRIVATE_KEY_FIELD)
    {
        fields.insert(PASSKEY_PRIVATE_KEY_FIELD.to_owned(), key.clone());
    }
    for section in sections.iter_mut() {
        if section
            .fields
            .iter()
            .any(|f| is_passkey_section_private_key(&section.title, &f.label))
        {
            continue;
        }
        let Some(credential) = passkey_section_credential(section) else {
            continue;
        };
        let stored = existing
            .sections
            .iter()
            .filter(|s| passkey_section_credential(s) == Some(credential))
            .find_map(|s| {
                s.fields
                    .iter()
                    .position(|f| is_passkey_section_private_key(&s.title, &f.label))
                    .map(|at| (at, s.fields[at].clone()))
            });
        if let Some((at, field)) = stored {
            let at = at.min(section.fields.len());
            section.fields.insert(at, field);
        }
    }
}

/// Puts back the passkey private keys of the stored item `item_id` into
/// `input`, which the app built from an [`ItemDetail`] without them, so an
/// edit, a rename or a tag change never drops a stored key.
pub(crate) async fn restore_stored_passkey_keys(
    engine: &MobileEngine,
    vault: &VaultRef,
    item_id: &str,
    input: &mut CoreRichItemInput,
) -> Result<()> {
    let view = engine.local_items(vault).await?;
    restore_passkey_private_keys(
        view.latest.get(item_id).map(|i| &i.plaintext),
        &input.kind,
        &mut input.fields,
        &mut input.sections,
    );
    Ok(())
}

/// `input`, which the app built from an [`ItemDetail`], as the next version of
/// `stored`: with the attachments and passkey private keys the app cannot
/// send back.
pub(crate) fn edited_item(
    stored: &dern_core::item::ItemPlaintext,
    mut input: CoreRichItemInput,
) -> CoreRichItemInput {
    restore_passkey_private_keys(
        Some(stored),
        &input.kind,
        &mut input.fields,
        &mut input.sections,
    );
    input.attachments.clone_from(&stored.attachments);
    input
}

/// Display priority tier for a field within an item type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, uniffi::Enum)]
pub enum FieldTier {
    /// Shown by default in item detail and editor views.
    #[default]
    Primary,
    /// Collapsed under a secondary expansion group by default.
    Secondary,
    /// Collapsed under a tertiary expansion group by default.
    Tertiary,
}

/// A field the editor offers for an item type.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FieldSpec {
    /// Field name, such as `password`.
    pub key: String,
    /// The type refuses an item without it.
    pub required: bool,
    /// Mask it while typing and showing.
    pub secret: bool,
    /// It holds more than one line, such as a private key.
    pub multiline: bool,
    /// What the type expects, when it constrains the value.
    pub hint: Option<String>,
    /// Display priority tier from the type's CUE schema.
    pub tier: FieldTier,
}

/// An item type the user can create in a vault.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ItemTypeInfo {
    /// The CUE definition, such as `#Login`.
    pub kind: String,
    /// What it is for.
    pub description: String,
    /// The fields it defines.
    pub fields: Vec<FieldSpec>,
    /// It accepts fields it does not name: offer adding custom ones.
    pub open: bool,
}

/// An item to create or update.
#[derive(Debug, Clone, uniffi::Record)]
pub struct ItemInput {
    /// Name, unique within the vault. Saving under an existing name
    /// replaces that item with a new version.
    pub name: String,
    /// Type, such as `#Login`.
    pub kind: String,
    /// Fields, by name. Empty values are left out.
    pub fields: Vec<ItemField>,
    /// Notes.
    pub notes: Option<String>,
}

/// A website URL or app URI binding on an item.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct UrlBindingEntry {
    /// Target URL or `androidapp://` URI.
    pub url: String,
    /// Match mode: `domain`, `host`, `exact`, `startsWith`, or `never`.
    pub mode: String,
    /// Optional human label (e.g. `"Admin"`).
    pub label: Option<String>,
}

/// A custom field inside a [`CustomSectionEntry`].
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CustomFieldEntry {
    /// Field label shown in the UI.
    pub label: String,
    /// Field value.
    pub value: String,
    /// Kind: `concealed`, `text`, `url`, `email`, `totp`, `date`,
    /// `monthYear`, `phone`, `address`, or `reference`.
    pub kind: String,
}

/// A titled group of custom fields stored alongside CUE fields.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CustomSectionEntry {
    /// Section title.
    pub title: String,
    /// Fields in display order.
    pub fields: Vec<CustomFieldEntry>,
}

/// Non-secret metadata for an encrypted file attachment on an item.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AttachmentSummary {
    /// Blob record ID.
    pub blob_id: String,
    /// Original filename.
    pub filename: String,
    /// MIME media type.
    pub mime_type: String,
    /// Plaintext size in bytes.
    pub size_bytes: u64,
}

/// Full rich item input for creating or updating items with tags,
/// multi-URL bindings, favourite/archived flags, and custom sections.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, uniffi::Record)]
pub struct RichItemInput {
    /// Name, unique within the vault.
    pub name: String,
    /// Type, such as `#Login`.
    pub kind: String,
    /// CUE-validated fields. Empty values are left out.
    pub fields: Vec<ItemField>,
    /// Notes.
    pub notes: Option<String>,
    /// User-defined tags.
    pub tags: Vec<String>,
    /// Favourite flag.
    pub favorite: bool,
    /// Archived flag.
    pub archived: bool,
    /// Multi-URL bindings.
    pub urls: Vec<UrlBindingEntry>,
    /// Custom sections.
    pub sections: Vec<CustomSectionEntry>,
}

/// Item listing entry paired with its vault coordinates (for cross-vault
/// Trash / Archive / Favorites views).
#[derive(Debug, Clone, uniffi::Record)]
pub struct VaultItemSummary {
    /// Vault `at:space/...` reference.
    pub vault: String,
    /// Vault display name.
    pub vault_name: String,
    /// Summary of the item.
    pub item: ItemSummary,
}

/// One historical version of an item.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, uniffi::Record)]
pub struct ItemHistoryVersion {
    /// Version number.
    pub version: u64,
    /// Author account DID.
    pub author_did: String,
    /// Author device identifier.
    pub author_device: String,
    /// Last modification timestamp in Unix seconds.
    pub updated_at: u64,
    /// Item name at this version.
    pub name: String,
    /// Item kind at this version.
    pub kind: String,
    /// Stored fields at this version.
    pub fields: Vec<ItemField>,
    /// Notes at this version.
    pub notes: Option<String>,
    /// Tags at this version.
    pub tags: Vec<String>,
    /// Favourite flag at this version.
    pub favorite: bool,
    /// Archived flag at this version.
    pub archived: bool,
    /// Soft-deleted into Trash at this version.
    pub trashed: bool,
    /// Tombstone deleted at this version.
    pub deleted: bool,
    /// URL bindings at this version.
    pub urls: Vec<UrlBindingEntry>,
    /// Custom sections at this version.
    pub sections: Vec<CustomSectionEntry>,
    /// Attachments at this version.
    pub attachments: Vec<AttachmentSummary>,
}

/// One changed field or property between two historical item versions.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ItemVersionDiffEntry {
    /// Field or metadata label.
    pub key: String,
    /// `added`, `removed`, or `changed`.
    pub change: String,
    /// Previous value, if any.
    pub old_value: Option<String>,
    /// New value, if any.
    pub new_value: Option<String>,
    /// Whether the value should be masked by default in the UI.
    pub secret: bool,
}

#[uniffi::export(async_runtime = "tokio")]
impl DernClient {
    /// The item types the editor offers for `vault`: the types its config
    /// defines, or the core types when it has no config.
    pub async fn item_types(&self, vault: String) -> Result<Vec<ItemTypeInfo>> {
        let engine = self.engine().await?;
        let view = engine.read_vault(&VaultRef::parse(&vault)?).await?;
        Ok(types_of(&view))
    }

    /// The fields of `kind` in `vault` that are secret: masked by default
    /// and copied as secrets. A field this list leaves out may still be
    /// secret: ask [`is_secret_field`] for any key, such as a custom one,
    /// that the type does not declare.
    pub async fn secret_fields(&self, vault: String, kind: String) -> Result<Vec<String>> {
        let engine = self.engine().await?;
        let view = engine.read_vault(&VaultRef::parse(&vault)?).await?;
        Ok(match crate::MobileEngine::config_of(&view) {
            Some(config) => secret_fields_in(
                &kind,
                &types_in(config.module.values().map(String::as_str)),
                config.module.values().map(String::as_str),
            ),
            None => secret_fields_in(
                &kind,
                &core_types(),
                dern_cue::core_types::CORE_TYPES
                    .iter()
                    .map(|(_, source)| *source),
            ),
        })
    }

    /// Commit an autofill login to the encrypted outbox before dismissing the sheet.
    pub async fn create_login(&self, vault: String, input: ItemInput) -> Result<()> {
        let engine = self.engine().await?;
        let _save = self.draft_saves.lock().await;
        let input = to_core(input)?;
        if input.kind.as_str() != "#Login" {
            return Err(DernError::new("expected login"));
        }
        engine
            .stage_item(&VaultRef::parse(&vault)?, input.into(), None, false)
            .await?;
        Ok(())
    }

    /// Creates a full rich item (tags, multi-URLs, favourite, archived,
    /// custom sections). A name already in use is refused.
    pub async fn put_rich_item(&self, vault: String, input: RichItemInput) -> Result<ItemDetail> {
        let engine = self.engine().await?;
        let name = input.name.trim().to_owned();
        engine
            .create_rich_item(&VaultRef::parse(&vault)?, to_core_rich(input)?)
            .await?;
        drop(engine);
        self.item(vault, name).await
    }

    /// Saves `input` as the next version of the item `item_id`, which may
    /// give it a new name. It stays the same item, so it keeps its history,
    /// attachments and passkey private keys. `vault`, `item_id` and `version`
    /// are those of the [`ItemDetail`] the edit was made from: an item that
    /// changed since is not overwritten but refused, as is a name already in
    /// use.
    pub async fn update_rich_item(
        &self,
        vault: String,
        item_id: String,
        version: u64,
        input: RichItemInput,
    ) -> Result<ItemDetail> {
        let engine = self.engine().await?;
        let name = input.name.trim().to_owned();
        let input = to_core_rich(input)?;
        engine
            .update_rich_item(&VaultRef::parse(&vault)?, &item_id, version, |stored| {
                Ok(edited_item(stored, input))
            })
            .await?;
        drop(engine);
        self.item(vault, name).await
    }

    /// Deletes an item immediately. Deleting a shared item's link deletes only
    /// the link.
    pub async fn delete_item(&self, vault: String, name_or_id: String) -> Result<()> {
        let engine = self.engine().await?;
        engine
            .delete_item(&VaultRef::parse(&vault)?, &name_or_id)
            .await?;
        Ok(())
    }

    /// Soft-deletes an item into Trash, preserving its payload for restore.
    pub async fn trash_item(&self, vault: String, name_or_id: String) -> Result<()> {
        let engine = self.engine().await?;
        engine
            .trash_item(&VaultRef::parse(&vault)?, &name_or_id)
            .await?;
        Ok(())
    }

    /// Restores a soft-deleted item from Trash back to active/archived state.
    pub async fn restore_trashed_item(&self, vault: String, name_or_id: String) -> Result<()> {
        let engine = self.engine().await?;
        engine
            .restore_trashed_item(&VaultRef::parse(&vault)?, &name_or_id)
            .await?;
        Ok(())
    }

    /// Permanently purges a trashed item into a tombstone.
    pub async fn purge_trashed_item(&self, vault: String, name_or_id: String) -> Result<()> {
        let engine = self.engine().await?;
        engine
            .purge_trashed_item(&VaultRef::parse(&vault)?, &name_or_id)
            .await?;
        Ok(())
    }

    /// Sets or clears an item's favourite flag.
    pub async fn set_item_favorite(
        &self,
        vault: String,
        name_or_id: String,
        favorite: bool,
    ) -> Result<()> {
        let engine = self.engine().await?;
        engine
            .set_item_favorite(&VaultRef::parse(&vault)?, &name_or_id, favorite)
            .await?;
        Ok(())
    }

    /// Sets or clears an item's archived flag.
    pub async fn set_item_archived(
        &self,
        vault: String,
        name_or_id: String,
        archived: bool,
    ) -> Result<()> {
        let engine = self.engine().await?;
        engine
            .set_item_archived(&VaultRef::parse(&vault)?, &name_or_id, archived)
            .await?;
        Ok(())
    }

    /// Trashed items in `vault` from the local/cached view.
    pub async fn trashed_items(&self, vault: String) -> Result<Vec<ItemSummary>> {
        let engine = self.engine().await?;
        let view = engine.read_vault(&VaultRef::parse(&vault)?).await?;
        Ok(view
            .trashed_items()
            .into_iter()
            .map(summary_of_view_item)
            .collect())
    }

    /// Archived items in `vault` from the local/cached view.
    pub async fn archived_items(&self, vault: String) -> Result<Vec<ItemSummary>> {
        let engine = self.engine().await?;
        let view = engine.local_items(&VaultRef::parse(&vault)?).await?;
        Ok(view
            .archived_items()
            .into_iter()
            .map(summary_of_view_item)
            .collect())
    }

    /// All trashed items across known vaults.
    pub async fn all_trashed_items(&self) -> Result<Vec<VaultItemSummary>> {
        let engine = self.engine().await?;
        let vaults = known_or_listed_vaults(&engine).await?;
        let views = join_all(vaults.iter().map(|v| engine.local_items(v))).await;
        let mut out = Vec::new();
        for (vref, view) in vaults.iter().zip(views) {
            let Ok(view) = view else { continue };
            for item in view.trashed_items() {
                out.push(VaultItemSummary {
                    vault: vref.to_string(),
                    vault_name: view.name.clone(),
                    item: summary_of_view_item(item),
                });
            }
        }
        Ok(out)
    }

    /// All archived items across known vaults.
    pub async fn all_archived_items(&self) -> Result<Vec<VaultItemSummary>> {
        let engine = self.engine().await?;
        let vaults = known_or_listed_vaults(&engine).await?;
        let views = join_all(vaults.iter().map(|v| engine.local_items(v))).await;
        let mut out = Vec::new();
        for (vref, view) in vaults.iter().zip(views) {
            let Ok(view) = view else { continue };
            for item in view.archived_items() {
                out.push(VaultItemSummary {
                    vault: vref.to_string(),
                    vault_name: view.name.clone(),
                    item: summary_of_view_item(item),
                });
            }
        }
        Ok(out)
    }

    /// Returns all verified historical versions of an item (newest first).
    pub async fn item_history(
        &self,
        vault: String,
        name_or_id: String,
    ) -> Result<Vec<ItemHistoryVersion>> {
        let started = self.lock_generation.start();
        let history = async {
            let engine = self.engine().await?;
            let mut versions = engine
                .item_history(&VaultRef::parse(&vault)?, &name_or_id)
                .await?;
            versions.reverse();
            Ok(versions.iter().map(history_entry_of).collect())
        }
        .await;
        self.release(started, history).await
    }

    /// Computes field-by-field diff entries between two historical versions.
    pub async fn item_version_diff(
        &self,
        vault: String,
        name_or_id: String,
        from_version: u64,
        to_version: u64,
    ) -> Result<Vec<ItemVersionDiffEntry>> {
        let started = self.lock_generation.start();
        let diff = async {
            let engine = self.engine().await?;
            let vault_ref = VaultRef::parse(&vault)?;
            let versions = engine.item_history(&vault_ref, &name_or_id).await?;
            // Resolve any trusted link so field secrecy declarations come
            // from the target vault where the versions live, never the link's
            // own vault; unknown/trashed lookups fail closed.
            let target_vault = match engine.trusted_link_target(&vault_ref, &name_or_id).await {
                Ok(Some((target, _))) => Some(target),
                Ok(None) => Some(vault_ref),
                Err(_) => None,
            };
            let cached = match target_vault {
                Some(ref target) => engine.open_cached(target).await.ok().flatten(),
                None => None,
            };
            let declarations = FieldDeclarations::of(cached.as_ref());
            let old_v = versions
                .iter()
                .find(|v| v.record.version == from_version)
                .ok_or_else(|| DernError::new(format!("version {from_version} not found")))?;
            let new_v = versions
                .iter()
                .find(|v| v.record.version == to_version)
                .ok_or_else(|| DernError::new(format!("version {to_version} not found")))?;
            Ok(diff_view_items(
                &old_v.plaintext,
                &new_v.plaintext,
                &|kind: &str, key: &str| declarations.is_secret(kind, key),
            ))
        }
        .await;
        self.release(started, diff).await
    }

    /// Restores an item to a verified historical version (appending a new version).
    pub async fn restore_item_version(
        &self,
        vault: String,
        name_or_id: String,
        version: u64,
    ) -> Result<ItemDetail> {
        let engine = self.engine().await?;
        let vref = VaultRef::parse(&vault)?;
        let rec = engine.restore_version(&vref, &name_or_id, version).await?;
        let view = engine.read_vault(&vref).await?;
        // The restored version may bring back an old name, so find the item by
        // id. A shared item's own id is in another vault: follow the link.
        let restored = view
            .item_by_id(&rec.item_id)
            .map_or(name_or_id, |i| i.record.item_id.clone());
        drop(engine);
        self.item(vault, restored).await
    }

    /// Encrypts and uploads a file attachment onto an item.
    pub async fn upload_attachment(
        &self,
        vault: String,
        name_or_id: String,
        filename: String,
        mime_type: String,
        data: Vec<u8>,
    ) -> Result<AttachmentSummary> {
        let engine = self.engine().await?;
        let att = engine
            .upload_attachment(
                &VaultRef::parse(&vault)?,
                &name_or_id,
                &filename,
                &mime_type,
                &data,
            )
            .await?;
        Ok(AttachmentSummary {
            blob_id: att.blob_id.clone(),
            filename: att.filename.clone(),
            mime_type: att.mime_type.clone(),
            size_bytes: att.size_bytes,
        })
    }

    /// Downloads, verifies, and decrypts an item's attachment bytes.
    pub async fn download_attachment(
        &self,
        vault: String,
        name_or_id: String,
        blob_id: String,
    ) -> Result<Vec<u8>> {
        let started = self.lock_generation.start();
        let download = async {
            let engine = self.engine().await?;
            let (_meta, bytes) = engine
                .download_attachment(&VaultRef::parse(&vault)?, &name_or_id, &blob_id)
                .await?;
            Ok(bytes)
        }
        .await;
        // Copied out of its wiped buffer only once no lock ran meanwhile.
        let bytes = self.release(started, download).await?;
        Ok(bytes.to_vec())
    }

    /// Removes an attachment from an item.
    pub async fn delete_attachment(
        &self,
        vault: String,
        name_or_id: String,
        blob_id: String,
    ) -> Result<()> {
        let engine = self.engine().await?;
        engine
            .delete_attachment(&VaultRef::parse(&vault)?, &name_or_id, &blob_id)
            .await?;
        Ok(())
    }

    /// A random password of `length` characters (clamped to 8 to 128) with
    /// lower and upper case letters and digits, and symbols if `symbols`.
    /// Characters that are easy to confuse (`0O1lI`) are left out.
    #[must_use]
    pub fn generate_password(&self, length: u32, symbols: bool) -> String {
        generate_password(length, symbols)
    }
}

pub(crate) async fn known_or_listed_vaults(engine: &crate::MobileEngine) -> Result<Vec<VaultRef>> {
    let known = engine.trust().known_vaults().await?;
    if known.is_empty() {
        Ok(engine.list_vaults().await?)
    } else {
        Ok(known)
    }
}

pub(crate) fn parse_url_mode(mode: &str) -> Result<UrlMatchMode> {
    match mode.trim().to_ascii_lowercase().as_str() {
        "" | "domain" => Ok(UrlMatchMode::Domain),
        "host" => Ok(UrlMatchMode::Host),
        "exact" => Ok(UrlMatchMode::Exact),
        "startswith" | "starts_with" | "starts-with" => Ok(UrlMatchMode::StartsWith),
        "never" => Ok(UrlMatchMode::Never),
        other => Err(DernError::new(format!("unknown URL match mode {other:?}"))),
    }
}

pub(crate) fn format_url_mode(mode: UrlMatchMode) -> String {
    match mode {
        UrlMatchMode::Domain => "domain",
        UrlMatchMode::Host => "host",
        UrlMatchMode::Exact => "exact",
        UrlMatchMode::StartsWith => "startsWith",
        UrlMatchMode::Never => "never",
    }
    .to_owned()
}

pub(crate) fn parse_custom_field_kind(kind: &str) -> Result<CustomFieldKind> {
    match kind.trim().to_ascii_lowercase().as_str() {
        "concealed" => Ok(CustomFieldKind::Concealed),
        "" | "text" => Ok(CustomFieldKind::Text),
        "url" => Ok(CustomFieldKind::Url),
        "email" => Ok(CustomFieldKind::Email),
        "totp" => Ok(CustomFieldKind::Totp),
        "date" => Ok(CustomFieldKind::Date),
        "monthyear" | "month_year" | "month-year" => Ok(CustomFieldKind::MonthYear),
        "phone" => Ok(CustomFieldKind::Phone),
        "address" => Ok(CustomFieldKind::Address),
        "reference" => Ok(CustomFieldKind::Reference),
        other => Err(DernError::new(format!(
            "unknown custom field kind {other:?}"
        ))),
    }
}

pub(crate) fn format_custom_field_kind(kind: CustomFieldKind) -> String {
    match kind {
        CustomFieldKind::Concealed => "concealed",
        CustomFieldKind::Text => "text",
        CustomFieldKind::Url => "url",
        CustomFieldKind::Email => "email",
        CustomFieldKind::Totp => "totp",
        CustomFieldKind::Date => "date",
        CustomFieldKind::MonthYear => "monthYear",
        CustomFieldKind::Phone => "phone",
        CustomFieldKind::Address => "address",
        CustomFieldKind::Reference => "reference",
    }
    .to_owned()
}

pub(crate) fn url_entries_of(urls: &[UrlBinding]) -> Vec<UrlBindingEntry> {
    urls.iter()
        .map(|u| UrlBindingEntry {
            url: u.url.clone(),
            mode: format_url_mode(u.mode),
            label: u.label.clone(),
        })
        .collect()
}

pub(crate) fn section_entries_of(sections: &[CustomSection]) -> Vec<CustomSectionEntry> {
    sections
        .iter()
        .map(|s| CustomSectionEntry {
            title: s.title.clone(),
            fields: s
                .fields
                .iter()
                .filter(|f| !is_passkey_section_private_key(&s.title, &f.label))
                .map(|f| CustomFieldEntry {
                    label: f.label.clone(),
                    value: f.value.clone(),
                    kind: format_custom_field_kind(f.kind),
                })
                .collect(),
        })
        .collect()
}

pub(crate) fn attachment_summaries_of(
    attachments: &[dern_core::item::AttachmentRef],
) -> Vec<AttachmentSummary> {
    attachments
        .iter()
        .map(|a| AttachmentSummary {
            blob_id: a.blob_id.clone(),
            filename: a.filename.clone(),
            mime_type: a.mime_type.clone(),
            size_bytes: a.size_bytes,
        })
        .collect()
}

fn history_entry_of(item: &ViewItem) -> ItemHistoryVersion {
    let pt = &item.plaintext;
    ItemHistoryVersion {
        version: item.record.version,
        author_did: item.record.author.did.clone(),
        author_device: item.record.author.device.to_string(),
        updated_at: pt.updated_at,
        name: pt.name.clone(),
        kind: pt.kind.as_str().to_owned(),
        fields: pt
            .fields
            .iter()
            .filter(|(k, _)| !is_passkey_private_key(pt.kind.as_str(), k))
            .map(|(k, v)| ItemField {
                key: k.clone(),
                value: v.clone(),
                derived: false,
            })
            .collect(),
        notes: pt.notes.clone(),
        tags: pt.tags.clone(),
        favorite: pt.favorite,
        archived: pt.archived,
        trashed: pt.is_trashed(),
        deleted: pt.deleted,
        urls: url_entries_of(&pt.urls),
        sections: section_entries_of(&pt.sections),
        attachments: attachment_summaries_of(&pt.attachments),
    }
}

/// Field keys that are not secret: `dern_session`'s allowlist, which every
/// classification here goes through. Every other key is secret, so a key
/// this list has never seen is masked. The iOS app keeps a copy in
/// `ios/DernKit/Security/FieldSecrecy.swift`; the
/// `secret_allowlist_fixture_is_current` test keeps the fixture that copy is
/// checked against (`ios/Tests/Fixtures/secret-allowlist.json`) in step.
#[cfg(test)]
const NON_SECRET_FIELD_KEYS: &[&str] = &dern_session::fields::NON_SECRET_KEYS;

#[cfg(test)]
fn is_secret_field_key(key: &str) -> bool {
    !dern_session::fields::is_non_secret_key(key)
}

/// What a vault's types declare about their fields, which decides whether a
/// stored field is secret in a version diff.
enum FieldDeclarations {
    /// The vault's types, the `(kind, key)` of every derived field their
    /// CUE sources define, and every open item kind (`#Name`).
    Read {
        types: Vec<ItemTypeInfo>,
        derived: BTreeSet<(String, String)>,
        open_kinds: BTreeSet<String>,
    },
    /// The vault's types cannot be read: every field is secret, so a failed
    /// lookup never lets the key allowlist make a declared secret public.
    Unreadable,
}

impl FieldDeclarations {
    /// The declarations of the copy of a vault this device holds, or
    /// [`Self::Unreadable`] when it holds none.
    fn of(view: Option<&VaultView>) -> Self {
        let Some(view) = view else {
            return Self::Unreadable;
        };
        let types = types_of(view);
        match crate::MobileEngine::config_of(view) {
            Some(config) => Self::read(types, config.module.values().map(String::as_str)),
            None => Self::read(
                types,
                dern_cue::core_types::CORE_TYPES
                    .iter()
                    .map(|(_, source)| *source),
            ),
        }
    }

    /// `types`, with the derived fields and open kinds the CUE files
    /// `sources` define.
    fn read<'a>(types: Vec<ItemTypeInfo>, sources: impl IntoIterator<Item = &'a str>) -> Self {
        let mut derived = BTreeSet::new();
        let mut open_kinds: BTreeSet<String> = types
            .iter()
            .filter(|info| info.open)
            .map(|info| info.kind.clone())
            .collect();
        for meta in dern_cue::parse_types(sources) {
            let kind = format!("#{}", meta.name);
            if meta.open {
                open_kinds.insert(kind.clone());
            }
            for field in meta.fields {
                if field.derived {
                    derived.insert((kind.clone(), field.key));
                }
            }
        }
        Self::Read {
            types,
            derived,
            open_kinds,
        }
    }

    /// Whether the stored field `key` of an item of type `kind` is secret,
    /// by [`dern_session::fields::is_secret_field`] with what is declared.
    fn is_secret(&self, kind: &str, key: &str) -> bool {
        use dern_session::fields::{FieldSpecification, is_secret_field};
        let Self::Read {
            types,
            derived,
            open_kinds,
        } = self
        else {
            return true;
        };
        if open_kinds.contains(kind) {
            return is_secret_field(kind, key, FieldSpecification::Open);
        }
        let declared_secret = types
            .iter()
            .find(|info| info.kind == kind)
            .and_then(|info| info.fields.iter().find(|spec| spec.key == key))
            .map(|spec| spec.secret);
        let specification = if derived.contains(&(kind.to_owned(), key.to_owned())) {
            FieldSpecification::Declared {
                secret: declared_secret.unwrap_or(false),
                derived: true,
            }
        } else {
            declared_secret.map_or(FieldSpecification::Unknown, |secret| {
                FieldSpecification::Declared {
                    secret,
                    derived: false,
                }
            })
        };
        is_secret_field(kind, key, specification)
    }
}

/// The changes from `a` to `b`. A field is secret when
/// `field_secret(kind, key)` says so for either version's type; notes and
/// every custom field are always secret.
fn diff_view_items(
    a: &ItemPlaintext,
    b: &ItemPlaintext,
    field_secret: &dyn Fn(&str, &str) -> bool,
) -> Vec<ItemVersionDiffEntry> {
    let mut diffs = Vec::new();
    let mut push_change = |key: String, old: Option<String>, new: Option<String>, secret: bool| {
        if old == new {
            return;
        }
        let change = match (&old, &new) {
            (None, Some(_)) => "added",
            (Some(_), None) => "removed",
            _ => "changed",
        }
        .to_owned();
        diffs.push(ItemVersionDiffEntry {
            key,
            change,
            old_value: old,
            new_value: new,
            secret,
        });
    };

    if a.name != b.name {
        push_change(
            "Name".into(),
            Some(a.name.clone()),
            Some(b.name.clone()),
            false,
        );
    }
    if a.kind != b.kind {
        push_change(
            "Type".into(),
            Some(a.kind.as_str().to_owned()),
            Some(b.kind.as_str().to_owned()),
            false,
        );
    }
    let all_keys: BTreeSet<&String> = a
        .fields
        .keys()
        .chain(b.fields.keys())
        .filter(|k| {
            !is_passkey_private_key(a.kind.as_str(), k)
                && !is_passkey_private_key(b.kind.as_str(), k)
        })
        .collect();
    for k in all_keys {
        push_change(
            k.clone(),
            a.fields.get(k).cloned(),
            b.fields.get(k).cloned(),
            field_secret(a.kind.as_str(), k) || field_secret(b.kind.as_str(), k),
        );
    }
    if a.notes != b.notes {
        push_change("Notes".into(), a.notes.clone(), b.notes.clone(), true);
    }
    if a.tags != b.tags {
        push_change(
            "Tags".into(),
            (!a.tags.is_empty()).then(|| a.tags.join(", ")),
            (!b.tags.is_empty()).then(|| b.tags.join(", ")),
            false,
        );
    }
    if a.favorite != b.favorite {
        push_change(
            "Favorite".into(),
            Some(a.favorite.to_string()),
            Some(b.favorite.to_string()),
            false,
        );
    }
    if a.archived != b.archived {
        push_change(
            "Archived".into(),
            Some(a.archived.to_string()),
            Some(b.archived.to_string()),
            false,
        );
    }
    if a.urls != b.urls {
        let fmt_urls = |urls: &[UrlBinding]| {
            (!urls.is_empty()).then(|| {
                urls.iter()
                    .map(|u| format!("{} ({})", u.url, format_url_mode(u.mode)))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
        };
        push_change("URLs".into(), fmt_urls(&a.urls), fmt_urls(&b.urls), false);
    }
    if a.sections != b.sections {
        diff_sections(&a.sections, &b.sections, &mut diffs);
    }
    diffs
}

fn diff_sections(
    old_secs: &[CustomSection],
    new_secs: &[CustomSection],
    diffs: &mut Vec<ItemVersionDiffEntry>,
) {
    // A change to a custom field is masked whatever its kind: the kind may
    // have changed between the versions, and an earlier one held a secret.
    let map_secs = |secs: &[CustomSection]| -> BTreeMap<String, (String, bool)> {
        let mut m = BTreeMap::new();
        for s in secs {
            for f in s
                .fields
                .iter()
                .filter(|f| !is_passkey_section_private_key(&s.title, &f.label))
            {
                let k = format!("{} · {}", s.title, f.label);
                m.insert(k, (f.value.clone(), true));
            }
        }
        m
    };
    let am = map_secs(old_secs);
    let bm = map_secs(new_secs);
    let skeys: BTreeSet<&String> = am.keys().chain(bm.keys()).collect();
    for sk in skeys {
        let av = am.get(sk);
        let bv = bm.get(sk);
        let old = av.map(|x| x.0.clone());
        let new = bv.map(|x| x.0.clone());
        if old == new {
            continue;
        }
        let change = match (&old, &new) {
            (None, Some(_)) => "added",
            (Some(_), None) => "removed",
            _ => "changed",
        }
        .to_owned();
        let secret = av.is_some_and(|x| x.1) || bv.is_some_and(|x| x.1);
        diffs.push(ItemVersionDiffEntry {
            key: sk.clone(),
            change,
            old_value: old,
            new_value: new,
            secret,
        });
    }
}

pub(crate) fn find_item_including_archived_trashed<'a>(
    view: &'a VaultView,
    name_or_id: &str,
) -> Option<&'a ViewItem> {
    view.latest.get(name_or_id).or_else(|| {
        view.latest
            .values()
            .find(|i| !i.plaintext.deleted && i.plaintext.name == name_or_id)
    })
}

pub(crate) fn to_core_rich(input: RichItemInput) -> Result<CoreRichItemInput> {
    let name = input.name.trim();
    if name.is_empty() {
        return Err(DernError::new("give the item a name"));
    }
    let mut fields = BTreeMap::new();
    for f in input.fields {
        let key = f.key.trim();
        if f.value.is_empty() {
            continue;
        }
        if key.is_empty() {
            return Err(DernError::new("give every field a name"));
        }
        if fields.insert(key.to_owned(), f.value).is_some() {
            return Err(DernError::new(format!("the field {key:?} is given twice")));
        }
    }
    let mut tags = Vec::new();
    for t in input.tags {
        let clean = t.trim().to_owned();
        if !clean.is_empty() && !tags.contains(&clean) {
            tags.push(clean);
        }
    }
    let mut urls = Vec::new();
    for u in input.urls {
        let url_str = u.url.trim().to_owned();
        if url_str.is_empty() {
            continue;
        }
        urls.push(UrlBinding {
            url: url_str,
            mode: parse_url_mode(&u.mode)?,
            label: u
                .label
                .map(|l| l.trim().to_owned())
                .filter(|l| !l.is_empty()),
        });
    }
    let mut sections = Vec::new();
    for s in input.sections {
        let title = s.title.trim().to_owned();
        let mut sfields = Vec::new();
        for cf in s.fields {
            if cf.value.is_empty() {
                continue;
            }
            // Leaving either out would drop the value without a word.
            let label = cf.label.trim().to_owned();
            if label.is_empty() {
                return Err(DernError::new("give every custom field a label"));
            }
            if title.is_empty() {
                return Err(DernError::new("give every custom section a title"));
            }
            sfields.push(CustomField {
                label,
                value: cf.value,
                kind: parse_custom_field_kind(&cf.kind)?,
            });
        }
        if !sfields.is_empty() {
            sections.push(CustomSection {
                title,
                fields: sfields,
            });
        }
    }
    Ok(CoreRichItemInput {
        name: name.to_owned(),
        kind: ItemType::parse(input.kind.trim())?,
        fields,
        notes: input.notes.filter(|n| !n.trim().is_empty()),
        tags,
        favorite: input.favorite,
        archived: input.archived,
        urls,
        sections,
        attachments: Vec::new(),
    })
}

fn to_core(input: ItemInput) -> Result<CoreItemInput> {
    let name = input.name.trim();
    if name.is_empty() {
        return Err(DernError::new("give the item a name"));
    }
    let mut fields = BTreeMap::new();
    for f in input.fields {
        let key = f.key.trim();
        if f.value.is_empty() {
            continue;
        }
        if key.is_empty() {
            return Err(DernError::new("give every field a name"));
        }
        if fields.insert(key.to_owned(), f.value).is_some() {
            return Err(DernError::new(format!("the field {key:?} is given twice")));
        }
    }
    Ok(CoreItemInput {
        name: name.to_owned(),
        kind: ItemType::parse(input.kind.trim())?,
        fields,
        notes: input.notes.filter(|n| !n.trim().is_empty()),
    })
}

fn generate_password(length: u32, symbols: bool) -> String {
    let length = length.clamp(*PASSWORD_LENGTHS.start(), *PASSWORD_LENGTHS.end()) as usize;
    let mut classes = vec![LOWER, UPPER, DIGITS];
    if symbols {
        classes.push(SYMBOLS);
    }
    let alphabet: Vec<char> = classes.iter().flat_map(|c| c.chars()).collect();
    // Draw uniformly from the whole alphabet and redraw until every class
    // appears, so every accepted password is equally likely.
    loop {
        let password: String = (0..length)
            .map(|_| alphabet[OsRng.gen_range(0..alphabet.len())])
            .collect();
        if classes
            .iter()
            .all(|class| password.chars().any(|c| class.contains(c)))
        {
            return password;
        }
    }
}

fn map_cue_tier(tier: dern_cue::FieldTier) -> FieldTier {
    match tier {
        dern_cue::FieldTier::Primary => FieldTier::Primary,
        dern_cue::FieldTier::Secondary => FieldTier::Secondary,
        dern_cue::FieldTier::Tertiary => FieldTier::Tertiary,
    }
}

/// Fields of the core types, from `dern_cue::core_types`, as the editor
/// offers them. Derived fields, such as `#Database.url`, are left out.
// A table with one arm per core type: splitting it would not read better.
#[allow(clippy::too_many_lines)]
fn core_spec(kind: &str) -> Option<(&'static str, Vec<FieldSpec>, bool)> {
    let f = |key: &str, required: bool, secret: bool, tier: FieldTier| FieldSpec {
        key: key.to_owned(),
        required,
        secret,
        multiline: false,
        hint: None,
        tier,
    };
    let hinted = |mut spec: FieldSpec, hint: &str| {
        spec.hint = Some(hint.to_owned());
        spec
    };
    let multiline = |mut spec: FieldSpec| {
        spec.multiline = true;
        spec
    };
    Some(match kind {
        "Secret" => (
            "A single secret value.",
            vec![f("value", true, true, FieldTier::Primary)],
            false,
        ),
        "Login" => (
            "A website or service login.",
            vec![
                f("username", false, false, FieldTier::Primary),
                f("password", true, true, FieldTier::Primary),
                hinted(f("url", false, false, FieldTier::Secondary), "https://…"),
                hinted(
                    f("totp", false, true, FieldTier::Primary),
                    "otpauth:// URI or base32 secret",
                ),
            ],
            false,
        ),
        "SsoLogin" => (
            "An account signed in to with another one, such as GitHub or Google.",
            vec![
                hinted(
                    f("provider", true, false, FieldTier::Primary),
                    "GitHub, Google…",
                ),
                f("username", false, false, FieldTier::Primary),
                hinted(f("url", false, false, FieldTier::Secondary), "https://…"),
            ],
            false,
        ),
        "Note" => (
            "Free text.",
            vec![multiline(f("text", true, false, FieldTier::Primary))],
            false,
        ),
        "Env" => ("Environment variables, one per field.", Vec::new(), true),
        "ApiKey" => (
            "An API key, optionally with its service and secret half.",
            vec![
                f("key", true, true, FieldTier::Primary),
                f("secret", false, true, FieldTier::Primary),
                f("service", false, false, FieldTier::Secondary),
            ],
            false,
        ),
        "Database" => (
            "Database credentials; the URL is derived.",
            vec![
                f("user", true, false, FieldTier::Primary),
                f("password", true, true, FieldTier::Primary),
                f("host", true, false, FieldTier::Primary),
                hinted(
                    f("port", false, false, FieldTier::Secondary),
                    "defaults to 5432",
                ),
                f("name", true, false, FieldTier::Primary),
                hinted(
                    f("scheme", false, false, FieldTier::Secondary),
                    "postgres (default), mysql or mongodb",
                ),
            ],
            false,
        ),
        "SshKey" => (
            "An SSH key pair.",
            vec![
                multiline(f("privateKey", true, true, FieldTier::Primary)),
                hinted(
                    f("publicKey", false, false, FieldTier::Primary),
                    "ssh-… or ecdsa-…",
                ),
                f("passphrase", false, true, FieldTier::Secondary),
            ],
            false,
        ),
        "CreditCard" => (
            "A payment card.",
            vec![
                f("holder", true, false, FieldTier::Primary),
                f("number", true, true, FieldTier::Primary),
                hinted(f("expiry", true, false, FieldTier::Primary), "MM/YY"),
                hinted(f("cvc", true, true, FieldTier::Primary), "3 or 4 digits"),
                hinted(f("pin", false, true, FieldTier::Secondary), "4 to 8 digits"),
            ],
            false,
        ),
        "Passport" => (
            "A passport.",
            vec![
                f("number", true, true, FieldTier::Primary),
                hinted(
                    f("country", true, false, FieldTier::Secondary),
                    "ISO 3166-1 alpha-3, such as GBR",
                ),
                f("surname", true, false, FieldTier::Primary),
                f("givenNames", true, false, FieldTier::Primary),
                hinted(
                    f("dateOfBirth", true, false, FieldTier::Secondary),
                    "YYYY-MM-DD",
                ),
                hinted(f("issued", false, false, FieldTier::Tertiary), "YYYY-MM-DD"),
                hinted(f("expires", true, false, FieldTier::Primary), "YYYY-MM-DD"),
            ],
            false,
        ),
        "DrivingLicence" => (
            "A driving licence.",
            vec![
                f("number", true, true, FieldTier::Primary),
                hinted(
                    f("country", true, false, FieldTier::Secondary),
                    "such as GB or GBR",
                ),
                f("surname", true, false, FieldTier::Primary),
                f("givenNames", true, false, FieldTier::Primary),
                hinted(f("expires", true, false, FieldTier::Primary), "YYYY-MM-DD"),
                f("categories", false, false, FieldTier::Tertiary),
            ],
            false,
        ),
        "Passkey" => (
            "A WebAuthn / FIDO2 passkey.",
            vec![
                f("rpId", true, false, FieldTier::Primary),
                f("rpName", false, false, FieldTier::Primary),
                f("userName", true, false, FieldTier::Primary),
                f("userDisplayName", false, false, FieldTier::Secondary),
                f("userHandle", false, false, FieldTier::Tertiary),
                f("credentialId", true, false, FieldTier::Secondary),
                f("privateKey", true, true, FieldTier::Tertiary),
                f("publicKey", false, false, FieldTier::Tertiary),
                f("signCount", false, false, FieldTier::Secondary),
            ],
            false,
        ),
        "BankAccount" => (
            "A bank account.",
            vec![
                f("bankName", true, false, FieldTier::Primary),
                f("accountHolder", false, false, FieldTier::Secondary),
                f("accountType", false, false, FieldTier::Secondary),
                f("routingNumber", false, false, FieldTier::Primary),
                f("accountNumber", true, true, FieldTier::Primary),
                f("iban", false, true, FieldTier::Secondary),
                f("swiftBic", false, false, FieldTier::Secondary),
                f("sortCode", false, false, FieldTier::Primary),
                f("branchPhone", false, false, FieldTier::Tertiary),
                f("pin", false, true, FieldTier::Tertiary),
            ],
            false,
        ),
        "CryptoWallet" => (
            "A cryptocurrency wallet.",
            vec![
                f("walletName", true, false, FieldTier::Primary),
                f("network", false, false, FieldTier::Secondary),
                f("address", false, false, FieldTier::Primary),
                multiline(f("seedPhrase", false, true, FieldTier::Primary)),
                multiline(f("privateKey", false, true, FieldTier::Secondary)),
                f("derivationPath", false, false, FieldTier::Tertiary),
                f("pin", false, true, FieldTier::Tertiary),
            ],
            false,
        ),
        "SoftwareLicense" => (
            "A software license key.",
            vec![
                f("product", true, false, FieldTier::Primary),
                f("version", false, false, FieldTier::Secondary),
                f("licenseKey", true, true, FieldTier::Primary),
                f("registeredTo", false, false, FieldTier::Secondary),
                f("email", false, false, FieldTier::Secondary),
                f("company", false, false, FieldTier::Tertiary),
                hinted(
                    f("purchaseDate", false, false, FieldTier::Tertiary),
                    "YYYY-MM-DD",
                ),
                hinted(
                    f("expires", false, false, FieldTier::Secondary),
                    "YYYY-MM-DD",
                ),
                f("publisher", false, false, FieldTier::Tertiary),
                f("website", false, false, FieldTier::Tertiary),
            ],
            false,
        ),
        "Identity" => (
            "A personal identity and address.",
            vec![
                f("firstName", true, false, FieldTier::Primary),
                f("middleName", false, false, FieldTier::Tertiary),
                f("lastName", true, false, FieldTier::Primary),
                f("username", false, false, FieldTier::Secondary),
                f("email", false, false, FieldTier::Primary),
                f("phone", false, false, FieldTier::Primary),
                hinted(
                    f("birthDate", false, false, FieldTier::Tertiary),
                    "YYYY-MM-DD",
                ),
                f("company", false, false, FieldTier::Tertiary),
                f("jobTitle", false, false, FieldTier::Tertiary),
                f("street", false, false, FieldTier::Secondary),
                f("city", false, false, FieldTier::Secondary),
                f("region", false, false, FieldTier::Secondary),
                f("postalCode", false, false, FieldTier::Secondary),
                f("country", false, false, FieldTier::Secondary),
                f("website", false, false, FieldTier::Tertiary),
            ],
            false,
        ),
        "Server" => (
            "A remote server and SSH credentials.",
            vec![
                f("host", true, false, FieldTier::Primary),
                f("port", false, false, FieldTier::Secondary),
                f("username", true, false, FieldTier::Primary),
                f("password", false, true, FieldTier::Primary),
                multiline(f("sshKey", false, true, FieldTier::Primary)),
                f("adminUrl", false, false, FieldTier::Secondary),
                f("hostingProvider", false, false, FieldTier::Tertiary),
            ],
            false,
        ),
        "WirelessRouter" => (
            "A Wi-Fi network and router admin credentials.",
            vec![
                f("ssid", true, false, FieldTier::Primary),
                f("password", true, true, FieldTier::Primary),
                f("security", false, false, FieldTier::Secondary),
                f("adminUrl", false, false, FieldTier::Secondary),
                f("adminUsername", false, false, FieldTier::Secondary),
                f("adminPassword", false, true, FieldTier::Secondary),
                f("macAddress", false, false, FieldTier::Tertiary),
                f("stationName", false, false, FieldTier::Tertiary),
            ],
            false,
        ),
        "MedicalRecord" => (
            "A medical record.",
            vec![
                f("patientName", true, false, FieldTier::Primary),
                hinted(f("date", false, false, FieldTier::Tertiary), "YYYY-MM-DD"),
                f("provider", false, false, FieldTier::Primary),
                f("providerPhone", false, false, FieldTier::Secondary),
                f("reason", false, false, FieldTier::Tertiary),
                f("medication", false, false, FieldTier::Secondary),
                f("dosage", false, false, FieldTier::Secondary),
                f("policyNumber", false, false, FieldTier::Secondary),
                f("groupNumber", false, false, FieldTier::Secondary),
                f("bloodType", false, false, FieldTier::Primary),
                f("allergies", false, false, FieldTier::Primary),
                multiline(f("notes", false, false, FieldTier::Tertiary)),
            ],
            false,
        ),
        "Membership" => (
            "A club or organization membership.",
            vec![
                f("organization", true, false, FieldTier::Primary),
                f("memberName", false, false, FieldTier::Primary),
                f("memberId", true, false, FieldTier::Primary),
                f("pin", false, true, FieldTier::Secondary),
                hinted(f("since", false, false, FieldTier::Tertiary), "YYYY-MM-DD"),
                hinted(
                    f("expires", false, false, FieldTier::Secondary),
                    "YYYY-MM-DD",
                ),
                f("telephone", false, false, FieldTier::Tertiary),
                f("website", false, false, FieldTier::Secondary),
            ],
            false,
        ),
        "Document" => (
            "A document reference.",
            vec![
                f("title", true, false, FieldTier::Primary),
                multiline(f("description", false, false, FieldTier::Secondary)),
                f("category", false, false, FieldTier::Secondary),
                hinted(f("issued", false, false, FieldTier::Tertiary), "YYYY-MM-DD"),
                hinted(f("expires", false, false, FieldTier::Primary), "YYYY-MM-DD"),
                f("issuer", false, false, FieldTier::Secondary),
                f("reference", false, false, FieldTier::Primary),
            ],
            false,
        ),
        _ => return None,
    })
}

fn info(name: &str) -> ItemTypeInfo {
    match core_spec(name) {
        Some((description, fields, open)) => ItemTypeInfo {
            kind: format!("#{name}"),
            description: description.to_owned(),
            fields,
            open,
        },
        None => ItemTypeInfo {
            kind: format!("#{name}"),
            description: "Defined by this vault's config.".to_owned(),
            fields: Vec::new(),
            open: true,
        },
    }
}

/// Whether the field `key` of an item of type `kind` is secret, knowing
/// nothing more about the type: every key not on a short list of
/// descriptive ones is, every value of an open type such as `#Env` is, and
/// a passkey's private key always is. [`DernClient::secret_fields`] also
/// knows what the vault's types declare.
#[uniffi::export]
#[must_use]
#[allow(clippy::needless_pass_by_value)] // UniFFI passes String arguments by value.
pub fn is_secret_field(kind: String, key: String) -> bool {
    dern_session::fields::is_secret_field(
        &kind,
        &key,
        dern_session::fields::FieldSpecification::Unknown,
    )
}

/// Whether a custom field of kind `field_kind` (as in
/// [`CustomFieldEntry::kind`]) on an item of type `kind` is masked until
/// revealed. A kind this version does not know is.
#[uniffi::export]
#[must_use]
#[allow(clippy::needless_pass_by_value)] // UniFFI passes String arguments by value.
pub fn is_secret_custom_field(kind: String, field_kind: String) -> bool {
    parse_custom_field_kind(&field_kind).map_or(true, |field| {
        dern_session::fields::is_secret_custom_field(&kind, field)
    })
}

/// The secret fields of `kind`, from its declared fields in `types` and
/// the derived ones its CUE `sources` define.
fn secret_fields_in<'a>(
    kind: &str,
    types: &[ItemTypeInfo],
    sources: impl IntoIterator<Item = &'a str>,
) -> Vec<String> {
    use dern_session::fields::{FieldSpecification, is_secret_field};
    let mut secret = BTreeSet::new();
    let info = types.iter().find(|t| t.kind == kind);
    let info_open = info.is_some_and(|t| t.open);
    if let Some(info) = info {
        for field in &info.fields {
            let specification = if info.open {
                FieldSpecification::Open
            } else {
                FieldSpecification::Declared {
                    secret: field.secret,
                    derived: false,
                }
            };
            if is_secret_field(kind, &field.key, specification) {
                secret.insert(field.key.clone());
            }
        }
    }
    let name = kind.strip_prefix('#').unwrap_or(kind);
    for meta in dern_cue::parse_types(sources) {
        if meta.name != name {
            continue;
        }
        let open = info_open || meta.open;
        for field in meta.fields {
            let specification = if open {
                FieldSpecification::Open
            } else {
                FieldSpecification::Declared {
                    secret: field.secret,
                    derived: field.derived,
                }
            };
            if is_secret_field(kind, &field.key, specification) {
                secret.insert(field.key);
            }
        }
    }
    secret.into_iter().collect()
}

/// The item types `view` offers: the types its config defines, or the core
/// types when it has no config.
pub(crate) fn types_of(view: &VaultView) -> Vec<ItemTypeInfo> {
    match crate::MobileEngine::config_of(view) {
        Some(config) => types_in(config.module.values().map(String::as_str)),
        None => core_types(),
    }
}

fn core_types() -> Vec<ItemTypeInfo> {
    dern_cue::core_types::names()
        .into_iter()
        .map(info)
        .collect()
}

/// The definitions (`#Name: ...`) in a config's files, `#Secret` first and
/// the rest by name, enriched with parsed CUE fields and `@dern(...)` tiers.
fn types_in<'a>(files: impl Iterator<Item = &'a str>) -> Vec<ItemTypeInfo> {
    let parsed = dern_cue::parse_types(files);

    parsed
        .into_iter()
        .map(|meta| {
            let parsed_fields: Vec<(FieldSpec, bool)> = meta
                .fields
                .iter()
                .filter(|f| !f.derived)
                .map(|f| {
                    (
                        FieldSpec {
                            key: f.key.clone(),
                            required: f.required,
                            secret: f.secret,
                            multiline: f.multiline,
                            hint: f.hint.clone(),
                            tier: map_cue_tier(f.tier),
                        },
                        f.explicit_tier,
                    )
                })
                .collect();

            match core_spec(&meta.name) {
                Some((description, mut fields, open)) => {
                    for (pf, explicit_tier) in parsed_fields {
                        if let Some(existing) = fields.iter_mut().find(|f| f.key == pf.key) {
                            if explicit_tier {
                                existing.tier = pf.tier;
                            }
                            if pf.secret {
                                existing.secret = true;
                            }
                            if pf.multiline {
                                existing.multiline = true;
                            }
                            if pf.hint.is_some() {
                                existing.hint = pf.hint;
                            }
                        } else {
                            fields.push(pf);
                        }
                    }
                    ItemTypeInfo {
                        kind: format!("#{}", meta.name),
                        description: description.to_owned(),
                        fields,
                        open: open || meta.open,
                    }
                }
                None => ItemTypeInfo {
                    kind: format!("#{}", meta.name),
                    description: meta
                        .description
                        .unwrap_or_else(|| "Defined by this vault's config.".to_owned()),
                    fields: parsed_fields.into_iter().map(|(f, _)| f).collect(),
                    open: meta.open,
                },
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The iOS fixture that `FieldSecrecyTests` compares Swift's allowlist
    /// with. Run with `DERN_WRITE_FIXTURES=1` to rewrite it after changing
    /// [`NON_SECRET_FIELD_KEYS`].
    #[test]
    fn secret_allowlist_fixture_is_current() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../ios/Tests/Fixtures/secret-allowlist.json");
        let mut expected = serde_json::to_string_pretty(&serde_json::json!({
            "source": "crates/dern-mobile/src/items.rs NON_SECRET_FIELD_KEYS",
            "nonSecretKeys": NON_SECRET_FIELD_KEYS,
        }))
        .unwrap();
        expected.push('\n');
        if std::env::var_os("DERN_WRITE_FIXTURES").is_some() {
            std::fs::write(&path, &expected).unwrap();
        }
        let actual = std::fs::read_to_string(&path).unwrap_or_default();
        assert_eq!(
            actual,
            expected,
            "{} is stale; rerun with DERN_WRITE_FIXTURES=1 and update FieldSecrecy.swift",
            path.display()
        );
    }

    /// A custom value whose label or title was cleared is refused. Left out,
    /// it would be lost without a word.
    #[test]
    fn a_value_with_no_label_or_title_is_refused_rather_than_dropped() {
        let input = |key: &str, title: &str, label: &str, value: &str| RichItemInput {
            name: "Bank".into(),
            kind: "#Login".into(),
            fields: vec![ItemField {
                key: key.into(),
                value: value.into(),
                derived: false,
            }],
            notes: None,
            tags: Vec::new(),
            favorite: false,
            archived: false,
            urls: Vec::new(),
            sections: vec![CustomSectionEntry {
                title: title.into(),
                fields: vec![CustomFieldEntry {
                    label: label.into(),
                    value: value.into(),
                    kind: "text".into(),
                }],
            }],
        };
        let kept = to_core_rich(input("password", "Extra", "PIN", "1234")).unwrap();
        assert_eq!(kept.sections[0].fields[0].value, "1234");
        for (key, title, label) in [
            ("password", " ", "PIN"),
            ("password", "Extra", ""),
            ("", "Extra", "PIN"),
        ] {
            assert!(to_core_rich(input(key, title, label, "1234")).is_err());
            // With no value there is nothing to lose.
            let empty = to_core_rich(input(key, title, label, "")).unwrap();
            assert!(empty.sections.is_empty() && empty.fields.is_empty());
        }
    }

    /// The diff the history sheet shows: `kind` with `fields`, and one
    /// custom field labelled "Website" holding `website`.
    fn diff_version(kind: &str, fields: &[(&str, &str)], website: &str) -> ItemPlaintext {
        let mut item = ItemPlaintext::new("item", ItemType::parse(kind).unwrap());
        item.fields = fields
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect();
        item.sections = vec![CustomSection {
            title: "Extra".into(),
            fields: vec![CustomField {
                label: "Website".into(),
                value: website.into(),
                kind: CustomFieldKind::Text,
            }],
        }];
        item
    }

    #[test]
    fn a_version_diff_masks_what_the_field_policy_calls_secret() {
        let declarations = core_declarations();
        let secret = |kind: &str, key: &str| declarations.is_secret(kind, key);
        let flag = |entries: &[ItemVersionDiffEntry], key: &str| {
            entries
                .iter()
                .find(|entry| entry.key == key)
                .unwrap_or_else(|| panic!("no change to {key}: {entries:?}"))
                .secret
        };

        let changes = diff_view_items(
            &diff_version(
                "#CreditCard",
                &[("number", "4111"), ("holder", "Alice"), ("pin", "1")],
                "a",
            ),
            &diff_version(
                "#CreditCard",
                &[("number", "5500"), ("holder", "Bob"), ("pin", "2")],
                "b",
            ),
            &secret,
        );
        assert!(flag(&changes, "number"), "#CreditCard.number");
        assert!(flag(&changes, "pin"), "#CreditCard.pin");
        assert!(!flag(&changes, "holder"), "#CreditCard.holder");
        assert!(flag(&changes, "Extra · Website"), "every custom field");

        let changes = diff_view_items(
            &diff_version("#Env", &[("url", "https://one.example")], "a"),
            &diff_version("#Env", &[("url", "https://two.example")], "a"),
            &secret,
        );
        assert!(flag(&changes, "url"), "every #Env value");

        // A key nothing declares is secret; a type can make any key secret.
        let changes = diff_view_items(
            &diff_version("#Login", &[("recoveryPhrase", "one")], "a"),
            &diff_version("#Login", &[("recoveryPhrase", "two")], "a"),
            &secret,
        );
        assert!(flag(&changes, "recoveryPhrase"), "unknown key");
        let declared = vec![ItemTypeInfo {
            kind: "#Custom".into(),
            description: String::new(),
            fields: vec![FieldSpec {
                key: "username".into(),
                required: false,
                secret: true,
                multiline: false,
                hint: None,
                tier: FieldTier::Primary,
            }],
            open: false,
        }];
        let declared = FieldDeclarations::read(declared, []);
        assert!(declared.is_secret("#Custom", "username"));
        assert!(!declared.is_secret("#Login", "username"));

        // A derived field can interpolate secrets, whatever its key.
        let changes = diff_view_items(
            &diff_version(
                "#Database",
                &[("url", "postgres://one"), ("host", "one.example")],
                "a",
            ),
            &diff_version(
                "#Database",
                &[("url", "postgres://two"), ("host", "two.example")],
                "a",
            ),
            &secret,
        );
        assert!(flag(&changes, "url"), "#Database.url");
        assert!(!flag(&changes, "host"), "#Database.host");
    }

    #[test]
    fn a_version_diff_masks_every_field_when_the_vault_types_cannot_be_read() {
        let declarations = FieldDeclarations::of(None);
        let changes = diff_view_items(
            &diff_version(
                "#Login",
                &[("username", "alice"), ("url", "https://one.example")],
                "a",
            ),
            &diff_version("#CreditCard", &[("holder", "Alice")], "a"),
            &|kind: &str, key: &str| declarations.is_secret(kind, key),
        );
        for key in ["username", "url", "holder"] {
            let entry = changes
                .iter()
                .find(|entry| entry.key == key)
                .unwrap_or_else(|| panic!("no change to {key}: {changes:?}"));
            assert!(entry.secret, "{key}");
        }
    }

    fn core_declarations() -> FieldDeclarations {
        FieldDeclarations::read(
            core_types(),
            dern_cue::core_types::CORE_TYPES
                .iter()
                .map(|(_, source)| *source),
        )
    }

    #[test]
    fn only_allowlisted_keys_are_public() {
        for key in NON_SECRET_FIELD_KEYS {
            assert!(!is_secret_field_key(key));
            assert!(!is_secret_field_key(&key.to_ascii_uppercase()));
        }
        for key in [
            "password",
            "number",
            "cvc",
            "DATABASE_URL",
            "privateKey",
            "",
        ] {
            assert!(is_secret_field_key(key), "{key}");
        }
    }

    #[test]
    fn secret_fields_follow_the_shared_classification() {
        let core = |kind: &str| {
            secret_fields_in(
                kind,
                &core_types(),
                dern_cue::core_types::CORE_TYPES
                    .iter()
                    .map(|(_, source)| *source),
            )
        };
        // The iOS regression: a card number is secret.
        let card = core("#CreditCard");
        assert!(card.contains(&"number".to_owned()), "{card:?}");
        assert!(!card.contains(&"holder".to_owned()), "{card:?}");
        let login = core("#Login");
        assert!(login.contains(&"password".to_owned()), "{login:?}");
        assert!(!login.contains(&"username".to_owned()), "{login:?}");
        // A derived field can interpolate secrets.
        let database = core("#Database");
        assert!(database.contains(&"url".to_owned()), "{database:?}");
        assert!(database.contains(&"password".to_owned()), "{database:?}");
        assert!(!database.contains(&"host".to_owned()), "{database:?}");
        assert!(is_secret_custom_field("#Login".into(), "concealed".into()));
        assert!(!is_secret_custom_field("#Login".into(), "date".into()));
        assert!(is_secret_custom_field("#Login".into(), "later".into()));
        assert!(is_secret_field("#CreditCard".into(), "number".into()));
        assert!(is_secret_field("#Env".into(), "HOST".into()));
        assert!(is_secret_field("#Login".into(), "recoveryCodes".into()));
        assert!(!is_secret_field("#Login".into(), "username".into()));
    }

    #[test]
    fn passwords_have_the_asked_length_and_every_class() {
        for (length, symbols) in [(8, false), (20, true), (64, true)] {
            let p = generate_password(length, symbols);
            assert_eq!(p.chars().count(), length as usize);
            assert!(p.chars().any(|c| LOWER.contains(c)));
            assert!(p.chars().any(|c| UPPER.contains(c)));
            assert!(p.chars().any(|c| DIGITS.contains(c)));
            assert_eq!(p.chars().any(|c| SYMBOLS.contains(c)), symbols);
        }
    }

    #[test]
    fn password_lengths_are_clamped() {
        assert_eq!(generate_password(1, false).len(), 8);
        assert_eq!(generate_password(10_000, true).len(), 128);
    }

    fn passkey_section(credential: &str, private_key: Option<&str>) -> CustomSection {
        let text = |label: &str, value: &str| CustomField {
            label: label.into(),
            value: value.into(),
            kind: CustomFieldKind::Text,
        };
        let mut fields = vec![
            text("rpId", "example.com"),
            text("credentialId", credential),
        ];
        if let Some(key) = private_key {
            fields.push(CustomField {
                label: PASSKEY_PRIVATE_KEY_FIELD.into(),
                value: key.into(),
                kind: CustomFieldKind::Concealed,
            });
        }
        fields.push(text("publicKey", "cose"));
        CustomSection {
            title: PASSKEY_SECTION_TITLE.into(),
            fields,
        }
    }

    #[test]
    fn passkey_private_keys_never_reach_the_app() {
        let entries = section_entries_of(&[
            passkey_section("cred-1", Some("secret-key")),
            CustomSection {
                title: "Other".into(),
                fields: vec![CustomField {
                    label: PASSKEY_PRIVATE_KEY_FIELD.into(),
                    value: "not a passkey".into(),
                    kind: CustomFieldKind::Concealed,
                }],
            },
        ]);
        assert!(
            entries[0]
                .fields
                .iter()
                .all(|f| f.label != PASSKEY_PRIVATE_KEY_FIELD && f.value != "secret-key")
        );
        assert_eq!(entries[0].fields.len(), 3);
        assert_eq!(entries[1].fields[0].value, "not a passkey");
        assert!(is_passkey_private_key(PASSKEY_ITEM_TYPE, "privateKey"));
        assert!(!is_passkey_private_key("#Login", "privateKey"));
    }

    #[test]
    fn saving_an_edited_passkey_keeps_its_stored_private_key() {
        let passkey = ItemType::parse(PASSKEY_ITEM_TYPE).unwrap();
        let mut stored = ItemPlaintext::new("pk", passkey.clone());
        stored
            .fields
            .insert(PASSKEY_PRIVATE_KEY_FIELD.into(), "stored-key".into());
        stored.sections = vec![passkey_section("cred-1", Some("stored-section-key"))];

        // What the app sends back after editing: no private keys.
        let mut fields = BTreeMap::from([("rpId".to_owned(), "example.com".to_owned())]);
        let mut sections = vec![
            passkey_section("cred-1", None),
            passkey_section("cred-unknown", None),
        ];
        restore_passkey_private_keys(Some(&stored), &passkey, &mut fields, &mut sections);
        assert_eq!(fields[PASSKEY_PRIVATE_KEY_FIELD], "stored-key");
        assert_eq!(sections[0].fields[2].label, PASSKEY_PRIVATE_KEY_FIELD);
        assert_eq!(sections[0].fields[2].value, "stored-section-key");
        assert!(
            sections[1]
                .fields
                .iter()
                .all(|f| f.label != PASSKEY_PRIVATE_KEY_FIELD)
        );

        // A key the input gives is kept, and other item types get nothing.
        let mut given = BTreeMap::from([(PASSKEY_PRIVATE_KEY_FIELD.to_owned(), "new".to_owned())]);
        restore_passkey_private_keys(Some(&stored), &passkey, &mut given, &mut []);
        assert_eq!(given[PASSKEY_PRIVATE_KEY_FIELD], "new");
        let mut login = BTreeMap::new();
        restore_passkey_private_keys(
            Some(&stored),
            &ItemType::parse("#Login").unwrap(),
            &mut login,
            &mut [],
        );
        assert!(login.is_empty());
    }

    #[test]
    fn passwords_differ() {
        assert_ne!(generate_password(20, true), generate_password(20, true));
    }

    #[test]
    fn every_core_type_has_a_spec() {
        for name in dern_cue::core_types::names() {
            assert!(core_spec(name).is_some(), "{name} has no spec");
        }
    }

    #[test]
    fn config_types_are_found_with_secret_first() {
        let files = [
            "package dern\n\n#Wifi: {\n\tssid: string\n}\n",
            "#Secret: {\n\tvalue: string\n}\n#Login: {}\n// #Commented: {}\n",
        ];
        let kinds: Vec<String> = types_in(files.into_iter())
            .into_iter()
            .map(|t| t.kind)
            .collect();
        assert_eq!(kinds, ["#Secret", "#Login", "#Wifi"]);
        let wifi = info("Wifi");
        assert!(wifi.open && wifi.fields.is_empty());
    }

    #[test]
    fn types_in_extracts_custom_fields_and_respects_vault_tier_overrides() {
        let files = [r#"package vault

// Office Wi-Fi credentials.
#Wifi: {
	ssid: string @dern(primary)
	passphrase: string @dern(secondary, secret)
	mac?: string @dern(tertiary, hint="aa:bb:cc:dd:ee:ff")
}

#Login: {
	username?: string @dern(secondary)
	url?: string @dern(primary)
}

#CustomBadge: {
	issued?: string @dern(primary)
}

#Passport: {
	issued?: string
}
"#];
        let types = types_in(files.into_iter());
        let wifi = types.iter().find(|t| t.kind == "#Wifi").unwrap();
        assert_eq!(wifi.description, "Office Wi-Fi credentials.");
        assert!(!wifi.open);
        assert_eq!(wifi.fields.len(), 3);
        assert_eq!(wifi.fields[0].key, "ssid");
        assert_eq!(wifi.fields[0].tier, FieldTier::Primary);
        assert_eq!(wifi.fields[1].key, "passphrase");
        assert_eq!(wifi.fields[1].tier, FieldTier::Secondary);
        assert!(wifi.fields[1].secret);
        assert_eq!(wifi.fields[2].key, "mac");
        assert_eq!(wifi.fields[2].tier, FieldTier::Tertiary);
        assert_eq!(wifi.fields[2].hint.as_deref(), Some("aa:bb:cc:dd:ee:ff"));

        let login = types.iter().find(|t| t.kind == "#Login").unwrap();
        let username = login.fields.iter().find(|f| f.key == "username").unwrap();
        let url = login.fields.iter().find(|f| f.key == "url").unwrap();
        assert_eq!(username.tier, FieldTier::Secondary);
        assert_eq!(url.tier, FieldTier::Primary);

        let passport = types.iter().find(|t| t.kind == "#Passport").unwrap();
        let issued = passport.fields.iter().find(|f| f.key == "issued").unwrap();
        assert_eq!(issued.tier, FieldTier::Tertiary);
    }

    #[test]
    fn inputs_are_trimmed_and_empty_fields_dropped() {
        let input = to_core(ItemInput {
            name: "  github ".into(),
            kind: "#Login".into(),
            fields: vec![
                ItemField {
                    key: "password".into(),
                    value: "hunter2".into(),
                    derived: false,
                },
                ItemField {
                    key: "username".into(),
                    value: String::new(),
                    derived: false,
                },
            ],
            notes: Some("  ".into()),
        })
        .unwrap();
        assert_eq!(input.name, "github");
        assert_eq!(input.fields.len(), 1);
        assert!(input.notes.is_none());
    }

    #[test]
    fn duplicate_fields_and_empty_names_are_refused() {
        let field = || ItemField {
            key: "value".into(),
            value: "x".into(),
            derived: false,
        };
        assert!(
            to_core(ItemInput {
                name: "a".into(),
                kind: "#Secret".into(),
                fields: vec![field(), field()],
                notes: None,
            })
            .is_err()
        );
        assert!(
            to_core(ItemInput {
                name: " ".into(),
                kind: "#Secret".into(),
                fields: vec![field()],
                notes: None,
            })
            .is_err()
        );
    }

    #[test]
    fn open_types_treat_all_fields_including_allowlisted_keys_as_secret() {
        let source = r"
            #VaultEnv: {
                username: string
                host?: string
                [string]: string
            }
        ";
        let types = types_in(std::iter::once(source));
        let info = types.iter().find(|t| t.kind == "#VaultEnv").unwrap();
        assert!(info.open);
        let secret = secret_fields_in("#VaultEnv", &types, std::iter::once(source));
        assert!(secret.contains(&"username".to_owned()));
        assert!(secret.contains(&"host".to_owned()));

        let decl = FieldDeclarations::read(types, std::iter::once(source));
        assert!(decl.is_secret("#VaultEnv", "username"));
        assert!(decl.is_secret("#VaultEnv", "host"));
    }
}
