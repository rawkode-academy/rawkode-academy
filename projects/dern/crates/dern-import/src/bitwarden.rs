//! Bitwarden and Vaultwarden JSON and CSV importers.

use std::collections::HashMap;

use dern_core::encoding::Bytes;
use dern_core::item::{
    CustomField, CustomFieldKind, CustomSection, ItemPlaintext, ItemType, PASSKEY_ITEM_TYPE,
    UrlMatchMode,
};
use dern_core::passkey::{PasskeyCredential, PasskeyImport};
use serde::Deserialize;
use zeroize::{Zeroize, Zeroizing};

use crate::error::{ImportError, Result};
use crate::model::{ImportBatch, ImportSource, ImportWarning, ImportedItem, WarningCode};
use crate::normalize::{
    normalize_card_number, normalize_expiry_mm_yy, normalize_login_url, normalize_totp,
    normalize_url_binding, parse_bool_flag, parse_iso_timestamp, passes_luhn, sanitize_item_name,
    sanitize_vault_name,
};
use crate::onepux::decode_flexible_bytes;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BwExport {
    #[serde(default)]
    encrypted: bool,
    #[serde(default)]
    folders: Vec<BwGroup>,
    #[serde(default)]
    collections: Vec<BwGroup>,
    #[serde(default)]
    items: Vec<BwItem>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BwGroup {
    id: String,
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BwItem {
    #[serde(default)]
    folder_id: Option<String>,
    #[serde(default)]
    collection_ids: Vec<String>,
    #[serde(rename = "type")]
    item_type: u8,
    #[serde(default)]
    name: String,
    #[serde(default)]
    notes: Option<String>,
    #[serde(default)]
    favorite: bool,
    #[serde(default)]
    creation_date: Option<String>,
    #[serde(default)]
    revision_date: Option<String>,
    #[serde(default)]
    deleted_date: Option<String>,
    #[serde(default)]
    login: Option<BwLogin>,
    #[serde(default)]
    card: Option<BwCard>,
    #[serde(default)]
    identity: Option<BwIdentity>,
    #[serde(default)]
    ssh_key: Option<BwSshKey>,
    #[serde(default)]
    fields: Vec<BwField>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BwLogin {
    #[serde(default)]
    uris: Vec<BwUri>,
    #[serde(default)]
    username: Option<String>,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    totp: Option<String>,
    #[serde(default)]
    fido2_credentials: Vec<BwFido2>,
}

impl Zeroize for BwLogin {
    fn zeroize(&mut self) {
        self.username.zeroize();
        self.password.zeroize();
        self.totp.zeroize();
        while let Some(mut pk) = self.fido2_credentials.pop() {
            pk.zeroize();
        }
    }
}

impl Drop for BwLogin {
    fn drop(&mut self) {
        self.zeroize();
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BwUri {
    #[serde(default)]
    uri: Option<String>,
    #[serde(rename = "match", default)]
    match_type: Option<u8>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BwFido2 {
    #[serde(default)]
    credential_id: String,
    #[serde(default)]
    key_value: String,
    #[serde(default)]
    rp_id: String,
    #[serde(default)]
    rp_name: Option<String>,
    #[serde(default)]
    user_handle: Option<String>,
    #[serde(default)]
    user_name: Option<String>,
    #[serde(default)]
    user_display_name: Option<String>,
    #[serde(default)]
    counter: Option<serde_json::Value>,
    #[serde(default)]
    creation_date: Option<String>,
}

impl Zeroize for BwFido2 {
    fn zeroize(&mut self) {
        self.credential_id.zeroize();
        self.key_value.zeroize();
        self.rp_id.zeroize();
        self.rp_name.zeroize();
        self.user_handle.zeroize();
        self.user_name.zeroize();
        self.user_display_name.zeroize();
    }
}

impl Drop for BwFido2 {
    fn drop(&mut self) {
        self.zeroize();
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BwCard {
    #[serde(default)]
    cardholder_name: Option<String>,
    #[serde(default)]
    brand: Option<String>,
    #[serde(default)]
    number: Option<String>,
    #[serde(default)]
    exp_month: Option<String>,
    #[serde(default)]
    exp_year: Option<String>,
    #[serde(default)]
    code: Option<String>,
}

impl Zeroize for BwCard {
    fn zeroize(&mut self) {
        self.cardholder_name.zeroize();
        self.brand.zeroize();
        self.number.zeroize();
        self.exp_month.zeroize();
        self.exp_year.zeroize();
        self.code.zeroize();
    }
}

impl Drop for BwCard {
    fn drop(&mut self) {
        self.zeroize();
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BwIdentity {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    first_name: Option<String>,
    #[serde(default)]
    middle_name: Option<String>,
    #[serde(default)]
    last_name: Option<String>,
    #[serde(default)]
    address1: Option<String>,
    #[serde(default)]
    address2: Option<String>,
    #[serde(default)]
    address3: Option<String>,
    #[serde(default)]
    city: Option<String>,
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    postal_code: Option<String>,
    #[serde(default)]
    country: Option<String>,
    #[serde(default)]
    company: Option<String>,
    #[serde(default)]
    email: Option<String>,
    #[serde(default)]
    phone: Option<String>,
    #[serde(default)]
    username: Option<String>,
    #[serde(default)]
    ssn: Option<String>,
    #[serde(default)]
    passport_number: Option<String>,
    #[serde(default)]
    license_number: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BwSshKey {
    #[serde(default)]
    private_key: Option<String>,
    #[serde(default)]
    public_key: Option<String>,
    #[serde(default)]
    key_fingerprint: Option<String>,
}

impl Zeroize for BwSshKey {
    fn zeroize(&mut self) {
        self.private_key.zeroize();
        self.public_key.zeroize();
        self.key_fingerprint.zeroize();
    }
}

impl Drop for BwSshKey {
    fn drop(&mut self) {
        self.zeroize();
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BwField {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    value: Option<String>,
    #[serde(rename = "type", default)]
    field_type: u8,
}

impl Zeroize for BwField {
    fn zeroize(&mut self) {
        self.name.zeroize();
        self.value.zeroize();
    }
}

impl Drop for BwField {
    fn drop(&mut self) {
        self.zeroize();
    }
}

/// Imports an unencrypted Bitwarden or Vaultwarden JSON export.
pub fn import_bitwarden_json(json_str: &str) -> Result<ImportBatch> {
    let limits = crate::model::ImportLimits::default();
    limits.check_metadata_len(json_str.len(), "Bitwarden JSON")?;
    let export: BwExport =
        serde_json::from_str(json_str).map_err(|e| ImportError::malformed("Bitwarden JSON", e))?;
    if export.encrypted {
        return Err(ImportError::Unsupported(
            "encrypted Bitwarden JSON exports require an unencrypted JSON export".into(),
        ));
    }
    limits.check_entry_count(export.items.len(), "Bitwarden JSON items")?;

    let folders: HashMap<String, String> = export
        .folders
        .into_iter()
        .map(|g| (g.id, sanitize_vault_name(&g.name)))
        .collect();
    let collections: HashMap<String, String> = export
        .collections
        .into_iter()
        .map(|g| (g.id, sanitize_vault_name(&g.name)))
        .collect();

    let mut batch = ImportBatch::new(ImportSource::BitwardenJson);
    for (idx, item) in export.items.iter().enumerate() {
        let imported = convert_bw_item(idx, item, &folders, &collections, &mut batch.warnings)?;
        batch.push_item(imported);
    }
    Ok(batch)
}

fn resolve_bw_vault(
    item: &BwItem,
    folders: &HashMap<String, String>,
    collections: &HashMap<String, String>,
) -> (String, Vec<String>) {
    let mut tags = Vec::new();
    for cid in &item.collection_ids {
        if let Some(cname) = collections.get(cid)
            && !tags.contains(cname)
        {
            tags.push(cname.clone());
        }
    }
    if let Some(first_col) = tags.first().cloned() {
        let extra_tags = tags.into_iter().skip(1).collect();
        return (first_col, extra_tags);
    }
    if let Some(fid) = &item.folder_id
        && let Some(fname) = folders.get(fid)
    {
        return (fname.clone(), Vec::new());
    }
    ("Personal".to_owned(), Vec::new())
}

fn convert_bw_item(
    idx: usize,
    item: &BwItem,
    folders: &HashMap<String, String>,
    collections: &HashMap<String, String>,
    warnings: &mut Vec<ImportWarning>,
) -> Result<ImportedItem> {
    let (vault_name, extra_tags) = resolve_bw_vault(item, folders, collections);
    let fallback = format!("Bitwarden Item {}", idx + 1);
    let name = sanitize_item_name(&item.name, &fallback);
    let created_at = item
        .creation_date
        .as_deref()
        .and_then(parse_iso_timestamp)
        .unwrap_or(0);
    let updated_at = item
        .revision_date
        .as_deref()
        .and_then(parse_iso_timestamp)
        .unwrap_or(created_at);
    let deleted_at = item
        .deleted_date
        .as_deref()
        .and_then(|d| parse_iso_timestamp(d).or(Some(updated_at.max(1))));

    let mut passkeys = Vec::new();
    let mut sections = extract_bw_custom_sections(&item.fields);
    let kind_str = resolve_bw_kind_str(item, &vault_name, &name, warnings);
    let kind = ItemType::parse(kind_str)?;

    let mut pt = ItemPlaintext::new(name.clone(), kind);
    pt.favorite = item.favorite;
    pt.tags = extra_tags;
    pt.created_at = created_at;
    pt.updated_at = updated_at;
    pt.deleted_at = deleted_at;
    pt.notes = item
        .notes
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);

    match item.item_type {
        1 => {
            if let Some(login) = &item.login {
                apply_bw_login(
                    login,
                    &vault_name,
                    &name,
                    &mut pt,
                    &mut passkeys,
                    &mut sections,
                    warnings,
                );
            }
        }
        2 => {
            pt.fields.insert(
                "text".into(),
                pt.notes.clone().unwrap_or_else(|| name.clone()),
            );
        }
        3 => {
            if let Some(card) = &item.card {
                apply_bw_card(card, &vault_name, &name, &mut pt, &mut sections, warnings);
            }
        }
        4 => {
            if let Some(ident) = &item.identity {
                apply_bw_identity(ident, &mut pt, &mut sections);
            }
        }
        5 => {
            if let Some(ssh) = &item.ssh_key {
                apply_bw_ssh(ssh, &mut pt, &mut sections);
            }
        }
        _ => {
            pt.fields.insert(
                "text".into(),
                pt.notes.clone().unwrap_or_else(|| name.clone()),
            );
        }
    }

    pt.sections = sections;
    let mut imported = ImportedItem::new(vault_name, pt);
    imported.passkeys = passkeys;
    Ok(imported)
}

fn extract_bw_custom_sections(fields: &[BwField]) -> Vec<CustomSection> {
    if fields.is_empty() {
        return Vec::new();
    }
    let custom: Vec<CustomField> = fields
        .iter()
        .filter_map(|f| {
            let label = f.name.as_deref()?.trim();
            let val = f.value.as_deref().unwrap_or("");
            if label.is_empty() && val.is_empty() {
                return None;
            }
            let kind = match f.field_type {
                1 => CustomFieldKind::Concealed,
                3 => CustomFieldKind::Reference,
                _ => CustomFieldKind::Text,
            };
            Some(CustomField {
                label: label.to_owned(),
                value: val.to_owned(),
                kind,
            })
        })
        .collect();
    if custom.is_empty() {
        Vec::new()
    } else {
        vec![CustomSection {
            title: "Custom Fields".into(),
            fields: custom,
        }]
    }
}

fn resolve_bw_kind_str(
    item: &BwItem,
    vault_name: &str,
    name: &str,
    warnings: &mut Vec<ImportWarning>,
) -> &'static str {
    match item.item_type {
        1 => {
            let has_pw = item
                .login
                .as_ref()
                .and_then(|l| l.password.as_deref())
                .is_some_and(|p| !p.is_empty());
            let pk_count = item.login.as_ref().map_or(0, |l| l.fido2_credentials.len());
            if !has_pw && pk_count == 1 {
                PASSKEY_ITEM_TYPE
            } else {
                "#Login"
            }
        }
        2 => "#Note",
        3 => "#CreditCard",
        4 => "#Identity",
        5 => "#SshKey",
        other => {
            warnings.push(ImportWarning::new(
                Some(vault_name),
                Some(name),
                WarningCode::FallbackType,
                format!("unknown Bitwarden item type {other} mapped to #Note"),
            ));
            "#Note"
        }
    }
}

fn apply_bw_login(
    login: &BwLogin,
    vault_name: &str,
    name: &str,
    pt: &mut ItemPlaintext,
    passkeys: &mut Vec<PasskeyCredential>,
    sections: &mut Vec<CustomSection>,
    warnings: &mut Vec<ImportWarning>,
) {
    let mut regex_patterns = Vec::new();
    for uri in &login.uris {
        let Some(raw) = uri.uri.as_deref() else {
            continue;
        };
        let mode = match uri.match_type {
            Some(1) => UrlMatchMode::Host,
            Some(2) => UrlMatchMode::StartsWith,
            Some(3) => UrlMatchMode::Exact,
            Some(4) => {
                warnings.push(ImportWarning::new(
                    Some(vault_name),
                    Some(name),
                    WarningCode::UnsupportedFeature,
                    format!("regex URI match mode on {raw:?} preserved in custom fields"),
                ));
                UrlMatchMode::Never
            }
            Some(5) => UrlMatchMode::Never,
            _ => UrlMatchMode::Domain,
        };
        if let Some(binding) = normalize_url_binding(raw, mode, None) {
            pt.urls.push(binding);
        } else if uri.match_type == Some(4) && !raw.trim().is_empty() {
            regex_patterns.push(CustomField {
                label: "Regex Pattern".into(),
                value: raw.trim().to_owned(),
                kind: CustomFieldKind::Text,
            });
        }
    }
    if !regex_patterns.is_empty() {
        sections.push(CustomSection {
            title: "Regex URIs".into(),
            fields: regex_patterns,
        });
    }
    for fido in &login.fido2_credentials {
        match convert_bw_fido2(fido) {
            Ok(cred) => passkeys.push(cred),
            Err(e) => warnings.push(ImportWarning::new(
                Some(vault_name),
                Some(name),
                WarningCode::MalformedField,
                format!("skipped Bitwarden passkey for {:?}: {e}", fido.rp_id),
            )),
        }
    }
    if pt.kind.as_str() == PASSKEY_ITEM_TYPE {
        if let Some(cred) = passkeys.first() {
            let converted = cred.to_item_plaintext(Some(name));
            pt.fields.clone_from(&converted.fields);
            if pt.urls.is_empty() {
                pt.urls.clone_from(&converted.urls);
            }
            sections.extend(converted.sections.clone());
        }
        return;
    }
    if let Some(u) = login.username.as_deref().filter(|s| !s.is_empty()) {
        pt.fields.insert("username".into(), u.to_owned());
    }
    if let Some(p) = login.password.as_deref().filter(|s| !s.is_empty()) {
        pt.fields.insert("password".into(), p.to_owned());
    } else {
        warnings.push(ImportWarning::new(
            Some(vault_name),
            Some(name),
            WarningCode::EmptySecret,
            "login item has no password",
        ));
    }
    // The primary `url` is matched in domain mode, so it never takes a URL
    // the export limited to "never" (or a regex Dern cannot apply).
    if let Some(u) = pt
        .urls
        .iter()
        .find(|b| b.mode != UrlMatchMode::Never)
        .map(|b| b.url.clone())
        .or_else(|| {
            login
                .uris
                .iter()
                .filter(|u| !matches!(u.match_type, Some(4 | 5)))
                .find_map(|u| u.uri.as_deref().and_then(normalize_login_url))
        })
    {
        pt.fields.insert("url".into(), u);
    }
    if let Some(t) = login.totp.as_deref().and_then(normalize_totp) {
        pt.fields.insert("totp".into(), t);
    }
}

fn apply_bw_card(
    card: &BwCard,
    vault_name: &str,
    name: &str,
    pt: &mut ItemPlaintext,
    sections: &mut Vec<CustomSection>,
    warnings: &mut Vec<ImportWarning>,
) {
    if let Some(h) = card
        .cardholder_name
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        pt.fields.insert("holder".into(), h.trim().to_owned());
    }
    if let Some(raw_num) = card.number.as_deref()
        && let Some(num) = normalize_card_number(raw_num)
    {
        if !passes_luhn(&num) {
            warnings.push(ImportWarning::new(
                Some(vault_name),
                Some(name),
                WarningCode::MalformedField,
                "credit card number failed Luhn checksum",
            ));
        }
        pt.fields.insert("number".into(), num);
    }
    if let (Some(m), Some(y)) = (card.exp_month.as_deref(), card.exp_year.as_deref()) {
        let combined = format!("{}/{}", m.trim(), y.trim());
        if let Some(exp) = normalize_expiry_mm_yy(&combined) {
            pt.fields.insert("expiry".into(), exp);
        }
    }
    if let Some(cvc) = card.code.as_deref().filter(|s| !s.trim().is_empty()) {
        pt.fields.insert("cvc".into(), cvc.trim().to_owned());
    }
    if let Some(brand) = card.brand.as_deref().filter(|s| !s.trim().is_empty()) {
        sections.push(CustomSection {
            title: "Card Details".into(),
            fields: vec![CustomField {
                label: "Brand".into(),
                value: brand.trim().to_owned(),
                kind: CustomFieldKind::Text,
            }],
        });
    }
}

fn apply_bw_identity(
    ident: &BwIdentity,
    pt: &mut ItemPlaintext,
    sections: &mut Vec<CustomSection>,
) {
    insert_bw_opt(&mut pt.fields, "firstName", ident.first_name.as_deref());
    insert_bw_opt(&mut pt.fields, "middleName", ident.middle_name.as_deref());
    insert_bw_opt(&mut pt.fields, "lastName", ident.last_name.as_deref());
    insert_bw_opt(&mut pt.fields, "username", ident.username.as_deref());
    insert_bw_opt(&mut pt.fields, "email", ident.email.as_deref());
    insert_bw_opt(&mut pt.fields, "phone", ident.phone.as_deref());
    insert_bw_opt(&mut pt.fields, "company", ident.company.as_deref());
    let street = [
        ident.address1.as_deref(),
        ident.address2.as_deref(),
        ident.address3.as_deref(),
    ]
    .into_iter()
    .flatten()
    .map(str::trim)
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join(", ");
    if !street.is_empty() {
        pt.fields.insert("street".into(), street);
    }
    insert_bw_opt(&mut pt.fields, "city", ident.city.as_deref());
    insert_bw_opt(&mut pt.fields, "region", ident.state.as_deref());
    insert_bw_opt(&mut pt.fields, "postalCode", ident.postal_code.as_deref());
    insert_bw_opt(&mut pt.fields, "country", ident.country.as_deref());

    let mut extra = Vec::new();
    for (label, val, kind) in [
        ("Title", ident.title.as_deref(), CustomFieldKind::Text),
        ("SSN", ident.ssn.as_deref(), CustomFieldKind::Concealed),
        (
            "Passport Number",
            ident.passport_number.as_deref(),
            CustomFieldKind::Concealed,
        ),
        (
            "License Number",
            ident.license_number.as_deref(),
            CustomFieldKind::Concealed,
        ),
    ] {
        if let Some(v) = val.map(str::trim).filter(|s| !s.is_empty()) {
            extra.push(CustomField {
                label: label.into(),
                value: v.to_owned(),
                kind,
            });
        }
    }
    if !extra.is_empty() {
        sections.push(CustomSection {
            title: "Identity Details".into(),
            fields: extra,
        });
    }
}

fn apply_bw_ssh(ssh: &BwSshKey, pt: &mut ItemPlaintext, sections: &mut Vec<CustomSection>) {
    insert_bw_opt(&mut pt.fields, "privateKey", ssh.private_key.as_deref());
    insert_bw_opt(&mut pt.fields, "publicKey", ssh.public_key.as_deref());
    if let Some(fp) = ssh
        .key_fingerprint
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        sections.push(CustomSection {
            title: "SSH Metadata".into(),
            fields: vec![CustomField {
                label: "Fingerprint".into(),
                value: fp.trim().to_owned(),
                kind: CustomFieldKind::Text,
            }],
        });
    }
}

fn convert_bw_fido2(fido: &BwFido2) -> Result<PasskeyCredential> {
    let cred_id = decode_flexible_bytes(&fido.credential_id)?;
    let user_handle = match fido.user_handle.as_deref() {
        Some(uh) if !uh.trim().is_empty() => decode_flexible_bytes(uh)?,
        _ => Vec::new(),
    };
    let priv_bytes = Zeroizing::new(decode_flexible_bytes(&fido.key_value)?);
    let sign_count = match &fido.counter {
        Some(serde_json::Value::Number(n)) => u32::try_from(n.as_u64().unwrap_or(0)).unwrap_or(0),
        Some(serde_json::Value::String(s)) => s.trim().parse::<u32>().unwrap_or(0),
        _ => 0,
    };
    let created_at = fido
        .creation_date
        .as_deref()
        .and_then(parse_iso_timestamp)
        .unwrap_or(0);
    let user_name = fido
        .user_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("passkey-user")
        .to_owned();
    Ok(PasskeyCredential::from_import(&PasskeyImport {
        rp_id: fido.rp_id.trim().to_owned(),
        rp_name: fido.rp_name.clone(),
        credential_id: Bytes(cred_id),
        user_handle: Bytes(user_handle),
        user_name,
        user_display_name: fido.user_display_name.clone(),
        algorithm: None,
        private_key: Bytes(priv_bytes.to_vec()),
        sign_count,
        created_at,
        updated_at: created_at,
        backup_eligible: true,
        backed_up: true,
    })?)
}

fn insert_bw_opt(
    map: &mut std::collections::BTreeMap<String, String>,
    key: &str,
    val: Option<&str>,
) {
    if let Some(v) = val.map(str::trim).filter(|s| !s.is_empty()) {
        map.insert(key.to_owned(), v.to_owned());
    }
}

/// Imports a Bitwarden / Vaultwarden CSV export.
pub fn import_bitwarden_csv(csv_data: &str) -> Result<ImportBatch> {
    let limits = crate::model::ImportLimits::default();
    limits.check_metadata_len(csv_data.len(), "Bitwarden CSV")?;
    let mut reader = csv::ReaderBuilder::new()
        .flexible(true)
        .from_reader(csv_data.as_bytes());
    let headers: Vec<String> = reader
        .headers()
        .map_err(|e| ImportError::malformed("Bitwarden CSV headers", e))?
        .iter()
        .map(|h| h.trim().to_ascii_lowercase())
        .collect();

    let mut batch = ImportBatch::new(ImportSource::BitwardenCsv);
    for (idx, record) in reader.records().enumerate() {
        limits.check_entry_count(idx + 1, "Bitwarden CSV rows")?;
        let row = record.map_err(|e| ImportError::malformed("Bitwarden CSV row", e))?;
        let col = |name: &str| -> Option<String> {
            headers
                .iter()
                .position(|h| h == name)
                .and_then(|i| row.get(i))
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
        };

        let vault_name =
            col("folder").map_or_else(|| "Personal".to_owned(), |f| sanitize_vault_name(&f));
        let item_name = sanitize_item_name(
            col("name").as_deref().unwrap_or(""),
            &format!("Bitwarden Item {}", idx + 1),
        );
        let row_type = col("type").unwrap_or_else(|| "login".into());
        let kind = match row_type.to_ascii_lowercase().as_str() {
            "note" | "securenote" => ItemType::parse("#Note")?,
            _ => ItemType::parse("#Login")?,
        };
        let mut pt = ItemPlaintext::new(item_name.clone(), kind.clone());
        pt.favorite = col("favorite").is_some_and(|v| parse_bool_flag(&v));
        pt.notes = col("notes");

        if let Some(uris) = col("login_uri") {
            for part in uris.split([',', '\n']) {
                if let Some(binding) = normalize_url_binding(part, UrlMatchMode::Domain, None) {
                    pt.urls.push(binding);
                }
            }
        }
        if let Some(raw_fields) = col("fields") {
            let mut cf = Vec::new();
            for line in raw_fields.lines() {
                if let Some((k, v)) = line.split_once(':') {
                    let label = k.trim();
                    let val = v.trim();
                    if !label.is_empty() {
                        cf.push(CustomField {
                            label: label.to_owned(),
                            value: val.to_owned(),
                            // The CSV does not say which fields were hidden.
                            kind: CustomFieldKind::Concealed,
                        });
                    }
                }
            }
            if !cf.is_empty() {
                pt.sections.push(CustomSection {
                    title: "Custom Fields".into(),
                    fields: cf,
                });
            }
        }

        if kind.as_str() == "#Note" {
            pt.fields.insert(
                "text".into(),
                pt.notes.clone().unwrap_or_else(|| item_name.clone()),
            );
        } else {
            insert_bw_opt(&mut pt.fields, "username", col("login_username").as_deref());
            if let Some(pw) = col("login_password") {
                pt.fields.insert("password".into(), pw);
            } else {
                batch.warnings.push(ImportWarning::new(
                    Some(&vault_name),
                    Some(&item_name),
                    WarningCode::EmptySecret,
                    "Bitwarden CSV login row has no password",
                ));
            }
            if let Some(u) = pt.urls.first().map(|b| b.url.clone()) {
                pt.fields.insert("url".into(), u);
            }
            if let Some(totp) = col("login_totp").as_deref().and_then(normalize_totp) {
                pt.fields.insert("totp".into(), totp);
            }
        }
        batch.push_item(ImportedItem::new(vault_name, pt));
    }
    Ok(batch)
}
