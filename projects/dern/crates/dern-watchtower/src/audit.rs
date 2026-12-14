//! 100% local Watchtower security hygiene checks:
//!
//! * Local password strength & pattern analysis (dictionary words, leetspeak,
//!   keyboard walks, repeats, sequences, Shannon & effective entropy).
//! * Cross-vault password reuse detection via ephemeral keyed `HMAC-SHA256`
//!   blinded digests in memory (zero plaintext or static hashes leave vaults).
//! * Insecure `http://`-only URLs & missing-HTTPS checks.
//! * Offline bundled snapshots of `2fa.directory` (TOTP / hardware key) and
//!   `passkeys.directory` (`WebAuthn` passkeys), with zero browsing telemetry.

use std::collections::BTreeMap;

use dern_core::crypto::random;
use dern_core::generate::{StrengthLevel, measure_strength};
use dern_core::item::{CustomFieldKind, ItemPlaintext};
use dern_core::vault::VaultRef;
use hkdf::Hkdf;
use hmac::{Hmac, Mac as _};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use url::{Host, Url};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

/// Non-secret item reference reported for cross-vault reuse findings.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditedItemLocation {
    /// Vault holding the item.
    pub vault: VaultRef,
    /// Decrypted vault display name.
    pub vault_name: String,
    /// Stable item identifier.
    pub item_id: String,
    /// Item display name.
    pub item_name: String,
}

/// Specific local weakness detected in a password (no secret material echoed).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PasswordIssue {
    /// Shorter than 12 characters.
    ShortLength,
    /// Matches or embeds a common leaked password or dictionary word (including leetspeak).
    CommonDictionaryWord,
    /// Contains a keyboard walk (such as `qwerty` or `asdf`).
    KeyboardWalk,
    /// Contains repeated characters or repeated substrings.
    RepeatedPattern,
    /// Contains sequential ascending or descending runs (such as `1234` or `abcd`).
    SequentialPattern,
    /// Missing character-class variety (only one or two classes).
    LowDiversity,
    /// Effective entropy below the Good threshold (60 bits).
    LowEntropy,
}

/// Result of 100% local password strength & pattern analysis.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PasswordAudit {
    /// Character count.
    pub length: usize,
    /// Observed Shannon entropy in bits.
    pub shannon_bits: f64,
    /// Pattern-adjusted effective entropy in bits.
    pub effective_bits: f64,
    /// Qualitative strength rating (`Weak | Fair | Good | Strong`).
    pub level: StrengthLevel,
    /// Normalised 0..=100 score.
    pub score: u8,
    /// Non-secret hygiene issues found.
    pub issues: Vec<PasswordIssue>,
}

const COMMON_DICTIONARY_WORDS: &[&str] = &[
    "password",
    "passw0rd",
    "admin",
    "administrator",
    "welcome",
    "letmein",
    "qwerty",
    "dragon",
    "monkey",
    "sunshine",
    "princess",
    "football",
    "baseball",
    "basketball",
    "iloveyou",
    "trustno1",
    "shadow",
    "master",
    "superman",
    "batman",
    "pokemon",
    "charlie",
    "michael",
    "jessica",
    "jennifer",
    "ashley",
    "matthew",
    "daniel",
    "andrew",
    "joshua",
    "thomas",
    "cookie",
    "pepper",
    "ginger",
    "summer",
    "winter",
    "spring",
    "autumn",
    "secret",
    "hunter",
    "freedom",
    "whatever",
    "buster",
    "soccer",
    "hockey",
    "cheese",
    "coffee",
    "orange",
    "purple",
    "silver",
    "golden",
    "flower",
    "matrix",
    "london",
    "paris",
    "america",
    "access",
    "change",
    "default",
    "rootuser",
    "login",
    "signin",
    "oracle",
    "google",
    "amazon",
    "apple",
    "github",
    "test",
    "guest",
    "sample",
    "demo",
    "foobar",
];

const KEYBOARD_ROWS: &[&str] = &[
    "qwertyuiop",
    "asdfghjkl",
    "zxcvbnm",
    "1234567890",
    "qazwsxedcrfvtgbyhnujmikolp",
    "1qaz2wsx3edc4rfv5tgb",
];

fn normalize_leet(s: &str) -> Zeroizing<String> {
    let mut out = Zeroizing::new(String::with_capacity(s.len()));
    for ch in s.chars() {
        let mapped = match ch.to_ascii_lowercase() {
            '@' | '4' => 'a',
            '8' => 'b',
            '3' => 'e',
            '6' => 'g',
            '1' | '!' | '|' => 'i',
            '0' => 'o',
            '$' | '5' => 's',
            '7' | '+' => 't',
            '2' => 'z',
            other => other,
        };
        out.push(mapped);
    }
    out
}

fn contains_dictionary_word(password: &str) -> bool {
    let lower = Zeroizing::new(password.to_ascii_lowercase());
    let leet = normalize_leet(password);
    for &word in COMMON_DICTIONARY_WORDS {
        if word.len() >= 4 && (lower.contains(word) || leet.contains(word)) {
            return true;
        }
    }
    false
}

fn contains_keyboard_walk(password: &str) -> bool {
    let lower = Zeroizing::new(password.to_ascii_lowercase());
    for row in KEYBOARD_ROWS {
        let row_b = row.as_bytes();
        let rev_b = Zeroizing::new(row_b.iter().copied().rev().collect::<Vec<u8>>());
        for chunk in lower.as_bytes().windows(4) {
            if row_b.windows(4).any(|w| w == chunk) || rev_b.windows(4).any(|w| w == chunk) {
                return true;
            }
        }
    }
    false
}

/// How many leading characters the repeated-block scan looks at.
///
/// The scan is quadratic in its input, and a shared-vault writer controls
/// the password length, so it only reads this prefix. Real passwords are far
/// shorter, and a repeat inside the prefix is still found.
const REPEAT_PATTERN_SCAN_LIMIT: usize = 256;

fn contains_repeat_pattern(chars: &[char]) -> bool {
    let chars = &chars[..chars.len().min(REPEAT_PATTERN_SCAN_LIMIT)];
    if chars.len() < 3 {
        return false;
    }
    if chars.windows(3).any(|w| w[0] == w[1] && w[1] == w[2]) {
        return true;
    }
    for block in 2..=chars.len() / 2 {
        if chars.windows(block * 2).any(|w| w[..block] == w[block..]) {
            return true;
        }
    }
    false
}

fn contains_sequence_run(chars: &[char]) -> bool {
    if chars.len() < 4 {
        return false;
    }
    for w in chars.windows(4) {
        let a = i64::from(u32::from(w[0]));
        let b = i64::from(u32::from(w[1]));
        let c = i64::from(u32::from(w[2]));
        let d = i64::from(u32::from(w[3]));
        if (b - a == 1 && c - b == 1 && d - c == 1) || (a - b == 1 && b - c == 1 && c - d == 1) {
            return true;
        }
    }
    false
}

fn class_count(chars: &[char]) -> usize {
    let lower = chars.iter().any(char::is_ascii_lowercase);
    let upper = chars.iter().any(char::is_ascii_uppercase);
    let digit = chars.iter().any(char::is_ascii_digit);
    let sym = chars.iter().any(|c| !c.is_ascii_alphanumeric());
    usize::from(lower) + usize::from(upper) + usize::from(digit) + usize::from(sym)
}

/// Evaluates a password 100% locally for strength, entropy, and weak patterns.
#[must_use]
pub fn audit_password(password: &str) -> PasswordAudit {
    let chars: Vec<char> = password.chars().collect();
    let length = chars.len();
    let base = measure_strength(password);
    let mut effective_bits = base.effective_bits;
    let mut issues = Vec::new();

    if length < 12 {
        issues.push(PasswordIssue::ShortLength);
        if length < 8 {
            effective_bits = effective_bits.min(28.0);
        }
    }
    if contains_dictionary_word(password) {
        issues.push(PasswordIssue::CommonDictionaryWord);
        effective_bits = (effective_bits * 0.45).min(38.0);
    }
    if contains_keyboard_walk(password) {
        issues.push(PasswordIssue::KeyboardWalk);
        effective_bits = (effective_bits * 0.55).min(45.0);
    }
    if contains_repeat_pattern(&chars) {
        issues.push(PasswordIssue::RepeatedPattern);
        effective_bits = (effective_bits * 0.65).min(52.0);
    }
    if contains_sequence_run(&chars) {
        issues.push(PasswordIssue::SequentialPattern);
        effective_bits = (effective_bits * 0.65).min(52.0);
    }
    if class_count(&chars) < 3 && length < 16 {
        issues.push(PasswordIssue::LowDiversity);
        effective_bits = (effective_bits * 0.8).min(58.0);
    }

    let level = StrengthLevel::from_bits(effective_bits);
    if matches!(level, StrengthLevel::Weak | StrengthLevel::Fair) {
        issues.push(PasswordIssue::LowEntropy);
    }
    let capped = effective_bits.clamp(0.0, 100.0);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    // `capped` is clamped to `0.0..=100.0`, so rounding to `u8` cannot overflow or lose sign.
    let score = capped.round() as u8;

    PasswordAudit {
        length,
        shannon_bits: base.shannon_bits,
        effective_bits,
        level,
        score,
        issues,
    }
}

/// Ephemeral in-memory keyed `HMAC-SHA256` detector for cross-vault password reuse.
///
/// The 256-bit key is derived via `HKDF-SHA256` from fresh CSPRNG material for
/// a single Watchtower audit pass and zeroized on drop; no plaintext or unkeyed
/// hash ever crosses vault boundaries.
pub struct ReuseDetector {
    key: Zeroizing<[u8; 32]>,
    entries: BTreeMap<[u8; 32], Vec<AuditedItemLocation>>,
}

impl Zeroize for ReuseDetector {
    fn zeroize(&mut self) {
        self.key.zeroize();
        self.entries.clear();
    }
}

impl Drop for ReuseDetector {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for ReuseDetector {}

impl Default for ReuseDetector {
    fn default() -> Self {
        Self::new()
    }
}

impl ReuseDetector {
    /// Creates a new detector with a fresh random 256-bit `HKDF-SHA256` HMAC key.
    #[must_use]
    pub fn new() -> Self {
        let ikm = Zeroizing::new(random::<32>());
        let salt = random::<16>();
        let hk = Hkdf::<Sha256>::new(Some(&salt), &*ikm);
        let mut key = Zeroizing::new([0u8; 32]);
        hk.expand(b"dern/watchtower/v1/reuse-hmac", &mut *key)
            .expect("32-byte HKDF expansion");
        Self {
            key,
            entries: BTreeMap::new(),
        }
    }

    /// Computes an ephemeral domain-separated `HMAC-SHA256` blinded digest in memory.
    #[must_use]
    pub fn blinded_digest(&self, password: &str) -> [u8; 32] {
        let mut mac =
            Hmac::<Sha256>::new_from_slice(&*self.key).expect("HMAC-SHA256 accepts 32-byte key");
        mac.update(b"dern/watchtower/v1/password-reuse\0");
        mac.update(password.as_bytes());
        mac.finalize().into_bytes().into()
    }

    /// Registers an item password using only its ephemeral blinded digest.
    pub fn insert(&mut self, location: AuditedItemLocation, password: &str) {
        if password.is_empty() {
            return;
        }
        let tag = self.blinded_digest(password);
        self.entries.entry(tag).or_default().push(location);
    }

    /// Returns all reuse groups containing two or more items (`(group_id, locations)`).
    #[must_use]
    pub fn reuse_groups(&self) -> Vec<(u32, Vec<AuditedItemLocation>)> {
        let mut groups = Vec::new();
        let mut next_id = 1u32;
        for locs in self.entries.values() {
            if locs.len() >= 2 {
                let mut sorted = locs.clone();
                sorted.sort();
                groups.push((next_id, sorted));
                next_id = next_id.saturating_add(1);
            }
        }
        groups
    }
}

/// Kind of URL transport security issue found on an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum UrlIssueKind {
    /// Item has `http://` URL(s) without any `https://` URL.
    InsecureHttpOnly,
    /// Item carries an `http://` URL alongside an `https://` URL.
    InsecureHttpPresent,
    /// URL lacks an `https://` scheme (for example bare hostname or insecure protocol).
    MissingHttpsScheme,
}

/// URL transport security finding for one URL on an item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UrlAuditHit {
    /// Offending URL string.
    pub url: String,
    /// Specific issue kind.
    pub kind: UrlIssueKind,
}

fn is_loopback_url(parsed: &Url) -> bool {
    match parsed.host() {
        Some(Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

/// Collects all unique non-empty URL strings attached to an [`ItemPlaintext`].
#[must_use]
pub fn collect_item_urls(item: &ItemPlaintext) -> Vec<String> {
    let mut urls = Vec::new();
    let mut push_unique = |raw: &str| {
        let trimmed = raw.trim();
        if !trimmed.is_empty()
            && !urls
                .iter()
                .any(|u: &String| u.eq_ignore_ascii_case(trimmed))
        {
            urls.push(trimmed.to_owned());
        }
    };
    for binding in &item.urls {
        push_unique(&binding.url);
    }
    for key in ["url", "adminUrl", "website"] {
        if let Some(val) = item.fields.get(key) {
            push_unique(val);
        }
    }
    for sec in &item.sections {
        for field in &sec.fields {
            if field.kind == CustomFieldKind::Url {
                push_unique(&field.value);
            }
        }
    }
    urls
}

/// Checks an item's URLs for `http://`-only logins and missing-HTTPS warnings.
#[must_use]
pub fn audit_item_urls(item: &ItemPlaintext, flag_localhost_http: bool) -> Vec<UrlAuditHit> {
    let urls = collect_item_urls(item);
    let has_https = urls
        .iter()
        .any(|u| u.to_ascii_lowercase().starts_with("https://"));

    let mut hits = Vec::new();
    for url in urls {
        let lower = url.to_ascii_lowercase();
        if lower.starts_with("androidapp://") || lower.starts_with("https://") {
            continue;
        }
        if lower.starts_with("http://") {
            if let Ok(parsed) = Url::parse(&url)
                && !flag_localhost_http
                && is_loopback_url(&parsed)
            {
                continue;
            }
            hits.push(UrlAuditHit {
                url,
                kind: if has_https {
                    UrlIssueKind::InsecureHttpPresent
                } else {
                    UrlIssueKind::InsecureHttpOnly
                },
            });
            continue;
        }
        hits.push(UrlAuditHit {
            url,
            kind: UrlIssueKind::MissingHttpsScheme,
        });
    }
    hits
}

/// Locally bundled entry from offline snapshots of `2fa.directory` and `passkeys.directory`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ServiceDirectoryEntry {
    /// Canonical lowercase domain (`"github.com"`).
    pub domain: &'static str,
    /// Human-readable service name (`"GitHub"`).
    pub name: &'static str,
    /// Supports TOTP / authenticator app 2FA (`2fa.directory`).
    pub supports_totp: bool,
    /// Supports hardware security keys (`2fa.directory`).
    pub supports_hardware_key: bool,
    /// Supports `WebAuthn` passkeys (`passkeys.directory`).
    pub supports_passkey: bool,
    /// Static setup documentation URL, if known.
    pub documentation: Option<&'static str>,
}

/// Extracts and normalizes the hostname of a URL string (`androidapp://` returns `None`).
#[must_use]
pub fn extract_url_host(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.to_ascii_lowercase().starts_with("androidapp://") {
        return None;
    }
    let parsed = Url::parse(trimmed)
        .or_else(|_| Url::parse(&format!("https://{trimmed}")))
        .ok()?;
    match parsed.host() {
        Some(Host::Domain(d)) => {
            let clean = d.trim_end_matches('.').to_ascii_lowercase();
            (!clean.is_empty()).then_some(clean)
        }
        _ => None,
    }
}

/// Looks up a URL or hostname in [`SERVICE_DIRECTORY`] using subdomain-to-registrable-domain
/// matching (`psl::domain_str`), with zero network telemetry.
#[must_use]
pub fn lookup_service_support(url_or_host: &str) -> Option<&'static ServiceDirectoryEntry> {
    let host = extract_url_host(url_or_host)?;
    let etld1 = psl::domain_str(&host)?;
    let mut cur = host.as_str();
    loop {
        if let Ok(idx) = SERVICE_DIRECTORY.binary_search_by_key(&cur, |e| e.domain) {
            return Some(&SERVICE_DIRECTORY[idx]);
        }
        if cur == etld1 {
            return None;
        }
        let (_, parent) = cur.split_once('.')?;
        cur = parent;
    }
}

const fn svc(
    domain: &'static str,
    name: &'static str,
    supports_totp: bool,
    supports_hardware_key: bool,
    supports_passkey: bool,
    documentation: Option<&'static str>,
) -> ServiceDirectoryEntry {
    ServiceDirectoryEntry {
        domain,
        name,
        supports_totp,
        supports_hardware_key,
        supports_passkey,
        documentation,
    }
}

/// Offline bundled snapshot of major services supporting 2FA (`2fa.directory`)
/// and Passkeys (`passkeys.directory`), sorted strictly by `domain`.
pub const SERVICE_DIRECTORY: &[ServiceDirectoryEntry] = &[
    svc(
        "1password.com",
        "1Password",
        true,
        true,
        true,
        Some("https://support.1password.com/two-factor-authentication/"),
    ),
    svc(
        "adobe.com",
        "Adobe",
        true,
        false,
        true,
        Some("https://helpx.adobe.com/manage-account/using/two-step-verification.html"),
    ),
    svc("airbnb.com", "Airbnb", false, false, true, None),
    svc(
        "amazon.com",
        "Amazon",
        true,
        true,
        true,
        Some("https://www.amazon.com/gp/help/customer/display.html?nodeId=G3PWZPU52FKN7PW4"),
    ),
    svc(
        "americanexpress.com",
        "American Express",
        true,
        false,
        true,
        None,
    ),
    svc("anthropic.com", "Anthropic", true, true, false, None),
    svc("aol.com", "AOL", true, true, true, None),
    svc(
        "apple.com",
        "Apple",
        true,
        true,
        true,
        Some("https://support.apple.com/en-us/102660"),
    ),
    svc("archlinux.org", "Arch Linux", true, false, false, None),
    svc(
        "atlassian.com",
        "Atlassian",
        true,
        true,
        true,
        Some(
            "https://support.atlassian.com/atlassian-account/docs/manage-two-step-verification-for-your-atlassian-account/",
        ),
    ),
    svc("auth0.com", "Auth0", true, true, true, None),
    svc(
        "aws.amazon.com",
        "Amazon Web Services",
        true,
        true,
        true,
        Some("https://docs.aws.amazon.com/IAM/latest/UserGuide/id_credentials_mfa.html"),
    ),
    svc("backblaze.com", "Backblaze", true, false, false, None),
    svc(
        "bankofamerica.com",
        "Bank of America",
        false,
        true,
        false,
        None,
    ),
    svc("basecamp.com", "Basecamp", true, false, false, None),
    svc("bestbuy.com", "Best Buy", true, false, true, None),
    svc("binance.com", "Binance", true, true, true, None),
    svc("bitbucket.org", "Bitbucket", true, true, false, None),
    svc(
        "bitwarden.com",
        "Bitwarden",
        true,
        true,
        true,
        Some("https://bitwarden.com/help/setup-two-step-login/"),
    ),
    svc("booking.com", "Booking.com", true, false, true, None),
    svc("box.com", "Box", true, false, false, None),
    svc("bsky.app", "Bluesky", true, false, false, None),
    svc("bsky.social", "Bluesky", true, false, false, None),
    svc("buildkite.com", "Buildkite", true, true, true, None),
    svc("bunny.net", "Bunny.net", true, false, false, None),
    svc("canva.com", "Canva", true, false, true, None),
    svc("capitalone.com", "Capital One", false, false, true, None),
    svc("chase.com", "Chase", false, false, true, None),
    svc("circleci.com", "CircleCI", true, false, false, None),
    svc(
        "cloudflare.com",
        "Cloudflare",
        true,
        true,
        true,
        Some("https://developers.cloudflare.com/fundamentals/setup/account/account-security/2fa/"),
    ),
    svc("codeberg.org", "Codeberg", true, true, true, None),
    svc("coinbase.com", "Coinbase", true, true, true, None),
    svc("crates.io", "crates.io", true, false, false, None),
    svc("dashlane.com", "Dashlane", true, true, true, None),
    svc("datadoghq.com", "Datadog", true, true, false, None),
    svc("digitalocean.com", "DigitalOcean", true, true, false, None),
    svc(
        "discord.com",
        "Discord",
        true,
        true,
        true,
        Some("https://support.discord.com/hc/en-us/articles/219576828"),
    ),
    svc("docker.com", "Docker", true, true, false, None),
    svc("docusign.com", "DocuSign", true, true, true, None),
    svc("doordash.com", "DoorDash", false, false, true, None),
    svc(
        "dropbox.com",
        "Dropbox",
        true,
        true,
        true,
        Some("https://help.dropbox.com/account-access/enable-two-step-verification"),
    ),
    svc("duckdns.org", "DuckDNS", false, false, false, None),
    svc("ebay.com", "eBay", true, false, true, None),
    svc("epicgames.com", "Epic Games", true, false, false, None),
    svc("etsy.com", "Etsy", true, false, false, None),
    svc("evernote.com", "Evernote", true, false, false, None),
    svc("facebook.com", "Facebook", true, true, true, None),
    svc("fastly.com", "Fastly", true, true, false, None),
    svc(
        "fastmail.com",
        "Fastmail",
        true,
        true,
        true,
        Some("https://www.fastmail.help/hc/en-us/articles/360060591073"),
    ),
    svc(
        "fedoraproject.org",
        "Fedora Project",
        true,
        true,
        false,
        None,
    ),
    svc("fidelity.com", "Fidelity", true, false, true, None),
    svc("figma.com", "Figma", true, true, false, None),
    svc("firefox.com", "Mozilla Firefox", true, false, false, None),
    svc("fly.io", "Fly.io", true, true, false, None),
    svc("gandi.net", "Gandi", true, true, false, None),
    svc(
        "github.com",
        "GitHub",
        true,
        true,
        true,
        Some(
            "https://docs.github.com/en/authentication/securing-your-account-with-two-factor-authentication-2fa",
        ),
    ),
    svc(
        "gitlab.com",
        "GitLab",
        true,
        true,
        true,
        Some("https://docs.gitlab.com/ee/user/profile/account/two_factor_authentication.html"),
    ),
    svc("godaddy.com", "GoDaddy", true, true, true, None),
    svc(
        "google.com",
        "Google",
        true,
        true,
        true,
        Some("https://myaccount.google.com/security"),
    ),
    svc("grafana.com", "Grafana", true, false, false, None),
    svc("grammarly.com", "Grammarly", true, false, false, None),
    svc("hackerone.com", "HackerOne", true, true, false, None),
    svc("heroku.com", "Heroku", true, true, false, None),
    svc("hetzner.com", "Hetzner", true, true, true, None),
    svc("hubspot.com", "HubSpot", true, true, true, None),
    svc("huggingface.co", "Hugging Face", true, false, false, None),
    svc("icloud.com", "iCloud", true, true, true, None),
    svc("instagram.com", "Instagram", true, true, false, None),
    svc("intuit.com", "Intuit", true, false, true, None),
    svc("jetbrains.com", "JetBrains", true, false, false, None),
    svc("kayak.com", "KAYAK", false, false, true, None),
    svc("keepersecurity.com", "Keeper", true, true, true, None),
    svc("kickstarter.com", "Kickstarter", true, false, false, None),
    svc("kraken.com", "Kraken", true, true, true, None),
    svc("lastpass.com", "LastPass", true, true, false, None),
    svc("lichess.org", "Lichess", true, false, false, None),
    svc("linear.app", "Linear", true, false, true, None),
    svc("linkedin.com", "LinkedIn", true, false, true, None),
    svc("linode.com", "Akamai Linode", true, true, false, None),
    svc("live.com", "Microsoft Live", true, true, true, None),
    svc("mailbox.org", "mailbox.org", true, true, false, None),
    svc("mailchimp.com", "Mailchimp", true, true, false, None),
    svc("mailgun.com", "Mailgun", true, false, false, None),
    svc("mastodon.social", "Mastodon", true, true, false, None),
    svc("mega.nz", "MEGA", true, false, false, None),
    svc("mercury.com", "Mercury", true, true, true, None),
    svc("meta.com", "Meta", true, true, true, None),
    svc(
        "microsoft.com",
        "Microsoft",
        true,
        true,
        true,
        Some(
            "https://support.microsoft.com/en-us/account-billing/how-to-use-two-step-verification-with-your-microsoft-account-c7910146-672f-01e9-50a0-93b4585e72a0",
        ),
    ),
    svc("mozilla.org", "Mozilla", true, false, false, None),
    svc("namecheap.com", "Namecheap", true, true, false, None),
    svc("netlify.com", "Netlify", true, true, true, None),
    svc("nextcloud.com", "Nextcloud", true, true, true, None),
    svc("nintendo.com", "Nintendo", true, false, true, None),
    svc("notion.so", "Notion", true, true, true, None),
    svc("npmjs.com", "npm", true, true, true, None),
    svc("nvidia.com", "NVIDIA", true, false, true, None),
    svc("office.com", "Microsoft 365", true, true, true, None),
    svc("okta.com", "Okta", true, true, true, None),
    svc("openai.com", "OpenAI", true, false, false, None),
    svc("oracle.com", "Oracle", true, false, false, None),
    svc("outlook.com", "Outlook", true, true, true, None),
    svc("ovhcloud.com", "OVHcloud", true, true, false, None),
    svc("pagerduty.com", "PagerDuty", true, false, false, None),
    svc("patreon.com", "Patreon", true, false, false, None),
    svc(
        "paypal.com",
        "PayPal",
        true,
        true,
        true,
        Some(
            "https://www.paypal.com/us/cshelp/article/what-is-2-step-verification-and-how-do-i-turn-it-on-help167",
        ),
    ),
    svc("pinterest.com", "Pinterest", true, false, false, None),
    svc("playstation.com", "PlayStation", true, false, true, None),
    svc("porkbun.com", "Porkbun", true, true, false, None),
    svc(
        "proton.me",
        "Proton",
        true,
        true,
        true,
        Some("https://proton.me/support/two-factor-authentication-2fa"),
    ),
    svc("protonmail.com", "Proton Mail", true, true, true, None),
    svc("pypi.org", "PyPI", true, true, false, None),
    svc("railway.app", "Railway", true, false, false, None),
    svc("reddit.com", "Reddit", true, false, false, None),
    svc("redhat.com", "Red Hat", true, true, false, None),
    svc("render.com", "Render", true, false, false, None),
    svc("revolut.com", "Revolut", false, false, true, None),
    svc("robinhood.com", "Robinhood", true, false, true, None),
    svc("roblox.com", "Roblox", true, true, true, None),
    svc("rubygems.org", "RubyGems", true, true, false, None),
    svc("salesforce.com", "Salesforce", true, true, true, None),
    svc("samsung.com", "Samsung", true, false, true, None),
    svc("schwab.com", "Charles Schwab", true, true, false, None),
    svc("sendgrid.com", "SendGrid", true, false, false, None),
    svc("sentry.io", "Sentry", true, true, false, None),
    svc("shopify.com", "Shopify", true, true, true, None),
    svc("slack.com", "Slack", true, false, false, None),
    svc("snapchat.com", "Snapchat", true, false, false, None),
    svc("sony.com", "Sony", true, false, true, None),
    svc("squarespace.com", "Squarespace", true, false, false, None),
    svc(
        "stackexchange.com",
        "Stack Exchange",
        true,
        false,
        false,
        None,
    ),
    svc(
        "stackoverflow.com",
        "Stack Overflow",
        true,
        false,
        false,
        None,
    ),
    svc("steampowered.com", "Steam", true, false, false, None),
    svc("stripe.com", "Stripe", true, true, true, None),
    svc("substack.com", "Substack", true, false, false, None),
    svc("supabase.com", "Supabase", true, false, false, None),
    svc("synology.com", "Synology", true, true, true, None),
    svc("tailscale.com", "Tailscale", true, true, true, None),
    svc("target.com", "Target", true, false, true, None),
    svc("tiktok.com", "TikTok", true, false, true, None),
    svc("trello.com", "Trello", true, true, true, None),
    svc("tuta.com", "Tuta", true, true, false, None),
    svc("twilio.com", "Twilio", true, false, false, None),
    svc("twitch.tv", "Twitch", true, false, false, None),
    svc("twitter.com", "X (Twitter)", true, true, true, None),
    svc("uber.com", "Uber", true, false, true, None),
    svc("ubuntu.com", "Ubuntu One", true, false, false, None),
    svc("vanguard.com", "Vanguard", true, true, false, None),
    svc("vercel.com", "Vercel", true, true, true, None),
    svc("vultr.com", "Vultr", true, true, false, None),
    svc("walmart.com", "Walmart", false, false, true, None),
    svc("wise.com", "Wise", true, false, true, None),
    svc("wordpress.com", "WordPress.com", true, true, true, None),
    svc("x.com", "X", true, true, true, None),
    svc("xbox.com", "Xbox", true, true, true, None),
    svc("yahoo.com", "Yahoo", true, true, true, None),
    svc("yubico.com", "Yubico", true, true, true, None),
    svc("zendesk.com", "Zendesk", true, false, false, None),
    svc("zoho.com", "Zoho", true, true, true, None),
    svc("zoom.us", "Zoom", true, false, true, None),
];

#[cfg(test)]
mod tests {
    use super::*;
    use dern_core::item::{ItemType, UrlBinding, UrlMatchMode};

    #[test]
    fn service_directory_is_sorted_and_unique() {
        let mut prev = "";
        for entry in SERVICE_DIRECTORY {
            assert!(
                entry.domain > prev,
                "SERVICE_DIRECTORY not strictly sorted at {:?}",
                entry.domain
            );
            prev = entry.domain;
        }
    }

    #[test]
    fn service_lookup_uses_psl_and_rejects_spoofed_domains() {
        let gh = lookup_service_support("https://gist.github.com/login").unwrap();
        assert_eq!(gh.domain, "github.com");
        assert!(gh.supports_totp);
        assert!(gh.supports_passkey);

        let aws = lookup_service_support("https://us-east-1.console.aws.amazon.com").unwrap();
        assert_eq!(aws.domain, "aws.amazon.com");

        assert!(lookup_service_support("https://evil-github.com/login").is_none());
        assert!(lookup_service_support("androidapp://com.github.android").is_none());
    }

    #[test]
    fn password_auditor_catches_common_leet_walks_repeats_and_sequences() {
        assert_eq!(audit_password("password").level, StrengthLevel::Weak);
        assert_eq!(audit_password("P@ssw0rd!").level, StrengthLevel::Weak);
        assert!(
            audit_password("P@ssw0rd!")
                .issues
                .contains(&PasswordIssue::CommonDictionaryWord)
        );
        assert!(
            audit_password("myQwerty!99")
                .issues
                .contains(&PasswordIssue::KeyboardWalk)
        );
        assert!(
            audit_password("xxxx9999abcd")
                .issues
                .contains(&PasswordIssue::RepeatedPattern)
        );
        assert!(
            audit_password("myAbcd1234!X")
                .issues
                .contains(&PasswordIssue::SequentialPattern)
        );
        assert_eq!(
            audit_password("k9$mP2!vQ8#zR4@nL7^w").level,
            StrengthLevel::Strong
        );
    }

    /// The first differences of the Thue-Morse sequence, a ternary word with
    /// no square (`xx`) factor, so the repeated-block scan never exits early.
    fn square_free_word(length: usize) -> String {
        let thue_morse = |index: usize| index.count_ones() % 2;
        (0..length)
            .map(|index| match (thue_morse(index + 1), thue_morse(index)) {
                (0, 1) => 'a',
                (1, 0) => 'c',
                _ => 'b',
            })
            .collect()
    }

    #[test]
    fn repeat_pattern_scan_is_bounded_for_long_square_free_passwords() {
        let prefix: Vec<char> = square_free_word(REPEAT_PATTERN_SCAN_LIMIT)
            .chars()
            .collect();
        assert!(!contains_repeat_pattern(&prefix));

        // Unbounded, this scan makes about n^2/4 window comparisons and runs
        // for a very long time.
        let long = square_free_word(50_000);
        let audit = audit_password(&long);
        assert_eq!(audit.length, 50_000);
        assert!(!audit.issues.contains(&PasswordIssue::RepeatedPattern));

        let mut repeated = String::from("k9$mP2!vk9$mP2!v");
        repeated.push_str(&long);
        assert!(
            audit_password(&repeated)
                .issues
                .contains(&PasswordIssue::RepeatedPattern)
        );
    }

    #[test]
    fn reuse_detector_flags_cross_vault_reuse_with_blinded_digests() {
        let v1 =
            VaultRef::parse("at:space/did:plc:alice/academy.rawkode.dern.vault/personal").unwrap();
        let v2 = VaultRef::parse("at:space/did:plc:alice/academy.rawkode.dern.vault/work").unwrap();
        let mut detector = ReuseDetector::new();

        let digest_a = detector.blinded_digest("shared-secret");
        assert_eq!(digest_a, detector.blinded_digest("shared-secret"));
        assert_ne!(
            digest_a,
            ReuseDetector::new().blinded_digest("shared-secret")
        );

        detector.insert(
            AuditedItemLocation {
                vault: v1,
                vault_name: "Personal".into(),
                item_id: "i1".into(),
                item_name: "GitHub".into(),
            },
            "shared-secret",
        );
        detector.insert(
            AuditedItemLocation {
                vault: v2,
                vault_name: "Work".into(),
                item_id: "i2".into(),
                item_name: "GitLab".into(),
            },
            "shared-secret",
        );
        let groups = detector.reuse_groups();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].1.len(), 2);
    }

    #[test]
    fn url_hygiene_flags_http_only_and_missing_https() {
        let mut pt = ItemPlaintext::new("Legacy", ItemType::parse("#Login").unwrap());
        pt.urls = vec![
            UrlBinding {
                url: "http://legacy.example.com/login".into(),
                mode: UrlMatchMode::Domain,
                label: None,
            },
            UrlBinding {
                url: "app.example.org/signin".into(),
                mode: UrlMatchMode::Domain,
                label: None,
            },
            UrlBinding {
                url: "androidapp://com.example.app".into(),
                mode: UrlMatchMode::Exact,
                label: None,
            },
            UrlBinding {
                url: "http://localhost:3000".into(),
                mode: UrlMatchMode::Host,
                label: None,
            },
        ];
        let hits = audit_item_urls(&pt, false);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].kind, UrlIssueKind::InsecureHttpOnly);
        assert_eq!(hits[1].kind, UrlIssueKind::MissingHttpsScheme);
    }

    #[test]
    fn password_auditor_handles_multibyte_utf8_safely() {
        let audit = audit_password("ééqwerty🔐");
        assert!(audit.issues.contains(&PasswordIssue::KeyboardWalk));
        assert_eq!(audit.length, 9);
    }
}
