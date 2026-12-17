//! Developer `.env` and JSON secret file importers.

use std::collections::BTreeMap;

use dern_core::item::{CustomField, CustomFieldKind, CustomSection, ItemPlaintext, ItemType};
use url::Url;
use zeroize::Zeroizing;

use crate::error::{ImportError, Result};
use crate::model::{ImportBatch, ImportSource, ImportWarning, ImportedItem, WarningCode};
use crate::normalize::{
    is_valid_env_key, normalize_db_scheme, sanitize_item_name, sanitize_vault_name,
};

/// Strategy for importing `.env` key-value pairs into Dern items.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DotEnvMode {
    /// Pack all environment variables into one `#Env` item (for `dern run`).
    #[default]
    SingleEnvItem,
    /// Extract database URLs (`#Database`) and API keys (`#ApiKey`) into separate items
    /// while placing remaining variables into an `#Env` item.
    SmartSplit,
}

/// Imports a `.env` file into `vault_name`.
pub fn import_dotenv(
    dotenv_text: &str,
    vault_name: &str,
    item_name: &str,
    mode: DotEnvMode,
) -> Result<ImportBatch> {
    let vault = sanitize_vault_name(vault_name);
    let target_name = sanitize_item_name(item_name, "env");
    let entries = parse_dotenv_entries(dotenv_text)?;

    let mut batch = ImportBatch::new(ImportSource::DotEnv);
    let mut env_fields = BTreeMap::new();
    let mut non_identifier_fields = Vec::new();

    for (key, val) in entries {
        if mode == DotEnvMode::SmartSplit {
            if let Some(db_item) = try_extract_database(&vault, &key, &val) {
                batch.push_item(db_item);
                continue;
            }
            if is_api_key_var(&key) && !val.is_empty() {
                let mut pt = ItemPlaintext::new(
                    sanitize_item_name(&key.to_ascii_lowercase(), "api-key"),
                    ItemType::parse("#ApiKey")?,
                );
                pt.fields.insert("key".into(), val.to_string());
                pt.fields.insert("service".into(), key);
                batch.push_item(ImportedItem::new(vault.clone(), pt));
                continue;
            }
        }
        if is_valid_env_key(&key) {
            env_fields.insert(key, val.to_string());
        } else {
            batch.warnings.push(ImportWarning::new(
                Some(&vault),
                Some(&target_name),
                WarningCode::NormalizedField,
                format!("key {key:?} is not a valid #Env identifier; moved to Custom Fields"),
            ));
            non_identifier_fields.push(CustomField {
                label: key,
                value: val.to_string(),
                kind: CustomFieldKind::Concealed,
            });
        }
    }

    if !env_fields.is_empty() || !non_identifier_fields.is_empty() {
        let mut pt = ItemPlaintext::new(target_name, ItemType::parse(ItemType::ENV)?);
        pt.fields = env_fields;
        if !non_identifier_fields.is_empty() {
            pt.sections.push(CustomSection {
                title: "Non-Identifier Variables".into(),
                fields: non_identifier_fields,
            });
        }
        batch.push_item(ImportedItem::new(vault, pt));
    }
    Ok(batch)
}

fn parse_dotenv_entries(input: &str) -> Result<Vec<(String, Zeroizing<String>)>> {
    let limits = crate::model::ImportLimits::default();
    limits.check_metadata_len(input.len(), ".env")?;
    let mut out = Vec::new();
    let bytes = input.as_bytes();
    let mut i = 0usize;
    let len = bytes.len();

    while i < len {
        while i < len && matches!(bytes[i], b' ' | b'\t' | b'\r' | b'\n') {
            i += 1;
        }
        if i >= len {
            break;
        }
        if bytes[i] == b'#' {
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }

        let line_start = i;
        let mut eq_pos = None;
        while i < len && bytes[i] != b'\n' {
            if bytes[i] == b'=' && eq_pos.is_none() {
                eq_pos = Some(i);
            }
            i += 1;
        }
        let Some(eq) = eq_pos else {
            return Err(ImportError::malformed(
                ".env line",
                format!("missing '=' in {:?}", input[line_start..i].trim()),
            ));
        };

        let raw_key = input[line_start..eq].trim();
        let key = raw_key
            .strip_prefix("export ")
            .unwrap_or(raw_key)
            .trim()
            .to_owned();
        if key.is_empty() {
            return Err(ImportError::malformed(".env key", "empty key before '='"));
        }

        let mut v_idx = eq + 1;
        while v_idx < len && matches!(bytes[v_idx], b' ' | b'\t') {
            v_idx += 1;
        }

        let value = if v_idx < len && matches!(bytes[v_idx], b'"' | b'\'') {
            let quote = bytes[v_idx] as char;
            v_idx += 1;
            let mut val = Zeroizing::new(String::new());
            let mut iter = input[v_idx..].char_indices();
            let mut closed_at = None;
            while let Some((offset, c)) = iter.next() {
                if c == quote {
                    closed_at = Some(v_idx + offset + c.len_utf8());
                    break;
                }
                if quote == '"'
                    && c == '\\'
                    && let Some((_, esc)) = iter.next()
                {
                    match esc {
                        'n' => val.push('\n'),
                        'r' => val.push('\r'),
                        't' => val.push('\t'),
                        '\\' => val.push('\\'),
                        '"' => val.push('"'),
                        other => {
                            val.push('\\');
                            val.push(other);
                        }
                    }
                    continue;
                }
                val.push(c);
            }
            let Some(mut end_idx) = closed_at else {
                return Err(ImportError::malformed(
                    ".env value",
                    format!("unterminated quoted string for key {key:?}"),
                ));
            };
            while end_idx < len && bytes[end_idx] != b'\n' {
                end_idx += 1;
            }
            i = end_idx;
            val
        } else {
            Zeroizing::new(strip_unquoted_comment(&input[v_idx..i]).to_owned())
        };
        limits.check_entry_count(out.len() + 1, ".env entries")?;
        out.push((key, value));
    }
    Ok(out)
}

fn strip_unquoted_comment(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let Some((before, _)) = trimmed.split_once(" #") {
        before.trim_end()
    } else if let Some((before, _)) = trimmed.split_once("\t#") {
        before.trim_end()
    } else {
        trimmed
    }
}

fn is_api_key_var(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    upper.ends_with("_API_KEY")
        || upper.ends_with("_TOKEN")
        || upper.ends_with("_ACCESS_KEY")
        || upper == "API_KEY"
}

fn try_extract_database(vault_name: &str, key: &str, val: &str) -> Option<ImportedItem> {
    let lower = val.trim().to_ascii_lowercase();
    if !(lower.starts_with("postgres://")
        || lower.starts_with("postgresql://")
        || lower.starts_with("mysql://")
        || lower.starts_with("mongodb://"))
    {
        return None;
    }
    let parsed = Url::parse(val.trim()).ok()?;
    let host = parsed.host_str()?.to_owned();
    let user = parsed.username();
    let password = parsed.password()?;
    if user.is_empty() || password.is_empty() {
        return None;
    }
    let db_name = parsed.path().trim_start_matches('/');
    if db_name.is_empty() {
        return None;
    }
    let scheme = normalize_db_scheme(parsed.scheme());
    let default_port = match scheme {
        "mysql" => "3306",
        "mongodb" => "27017",
        _ => "5432",
    };
    let port = parsed
        .port()
        .map_or_else(|| default_port.to_owned(), |p| p.to_string());

    let mut pt = ItemPlaintext::new(
        sanitize_item_name(&key.to_ascii_lowercase(), "database"),
        ItemType::parse("#Database").ok()?,
    );
    pt.fields.insert("user".into(), user.to_owned());
    pt.fields.insert("password".into(), password.to_owned());
    pt.fields.insert("host".into(), host);
    pt.fields.insert("port".into(), port);
    pt.fields.insert("name".into(), db_name.to_owned());
    pt.fields.insert("scheme".into(), scheme.to_owned());
    Some(ImportedItem::new(vault_name, pt))
}

/// Imports a developer JSON secrets file (`{"KEY": "VALUE", ...}`) into `#Env`.
pub fn import_json_secrets(
    json_str: &str,
    vault_name: &str,
    item_name: &str,
) -> Result<ImportBatch> {
    let limits = crate::model::ImportLimits::default();
    limits.check_metadata_len(json_str.len(), "JSON secrets")?;
    let vault = sanitize_vault_name(vault_name);
    let target_name = sanitize_item_name(item_name, "secrets");
    let value: serde_json::Value =
        serde_json::from_str(json_str).map_err(|e| ImportError::malformed("JSON secrets", e))?;
    let Some(obj) = value.as_object() else {
        return Err(ImportError::malformed(
            "JSON secrets",
            "expected a top-level JSON object of key/value pairs",
        ));
    };
    limits.check_entry_count(obj.len(), "JSON secrets entries")?;

    let mut batch = ImportBatch::new(ImportSource::JsonSecrets);
    let mut env_fields = BTreeMap::new();
    let mut non_ident = Vec::new();

    for (k, v) in obj {
        let stringified = match v {
            serde_json::Value::String(s) => s.clone(),
            serde_json::Value::Number(n) => n.to_string(),
            serde_json::Value::Bool(b) => b.to_string(),
            serde_json::Value::Null => continue,
            other => {
                batch.warnings.push(ImportWarning::new(
                    Some(&vault),
                    Some(&target_name),
                    WarningCode::NormalizedField,
                    format!("nested JSON value for {k:?} serialized compactly"),
                ));
                other.to_string()
            }
        };
        if is_valid_env_key(k) {
            env_fields.insert(k.clone(), stringified);
        } else {
            non_ident.push(CustomField {
                label: k.clone(),
                value: stringified,
                kind: CustomFieldKind::Concealed,
            });
        }
    }

    let mut pt = ItemPlaintext::new(target_name, ItemType::parse(ItemType::ENV)?);
    pt.fields = env_fields;
    if !non_ident.is_empty() {
        pt.sections.push(CustomSection {
            title: "Non-Identifier Keys".into(),
            fields: non_ident,
        });
    }
    batch.push_item(ImportedItem::new(vault, pt));
    Ok(batch)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write as _;

    #[test]
    fn dotenv_parses_utf8_quotes_and_rejects_excessive_entries() {
        let env_text = "GREETING=\"héllo \\nworld\"\nAPI_TOKEN='café'\n";
        let entries = parse_dotenv_entries(env_text).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].0, "GREETING");
        assert_eq!(entries[0].1.as_str(), "héllo \nworld");
        assert_eq!(entries[1].0, "API_TOKEN");
        assert_eq!(entries[1].1.as_str(), "café");

        let mut too_many = String::new();
        for i in 0..=crate::model::ImportLimits::default().max_archive_entries {
            writeln!(too_many, "K_{i}=v").unwrap();
        }
        assert!(parse_dotenv_entries(&too_many).is_err());
    }
}
