//! Strict parser and resolver for `dern://<vault>/<item>/<field>` secret references.
//!
//! Supported forms:
//! - `dern://<vault>/<item>/<field>`
//! - `dern://<vault>/<item>/<field>#<section>`
//! - `dern://<vault>/<item>/<section>/<field>`
//! - `dern://<vault>/<item>/<field>?attribute=<totp|otp|password|username|notes>`
//! - `dern://<vault>/<item>?attribute=<totp|otp|password|username|notes>`
//!
//! Percent-encoded segments (such as spaces `%20` or slashes `%2F`) are decoded
//! strictly per segment after splitting.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context as _, Result, bail};
use dern_agent::{AgentClient, ItemDetail};
use dern_core::engine::{Engine, UnopenedVaults};
use dern_core::item::{CustomField, CustomFieldKind, ItemPlaintext, ItemType};
use dern_core::ports::{Clock, Network, SystemClock, TrustStore};
use dern_core::totp::{totp_at, validate_totp_secret};
use dern_core::vault::VaultRef;
use dern_core::view::{VaultView, ViewItem};
use url::Url;
use zeroize::Zeroizing;

use crate::context::{Ctx, check_unopened_vaults, json_value_to_string_opt, sanitize_terminal};

/// Supported `?attribute=...` query selectors on a `dern://` secret reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SecretAttribute {
    /// Live RFC 6238 TOTP code (`?attribute=totp` or `?attribute=otp`).
    Totp,
    /// Item password (`?attribute=password`).
    Password,
    /// Item username (`?attribute=username`).
    Username,
    /// Item notes (`?attribute=notes`).
    Notes,
}

impl SecretAttribute {
    /// Parses a `?attribute=` value strictly.
    pub fn parse(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "totp" | "otp" => Ok(Self::Totp),
            "password" => Ok(Self::Password),
            "username" => Ok(Self::Username),
            "notes" => Ok(Self::Notes),
            other => bail!(
                "unsupported secret reference attribute {:?}; expected totp, otp, password, username or notes",
                sanitize_terminal(other)
            ),
        }
    }

    /// Canonical lowercase name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Totp => "totp",
            Self::Password => "password",
            Self::Username => "username",
            Self::Notes => "notes",
        }
    }
}

/// A parsed `dern://` secret reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretRef {
    /// Vault name or `at:space/...` reference.
    pub vault: String,
    /// Item name or stable item identifier.
    pub item: String,
    /// Field name (optional only when `attribute` is set).
    pub field: Option<String>,
    /// Optional custom section title (`#<section>` or 4-segment path).
    pub section: Option<String>,
    /// Optional `?attribute=...` selector.
    pub attribute: Option<SecretAttribute>,
}

impl SecretRef {
    /// Strictly parses `raw` as a `dern://<vault>/<item>/<field>` reference.
    pub fn parse(raw: &str) -> Result<Self> {
        if raw.is_empty() {
            bail!("secret reference cannot be empty");
        }
        if raw.chars().any(char::is_control) {
            bail!("secret reference contains control characters");
        }
        if raw.trim() != raw {
            bail!("secret reference must not have leading or trailing whitespace");
        }
        if !raw
            .get(..7)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("dern://"))
        {
            bail!("secret reference must start with `dern://`");
        }

        let parsed = Url::parse(raw).map_err(|e| {
            anyhow::anyhow!("invalid secret reference {}: {e}", sanitize_terminal(raw))
        })?;
        if !parsed.scheme().eq_ignore_ascii_case("dern") {
            bail!("secret reference must use the `dern://` scheme");
        }
        if !parsed.username().is_empty() || parsed.password().is_some() {
            bail!("secret reference must not contain userinfo (`@`)");
        }
        if parsed.port().is_some() {
            bail!("secret reference must not contain a port number");
        }

        let raw_host = parsed
            .host_str()
            .filter(|h| !h.is_empty())
            .context("secret reference is missing `<vault>`")?;
        let vault = percent_decode_strict(raw_host, "vault")?;

        if vault.eq_ignore_ascii_case("join") && parsed.path().starts_with("/at:space/") {
            bail!("`dern://join/...` is an invite link, not a secret reference");
        }

        let (section, attribute) = extract_section_and_attribute(&parsed)?;

        let segments: Vec<&str> = parsed.path_segments().map_or_default(Iterator::collect);
        if segments.is_empty() {
            bail!("secret reference is missing `/<item>/<field>`");
        }
        if segments.iter().any(|s| s.is_empty()) {
            bail!("secret reference contains an empty path segment");
        }

        let (item, path_section, field) = match segments.len() {
            1 => {
                let item = percent_decode_strict(segments[0], "item")?;
                if attribute.is_none() {
                    bail!(
                        "secret reference `dern://{}/{}` is missing `/<field>`",
                        sanitize_terminal(&vault),
                        sanitize_terminal(&item)
                    );
                }
                (item, None, None)
            }
            2 => {
                let item = percent_decode_strict(segments[0], "item")?;
                let field = percent_decode_strict(segments[1], "field")?;
                (item, None, Some(field))
            }
            3 => {
                if section.is_some() {
                    bail!("secret reference specifies section both in path and `#fragment`");
                }
                let item = percent_decode_strict(segments[0], "item")?;
                let sec = percent_decode_strict(segments[1], "section")?;
                let field = percent_decode_strict(segments[2], "field")?;
                (item, Some(sec), Some(field))
            }
            _ => bail!("secret reference has too many path segments"),
        };

        Ok(Self {
            vault,
            item,
            field,
            section: section.or(path_section),
            attribute,
        })
    }

    /// Formats the canonical `dern://` coordinate (never containing any secret).
    #[must_use]
    pub fn canonical_uri(&self) -> String {
        let mut s = format!(
            "dern://{}/{}",
            percent_encode_component(&self.vault),
            percent_encode_component(&self.item)
        );
        if let Some(field) = &self.field {
            s.push('/');
            s.push_str(&percent_encode_component(field));
        }
        if let Some(sec) = &self.section {
            s.push('#');
            s.push_str(&percent_encode_component(sec));
        }
        if let Some(attr) = self.attribute {
            s.push_str("?attribute=");
            s.push_str(attr.as_str());
        }
        s
    }
}

fn extract_section_and_attribute(
    parsed: &Url,
) -> Result<(Option<String>, Option<SecretAttribute>)> {
    // Support both RFC 3986 `?attribute=...#section` and `#section?attribute=...`.
    let (raw_query, raw_fragment) = match (parsed.query(), parsed.fragment()) {
        (Some(q), Some(f)) => (Some(q), Some(f)),
        (Some(q), None) => (Some(q), None),
        (None, Some(f)) => {
            if let Some((sec_part, q_part)) = f.split_once('?') {
                (Some(q_part), Some(sec_part))
            } else {
                (None, Some(f))
            }
        }
        (None, None) => (None, None),
    };
    let section = match raw_fragment {
        Some("") => bail!("secret reference has an empty `#section` fragment"),
        Some(f) => Some(percent_decode_strict(f, "section")?),
        None => None,
    };
    let attribute = match raw_query {
        Some("") => bail!("secret reference has an empty `?` query"),
        Some(q) => parse_query_attribute(q)?,
        None => None,
    };
    Ok((section, attribute))
}

fn parse_query_attribute(query: &str) -> Result<Option<SecretAttribute>> {
    let mut attr: Option<SecretAttribute> = None;
    for pair in query.split('&') {
        if pair.is_empty() {
            bail!("secret reference contains an empty query parameter");
        }
        let (raw_k, raw_v) = pair.split_once('=').with_context(|| {
            format!(
                "query parameter {:?} is missing `=`",
                sanitize_terminal(pair)
            )
        })?;
        let key = percent_decode_strict(raw_k, "query parameter")?;
        if !key.eq_ignore_ascii_case("attribute") {
            bail!(
                "unsupported query parameter {:?}; only `attribute` is allowed",
                sanitize_terminal(&key)
            );
        }
        if attr.is_some() {
            bail!("duplicate `attribute` query parameter in secret reference");
        }
        let val = percent_decode_strict(raw_v, "attribute")?;
        attr = Some(SecretAttribute::parse(&val)?);
    }
    Ok(attr)
}

/// Strictly decodes RFC 3986 percent-encoding, rejecting invalid `%` sequences
/// and control/NUL characters after decoding.
pub(crate) fn percent_decode_strict(input: &str, what: &str) -> Result<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                bail!("malformed percent-encoding in {what}");
            }
            let hi = hex_val(bytes[i + 1])
                .ok_or_else(|| anyhow::anyhow!("invalid hex escape in {what}"))?;
            let lo = hex_val(bytes[i + 2])
                .ok_or_else(|| anyhow::anyhow!("invalid hex escape in {what}"))?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    let decoded = String::from_utf8(out)
        .map_err(|_| anyhow::anyhow!("{what} is not valid UTF-8 after percent-decoding"))?;
    if decoded.is_empty() {
        bail!("{what} cannot be empty");
    }
    if decoded.chars().any(|c| c == '\0' || c.is_control()) {
        bail!("{what} contains forbidden control characters");
    }
    Ok(decoded)
}

const fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn percent_encode_component(s: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// Typed error distinguishing missing targets from ambiguity or malformed refs.
#[derive(Debug)]
pub enum ResolveError {
    /// Vault, item, section, or field could not be found.
    NotFound(String),
    /// Multiple vaults, items, sections, or fields matched ambiguously.
    Ambiguous(String),
    /// Any other error (authorization, protocol, travel mode, TOTP malformed, etc.).
    Other(anyhow::Error),
}

impl ResolveError {
    /// Returns `true` when the failure is a missing target (`--allow-empty` may blank it).
    #[must_use]
    pub const fn is_unresolved(&self) -> bool {
        matches!(self, Self::NotFound(_))
    }

    /// Converts into `anyhow::Error`.
    #[must_use]
    pub fn into_anyhow(self) -> anyhow::Error {
        match self {
            Self::NotFound(msg) | Self::Ambiguous(msg) => anyhow::Error::msg(msg),
            Self::Other(err) => err,
        }
    }
}

impl std::fmt::Display for ResolveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound(m) | Self::Ambiguous(m) => f.write_str(m),
            Self::Other(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for ResolveError {}

impl From<anyhow::Error> for ResolveError {
    fn from(value: anyhow::Error) -> Self {
        Self::Other(value)
    }
}

/// Extracted fields and evaluated value for resolving a single item.
pub struct ItemSnapshot<'a> {
    /// Vault reference where this item lives.
    pub vault_label: &'a str,
    /// Display name of the item.
    pub name: &'a str,
    /// Stored fields.
    pub fields: &'a BTreeMap<String, String>,
    /// Evaluated fields (including CUE-derived fields).
    pub evaluated: &'a serde_json::Value,
    /// Free-text notes.
    pub notes: Option<&'a str>,
    /// Custom sections.
    pub sections: &'a [dern_core::item::CustomSection],
}

/// Resolves a `SecretRef`'s field/section/attribute from an [`ItemSnapshot`].
pub fn resolve_item_field(
    item: &ItemSnapshot<'_>,
    r: &SecretRef,
    now_secs: u64,
) -> std::result::Result<Zeroizing<String>, ResolveError> {
    if let Some(attr) = r.attribute {
        return resolve_attribute(item, r, attr, now_secs);
    }

    let field_name = r.field.as_deref().ok_or_else(|| {
        ResolveError::NotFound(format!(
            "missing field name for item {:?}",
            sanitize_terminal(item.name)
        ))
    })?;

    if let Some(sec_title) = r.section.as_deref() {
        let sec = find_unique_section(item.sections, sec_title)?;
        return find_unique_section_field(sec.title.as_str(), &sec.fields, field_name)
            .map(|f| Zeroizing::new(f.value.clone()));
    }

    // 1. Check top-level stored fields and CUE-evaluated fields (including derived fields).
    if let Some(val) = lookup_top_level_field(item, field_name)? {
        return Ok(val);
    }

    // 2. Check item notes if explicitly asked for `notes`.
    if field_name.eq_ignore_ascii_case("notes")
        && let Some(notes) = item.notes
    {
        return Ok(Zeroizing::new(notes.to_owned()));
    }

    // 3. Fall back to custom sections if unique across all non-passkey sections.
    let mut matches: Vec<(&str, &CustomField)> = Vec::new();
    for sec in item.sections {
        for cf in sec.fields.iter().filter(|f| f.label == field_name) {
            matches.push((sec.title.as_str(), cf));
        }
    }
    if matches.is_empty() {
        for sec in item.sections {
            for cf in &sec.fields {
                if cf.label.eq_ignore_ascii_case(field_name) {
                    matches.push((sec.title.as_str(), cf));
                }
            }
        }
    }
    match matches.len() {
        0 => Err(ResolveError::NotFound(format!(
            "item {:?} in {} has no field {:?}",
            sanitize_terminal(item.name),
            sanitize_terminal(item.vault_label),
            sanitize_terminal(field_name)
        ))),
        1 => Ok(Zeroizing::new(matches[0].1.value.clone())),
        _ => {
            let secs: Vec<String> = matches
                .iter()
                .map(|(title, _)| format!("#{}", sanitize_terminal(title)))
                .collect();
            Err(ResolveError::Ambiguous(format!(
                "field {:?} in item {:?} appears more than once (in {}); specify `#<section>`",
                sanitize_terminal(field_name),
                sanitize_terminal(item.name),
                secs.join(", ")
            )))
        }
    }
}

fn lookup_top_level_field(
    item: &ItemSnapshot<'_>,
    field_name: &str,
) -> std::result::Result<Option<Zeroizing<String>>, ResolveError> {
    if let Some(v) = item.fields.get(field_name) {
        return Ok(Some(Zeroizing::new(v.clone())));
    }
    if let Some(obj) = item.evaluated.as_object()
        && let Some(v) = obj.get(field_name)
        && let Some(s) = json_value_to_string_opt(v)
    {
        return Ok(Some(Zeroizing::new(s)));
    }

    // Case-insensitive match across top-level fields + evaluated derived fields.
    let mut candidates: BTreeMap<&str, Zeroizing<String>> = BTreeMap::new();
    for (k, v) in item.fields {
        if k.eq_ignore_ascii_case(field_name) {
            candidates.insert(k.as_str(), Zeroizing::new(v.clone()));
        }
    }
    if let Some(obj) = item.evaluated.as_object() {
        for (k, v) in obj {
            if k.eq_ignore_ascii_case(field_name)
                && !candidates.contains_key(k.as_str())
                && let Some(s) = json_value_to_string_opt(v)
            {
                candidates.insert(k.as_str(), Zeroizing::new(s));
            }
        }
    }

    match candidates.len() {
        0 => Ok(None),
        1 => Ok(candidates.into_values().next()),
        _ => {
            let keys: Vec<String> = candidates.keys().map(|k| sanitize_terminal(k)).collect();
            Err(ResolveError::Ambiguous(format!(
                "field {:?} in item {:?} is ambiguous ({})",
                sanitize_terminal(field_name),
                sanitize_terminal(item.name),
                keys.join(", ")
            )))
        }
    }
}

fn find_unique_section<'a>(
    sections: &'a [dern_core::item::CustomSection],
    title: &str,
) -> std::result::Result<&'a dern_core::item::CustomSection, ResolveError> {
    let exact: Vec<&dern_core::item::CustomSection> =
        sections.iter().filter(|s| s.title == title).collect();
    if exact.len() == 1 {
        return Ok(exact[0]);
    }
    if exact.len() > 1 {
        return Err(ResolveError::Ambiguous(format!(
            "multiple sections named {:?}",
            sanitize_terminal(title)
        )));
    }
    let ci: Vec<&dern_core::item::CustomSection> = sections
        .iter()
        .filter(|s| s.title.eq_ignore_ascii_case(title))
        .collect();
    match ci.len() {
        0 => Err(ResolveError::NotFound(format!(
            "section {:?} not found",
            sanitize_terminal(title)
        ))),
        1 => Ok(ci[0]),
        _ => Err(ResolveError::Ambiguous(format!(
            "multiple sections match {:?}",
            sanitize_terminal(title)
        ))),
    }
}

fn find_unique_section_field<'a>(
    section_title: &str,
    fields: &'a [CustomField],
    label: &str,
) -> std::result::Result<&'a CustomField, ResolveError> {
    let exact: Vec<&CustomField> = fields.iter().filter(|f| f.label == label).collect();
    if exact.len() == 1 {
        return Ok(exact[0]);
    }
    if exact.len() > 1 {
        return Err(ResolveError::Ambiguous(format!(
            "multiple fields named {:?} in section {:?}",
            sanitize_terminal(label),
            sanitize_terminal(section_title)
        )));
    }
    let ci: Vec<&CustomField> = fields
        .iter()
        .filter(|f| f.label.eq_ignore_ascii_case(label))
        .collect();
    match ci.len() {
        0 => Err(ResolveError::NotFound(format!(
            "field {:?} not found in section {:?}",
            sanitize_terminal(label),
            sanitize_terminal(section_title)
        ))),
        1 => Ok(ci[0]),
        _ => Err(ResolveError::Ambiguous(format!(
            "multiple fields match {:?} in section {:?}",
            sanitize_terminal(label),
            sanitize_terminal(section_title)
        ))),
    }
}

fn resolve_attribute(
    item: &ItemSnapshot<'_>,
    r: &SecretRef,
    attr: SecretAttribute,
    now_secs: u64,
) -> std::result::Result<Zeroizing<String>, ResolveError> {
    match attr {
        SecretAttribute::Totp => {
            let secret = extract_totp_secret_for_ref(item, r)?;
            let mut res = totp_at(&secret, now_secs).map_err(|e| {
                ResolveError::Other(anyhow::anyhow!(
                    "computing TOTP for {:?}: {e}",
                    sanitize_terminal(item.name)
                ))
            })?;
            Ok(Zeroizing::new(std::mem::take(&mut res.code)))
        }
        SecretAttribute::Password => {
            if let Some(sec_title) = r.section.as_deref() {
                let sec = find_unique_section(item.sections, sec_title)?;
                let target = r
                    .field
                    .as_deref()
                    .filter(|f| !f.is_empty())
                    .unwrap_or("password");
                return find_unique_section_field(&sec.title, &sec.fields, target)
                    .map(|f| Zeroizing::new(f.value.clone()));
            }
            if let Some(field) = r
                .field
                .as_deref()
                .filter(|f| !f.is_empty() && !f.eq_ignore_ascii_case("password"))
                && let Some(val) = lookup_top_level_field(item, field)?
            {
                return Ok(val);
            }
            lookup_top_level_field(item, "password")?.ok_or_else(|| {
                ResolveError::NotFound(format!(
                    "item {:?} has no password field",
                    sanitize_terminal(item.name)
                ))
            })
        }
        SecretAttribute::Username => {
            if let Some(sec_title) = r.section.as_deref() {
                let sec = find_unique_section(item.sections, sec_title)?;
                let target = r
                    .field
                    .as_deref()
                    .filter(|f| !f.is_empty())
                    .unwrap_or("username");
                return find_unique_section_field(&sec.title, &sec.fields, target)
                    .map(|f| Zeroizing::new(f.value.clone()));
            }
            for candidate in ["username", "userName", "user"] {
                if let Some(v) = lookup_top_level_field(item, candidate)? {
                    return Ok(v);
                }
            }
            Err(ResolveError::NotFound(format!(
                "item {:?} has no username field",
                sanitize_terminal(item.name)
            )))
        }
        SecretAttribute::Notes => {
            item.notes
                .map(|n| Zeroizing::new(n.to_owned()))
                .ok_or_else(|| {
                    ResolveError::NotFound(format!(
                        "item {:?} has no notes",
                        sanitize_terminal(item.name)
                    ))
                })
        }
    }
}

fn is_generic_totp_placeholder(field: &str) -> bool {
    matches!(
        field.trim().to_ascii_lowercase().as_str(),
        "totp" | "otp" | "one-time password" | "one_time_password" | "2fa" | "_"
    )
}

fn extract_totp_secret_for_ref(
    item: &ItemSnapshot<'_>,
    r: &SecretRef,
) -> std::result::Result<Zeroizing<String>, ResolveError> {
    let raw = extract_raw_totp_secret_for_ref(item, r)?;
    let validated = validate_totp_secret(&raw).map_err(|e| {
        ResolveError::Other(anyhow::anyhow!(
            "invalid TOTP secret for {:?}: {e}",
            sanitize_terminal(item.name)
        ))
    })?;
    Ok(Zeroizing::new(validated))
}

fn extract_raw_totp_secret_for_ref(
    item: &ItemSnapshot<'_>,
    r: &SecretRef,
) -> std::result::Result<Zeroizing<String>, ResolveError> {
    if let Some(sec_title) = r.section.as_deref() {
        let sec = find_unique_section(item.sections, sec_title)?;
        if let Some(field) = r
            .field
            .as_deref()
            .filter(|f| !f.is_empty() && !is_generic_totp_placeholder(f))
        {
            return find_unique_section_field(&sec.title, &sec.fields, field)
                .map(|f| Zeroizing::new(f.value.clone()));
        }
        let totps: Vec<&CustomField> = sec
            .fields
            .iter()
            .filter(|f| f.kind == CustomFieldKind::Totp && !f.value.trim().is_empty())
            .collect();
        return match totps.len() {
            0 => Err(ResolveError::NotFound(format!(
                "section {:?} on item {:?} has no TOTP field",
                sanitize_terminal(&sec.title),
                sanitize_terminal(item.name)
            ))),
            1 => Ok(Zeroizing::new(totps[0].value.clone())),
            _ => Err(ResolveError::Ambiguous(format!(
                "section {:?} on item {:?} has multiple TOTP fields; specify the field name",
                sanitize_terminal(&sec.title),
                sanitize_terminal(item.name)
            ))),
        };
    }

    if let Some(field) = r
        .field
        .as_deref()
        .filter(|f| !f.is_empty() && !is_generic_totp_placeholder(f))
    {
        if let Some(v) = lookup_top_level_field(item, field)? {
            return Ok(v);
        }
        let mut sec_matches = Vec::new();
        for sec in item.sections {
            sec_matches.extend(
                sec.fields
                    .iter()
                    .filter(|f| f.label.eq_ignore_ascii_case(field) && !f.value.trim().is_empty()),
            );
        }
        return match sec_matches.len() {
            0 => Err(ResolveError::NotFound(format!(
                "item {:?} has no TOTP field {:?}",
                sanitize_terminal(item.name),
                sanitize_terminal(field)
            ))),
            1 => Ok(Zeroizing::new(sec_matches[0].value.clone())),
            _ => Err(ResolveError::Ambiguous(format!(
                "TOTP field {:?} on item {:?} appears more than once; specify `#<section>`",
                sanitize_terminal(field),
                sanitize_terminal(item.name)
            ))),
        };
    }

    // Collect all TOTP secrets across `fields["totp"]` and custom sections.
    let mut found: Vec<(String, Zeroizing<String>)> = Vec::new();
    if let Some(top) = item.fields.get("totp").filter(|s| !s.trim().is_empty()) {
        found.push(("totp".to_owned(), Zeroizing::new(top.clone())));
    }
    for sec in item.sections {
        for cf in &sec.fields {
            if cf.kind == CustomFieldKind::Totp && !cf.value.trim().is_empty() {
                found.push((
                    format!("{}#{}", cf.label, sec.title),
                    Zeroizing::new(cf.value.clone()),
                ));
            }
        }
    }
    match found.len() {
        0 => Err(ResolveError::NotFound(format!(
            "item {:?} has no TOTP secret",
            sanitize_terminal(item.name)
        ))),
        1 => Ok(found.remove(0).1),
        _ => {
            // If all candidates hold the exact same secret, treat as unambiguous.
            let first = &found[0].1;
            if found.iter().all(|(_, v)| v.as_str() == first.as_str()) {
                return Ok(first.clone());
            }
            let locations: Vec<String> = found
                .iter()
                .map(|(loc, _)| sanitize_terminal(loc))
                .collect();
            Err(ResolveError::Ambiguous(format!(
                "item {:?} has multiple TOTP secrets ({}); specify `#<section>`",
                sanitize_terminal(item.name),
                locations.join(", ")
            )))
        }
    }
}

/// Extracts the single TOTP secret from an [`ItemPlaintext`], returning an explicit
/// error on missing or ambiguous TOTP secrets.
pub fn extract_item_totp_secret(
    pt: &ItemPlaintext,
    section: Option<&str>,
    field: Option<&str>,
) -> std::result::Result<Zeroizing<String>, ResolveError> {
    let empty_eval = serde_json::Value::Null;
    let snap = ItemSnapshot {
        vault_label: "",
        name: &pt.name,
        fields: &pt.fields,
        evaluated: &empty_eval,
        notes: pt.notes.as_deref(),
        sections: &pt.sections,
    };
    let dummy_ref = SecretRef {
        vault: String::new(),
        item: pt.name.clone(),
        field: field.map(str::to_owned),
        section: section.map(str::to_owned),
        attribute: Some(SecretAttribute::Totp),
    };
    extract_totp_secret_for_ref(&snap, &dummy_ref)
}

/// Caching secret resolver over an [`Engine`], avoiding repeated network syncs
/// during `dern inject` and `dern run`.
pub struct EngineSecretResolver<'a, N: Network, T: TrustStore, C: Clock> {
    engine: &'a Engine<N, T, C>,
    vault_list: Option<Vec<VaultRef>>,
    views: BTreeMap<VaultRef, VaultView>,
}

impl<'a, N: Network, T: TrustStore, C: Clock> EngineSecretResolver<'a, N, T, C> {
    /// Creates a new caching resolver backed by `engine`.
    #[must_use]
    pub fn new(engine: &'a Engine<N, T, C>) -> Self {
        Self {
            engine,
            vault_list: None,
            views: BTreeMap::new(),
        }
    }

    async fn load_view(
        &mut self,
        vault: &VaultRef,
    ) -> std::result::Result<&VaultView, ResolveError> {
        if !self.views.contains_key(vault) {
            let view = self
                .engine
                .open_vault(vault)
                .await
                .map_err(|e| ResolveError::Other(e.into()))?;
            self.views.insert(vault.clone(), view);
        }
        Ok(&self.views[vault])
    }

    /// Resolves a vault name or `at:space/...` reference, returning explicit
    /// `NotFound` or `Ambiguous` errors.
    pub async fn resolve_vault_ref(
        &mut self,
        vault_arg: &str,
    ) -> std::result::Result<VaultRef, ResolveError> {
        if vault_arg.starts_with("at:space/") {
            let vref = VaultRef::parse(vault_arg).map_err(|e| ResolveError::Other(e.into()))?;
            return Ok(vref);
        }
        if self.vault_list.is_none() {
            let list = self
                .engine
                .list_vaults()
                .await
                .map_err(|e| ResolveError::Other(e.into()))?;
            self.vault_list = Some(list);
        }
        let all = self.vault_list.clone().unwrap_or_default();
        let mut exact_matches = Vec::new();
        let mut ci_matches = Vec::new();
        let mut unopened = UnopenedVaults::default();
        for vref in all {
            if !self.views.contains_key(&vref) {
                match self.engine.open_vault(&vref).await {
                    Ok(view) => {
                        self.views.insert(vref.clone(), view);
                    }
                    Err(e) => {
                        // A vault that fails verification is an error, not
                        // an absent vault: passing over it could hand its
                        // name to another vault, or let `--allow-empty`
                        // blank a tampered secret.
                        self.engine
                            .note_unopened_vault(&mut unopened, &vref, e, |view| {
                                view.name.eq_ignore_ascii_case(vault_arg)
                            })
                            .await
                            .map_err(|e| ResolveError::Other(e.into()))?;
                        continue;
                    }
                }
            }
            let name = &self.views[&vref].name;
            if name == vault_arg {
                exact_matches.push(vref.clone());
            }
            if name.eq_ignore_ascii_case(vault_arg) {
                ci_matches.push(vref);
            }
        }
        let matches = if exact_matches.is_empty() {
            ci_matches
        } else {
            exact_matches
        };
        check_unopened_vaults(
            unopened,
            &self.engine.identity().did,
            &matches.iter().collect::<Vec<_>>(),
        )
        .map_err(ResolveError::Other)?;
        match matches.len() {
            0 => Err(ResolveError::NotFound(format!(
                "no vault named {:?}",
                sanitize_terminal(vault_arg)
            ))),
            1 => Ok(matches.into_iter().next().expect("len == 1")),
            _ => {
                let refs: Vec<String> = matches
                    .iter()
                    .map(|v| sanitize_terminal(v.as_str()))
                    .collect();
                Err(ResolveError::Ambiguous(format!(
                    "several vaults match {:?}; pass one of: {}",
                    sanitize_terminal(vault_arg),
                    refs.join(", ")
                )))
            }
        }
    }

    /// Resolves a parsed [`SecretRef`] against `self.engine` at `now_secs`.
    pub async fn resolve_ref(
        &mut self,
        r: &SecretRef,
        now_secs: u64,
    ) -> std::result::Result<Zeroizing<String>, ResolveError> {
        let vref = self.resolve_vault_ref(&r.vault).await?;
        let item_name = {
            let view = self.load_view(&vref).await?;
            find_unique_active_item_name(view, &r.item)?
        };
        let resolved = self
            .engine
            .read_item(&vref, &item_name)
            .await
            .map_err(|e| match e {
                dern_core::Error::NotFound(m) => ResolveError::NotFound(m),
                other => ResolveError::Other(other.into()),
            })?;
        let snap = ItemSnapshot {
            vault_label: resolved.vault.as_str(),
            name: &resolved.plaintext.name,
            fields: &resolved.plaintext.fields,
            evaluated: &resolved.value,
            notes: resolved.plaintext.notes.as_deref(),
            sections: &resolved.plaintext.sections,
        };
        resolve_item_field(&snap, r, now_secs)
    }
}

fn is_hidden_internal(kind: &ItemType) -> bool {
    matches!(
        kind.as_str(),
        ItemType::CONFIG | ItemType::CONTACTS | ItemType::INDEX | ItemType::INVITE
    )
}

fn find_unique_active_item_name(
    view: &VaultView,
    item_arg: &str,
) -> std::result::Result<String, ResolveError> {
    if let Some(by_id) = view
        .latest
        .get(item_arg)
        .filter(|i| i.plaintext.is_active() && !is_hidden_internal(&i.plaintext.kind))
    {
        return Ok(by_id.plaintext.name.clone());
    }

    let exact: Vec<&ViewItem> = view
        .latest
        .values()
        .filter(|i| {
            i.plaintext.is_active()
                && !is_hidden_internal(&i.plaintext.kind)
                && i.plaintext.name == item_arg
        })
        .collect();
    if exact.len() == 1 {
        return Ok(exact[0].plaintext.name.clone());
    }
    if exact.len() > 1 {
        let ids: Vec<String> = exact
            .iter()
            .map(|i| sanitize_terminal(&i.record.item_id))
            .collect();
        return Err(ResolveError::Ambiguous(format!(
            "multiple active items named {:?} in vault {:?} (ids: {}); pass the item ID",
            sanitize_terminal(item_arg),
            sanitize_terminal(&view.name),
            ids.join(", ")
        )));
    }

    let ci: Vec<&ViewItem> = view
        .latest
        .values()
        .filter(|i| {
            i.plaintext.is_active()
                && !is_hidden_internal(&i.plaintext.kind)
                && i.plaintext.name.eq_ignore_ascii_case(item_arg)
        })
        .collect();
    match ci.len() {
        0 => Err(ResolveError::NotFound(format!(
            "item {:?} not found in vault {:?}",
            sanitize_terminal(item_arg),
            sanitize_terminal(&view.name)
        ))),
        1 => Ok(ci[0].plaintext.name.clone()),
        _ => {
            let names: Vec<String> = ci
                .iter()
                .map(|i| {
                    format!(
                        "{} ({})",
                        sanitize_terminal(&i.plaintext.name),
                        sanitize_terminal(&i.record.item_id)
                    )
                })
                .collect();
            Err(ResolveError::Ambiguous(format!(
                "multiple items match {:?} in vault {:?}: {}",
                sanitize_terminal(item_arg),
                sanitize_terminal(&view.name),
                names.join(", ")
            )))
        }
    }
}

/// Resolves a `SecretRef` using an unlocked `dern-agent` IPC session, falling back
/// to `ctx.engine()` when no agent daemon is running.
pub async fn resolve_with_ctx(
    ctx: &Ctx,
    r: &SecretRef,
) -> std::result::Result<Zeroizing<String>, ResolveError> {
    let now_secs = SystemClock.now();
    if let Some(mut client) = ctx.agent_session().await.map_err(ResolveError::Other)? {
        return resolve_with_agent(&mut client, r, now_secs).await;
    }
    let (engine, _) = ctx.engine().await.map_err(ResolveError::Other)?;
    let mut resolver = EngineSecretResolver::new(&engine);
    resolver.resolve_ref(r, now_secs).await
}

/// Resolves a `SecretRef` through an unlocked [`AgentClient`].
pub async fn resolve_with_agent(
    client: &mut AgentClient,
    r: &SecretRef,
    now_secs: u64,
) -> std::result::Result<Zeroizing<String>, ResolveError> {
    let vault_ref = resolve_agent_vault(client, &r.vault).await?;
    let detail = get_agent_item_strict(client, &vault_ref, &r.item).await?;
    let snap = ItemSnapshot {
        vault_label: &detail.vault,
        name: &detail.name,
        fields: &detail.fields,
        evaluated: &detail.evaluated,
        notes: detail.notes.as_deref(),
        sections: &detail.sections,
    };
    resolve_item_field(&snap, r, now_secs)
}

async fn resolve_agent_vault(
    client: &mut AgentClient,
    vault_arg: &str,
) -> std::result::Result<String, ResolveError> {
    if vault_arg.starts_with("at:space/") {
        VaultRef::parse(vault_arg).map_err(|e| ResolveError::Other(e.into()))?;
        return Ok(vault_arg.to_owned());
    }
    // The agent resolves the name itself, so that a vault it cannot open is
    // an error rather than a vault left out of a listing.
    match client.resolve_vault(vault_arg).await {
        Ok(summary) => Ok(summary.vault),
        Err(e) if matches!(e.code(), dern_agent::AgentErrorCode::NotFound) => Err(
            ResolveError::NotFound(format!("no vault named {:?}", sanitize_terminal(vault_arg))),
        ),
        Err(e) => Err(ResolveError::Other(e.into())),
    }
}

async fn get_agent_item_strict(
    client: &mut AgentClient,
    vault_ref: &str,
    item_arg: &str,
) -> std::result::Result<ItemDetail, ResolveError> {
    match client.get_item(vault_ref, item_arg).await {
        Ok(detail) => {
            // Check whether multiple items in this vault match by name/case.
            if let Ok(hits) = client
                .search_items(Some(vault_ref.to_owned()), item_arg, false, false)
                .await
            {
                let id_hits: BTreeSet<&str> = hits
                    .iter()
                    .filter(|h| h.item_id == item_arg)
                    .map(|h| h.item_id.as_str())
                    .collect();
                if id_hits.is_empty() {
                    let exact_names: Vec<&str> = hits
                        .iter()
                        .filter(|h| h.name == item_arg)
                        .map(|h| h.item_id.as_str())
                        .collect();
                    if exact_names.len() > 1 {
                        return Err(ResolveError::Ambiguous(format!(
                            "multiple active items named {:?}; pass the item ID",
                            sanitize_terminal(item_arg)
                        )));
                    }
                }
            }
            Ok(detail)
        }
        Err(e) if matches!(e.code(), dern_agent::AgentErrorCode::NotFound) => {
            let hits = client
                .search_items(Some(vault_ref.to_owned()), item_arg, false, false)
                .await
                .map_err(|err| ResolveError::Other(err.into()))?;
            let ci: Vec<_> = hits
                .into_iter()
                .filter(|h| h.name.eq_ignore_ascii_case(item_arg))
                .collect();
            match ci.len() {
                0 => Err(ResolveError::NotFound(format!(
                    "item {:?} not found in vault {}",
                    sanitize_terminal(item_arg),
                    sanitize_terminal(vault_ref)
                ))),
                1 => client
                    .get_item(vault_ref, &ci[0].item_id)
                    .await
                    .map_err(|err| ResolveError::Other(err.into())),
                _ => Err(ResolveError::Ambiguous(format!(
                    "multiple items match {:?}",
                    sanitize_terminal(item_arg)
                ))),
            }
        }
        Err(e) => Err(ResolveError::Other(e.into())),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use dern_core::engine::{Engine, ItemInput, PERSONAL_SKEY, RichItemInput};
    use dern_core::item::{CustomField, CustomFieldKind, CustomSection, ItemPlaintext, ItemType};
    use dern_core::nsid;
    use dern_core::ports::memory::{MemoryClient, MemoryNetwork, MemoryTrust};
    use dern_core::ports::{SpacePolicy, SystemClock};
    use dern_core::vault::VaultRef;
    use proptest::prelude::*;

    use super::{EngineSecretResolver, ResolveError, SecretAttribute, SecretRef};

    #[test]
    fn parses_valid_secret_refs_and_percent_decodes() {
        let r1 = SecretRef::parse("dern://Personal/GitHub/password").unwrap();
        assert_eq!(r1.vault, "Personal");
        assert_eq!(r1.item, "GitHub");
        assert_eq!(r1.field.as_deref(), Some("password"));
        assert_eq!(r1.section, None);
        assert_eq!(r1.attribute, None);

        let r2 = SecretRef::parse(
            "dern://Work%20Vault/AWS%2FProd/secret%20key#API%20Tokens?attribute=password",
        )
        .unwrap();
        assert_eq!(r2.vault, "Work Vault");
        assert_eq!(r2.item, "AWS/Prod");
        assert_eq!(r2.field.as_deref(), Some("secret key"));
        assert_eq!(r2.section.as_deref(), Some("API Tokens"));
        assert_eq!(r2.attribute, Some(SecretAttribute::Password));

        let r3 =
            SecretRef::parse("dern://Personal/GitHub/2FA?attribute=otp#Recovery%20Codes").unwrap();
        assert_eq!(r3.section.as_deref(), Some("Recovery Codes"));
        assert_eq!(r3.attribute, Some(SecretAttribute::Totp));

        let r4 = SecretRef::parse("dern://Personal/GitHub?attribute=totp").unwrap();
        assert_eq!(r4.field, None);
        assert_eq!(r4.attribute, Some(SecretAttribute::Totp));

        let r5 = SecretRef::parse("dern://Personal/GitHub/Recovery/backupCode").unwrap();
        assert_eq!(r5.section.as_deref(), Some("Recovery"));
        assert_eq!(r5.field.as_deref(), Some("backupCode"));

        let r6 = SecretRef::parse(
            "dern://at%3Aspace%2Fdid%3Aplc%3Aalice%2Facademy.rawkode.dern.vault%2Fpersonal/GitHub/notes?attribute=notes",
        )
        .unwrap();
        assert_eq!(
            r6.vault,
            "at:space/did:plc:alice/academy.rawkode.dern.vault/personal"
        );
        assert_eq!(r6.attribute, Some(SecretAttribute::Notes));
    }

    #[test]
    fn rejects_malformed_secret_refs_strictly() {
        for bad in [
            "",
            "http://Personal/GitHub/password",
            "dern://",
            "dern://Personal",
            "dern://Personal/",
            "dern://Personal/GitHub",
            "dern://Personal/GitHub/",
            "dern:///GitHub/password",
            "dern://Personal//password",
            "dern://Personal/GitHub/a/b/c",
            "dern://user@Personal/GitHub/password",
            "dern://Personal:8080/GitHub/password",
            "dern://Personal/GitHub/password#",
            "dern://Personal/GitHub/password?",
            "dern://Personal/GitHub/password?foo=bar",
            "dern://Personal/GitHub/password?attribute=unknown",
            "dern://Personal/GitHub/password?attribute=totp&attribute=otp",
            "dern://Personal/GitHub/Sec/field#OtherSec",
            "dern://Personal/GitHub/bad%ZZescape",
            "dern://Personal/GitHub/bad%2",
            "dern://Personal/GitHub/nul%00byte",
            "dern://Personal/GitHub/ctrl\x1b",
            "dern://join/at:space/did:plc:alice/academy.rawkode.dern.vault/team#00",
        ] {
            assert!(SecretRef::parse(bad).is_err(), "{bad:?} must fail");
        }
    }

    proptest! {
        #[test]
        fn parser_never_panics_on_arbitrary_input(s in ".*") {
            let _ = SecretRef::parse(&s);
        }
    }

    async fn seed_github_resolver_engine() -> Engine<MemoryClient, MemoryTrust, SystemClock> {
        let net = MemoryNetwork::new();
        let (engine, _) = Engine::test_account(
            net.client("did:plc:alice", "alice.test"),
            MemoryTrust::default(),
            SystemClock,
            "cli",
        )
        .await
        .unwrap();
        let personal = VaultRef::parse(&format!(
            "at:space/did:plc:alice/{}/{}",
            nsid::VAULT_SPACE,
            PERSONAL_SKEY
        ))
        .unwrap();

        engine
            .put_rich_item(
                &personal,
                RichItemInput {
                    name: "GitHub".into(),
                    kind: ItemType::parse("#Login").unwrap(),
                    fields: BTreeMap::from([
                        ("username".into(), "alice".into()),
                        ("password".into(), "gh-secret-pw".into()),
                        ("totp".into(), "JBSWY3DPEHPK3PXP".into()),
                    ]),
                    notes: Some("Primary GitHub account".into()),
                    tags: vec!["dev".into()],
                    favorite: false,
                    archived: false,
                    urls: Vec::new(),
                    sections: vec![
                        CustomSection {
                            title: "Recovery".into(),
                            fields: vec![
                                CustomField {
                                    label: "token".into(),
                                    value: "rec-tok".into(),
                                    kind: CustomFieldKind::Concealed,
                                },
                                CustomField {
                                    label: "Backup 2FA".into(),
                                    value: "GEZDGNBVGY3TQOJQ".into(),
                                    kind: CustomFieldKind::Totp,
                                },
                            ],
                        },
                        CustomSection {
                            title: "Staging".into(),
                            fields: vec![CustomField {
                                label: "token".into(),
                                value: "stg-tok".into(),
                                kind: CustomFieldKind::Concealed,
                            }],
                        },
                    ],
                    attachments: Vec::new(),
                },
            )
            .await
            .unwrap();
        engine
    }

    #[tokio::test]
    async fn resolver_handles_fields_sections_totp_ambiguity_and_links() {
        let engine = seed_github_resolver_engine().await;
        let mut resolver = EngineSecretResolver::new(&engine);
        let now = 1_700_000_000u64;

        let pw = resolver
            .resolve_ref(
                &SecretRef::parse("dern://Personal/GitHub/password").unwrap(),
                now,
            )
            .await
            .unwrap();
        assert_eq!(pw.as_str(), "gh-secret-pw");

        let user = resolver
            .resolve_ref(
                &SecretRef::parse("dern://Personal/GitHub?attribute=username").unwrap(),
                now,
            )
            .await
            .unwrap();
        assert_eq!(user.as_str(), "alice");

        let user_ci_snap = super::ItemSnapshot {
            vault_label: "Personal",
            name: "EvalLogin",
            fields: &BTreeMap::from([("Username".into(), "bob".into())]),
            evaluated: &serde_json::json!({ "password": "pw", "user": "bob-eval" }),
            notes: None,
            sections: &[],
        };
        let eval_user = super::resolve_item_field(
            &user_ci_snap,
            &SecretRef::parse("dern://Personal/EvalLogin?attribute=username").unwrap(),
            now,
        )
        .unwrap();
        assert_eq!(eval_user.as_str(), "bob");

        let notes = resolver
            .resolve_ref(
                &SecretRef::parse("dern://Personal/GitHub/notes?attribute=notes").unwrap(),
                now,
            )
            .await
            .unwrap();
        assert_eq!(notes.as_str(), "Primary GitHub account");

        let sec_tok = resolver
            .resolve_ref(
                &SecretRef::parse("dern://Personal/GitHub/token#Staging").unwrap(),
                now,
            )
            .await
            .unwrap();
        assert_eq!(sec_tok.as_str(), "stg-tok");

        // Ambiguous custom section field without `#section` must fail cleanly.
        let amb = resolver
            .resolve_ref(
                &SecretRef::parse("dern://Personal/GitHub/token").unwrap(),
                now,
            )
            .await
            .unwrap_err();
        assert!(matches!(amb, ResolveError::Ambiguous(_)));

        // Ambiguous TOTP across `fields["totp"]` and section `Backup 2FA` fails without `#section`.
        let totp_amb = resolver
            .resolve_ref(
                &SecretRef::parse("dern://Personal/GitHub?attribute=totp").unwrap(),
                now,
            )
            .await
            .unwrap_err();
        assert!(matches!(totp_amb, ResolveError::Ambiguous(_)));

        // Specifying `#Recovery` disambiguates the TOTP computation.
        let totp_rec = resolver
            .resolve_ref(
                &SecretRef::parse("dern://Personal/GitHub/Backup%202FA#Recovery?attribute=otp")
                    .unwrap(),
                now,
            )
            .await
            .unwrap();
        assert_eq!(totp_rec.len(), 6);
        assert!(totp_rec.chars().all(|c| c.is_ascii_digit()));

        // Missing field returns NotFound without leaking secrets.
        let missing = resolver
            .resolve_ref(
                &SecretRef::parse("dern://Personal/GitHub/missingField").unwrap(),
                now,
            )
            .await
            .unwrap_err();
        assert!(matches!(missing, ResolveError::NotFound(_)));
        assert!(!missing.to_string().contains("gh-secret-pw"));
    }

    /// Items imported from other password managers can repeat a label in one
    /// section. Such a reference must fail, not take the first value.
    #[test]
    fn a_label_repeated_in_one_section_is_ambiguous() {
        let field = |value: &str| CustomField {
            label: "code".into(),
            value: value.into(),
            kind: CustomFieldKind::Totp,
        };
        let snapshot = super::ItemSnapshot {
            vault_label: "Personal",
            name: "Bank",
            fields: &BTreeMap::new(),
            evaluated: &serde_json::json!({}),
            notes: None,
            sections: &[CustomSection {
                title: "Codes".into(),
                fields: vec![field("JBSWY3DPEHPK3PXP"), field("GEZDGNBVGY3TQOJQ")],
            }],
        };
        for reference in [
            "dern://Personal/Bank/code",
            "dern://Personal/Bank/code#Codes",
            "dern://Personal/Bank/code?attribute=totp",
            "dern://Personal/Bank/code#Codes?attribute=totp",
        ] {
            let resolved = super::resolve_item_field(
                &snapshot,
                &SecretRef::parse(reference).unwrap(),
                1_700_000_000,
            );
            assert!(
                matches!(resolved, Err(ResolveError::Ambiguous(_))),
                "{reference}"
            );
        }
    }

    #[tokio::test]
    async fn resolver_disambiguates_duplicate_vaults_with_at_space_ref() {
        let net = MemoryNetwork::new();
        let (engine, _) = Engine::test_account(
            net.client("did:plc:alice", "alice.test"),
            MemoryTrust::default(),
            SystemClock,
            "cli",
        )
        .await
        .unwrap();
        let now = 1_700_000_000u64;

        let dup_a = engine
            .create_vault("Shared", SpacePolicy::Personal, None)
            .await
            .unwrap();
        let _dup_b = engine
            .create_vault("Shared", SpacePolicy::Personal, None)
            .await
            .unwrap();
        engine
            .put_item(
                &dup_a,
                ItemInput {
                    name: "Key".into(),
                    kind: ItemType::parse("#Secret").unwrap(),
                    fields: BTreeMap::from([("value".into(), "v1".into())]),
                    notes: None,
                },
            )
            .await
            .unwrap();
        let mut resolver = EngineSecretResolver::new(&engine);
        let vault_amb = resolver
            .resolve_ref(&SecretRef::parse("dern://Shared/Key/value").unwrap(), now)
            .await
            .unwrap_err();
        assert!(matches!(vault_amb, ResolveError::Ambiguous(_)));

        // Direct `at:space/...` reference disambiguates duplicate vault names.
        let direct_uri = format!(
            "dern://{}/Key/value",
            super::percent_encode_component(dup_a.as_str())
        );
        let direct_val = resolver
            .resolve_ref(&SecretRef::parse(&direct_uri).unwrap(), now)
            .await
            .unwrap();
        assert_eq!(direct_val.as_str(), "v1");
    }

    #[test]
    fn totp_secret_extraction_validates_and_computes_rfc6238_codes() {
        let mut pt = ItemPlaintext::new("CorpSso", ItemType::parse("#Login").unwrap());
        pt.fields.insert(
            "totp".into(),
            "  otpauth://totp/Corp:alice?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZA&digits=8&algorithm=SHA256  ".into(),
        );
        let validated = super::extract_item_totp_secret(&pt, None, None).unwrap();
        assert!(!validated.starts_with(' '));
        let snap = super::ItemSnapshot {
            vault_label: "Personal",
            name: &pt.name,
            fields: &pt.fields,
            evaluated: &serde_json::Value::Null,
            notes: None,
            sections: &pt.sections,
        };
        let code = super::resolve_item_field(
            &snap,
            &SecretRef::parse("dern://Personal/CorpSso?attribute=totp").unwrap(),
            59,
        )
        .unwrap();
        assert_eq!(code.as_str(), "46119246");

        pt.fields.insert("totp".into(), "not-valid-base32!".into());
        assert!(super::extract_item_totp_secret(&pt, None, None).is_err());
    }

    /// A vault whose host makes it fail to open is reported, not passed over
    /// for another vault of the same name or blanked as not found.
    #[tokio::test]
    async fn a_vault_that_fails_to_open_is_not_passed_over() {
        let net = MemoryNetwork::new();
        let (engine, _) = Engine::test_account(
            net.client("did:plc:alice", "alice.test"),
            MemoryTrust::default(),
            SystemClock,
            "cli",
        )
        .await
        .unwrap();
        let now = 1_700_000_000u64;
        let mut vaults = Vec::new();
        for name in ["Prod", "Prod", "Staging"] {
            let vault = engine
                .create_vault(name, SpacePolicy::Personal, None)
                .await
                .unwrap();
            engine
                .put_item(
                    &vault,
                    ItemInput {
                        name: "Key".into(),
                        kind: ItemType::parse("#Secret").unwrap(),
                        fields: BTreeMap::from([("value".into(), name.into())]),
                        notes: None,
                    },
                )
                .await
                .unwrap();
            engine.open_vault(&vault).await.unwrap();
            vaults.push(vault);
        }
        // Prod's host drops its membership log, so it no longer opens.
        net.tamper(&vaults[0], "did:plc:alice", |records| {
            records.retain(|(collection, _), _| collection != nsid::META);
        });

        let mut resolver = EngineSecretResolver::new(&engine);
        let error = resolver
            .resolve_ref(&SecretRef::parse("dern://Prod/Key/value").unwrap(), now)
            .await
            .unwrap_err();
        assert!(matches!(error, ResolveError::Other(_)), "{error}");
        assert!(!error.is_unresolved(), "--allow-empty must not blank it");

        // A vault whose last known name differs is still passed over.
        let staging = resolver
            .resolve_ref(&SecretRef::parse("dern://Staging/Key/value").unwrap(), now)
            .await
            .unwrap();
        assert_eq!(staging.as_str(), "Staging");
    }
}
