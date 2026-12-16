//! Apple Passwords, Google Chrome, Microsoft Edge, and Mozilla Firefox CSV importers.

use dern_core::item::{
    CustomField, CustomFieldKind, CustomSection, ItemPlaintext, ItemType, UrlMatchMode,
};
use url::Url;

use crate::error::{ImportError, Result};
use crate::model::{ImportBatch, ImportSource, ImportWarning, ImportedItem, WarningCode};
use crate::normalize::{
    normalize_login_url, normalize_totp, normalize_url_binding, sanitize_item_name,
};

/// Imports an Apple Passwords CSV export (`Title,URL,Username,Password,Notes,OTPAuth`).
pub fn import_apple_passwords_csv(csv_data: &str) -> Result<ImportBatch> {
    parse_generic_browser_csv(csv_data, ImportSource::ApplePasswordsCsv)
}

/// Imports a Google Chrome password CSV export (`name,url,username,password,note`).
pub fn import_chrome_csv(csv_data: &str) -> Result<ImportBatch> {
    parse_generic_browser_csv(csv_data, ImportSource::ChromeCsv)
}

/// Imports a Microsoft Edge password CSV export (`name,url,username,password,note`).
pub fn import_edge_csv(csv_data: &str) -> Result<ImportBatch> {
    parse_generic_browser_csv(csv_data, ImportSource::EdgeCsv)
}

/// Imports a Mozilla Firefox password CSV export
/// (`url,username,password,httpRealm,formActionOrigin,guid,timeCreated,timeLastUsed,timePasswordChanged`).
pub fn import_firefox_csv(csv_data: &str) -> Result<ImportBatch> {
    parse_generic_browser_csv(csv_data, ImportSource::FirefoxCsv)
}

/// Auto-detects the browser CSV dialect from headers and imports the rows.
pub fn import_browser_csv(csv_data: &str) -> Result<ImportBatch> {
    crate::model::ImportLimits::default().check_metadata_len(csv_data.len(), "browser CSV")?;
    let cleaned = csv_data.strip_prefix('\u{feff}').unwrap_or(csv_data);
    let mut reader = csv::ReaderBuilder::new()
        .flexible(true)
        .from_reader(cleaned.as_bytes());
    let headers: Vec<String> = reader
        .headers()
        .map_err(|e| ImportError::malformed("browser CSV headers", e))?
        .iter()
        .map(|h| h.trim().to_ascii_lowercase())
        .collect();

    let source = if headers
        .iter()
        .any(|h| h == "httprealm" || h == "formactionorigin")
    {
        ImportSource::FirefoxCsv
    } else if headers.iter().any(|h| h == "otpauth") {
        ImportSource::ApplePasswordsCsv
    } else {
        ImportSource::ChromeCsv
    };
    parse_generic_browser_csv(cleaned, source)
}

fn parse_generic_browser_csv(csv_data: &str, source: ImportSource) -> Result<ImportBatch> {
    let limits = crate::model::ImportLimits::default();
    limits.check_metadata_len(csv_data.len(), "browser CSV")?;
    let cleaned = csv_data.strip_prefix('\u{feff}').unwrap_or(csv_data);
    let mut reader = csv::ReaderBuilder::new()
        .flexible(true)
        .from_reader(cleaned.as_bytes());
    let headers: Vec<String> = reader
        .headers()
        .map_err(|e| ImportError::malformed("browser CSV headers", e))?
        .iter()
        .map(|h| h.trim().to_ascii_lowercase())
        .collect();

    if headers.is_empty() {
        return Err(ImportError::malformed("browser CSV", "missing header row"));
    }

    let mut batch = ImportBatch::new(source);
    let vault_name = "Personal".to_owned();
    let login_kind = ItemType::parse("#Login")?;

    for (idx, record) in reader.records().enumerate() {
        limits.check_entry_count(idx + 1, "browser CSV rows")?;
        let row = record.map_err(|e| ImportError::malformed("browser CSV row", e))?;
        let item = parse_browser_csv_row(
            idx,
            &headers,
            &row,
            &vault_name,
            &login_kind,
            &mut batch.warnings,
        );
        batch.push_item(item);
    }

    Ok(batch)
}

fn parse_browser_csv_row(
    idx: usize,
    headers: &[String],
    row: &csv::StringRecord,
    vault_name: &str,
    login_kind: &ItemType,
    warnings: &mut Vec<ImportWarning>,
) -> ImportedItem {
    let col = |names: &[&str]| -> Option<String> {
        for target in names {
            if let Some(pos) = headers.iter().position(|h| h == target)
                && let Some(val) = row.get(pos)
            {
                let trimmed = val.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_owned());
                }
            }
        }
        None
    };

    let raw_url = col(&["url", "website", "origin"]);
    let username = col(&["username", "user", "login"]);
    let password = col(&["password", "pass"]);
    let notes = col(&["notes", "note"]);
    let totp = col(&["otpauth", "totp"]).and_then(|v| normalize_totp(&v));

    let raw_title = col(&["title", "name"]).unwrap_or_else(|| {
        derive_name_from_url_or_user(raw_url.as_deref(), username.as_deref(), idx)
    });
    let name = sanitize_item_name(&raw_title, &format!("Browser Login {}", idx + 1));

    let mut pt = ItemPlaintext::new(name.clone(), login_kind.clone());
    pt.notes = notes;
    if let Some(u) = &raw_url
        && let Some(binding) = normalize_url_binding(u, UrlMatchMode::Domain, None)
    {
        pt.urls.push(binding);
    }
    if let Some(u) = username {
        pt.fields.insert("username".into(), u);
    }
    if let Some(p) = password {
        pt.fields.insert("password".into(), p);
    } else {
        warnings.push(ImportWarning::new(
            Some(vault_name),
            Some(&name),
            WarningCode::EmptySecret,
            "browser CSV row has no password",
        ));
    }
    if let Some(u) = pt
        .urls
        .first()
        .map(|b| b.url.clone())
        .or_else(|| raw_url.as_deref().and_then(normalize_login_url))
    {
        pt.fields.insert("url".into(), u);
    }
    if let Some(t) = totp {
        pt.fields.insert("totp".into(), t);
    }

    if let Some(ms) = col(&["timecreated"]).and_then(|v| v.parse::<u64>().ok()) {
        pt.created_at = if ms > 100_000_000_000 { ms / 1000 } else { ms };
    }
    if let Some(ms) =
        col(&["timepasswordchanged", "timelastused"]).and_then(|v| v.parse::<u64>().ok())
    {
        pt.updated_at = if ms > 100_000_000_000 { ms / 1000 } else { ms };
    }

    let mut extra = Vec::new();
    for (col_name, label, kind) in [
        ("httprealm", "HTTP Realm", CustomFieldKind::Text),
        (
            "formactionorigin",
            "Form Action Origin",
            CustomFieldKind::Url,
        ),
        ("guid", "Firefox GUID", CustomFieldKind::Reference),
    ] {
        if let Some(val) = col(&[col_name]) {
            extra.push(CustomField {
                label: label.into(),
                value: val,
                kind,
            });
        }
    }
    if !extra.is_empty() {
        pt.sections.push(CustomSection {
            title: "Browser Metadata".into(),
            fields: extra,
        });
    }

    ImportedItem::new(vault_name, pt)
}

fn derive_name_from_url_or_user(url: Option<&str>, user: Option<&str>, idx: usize) -> String {
    let host = url
        .and_then(|raw| {
            let candidate = if raw.contains("://") {
                raw.to_owned()
            } else {
                format!("https://{raw}")
            };
            Url::parse(&candidate)
                .ok()
                .and_then(|u| u.host_str().map(ToOwned::to_owned))
        })
        .filter(|h| !h.is_empty());

    match (host, user) {
        (Some(h), Some(u)) => format!("{h} ({u})"),
        (Some(h), None) => h,
        (None, Some(u)) => u.to_owned(),
        (None, None) => format!("Browser Login {}", idx + 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write as _;

    #[test]
    fn browser_csv_rejects_rows_exceeding_entry_limit() {
        let mut csv = String::from("name,url,username,password,note\n");
        for i in 0..=crate::model::ImportLimits::default().max_archive_entries {
            writeln!(csv, "Site {i},https://example.com,u,p,").unwrap();
        }
        assert!(import_chrome_csv(&csv).is_err());
    }
}
