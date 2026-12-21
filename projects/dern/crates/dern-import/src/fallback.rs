//! Keeps items a destination vault's types refuse by importing them as notes.
//!
//! Password managers hold plenty of items that strict types do not accept: a
//! login without a password, a card without its security code, a passport
//! with only a number. Refusing them would lose data, so each one becomes a
//! `#Note` with every value kept.

use dern_core::item::{
    CustomField, CustomFieldKind, CustomSection, ItemPlaintext, ItemType, PASSKEY_ITEM_TYPE,
};
use dern_session::fields::{FieldSpecification, is_secret_field};

use crate::model::ImportSource;

const NOTE_TYPE: &str = "#Note";

/// Whether refused items of `source` become notes.
///
/// Developer secrets are refused instead, since whatever reads them expects
/// their type, and a backup must restore exactly what it holds.
pub(crate) const fn falls_back_to_notes(source: ImportSource) -> bool {
    match source {
        ImportSource::OnePassword1Pux
        | ImportSource::OnePasswordCsv
        | ImportSource::BitwardenJson
        | ImportSource::BitwardenCsv
        | ImportSource::KeePassKdbx
        | ImportSource::ApplePasswordsCsv
        | ImportSource::ChromeCsv
        | ImportSource::EdgeCsv
        | ImportSource::FirefoxCsv => true,
        ImportSource::DotEnv
        | ImportSource::JsonSecrets
        | ImportSource::FidoCxf
        | ImportSource::DernBackup => false,
    }
}

/// `item` as a `#Note`, with its typed fields moved into a custom section and
/// everything else (notes, URLs, tags, other sections, past passwords) as it
/// is. `None` for a note or a standalone passkey, which have no simpler form.
pub(crate) fn as_note(item: &ItemPlaintext) -> Option<ItemPlaintext> {
    let mut pt = item.clone();
    let kind = pt.kind.as_str().to_owned();
    if kind == NOTE_TYPE || kind == PASSKEY_ITEM_TYPE {
        return None;
    }
    let mut kept = Vec::new();
    while let Some((label, value)) = pt.fields.pop_first() {
        let already_kept = value.is_empty()
            || pt.urls.iter().any(|u| u.url == value)
            || pt
                .sections
                .iter()
                .flat_map(|s| &s.fields)
                .any(|f| f.value == value && f.label.eq_ignore_ascii_case(&label));
        if already_kept {
            continue;
        }
        let field_kind = match label.as_str() {
            "totp" => CustomFieldKind::Totp,
            "email" => CustomFieldKind::Email,
            "url" | "website" => CustomFieldKind::Url,
            key if is_secret_field(&kind, key, FieldSpecification::Unknown) => {
                CustomFieldKind::Concealed
            }
            _ => CustomFieldKind::Text,
        };
        kept.push(CustomField {
            label,
            value,
            kind: field_kind,
        });
    }
    if !kept.is_empty() {
        pt.sections.insert(
            0,
            CustomSection {
                title: format!("{} Details", kind.trim_start_matches('#')),
                fields: kept,
            },
        );
    }
    let text = pt.notes.clone().unwrap_or_else(|| pt.name.clone());
    pt.fields.insert("text".into(), text);
    pt.kind = ItemType::parse(NOTE_TYPE).expect("core type name is valid");
    Some(pt)
}
