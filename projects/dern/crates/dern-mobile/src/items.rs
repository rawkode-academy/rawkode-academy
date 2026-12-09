//! Creating, editing and deleting items, history, trash/archive, attachments,
//! and what the editor needs to offer.

use std::collections::{BTreeMap, BTreeSet};

use dern_core::engine::{ItemInput as CoreItemInput, RichItemInput as CoreRichItemInput};
use dern_core::item::{
    CustomField, CustomFieldKind, CustomSection, ItemType, UrlBinding, UrlMatchMode,
};
use dern_core::ports::TrustStore as _;
use dern_core::vault::VaultRef;
use dern_core::view::{VaultView, ViewItem};
use futures_util::future::join_all;
use rand::Rng as _;
use rand::rngs::OsRng;

use crate::{
    DernClient, DernError, ItemDetail, ItemField, ItemSummary, Result, summary_of_view_item,
};

/// The shortest and longest passwords [`DernClient::generate_password`]
/// makes.
const PASSWORD_LENGTHS: std::ops::RangeInclusive<u32> = 8..=128;

const LOWER: &str = "abcdefghijkmnopqrstuvwxyz";
const UPPER: &str = "ABCDEFGHJKLMNPQRSTUVWXYZ";
const DIGITS: &str = "23456789";
const SYMBOLS: &str = "!#$%&()*+,-./:;<=>?@[]^_{|}~";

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
        let config = engine.config(&VaultRef::parse(&vault)?).await?;
        Ok(match config {
            Some(cfg) => types_in(cfg.module.values().map(String::as_str)),
            None => core_types(),
        })
    }

    /// Creates or updates an item. The vault's config must accept it.
    pub async fn put_item(&self, vault: String, input: ItemInput) -> Result<ItemDetail> {
        let engine = self.engine().await?;
        let name = input.name.trim().to_owned();
        let input = to_core(input)?;
        engine.put_item(&VaultRef::parse(&vault)?, input).await?;
        drop(engine);
        self.item(vault, name).await
    }

    /// Creates or updates a full rich item (tags, multi-URLs, favourite,
    /// archived, custom sections), preserving existing attachments.
    pub async fn put_rich_item(&self, vault: String, input: RichItemInput) -> Result<ItemDetail> {
        let engine = self.engine().await?;
        let vref = VaultRef::parse(&vault)?;
        let name = input.name.trim().to_owned();
        let mut core_input = to_core_rich(input)?;

        // Preserve attachments from existing item (following link if needed).
        let view = engine.open_vault(&vref).await?;
        if let Some(existing) = view
            .latest
            .values()
            .find(|i| !i.plaintext.deleted && i.plaintext.name == name)
        {
            if existing.plaintext.kind.as_str() == ItemType::LINK
                && let Some(target_ref) = existing
                    .plaintext
                    .fields
                    .get("vault")
                    .and_then(|s| VaultRef::parse(s).ok())
                && let Some(target_name) = existing.plaintext.fields.get("item")
                && let Ok(target_view) = engine.open_vault(&target_ref).await
                && let Some(target_item) = target_view
                    .latest
                    .values()
                    .find(|i| !i.plaintext.deleted && i.plaintext.name == *target_name)
            {
                core_input.attachments = target_item.plaintext.attachments.clone();
            } else {
                core_input.attachments = existing.plaintext.attachments.clone();
            }
        }

        engine.put_rich_item(&vref, core_input).await?;
        drop(engine);
        self.item(vault, name).await
    }

    /// Deletes an item immediately. Deleting a shared item's link deletes only
    /// the link.
    pub async fn delete_item(&self, vault: String, name: String) -> Result<()> {
        let engine = self.engine().await?;
        engine.delete_item(&VaultRef::parse(&vault)?, &name).await?;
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
        let view = engine.read_vault(&VaultRef::parse(&vault)?).await?;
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
        let views = join_all(vaults.iter().map(|v| engine.read_vault(v))).await;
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
        let views = join_all(vaults.iter().map(|v| engine.read_vault(v))).await;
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
        let engine = self.engine().await?;
        let mut versions = engine
            .item_history(&VaultRef::parse(&vault)?, &name_or_id)
            .await?;
        versions.reverse();
        Ok(versions.iter().map(history_entry_of).collect())
    }

    /// Computes field-by-field diff entries between two historical versions.
    pub async fn item_version_diff(
        &self,
        vault: String,
        name_or_id: String,
        from_version: u64,
        to_version: u64,
    ) -> Result<Vec<ItemVersionDiffEntry>> {
        let engine = self.engine().await?;
        let versions = engine
            .item_history(&VaultRef::parse(&vault)?, &name_or_id)
            .await?;
        let old_v = versions
            .iter()
            .find(|v| v.record.version == from_version)
            .ok_or_else(|| DernError::new(format!("version {from_version} not found")))?;
        let new_v = versions
            .iter()
            .find(|v| v.record.version == to_version)
            .ok_or_else(|| DernError::new(format!("version {to_version} not found")))?;
        Ok(diff_view_items(old_v, new_v))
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
        let resolved_name = view
            .item_by_id(&rec.item_id)
            .map_or_else(|_| name_or_id.clone(), |i| i.plaintext.name.clone());
        drop(engine);
        self.item(vault, resolved_name).await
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
        let engine = self.engine().await?;
        let (_meta, bytes) = engine
            .download_attachment(&VaultRef::parse(&vault)?, &name_or_id, &blob_id)
            .await?;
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

fn is_secret_field_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    !matches!(
        lower.as_str(),
        "username"
            | "email"
            | "user"
            | "url"
            | "website"
            | "host"
            | "hostname"
            | "port"
            | "database"
            | "name"
            | "tags"
            | "favorite"
            | "archived"
            | "kind"
            | "holder"
            | "expiry"
            | "rpid"
            | "rpname"
    )
}

fn diff_view_items(old_v: &ViewItem, new_v: &ViewItem) -> Vec<ItemVersionDiffEntry> {
    let a = &old_v.plaintext;
    let b = &new_v.plaintext;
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
    let all_keys: BTreeSet<&String> = a.fields.keys().chain(b.fields.keys()).collect();
    for k in all_keys {
        push_change(
            k.clone(),
            a.fields.get(k).cloned(),
            b.fields.get(k).cloned(),
            is_secret_field_key(k),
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
    let map_secs = |secs: &[CustomSection]| -> BTreeMap<String, (String, bool)> {
        let mut m = BTreeMap::new();
        for s in secs {
            for f in &s.fields {
                let k = format!("{} · {}", s.title, f.label);
                let sec = matches!(f.kind, CustomFieldKind::Concealed | CustomFieldKind::Totp);
                m.insert(k, (f.value.clone(), sec));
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
        if key.is_empty() || f.value.is_empty() {
            continue;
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
        if title.is_empty() {
            continue;
        }
        let mut sfields = Vec::new();
        for cf in s.fields {
            let label = cf.label.trim().to_owned();
            if label.is_empty() || cf.value.is_empty() {
                continue;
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
        if key.is_empty() || f.value.is_empty() {
            continue;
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

/// Fields of the core types, from `dern_cue::core_types`, as the editor
/// offers them. Derived fields, such as `#Database.url`, are left out.
// A table with one arm per core type: splitting it would not read better.
#[allow(clippy::too_many_lines)]
fn core_spec(kind: &str) -> Option<(&'static str, Vec<FieldSpec>, bool)> {
    let f = |key: &str, required: bool, secret: bool| FieldSpec {
        key: key.to_owned(),
        required,
        secret,
        multiline: false,
        hint: None,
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
            vec![f("value", true, true)],
            false,
        ),
        "Login" => (
            "A website or service login.",
            vec![
                f("username", false, false),
                f("password", true, true),
                hinted(f("url", false, false), "https://…"),
                hinted(f("totp", false, true), "otpauth:// URI or base32 secret"),
            ],
            false,
        ),
        "Note" => ("Free text.", vec![multiline(f("text", true, false))], false),
        "Env" => ("Environment variables, one per field.", Vec::new(), true),
        "ApiKey" => (
            "An API key, optionally with its service and secret half.",
            vec![
                f("key", true, true),
                f("secret", false, true),
                f("service", false, false),
            ],
            false,
        ),
        "Database" => (
            "Database credentials; the URL is derived.",
            vec![
                f("user", true, false),
                f("password", true, true),
                f("host", true, false),
                hinted(f("port", false, false), "defaults to 5432"),
                f("name", true, false),
                hinted(
                    f("scheme", false, false),
                    "postgres (default), mysql or mongodb",
                ),
            ],
            false,
        ),
        "SshKey" => (
            "An SSH key pair.",
            vec![
                multiline(f("privateKey", true, true)),
                hinted(f("publicKey", false, false), "ssh-… or ecdsa-…"),
                f("passphrase", false, true),
            ],
            false,
        ),
        "CreditCard" => (
            "A payment card.",
            vec![
                f("holder", true, false),
                f("number", true, true),
                hinted(f("expiry", true, false), "MM/YY"),
                hinted(f("cvc", true, true), "3 or 4 digits"),
                hinted(f("pin", false, true), "4 to 8 digits"),
            ],
            false,
        ),
        "Passport" => (
            "A passport.",
            vec![
                f("number", true, true),
                hinted(f("country", true, false), "ISO 3166-1 alpha-3, such as GBR"),
                f("surname", true, false),
                f("givenNames", true, false),
                hinted(f("dateOfBirth", true, false), "YYYY-MM-DD"),
                hinted(f("issued", false, false), "YYYY-MM-DD"),
                hinted(f("expires", true, false), "YYYY-MM-DD"),
            ],
            false,
        ),
        "DrivingLicence" => (
            "A driving licence.",
            vec![
                f("number", true, true),
                hinted(f("country", true, false), "such as GB or GBR"),
                f("surname", true, false),
                f("givenNames", true, false),
                hinted(f("expires", true, false), "YYYY-MM-DD"),
                f("categories", false, false),
            ],
            false,
        ),
        "Passkey" => (
            "A WebAuthn / FIDO2 passkey.",
            vec![
                f("rpId", true, false),
                f("rpName", false, false),
                f("userName", true, false),
                f("userDisplayName", false, false),
                f("userHandle", false, false),
                f("credentialId", true, false),
                f("privateKey", true, true),
                f("publicKey", false, false),
                f("signCount", false, false),
            ],
            false,
        ),
        "BankAccount" => (
            "A bank account.",
            vec![
                f("bankName", true, false),
                f("accountHolder", false, false),
                f("accountType", false, false),
                f("routingNumber", false, false),
                f("accountNumber", true, true),
                f("iban", false, true),
                f("swiftBic", false, false),
                f("sortCode", false, false),
                f("branchPhone", false, false),
                f("pin", false, true),
            ],
            false,
        ),
        "CryptoWallet" => (
            "A cryptocurrency wallet.",
            vec![
                f("walletName", true, false),
                f("network", false, false),
                f("address", false, false),
                multiline(f("seedPhrase", false, true)),
                multiline(f("privateKey", false, true)),
                f("derivationPath", false, false),
                f("pin", false, true),
            ],
            false,
        ),
        "SoftwareLicense" => (
            "A software license key.",
            vec![
                f("product", true, false),
                f("version", false, false),
                f("licenseKey", true, true),
                f("registeredTo", false, false),
                f("email", false, false),
                f("company", false, false),
                hinted(f("purchaseDate", false, false), "YYYY-MM-DD"),
                hinted(f("expires", false, false), "YYYY-MM-DD"),
                f("publisher", false, false),
                f("website", false, false),
            ],
            false,
        ),
        "Identity" => (
            "A personal identity and address.",
            vec![
                f("firstName", true, false),
                f("middleName", false, false),
                f("lastName", true, false),
                f("username", false, false),
                f("email", false, false),
                f("phone", false, false),
                hinted(f("birthDate", false, false), "YYYY-MM-DD"),
                f("company", false, false),
                f("jobTitle", false, false),
                f("street", false, false),
                f("city", false, false),
                f("region", false, false),
                f("postalCode", false, false),
                f("country", false, false),
                f("website", false, false),
            ],
            false,
        ),
        "Server" => (
            "A remote server and SSH credentials.",
            vec![
                f("host", true, false),
                f("port", false, false),
                f("username", true, false),
                f("password", false, true),
                multiline(f("sshKey", false, true)),
                f("adminUrl", false, false),
                f("hostingProvider", false, false),
            ],
            false,
        ),
        "WirelessRouter" => (
            "A Wi-Fi network and router admin credentials.",
            vec![
                f("ssid", true, false),
                f("password", true, true),
                f("security", false, false),
                f("adminUrl", false, false),
                f("adminUsername", false, false),
                f("adminPassword", false, true),
                f("macAddress", false, false),
                f("stationName", false, false),
            ],
            false,
        ),
        "MedicalRecord" => (
            "A medical record.",
            vec![
                f("patientName", true, false),
                hinted(f("date", false, false), "YYYY-MM-DD"),
                f("provider", false, false),
                f("providerPhone", false, false),
                f("reason", false, false),
                f("medication", false, false),
                f("dosage", false, false),
                f("policyNumber", false, false),
                f("groupNumber", false, false),
                f("bloodType", false, false),
                f("allergies", false, false),
                multiline(f("notes", false, false)),
            ],
            false,
        ),
        "Membership" => (
            "A club or organization membership.",
            vec![
                f("organization", true, false),
                f("memberName", false, false),
                f("memberId", true, false),
                f("pin", false, true),
                hinted(f("since", false, false), "YYYY-MM-DD"),
                hinted(f("expires", false, false), "YYYY-MM-DD"),
                f("telephone", false, false),
                f("website", false, false),
            ],
            false,
        ),
        "Document" => (
            "A document reference.",
            vec![
                f("title", true, false),
                multiline(f("description", false, false)),
                f("category", false, false),
                hinted(f("issued", false, false), "YYYY-MM-DD"),
                hinted(f("expires", false, false), "YYYY-MM-DD"),
                f("issuer", false, false),
                f("reference", false, false),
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

fn core_types() -> Vec<ItemTypeInfo> {
    dern_cue::core_types::names()
        .into_iter()
        .map(info)
        .collect()
}

/// The definitions (`#Name: ...` at the start of a line) in a config's
/// files, `#Secret` first and the rest by name.
fn types_in<'a>(files: impl Iterator<Item = &'a str>) -> Vec<ItemTypeInfo> {
    let mut names: Vec<&str> = files
        .flat_map(str::lines)
        .filter_map(|line| {
            let rest = line.strip_prefix('#')?;
            let (name, _) = rest.split_once(':')?;
            (!name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
                .then_some(name)
        })
        .collect();
    names.sort_unstable();
    names.dedup();
    names.sort_by_key(|n| *n != "Secret");
    names.into_iter().map(info).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
