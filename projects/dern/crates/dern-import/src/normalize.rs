//! Shared field normalization, sanitization, and CUE type mapping helpers.

use dern_core::item::{UrlBinding, UrlMatchMode};
use url::Url;

/// Sanitizes an imported item display name so it never starts with `.`
/// (reserved for internal Dern items) and contains no control characters.
#[must_use]
pub fn sanitize_item_name(raw: &str, fallback: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|c| !c.is_control() && *c != '\0')
        .collect();
    let trimmed = cleaned.trim().trim_start_matches('.').trim();
    if trimmed.is_empty() {
        fallback.to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// Sanitizes a vault display name.
#[must_use]
pub fn sanitize_vault_name(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|c| !c.is_control() && *c != '\0')
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "Personal".to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// Sanitizes an attachment filename into a safe single-component filename (`<= 255` bytes)
/// accepted by [`dern_core::engine::Engine::upload_attachment`].
#[must_use]
pub fn sanitize_attachment_filename(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or(raw);
    let cleaned: String = base
        .chars()
        .filter(|c| !c.is_control() && *c != '\0' && *c != '/' && *c != '\\')
        .collect();
    let mut trimmed = cleaned.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return "attachment.bin".to_owned();
    }
    while trimmed.len() > 255 {
        let mut end = 255;
        while !trimmed.is_char_boundary(end) {
            end -= 1;
        }
        trimmed = &trimmed[..end];
    }
    let trimmed = trimmed.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        "attachment.bin".to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// Infers a MIME media type from a filename extension when none was provided.
#[must_use]
pub fn guess_mime_type(filename: &str) -> &'static str {
    let ext = filename
        .rsplit('.')
        .next()
        .map_or_default(str::to_ascii_lowercase);
    match ext.as_str() {
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "txt" | "log" | "env" => "text/plain",
        "md" => "text/markdown",
        "json" => "application/json",
        "csv" => "text/csv",
        "xml" => "application/xml",
        "pem" | "key" | "crt" | "cer" | "pub" => "application/x-pem-file",
        "p12" | "pfx" => "application/x-pkcs12",
        "zip" => "application/zip",
        _ => "application/octet-stream",
    }
}

/// Normalizes an external URL or app URI into a [`UrlBinding`].
///
/// Bare hostnames (such as `"github.com"`) are prefixed with `"https://"`.
/// Invalid or empty URLs return `None`.
#[must_use]
pub fn normalize_url_binding(
    raw: &str,
    mode: UrlMatchMode,
    label: Option<String>,
) -> Option<UrlBinding> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return None;
    }
    let candidate = if trimmed.contains("://") || trimmed.starts_with("androidapp://") {
        trimmed.to_owned()
    } else if !trimmed.chars().any(char::is_whitespace) && trimmed.contains('.') {
        format!("https://{trimmed}")
    } else {
        return None;
    };

    if candidate.starts_with("androidapp://") {
        let pkg = candidate.strip_prefix("androidapp://").unwrap_or("");
        if pkg.is_empty() || pkg.chars().any(char::is_whitespace) {
            return None;
        }
        return Some(UrlBinding {
            url: candidate,
            mode,
            label: label.filter(|s| !s.trim().is_empty()),
        });
    }

    let parsed = Url::parse(&candidate).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return None;
    }
    Some(UrlBinding {
        url: candidate,
        mode,
        label: label.filter(|s| !s.trim().is_empty()),
    })
}

/// Like [`normalize_url_binding`], but keeps addresses it would reject
/// (`ssh://`, `smb://`, `ftp://`, bare `localhost:8080`, intranet names) instead
/// of dropping them.
///
/// Kept addresses are stored verbatim with [`UrlMatchMode::Never`], so they are
/// shown for reference but never offered for autofill: a non-web scheme or a
/// dotless host cannot be matched safely against a browser origin.
#[must_use]
pub fn preserve_url_binding(
    raw: &str,
    mode: UrlMatchMode,
    label: Option<String>,
) -> Option<UrlBinding> {
    if let Some(binding) = normalize_url_binding(raw, mode, label.clone()) {
        return Some(binding);
    }
    let cleaned: String = raw.chars().filter(|c| !c.is_control()).collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(UrlBinding {
        url: trimmed.to_owned(),
        mode: UrlMatchMode::Never,
        label: label.filter(|s| !s.trim().is_empty()),
    })
}

/// Normalizes a `#Login.url` string so it matches Dern's `#Login` CUE constraint.
#[must_use]
pub fn normalize_login_url(raw: &str) -> Option<String> {
    normalize_url_binding(raw, UrlMatchMode::Domain, None).map(|b| b.url.clone())
}

/// Normalizes a strict `http://` or `https://` URL for CUE `website` / `adminUrl` fields.
#[must_use]
pub fn normalize_http_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_whitespace) {
        return None;
    }
    let candidate = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_owned()
    } else if !trimmed.contains("://") && trimmed.contains('.') {
        format!("https://{trimmed}")
    } else {
        return None;
    };
    let parsed = Url::parse(&candidate).ok()?;
    if matches!(parsed.scheme(), "http" | "https") && parsed.host_str().is_some() {
        Some(candidate)
    } else {
        None
    }
}

/// Normalizes a TOTP value, preserving valid `otpauth://` URIs and trimming whitespace.
#[must_use]
pub fn normalize_totp(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.to_ascii_lowercase().starts_with("otpauth://") {
        Some(trimmed.to_owned())
    } else {
        let compact: String = trimmed
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '-')
            .map(|c| c.to_ascii_uppercase())
            .collect();
        (!compact.is_empty()).then_some(compact)
    }
}

/// Formats a card expiry string or numeric `YYYYMM` into `MM/YY` matching `#CreditCard.expiry`.
#[must_use]
pub fn normalize_expiry_mm_yy(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    // 1Password exports `monthYear` as an integer such as `202808` (YYYYMM).
    if trimmed.len() == 6 && trimmed.chars().all(|c| c.is_ascii_digit()) {
        let year = &trimmed[2..4];
        let month: u32 = trimmed[4..6].parse().ok()?;
        if (1..=12).contains(&month) {
            return Some(format!("{month:02}/{year}"));
        }
    }
    // `YYYY-MM` or `YYYY/MM`.
    if let Some((y, m)) = trimmed
        .split_once('-')
        .or_else(|| trimmed.split_once('/'))
        .filter(|(a, _)| a.len() == 4 && a.chars().all(|c| c.is_ascii_digit()))
    {
        let month: u32 = m.trim().parse().ok()?;
        if (1..=12).contains(&month) {
            return Some(format!("{month:02}/{}", &y[2..4]));
        }
    }
    // `MM/YY`, `M/YY`, `MM/YYYY`, `MM-YY`.
    if let Some((m, y)) = trimmed.split_once('/').or_else(|| trimmed.split_once('-')) {
        let month: u32 = m.trim().parse().ok()?;
        let y_trim = y.trim();
        let yy = match y_trim.len() {
            2 if y_trim.chars().all(|c| c.is_ascii_digit()) => y_trim,
            4 if y_trim.chars().all(|c| c.is_ascii_digit()) => &y_trim[2..4],
            _ => return None,
        };
        if (1..=12).contains(&month) {
            return Some(format!("{month:02}/{yy}"));
        }
    }
    None
}

/// Normalizes a card number by removing spaces and hyphens and validating digits.
#[must_use]
pub fn normalize_card_number(raw: &str) -> Option<String> {
    let digits: String = raw.chars().filter(char::is_ascii_digit).collect();
    if (12..=19).contains(&digits.len()) && digits.bytes().any(|b| b != b'0') {
        Some(digits)
    } else {
        None
    }
}

/// Validates a card number's Luhn checksum matching `#CreditCard`'s CUE constraint.
#[must_use]
pub fn passes_luhn(digits: &str) -> bool {
    let nums: Vec<u32> = digits
        .bytes()
        .filter(u8::is_ascii_digit)
        .map(|b| u32::from(b - b'0'))
        .collect();
    if nums.is_empty() || nums.len() != digits.bytes().filter(u8::is_ascii_digit).count() {
        return false;
    }
    let mut sum = 0u32;
    for (i, &d) in nums.iter().rev().enumerate() {
        if i % 2 == 1 {
            let doubled = d * 2;
            sum += if doubled > 9 { doubled - 9 } else { doubled };
        } else {
            sum += d;
        }
    }
    sum.is_multiple_of(10)
}

/// Converts a Unix timestamp in seconds (UTC) into `YYYY-MM-DD`.
#[must_use]
pub fn unix_secs_to_iso_date(secs: i64) -> Option<String> {
    // Civil date from Unix days using Howard Hinnant's algorithm (no external time crate needed).
    let days = secs.div_euclid(86_400);
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = u64::try_from(z - era * 146_097).ok()?;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = i64::try_from(yoe).ok()? + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    if !(0..=9999).contains(&year) {
        return None;
    }
    Some(format!("{year:04}-{m:02}-{d:02}"))
}

/// Normalizes a date string (`YYYY-MM-DD`, `YYYY/MM/DD`, ISO-8601, or Unix seconds) to `YYYY-MM-DD`.
#[must_use]
pub fn normalize_iso_date(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    // Numeric Unix seconds (or milliseconds if > 1e11).
    if let Ok(num) = trimmed.parse::<i64>() {
        let secs = if num.abs() > 100_000_000_000 {
            num / 1000
        } else {
            num
        };
        return unix_secs_to_iso_date(secs);
    }
    let date_part = trimmed.split(['T', ' ']).next().unwrap_or(trimmed);
    let normalized = date_part.replace('/', "-");
    let mut parts = normalized.split('-');
    let y = parts.next()?;
    let m = parts.next()?;
    let d = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    let year: u32 = y.parse().ok()?;
    let month: u32 = m.parse().ok()?;
    let day: u32 = d.parse().ok()?;
    if y.len() == 4 && (1..=12).contains(&month) && (1..=31).contains(&day) {
        Some(format!("{year:04}-{month:02}-{day:02}"))
    } else {
        None
    }
}

/// Parses an ISO-8601 UTC timestamp (`YYYY-MM-DDTHH:MM:SSZ` or fractional seconds) into Unix seconds.
#[must_use]
pub fn parse_iso_timestamp(raw: &str) -> Option<u64> {
    let trimmed = raw.trim();
    let (date_str, time_str) = trimmed.split_once('T')?;
    let mut dp = date_str.split('-');
    let y: i64 = dp.next()?.parse().ok()?;
    let m: i64 = dp.next()?.parse().ok()?;
    let d: i64 = dp.next()?.parse().ok()?;
    if dp.next().is_some()
        || !(0..=9999).contains(&y)
        || !(1..=12).contains(&m)
        || !(1..=31).contains(&d)
    {
        return None;
    }
    let time_clean = time_str
        .trim_end_matches('Z')
        .split(['+', '-'])
        .next()
        .unwrap_or(time_str);
    let time_no_frac = time_clean.split('.').next().unwrap_or(time_clean);
    let mut tp = time_no_frac.split(':');
    let hh: i64 = tp.next()?.parse().ok()?;
    let mm: i64 = tp.next()?.parse().ok()?;
    let ss: i64 = tp.next().unwrap_or("0").parse().ok()?;
    if tp.next().is_some()
        || !(0..=23).contains(&hh)
        || !(0..=59).contains(&mm)
        || !(0..=60).contains(&ss)
    {
        return None;
    }

    // Howard Hinnant's days_from_civil (checked arithmetic against malformed years).
    let y_adj = y.checked_sub(i64::from(m <= 2))?;
    let era = if y_adj >= 0 {
        y_adj
    } else {
        y_adj.checked_sub(399)?
    } / 400;
    let yoe = y_adj.checked_sub(era.checked_mul(400)?)?;
    let m_adj = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * m_adj + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era
        .checked_mul(146_097)?
        .checked_add(doe)?
        .checked_sub(719_468)?;
    let total = days
        .checked_mul(86_400)?
        .checked_add(hh * 3_600)?
        .checked_add(mm * 60)?
        .checked_add(ss)?;
    u64::try_from(total).ok()
}

/// Checks whether `name` is a valid `#Env` identifier (`^[A-Za-z_][A-Za-z0-9_]*$`).
#[must_use]
pub fn is_valid_env_key(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Normalizes a database scheme name to Dern's `#Database.scheme` choices (`postgres`, `mysql`, `mongodb`).
#[must_use]
pub fn normalize_db_scheme(raw: &str) -> &'static str {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.contains("mysql") || lower.contains("maria") {
        "mysql"
    } else if lower.contains("mongo") {
        "mongodb"
    } else {
        "postgres"
    }
}

/// Splits semicolon- or comma-separated tag lists, trimming and deduplicating cleanly.
#[must_use]
pub fn parse_tag_list(raw: &str) -> Vec<String> {
    let mut tags = Vec::new();
    for part in raw.split([',', ';']) {
        let t = part.trim();
        if !t.is_empty() && !tags.iter().any(|existing| existing == t) {
            tags.push(t.to_owned());
        }
    }
    tags
}

/// Parses permissive boolean flags (`"true"`, `"1"`, `"yes"`).
#[must_use]
pub fn parse_bool_flag(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "y"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_iso_timestamp_rejects_overflow_and_out_of_range_fields() {
        assert_eq!(
            parse_iso_timestamp("2024-03-15T12:30:45Z"),
            Some(1_710_505_845)
        );
        assert_eq!(
            parse_iso_timestamp("999999999999999999-01-01T00:00:00Z"),
            None
        );
        assert_eq!(parse_iso_timestamp("2024-01-01T25:00:00Z"), None);
        assert_eq!(parse_iso_timestamp("2024-01-01T00:60:00Z"), None);
        assert_eq!(parse_iso_timestamp("2024-01-01-02T00:00:00Z"), None);
        assert_eq!(parse_iso_timestamp("2024-01-01T00:00:00:00Z"), None);
    }
}
