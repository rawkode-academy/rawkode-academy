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
    let mut out = Vec::new();
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0usize;
    let len = chars.len();

    while i < len {
        while i < len && matches!(chars[i], ' ' | '\t' | '\r' | '\n') {
            i += 1;
        }
        if i >= len {
            break;
        }
        if chars[i] == '#' {
            while i < len && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }

        let line_start = i;
        let mut eq_pos = None;
        while i < len && chars[i] != '\n' {
            if chars[i] == '=' && eq_pos.is_none() {
                eq_pos = Some(i);
            }
            i += 1;
        }
        let Some(eq) = eq_pos else {
            let line: String = chars[line_start..i].iter().collect();
            return Err(ImportError::malformed(
                ".env line",
                format!("missing '=' in {:?}", line.trim()),
            ));
        };

        let raw_key: String = chars[line_start..eq].iter().collect();
        let key = raw_key
            .trim()
            .strip_prefix("export ")
            .unwrap_or(raw_key.trim())
            .trim()
            .to_owned();
        if key.is_empty() {
            return Err(ImportError::malformed(".env key", "empty key before '='"));
        }

        let mut v_idx = eq + 1;
        while v_idx < len && matches!(chars[v_idx], ' ' | '\t') {
            v_idx += 1;
        }

        let value = if v_idx < len && (chars[v_idx] == '"' || chars[v_idx] == '\'') {
            let quote = chars[v_idx];
            v_idx += 1;
            let mut val = Zeroizing::new(String::new());
            let mut closed = false;
            while v_idx < len {
                let c = chars[v_idx];
                v_idx += 1;
                if c == quote {
                    closed = true;
                    break;
                }
                if quote == '"' && c == '\\' && v_idx < len {
                    let esc = chars[v_idx];
                    v_idx += 1;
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
                } else {
                    val.push(c);
                }
            }
            if !closed {
                return Err(ImportError::malformed(
                    ".env value",
                    format!("unterminated quoted string for key {key:?}"),
                ));
            }
            while v_idx < len && chars[v_idx] != '\n' {
                v_idx += 1;
            }
            i = v_idx;
            val
        } else {
            let raw_val: String = chars[v_idx..i].iter().collect();
            Zeroizing::new(strip_unquoted_comment(&raw_val).to_owned())
        };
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
