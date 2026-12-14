//! What the Android autofill service needs: the logins this device can
//! read, without their secrets, and which of them fit the app or web page
//! asking.
//!
//! Matching decides which credentials an app is offered, so it is strict:
//!
//! * A web page is only trusted when Android verified the caller as a known
//!   browser; `web_scheme` (`http` or `https`) is required, preventing
//!   HTTPS-to-HTTP credential downgrades.
//! * Subdomain matching checks both hosts against the Public Suffix List
//!   (`psl`) so public or multi-tenant suffixes (`co.uk`, `github.io`,
//!   `pages.dev`) never match sibling sites, requires matching ports, and
//!   never strips `www.` to widen scope to arbitrary subdomains.
//! * An app matches only a login whose `url` names it as
//!   `androidapp://<package>` (optionally pinned with `?sha256=<64-hex>` or
//!   `#sha256=<64-hex>`). A package name is never mapped to a website.

use std::net::{Ipv4Addr, Ipv6Addr};

use dern_core::item::{ItemType, UrlMatchMode};
use futures_util::future::join_all;
use url::{Host, Url};

use crate::items::{UrlBindingEntry, parse_url_mode, url_entries_of};
use crate::{DernClient, Result};

/// The field that holds a login's address.
const URL_FIELD: &str = "url";
/// Fields that can hold a login's user name, in order of preference.
const USERNAME_FIELDS: [&str; 3] = ["username", "email", "user"];
/// The scheme that names an Android app in a `url` field.
const APP_SCHEME: &str = "androidapp://";

/// A login, without its secrets.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LoginEntry {
    /// The vault it is read through (`at:space/...`): for a shared item,
    /// the vault holding its link.
    pub vault: String,
    /// That vault's name.
    pub vault_name: String,
    /// The item's name in that vault.
    pub name: String,
    /// Its user name, if it has one.
    pub username: Option<String>,
    /// Its `url`, if it has one.
    pub url: Option<String>,
    /// Additional URL bindings with explicit match rules.
    pub url_bindings: Vec<UrlBindingEntry>,
}

/// A payment card summary for autofill selection, without its number, CVC,
/// or PIN.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CardEntry {
    /// Vault holding the card item (or its link).
    pub vault: String,
    /// Display name of that vault.
    pub vault_name: String,
    /// Item name.
    pub name: String,
    /// Cardholder name, if present.
    pub holder: Option<String>,
    /// Last 4 digits of the card number for display only.
    pub last4: Option<String>,
    /// Expiry (`MM/YY`), if present.
    pub expiry: Option<String>,
}

/// An identity, passport, or driving licence summary for autofill selection,
/// without sensitive document numbers.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct IdentityEntry {
    /// Vault holding the item (or its link).
    pub vault: String,
    /// Display name of that vault.
    pub vault_name: String,
    /// Item name.
    pub name: String,
    /// Item kind (`#Identity`, `#Passport`, or `#DrivingLicence`).
    pub kind: String,
    /// Person's display name (`firstName lastName` or `givenNames surname`).
    pub full_name: Option<String>,
    /// Non-secret subtitle (such as `email` or `country`).
    pub subtitle: Option<String>,
}

/// A non-secret summary of an item with a TOTP secret, for OS `AutoFill` indexing.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TotpEntry {
    /// Vault holding the item (or its link).
    pub vault: String,
    /// Display name of that vault.
    pub vault_name: String,
    /// Item name.
    pub name: String,
    /// Username, if present.
    pub username: Option<String>,
    /// Primary URL, if present.
    pub url: Option<String>,
    /// Additional URL bindings with explicit match rules.
    pub url_bindings: Vec<UrlBindingEntry>,
}

#[uniffi::export(async_runtime = "tokio")]
impl DernClient {
    /// Every item with a `password` field that this device can read, as
    /// entries without secrets. Shared items are read through their link.
    /// Vaults that fail to verify are left out.
    pub async fn logins(&self) -> Result<Vec<LoginEntry>> {
        let engine = self.engine().await?;
        // Vaults as this device last saw them: autofill must not wait on
        // the network. A fresh install has nothing cached and syncs.
        let mut vaults = engine.trust().known_vaults().await?;
        if vaults.is_empty() {
            vaults = engine.list_vaults().await?;
        }
        let views = join_all(vaults.iter().map(|v| engine.local_items(v))).await;
        let mut out = Vec::new();
        for (vault, view) in vaults.iter().zip(views) {
            let Ok(view) = view else {
                continue;
            };
            for (name, item) in view.items() {
                let pt = if item.plaintext.kind.as_str() == ItemType::LINK {
                    match engine.local_item(vault, name).await {
                        Ok(resolved) => resolved.plaintext,
                        Err(_) => continue,
                    }
                } else {
                    item.plaintext.clone()
                };
                if !pt.fields.contains_key("password") {
                    continue;
                }
                out.push(LoginEntry {
                    vault: vault.to_string(),
                    vault_name: view.name.clone(),
                    name: name.to_owned(),
                    username: USERNAME_FIELDS
                        .iter()
                        .find_map(|k| pt.fields.get(*k).filter(|s| !s.trim().is_empty()))
                        .cloned(),
                    url: pt.fields.get(URL_FIELD).cloned(),
                    url_bindings: url_entries_of(&pt.urls),
                });
            }
        }
        Ok(out)
    }

    /// Every `#CreditCard` item this device can read, without its card number,
    /// CVC, or PIN.
    pub async fn credit_cards(&self) -> Result<Vec<CardEntry>> {
        let engine = self.engine().await?;
        let mut vaults = engine.trust().known_vaults().await?;
        if vaults.is_empty() {
            vaults = engine.list_vaults().await?;
        }
        let views = join_all(vaults.iter().map(|v| engine.local_items(v))).await;
        let mut out = Vec::new();
        for (vault, view) in vaults.iter().zip(views) {
            let Ok(view) = view else {
                continue;
            };
            for (name, item) in view.items() {
                let pt = if item.plaintext.kind.as_str() == ItemType::LINK {
                    match engine.local_item(vault, name).await {
                        Ok(resolved) => resolved.plaintext,
                        Err(_) => continue,
                    }
                } else {
                    item.plaintext.clone()
                };
                if pt.kind.as_str() != "#CreditCard" {
                    continue;
                }
                let digits: String = pt
                    .fields
                    .get("number")
                    .map_or_default(|n| n.chars().filter(char::is_ascii_digit).collect());
                let last4 = (digits.len() >= 4).then(|| digits[digits.len() - 4..].to_owned());
                out.push(CardEntry {
                    vault: vault.to_string(),
                    vault_name: view.name.clone(),
                    name: name.to_owned(),
                    holder: pt.fields.get("holder").cloned(),
                    last4,
                    expiry: pt.fields.get("expiry").cloned(),
                });
            }
        }
        out.sort_by(|a, b| {
            a.name
                .cmp(&b.name)
                .then_with(|| a.vault_name.cmp(&b.vault_name))
        });
        Ok(out)
    }

    /// Every `#Identity`, `#Passport`, and `#DrivingLicence` item this device
    /// can read, without document numbers.
    pub async fn identities(&self) -> Result<Vec<IdentityEntry>> {
        let engine = self.engine().await?;
        let mut vaults = engine.trust().known_vaults().await?;
        if vaults.is_empty() {
            vaults = engine.list_vaults().await?;
        }
        let views = join_all(vaults.iter().map(|v| engine.local_items(v))).await;
        let mut out = Vec::new();
        for (vault, view) in vaults.iter().zip(views) {
            let Ok(view) = view else {
                continue;
            };
            for (name, item) in view.items() {
                let pt = if item.plaintext.kind.as_str() == ItemType::LINK {
                    match engine.local_item(vault, name).await {
                        Ok(resolved) => resolved.plaintext,
                        Err(_) => continue,
                    }
                } else {
                    item.plaintext.clone()
                };
                let kind = pt.kind.as_str();
                if !matches!(kind, "#Identity" | "#Passport" | "#DrivingLicence") {
                    continue;
                }
                let full_name = if kind == "#Identity" {
                    join_non_empty(
                        pt.fields.get("firstName").map(String::as_str),
                        pt.fields.get("lastName").map(String::as_str),
                    )
                } else {
                    join_non_empty(
                        pt.fields.get("givenNames").map(String::as_str),
                        pt.fields.get("surname").map(String::as_str),
                    )
                };
                let subtitle = if kind == "#Identity" {
                    pt.fields
                        .get("email")
                        .or_else(|| pt.fields.get("city"))
                        .cloned()
                } else {
                    pt.fields.get("country").cloned()
                };
                out.push(IdentityEntry {
                    vault: vault.to_string(),
                    vault_name: view.name.clone(),
                    name: name.to_owned(),
                    kind: kind.to_owned(),
                    full_name,
                    subtitle,
                });
            }
        }
        out.sort_by(|a, b| {
            a.name
                .cmp(&b.name)
                .then_with(|| a.vault_name.cmp(&b.vault_name))
        });
        Ok(out)
    }

    /// Every item with a TOTP secret that this device can read, without
    /// exposing the TOTP secret itself, for iOS/Android `AutoFill` OTP indexing.
    pub async fn totp_entries(&self) -> Result<Vec<TotpEntry>> {
        let engine = self.engine().await?;
        let mut vaults = engine.trust().known_vaults().await?;
        if vaults.is_empty() {
            vaults = engine.list_vaults().await?;
        }
        let views = join_all(vaults.iter().map(|v| engine.local_items(v))).await;
        let mut out = Vec::new();
        for (vault, view) in vaults.iter().zip(views) {
            let Ok(view) = view else {
                continue;
            };
            for (name, item) in view.items() {
                let pt = if item.plaintext.kind.as_str() == ItemType::LINK {
                    match engine.local_item(vault, name).await {
                        Ok(resolved) => resolved.plaintext,
                        Err(_) => continue,
                    }
                } else {
                    item.plaintext.clone()
                };
                if !pt.has_totp() {
                    continue;
                }
                out.push(TotpEntry {
                    vault: vault.to_string(),
                    vault_name: view.name.clone(),
                    name: name.to_owned(),
                    username: USERNAME_FIELDS
                        .iter()
                        .find_map(|k| pt.fields.get(*k).filter(|s| !s.trim().is_empty()))
                        .cloned(),
                    url: pt.fields.get(URL_FIELD).cloned(),
                    url_bindings: url_entries_of(&pt.urls),
                });
            }
        }
        out.sort_by(|a, b| {
            a.name
                .cmp(&b.name)
                .then_with(|| a.vault_name.cmp(&b.vault_name))
        });
        Ok(out)
    }

    /// Vaults this account can write to, for saving a new login.
    pub async fn writable_vaults(&self) -> Result<Vec<crate::VaultSummary>> {
        // Picker hints only. Every actual save still checks fresh membership.
        let cached = self.cached_vaults().await.unwrap_or_default();
        let vaults = if cached
            .iter()
            .any(|v| v.role == "owner" || v.role == "writer")
        {
            cached
        } else {
            self.vaults().await?
        };
        Ok(vaults
            .into_iter()
            .filter(|v| v.role == "owner" || v.role == "writer")
            .collect())
    }
}

fn join_non_empty(first: Option<&str>, second: Option<&str>) -> Option<String> {
    let parts: Vec<&str> = [first, second]
        .into_iter()
        .flatten()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// The logins in `entries` that fit a web page on `web_scheme://web_domain`,
/// or else the app `app_package` (verified against `app_cert_sha256s`: an
/// `androidapp://` login must pin a signing certificate, since any app can
/// claim a package name). A verified browser passes `web_domain`
/// and `web_scheme`: the page's origin wins and never falls back to the
/// browser's package.
#[uniffi::export]
#[must_use]
#[allow(clippy::needless_pass_by_value)] // UniFFI passes arguments by value.
pub fn autofill_matches(
    entries: Vec<LoginEntry>,
    web_domain: Option<String>,
    web_scheme: Option<String>,
    app_package: Option<String>,
    app_cert_sha256s: Vec<String>,
) -> Vec<LoginEntry> {
    let has_web_domain = web_domain.as_deref().is_some_and(|d| !d.trim().is_empty());
    let target = if has_web_domain {
        let Some(origin) = parse_page_origin(
            web_domain.as_deref().unwrap_or_default(),
            web_scheme.as_deref(),
        ) else {
            return Vec::new();
        };
        Target::Web(origin)
    } else if let Some(package) = app_package
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        let certs: Vec<String> = app_cert_sha256s
            .iter()
            .filter_map(|c| normalize_sha256(c))
            .collect();
        Target::App {
            package: package.to_owned(),
            certs,
        }
    } else {
        return Vec::new();
    };

    let mut out: Vec<LoginEntry> = entries
        .into_iter()
        .filter(|e| {
            // The primary `url` field matches in domain mode only when no
            // binding names it: importers copy the first binding's URL into
            // the field, and that binding's own mode (host, exact, never)
            // must not be widened to domain.
            let primary = e.url.as_deref().is_some_and(|url| {
                !primary_url_is_bound(url, &e.url_bindings)
                    && target.accepts_with_mode(url, UrlMatchMode::Domain)
            });
            let bound = e.url_bindings.iter().any(|b| {
                parse_url_mode(&b.mode).is_ok_and(|mode| target.accepts_with_mode(&b.url, mode))
            });
            primary || bound
        })
        .collect();
    out.sort_by(|a, b| {
        a.name
            .cmp(&b.name)
            .then_with(|| a.vault_name.cmp(&b.vault_name))
    });
    out
}

/// The logins in `entries` saved for the app `app_package` only through an
/// `androidapp://` binding with no signing-certificate pin, as importers from
/// other password managers create them. [`autofill_matches`] never returns
/// these, since any app can claim a package name: a caller may offer them
/// only behind a confirmation that then pins the binding to the app's
/// certificate. Logins that already match the app are left out.
#[uniffi::export]
#[must_use]
#[allow(clippy::needless_pass_by_value)] // UniFFI passes arguments by value.
pub fn autofill_unpinned_app_matches(
    entries: Vec<LoginEntry>,
    app_package: String,
    app_cert_sha256s: Vec<String>,
) -> Vec<LoginEntry> {
    let package = app_package.trim();
    if package.is_empty() {
        return Vec::new();
    }
    let certs: Vec<String> = app_cert_sha256s
        .iter()
        .filter_map(|c| normalize_sha256(c))
        .collect();
    let unpinned_for_package = |url: &str| {
        parse_app_binding(url).is_some_and(|(pkg, pins)| pkg == package && pins.is_empty())
    };
    let mut out: Vec<LoginEntry> = entries
        .into_iter()
        .filter(|e| {
            let primary = e.url.as_deref().is_some_and(|url| {
                !primary_url_is_bound(url, &e.url_bindings) && unpinned_for_package(url)
            });
            let bound = e.url_bindings.iter().any(|b| {
                parse_url_mode(&b.mode).is_ok_and(|mode| mode != UrlMatchMode::Never)
                    && unpinned_for_package(&b.url)
            });
            let pinned = e.url_bindings.iter().any(|b| {
                parse_url_mode(&b.mode).is_ok_and(|mode| mode != UrlMatchMode::Never)
                    && app_matches(package, &certs, &b.url)
            }) || e
                .url
                .as_deref()
                .is_some_and(|url| app_matches(package, &certs, url));
            (primary || bound) && !pinned
        })
        .collect();
    out.sort_by(|a, b| {
        a.name
            .cmp(&b.name)
            .then_with(|| a.vault_name.cmp(&b.vault_name))
    });
    out
}

/// Whether `url` is the URL (or the web origin) of one of `bindings`, so the
/// binding's match mode governs it rather than domain mode.
fn primary_url_is_bound(url: &str, bindings: &[UrlBindingEntry]) -> bool {
    let url = url.trim();
    let origin = parse_saved_origin(url);
    bindings.iter().any(|binding| {
        let bound = binding.url.trim();
        bound == url || (origin.is_some() && parse_saved_origin(bound) == origin)
    })
}

/// A suggested item name and `url` for saving a login from `web_domain` /
/// `web_scheme` or `app_package` pinned to `app_cert_sha256`. Without a valid
/// certificate the app gets a name but no `url`: an unpinned
/// `androidapp://` binding would never match, and would name any app that
/// reuses the package.
#[uniffi::export]
#[must_use]
#[allow(clippy::needless_pass_by_value)] // UniFFI passes arguments by value.
pub fn autofill_save_target(
    web_domain: Option<String>,
    web_scheme: Option<String>,
    app_package: Option<String>,
    app_cert_sha256: Option<String>,
) -> SaveTarget {
    if let Some(domain) = web_domain
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty())
        && let Some(origin) = parse_save_origin(domain, web_scheme.as_deref())
    {
        return SaveTarget {
            name: origin.display_host(),
            url: origin.format_origin(),
        };
    }
    let package = app_package.as_deref().map_or_default(str::trim).to_owned();
    if package.is_empty() {
        return SaveTarget {
            name: String::new(),
            url: String::new(),
        };
    }
    let url = app_cert_sha256
        .as_deref()
        .and_then(normalize_sha256)
        .map_or_else(String::new, |sha| {
            format!("{APP_SCHEME}{package}?sha256={sha}")
        });
    SaveTarget { name: package, url }
}

/// Where a new login is saved from.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SaveTarget {
    /// A name for the item.
    pub name: String,
    /// Its `url`.
    pub url: String,
}

enum Target {
    Web(WebOrigin),
    App { package: String, certs: Vec<String> },
}

impl Target {
    fn accepts_with_mode(&self, url: &str, mode: UrlMatchMode) -> bool {
        if mode == UrlMatchMode::Never {
            return false;
        }
        match self {
            Self::Web(page) => parse_saved_origin(url).is_some_and(|saved| match mode {
                UrlMatchMode::Domain => web_origin_matches(page, &saved),
                UrlMatchMode::Host | UrlMatchMode::Exact | UrlMatchMode::StartsWith => {
                    web_origin_exact_host_matches(page, &saved)
                }
                UrlMatchMode::Never => false,
            }),
            Self::App { package, certs } => app_matches(package, certs, url),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum WebHost {
    Domain(String),
    Ipv4(Ipv4Addr),
    Ipv6(Ipv6Addr),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WebOrigin {
    scheme: String,
    host: WebHost,
    port: u16,
}

impl WebOrigin {
    fn display_host(&self) -> String {
        match &self.host {
            WebHost::Domain(d) => d.clone(),
            WebHost::Ipv4(ip) => ip.to_string(),
            WebHost::Ipv6(ip) => ip.to_string(),
        }
    }

    fn format_origin(&self) -> String {
        let host = match &self.host {
            WebHost::Domain(d) => d.clone(),
            WebHost::Ipv4(ip) => ip.to_string(),
            WebHost::Ipv6(ip) => format!("[{ip}]"),
        };
        let default = default_port(&self.scheme);
        if Some(self.port) == default {
            format!("{}://{host}", self.scheme)
        } else {
            format!("{}://{host}:{}", self.scheme, self.port)
        }
    }
}

fn default_port(scheme: &str) -> Option<u16> {
    match scheme {
        "http" => Some(80),
        "https" => Some(443),
        _ => None,
    }
}

fn normalize_http_scheme(s: &str) -> Option<String> {
    let lower = s.trim().to_ascii_lowercase();
    matches!(lower.as_str(), "http" | "https").then_some(lower)
}

fn extract_origin_from_url(parsed: &Url) -> Option<WebOrigin> {
    let scheme = normalize_http_scheme(parsed.scheme())?;
    let port = parsed.port_or_known_default()?;
    let host = match parsed.host()? {
        Host::Domain(d) => {
            let norm = d.trim_end_matches('.').to_ascii_lowercase();
            if norm.is_empty() || norm.contains("..") {
                return None;
            }
            WebHost::Domain(norm)
        }
        Host::Ipv4(ip) => WebHost::Ipv4(ip),
        Host::Ipv6(ip) => WebHost::Ipv6(ip),
    };
    Some(WebOrigin { scheme, host, port })
}

fn parse_authority_with_scheme(domain: &str, scheme: &str) -> Option<WebOrigin> {
    let domain = domain.trim();
    if domain.is_empty()
        || domain.chars().any(|c| {
            c.is_whitespace() || c.is_control() || matches!(c, '/' | '?' | '#' | '@' | '\\')
        })
    {
        return None;
    }
    let parsed = Url::parse(&format!("{scheme}://{domain}")).ok()?;
    if !parsed.username().is_empty()
        || parsed.password().is_some()
        || (parsed.path() != "/" && !parsed.path().is_empty())
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return None;
    }
    extract_origin_from_url(&parsed)
}

/// Parses a live page origin for matching: requires explicit `http` or `https`
/// scheme (from `raw_scheme`, or embedded in `raw_domain` when `raw_scheme`
/// is `None` or identical) so unknown/non-web schemes fail closed.
fn parse_page_origin(raw_domain: &str, raw_scheme: Option<&str>) -> Option<WebOrigin> {
    let domain = raw_domain.trim();
    if domain.is_empty() {
        return None;
    }
    let scheme_arg = match raw_scheme.map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) => Some(normalize_http_scheme(s)?),
        None => None,
    };
    if domain.contains("://") {
        let parsed = Url::parse(domain).ok()?;
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return None;
        }
        let origin = extract_origin_from_url(&parsed)?;
        if let Some(s) = scheme_arg
            && origin.scheme != s
        {
            return None;
        }
        Some(origin)
    } else {
        let scheme = scheme_arg?;
        parse_authority_with_scheme(domain, &scheme)
    }
}

/// Parses a page origin for `autofill_save_target`. Rejects non-http(s)
/// schemes; defaults to `https` only if no scheme was reported at all.
fn parse_save_origin(raw_domain: &str, raw_scheme: Option<&str>) -> Option<WebOrigin> {
    let domain = raw_domain.trim();
    if domain.is_empty() {
        return None;
    }
    let scheme_arg = match raw_scheme.map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) => Some(normalize_http_scheme(s)?),
        None => None,
    };
    if domain.contains("://") {
        let parsed = Url::parse(domain).ok()?;
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return None;
        }
        let origin = extract_origin_from_url(&parsed)?;
        if let Some(s) = scheme_arg
            && origin.scheme != s
        {
            return None;
        }
        Some(origin)
    } else {
        let scheme = scheme_arg.unwrap_or_else(|| "https".to_owned());
        parse_authority_with_scheme(domain, &scheme)
    }
}

fn parse_saved_origin(url: &str) -> Option<WebOrigin> {
    let parsed = Url::parse(url.trim()).ok()?;
    extract_origin_from_url(&parsed)
}

fn web_origin_matches(page: &WebOrigin, saved: &WebOrigin) -> bool {
    let scheme_port_ok = match (page.scheme.as_str(), saved.scheme.as_str()) {
        ("https", "https") | ("http", "http") => page.port == saved.port,
        // Never downgrade https -> http. Only allow http -> https upgrade when
        // both use their standard default ports.
        ("https", "http") => page.port == 443 && saved.port == 80,
        // Never downgrade https -> http or accept unknown schemes.
        _ => false,
    };
    if !scheme_port_ok {
        return false;
    }
    match (&page.host, &saved.host) {
        (WebHost::Ipv4(a), WebHost::Ipv4(b)) => a == b,
        (WebHost::Ipv6(a), WebHost::Ipv6(b)) => a == b,
        (WebHost::Domain(p), WebHost::Domain(s)) => domain_fits(p, s),
        _ => false,
    }
}

fn web_origin_exact_host_matches(page: &WebOrigin, saved: &WebOrigin) -> bool {
    let scheme_port_ok = match (page.scheme.as_str(), saved.scheme.as_str()) {
        ("https", "https") | ("http", "http") => page.port == saved.port,
        ("https", "http") => page.port == 443 && saved.port == 80,
        _ => false,
    };
    if !scheme_port_ok {
        return false;
    }
    page.host == saved.host
}

/// Checks whether a page on `page` may use a login saved for `saved`.
///
/// Uses the Public Suffix List so public suffixes (`com`, `co.uk`,
/// `github.io`, `pages.dev`) can never match sibling sites or any subdomain,
/// and never strips `www.` to widen scope.
fn domain_fits(page: &str, saved: &str) -> bool {
    if page == "localhost" && saved == "localhost" {
        return true;
    }
    let Some(page_etld1) = psl::domain_str(page) else {
        return false;
    };
    let Some(saved_etld1) = psl::domain_str(saved) else {
        return false;
    };
    if page_etld1 != saved_etld1 {
        return false;
    }
    page == saved
        || page
            .strip_suffix(saved)
            .is_some_and(|prefix| prefix.ends_with('.'))
}

fn normalize_sha256(s: &str) -> Option<String> {
    let compact: String = s
        .trim()
        .chars()
        .filter(|c| *c != ':')
        .map(|c| c.to_ascii_lowercase())
        .collect();
    (compact.len() == 64 && compact.bytes().all(|b| b.is_ascii_hexdigit())).then_some(compact)
}

/// The package and the normalized certificate pins of an `androidapp://`
/// binding, or `None` when `saved_url` is not one or carries a malformed pin.
fn parse_app_binding(saved_url: &str) -> Option<(&str, Vec<String>)> {
    let rest = saved_url.trim().strip_prefix(APP_SCHEME)?;
    let (authority_and_path, suffix) = match rest.find(['?', '#']) {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, ""),
    };
    let pkg = authority_and_path.trim_end_matches('/');
    if pkg.is_empty() || pkg.contains('/') {
        return None;
    }
    let mut pins = Vec::new();
    if let Some(after_q) = suffix.strip_prefix('?') {
        let query = after_q.split('#').next().unwrap_or(after_q);
        for (k, v) in url::form_urlencoded::parse(query.as_bytes()) {
            if k.eq_ignore_ascii_case("sha256") {
                pins.push(normalize_sha256(&v)?);
            }
        }
    }
    if let Some((_, frag)) = suffix.split_once('#') {
        for (k, v) in url::form_urlencoded::parse(frag.as_bytes()) {
            if k.eq_ignore_ascii_case("sha256") {
                pins.push(normalize_sha256(&v)?);
            }
        }
    }
    Some((pkg, pins))
}

fn app_matches(target_pkg: &str, target_certs: &[String], saved_url: &str) -> bool {
    let Some((pkg, pins)) = parse_app_binding(saved_url) else {
        return false;
    };
    if pkg != target_pkg {
        return false;
    }
    // A package name alone proves nothing: any app can claim it. Without a
    // pinned signing certificate the login is offered only behind a
    // confirmation that pins it (`autofill_unpinned_app_matches`).
    if pins.is_empty() {
        return false;
    }
    pins.iter().any(|pin| target_certs.iter().any(|c| c == pin))
}

#[cfg(test)]
mod tests {
    use super::*;

    const CERT_A: &str = "f0fd6c5b410f25cb25c3b53346c8972fae30f8ee7411df910480ad6b2d60db83";
    const CERT_B: &str = "a78b62a5165b4494b2fead9e76a280d22d937fee6251aece599446b2ea319b04";

    fn entry(name: &str, url: &str) -> LoginEntry {
        LoginEntry {
            vault: "at:space/did:plc:aaaaaaaaaaaaaaaaaaaaaaaa/academy.rawkode.dern.vault/personal"
                .into(),
            vault_name: "Personal".into(),
            name: name.into(),
            username: Some("me".into()),
            url: Some(url.into()),
            url_bindings: vec![],
        }
    }

    fn names(found: &[LoginEntry]) -> Vec<String> {
        found.iter().map(|e| e.name.clone()).collect()
    }

    fn all() -> Vec<LoginEntry> {
        vec![
            entry("github", "https://github.com/login"),
            entry("www_only", "https://www.example.com/login"),
            entry("google", "https://accounts.google.com"),
            entry("evil", "https://github.com.evil.example"),
            entry("plain", "http://example.org"),
            entry("port_8443", "https://app.example.net:8443/login"),
            entry("local_8080", "http://localhost:8080"),
            entry("alice_gh", "https://alice.github.io"),
            entry("bare_ghio", "https://github.io"),
            entry("bare_couk", "https://co.uk"),
            entry("bare_pages", "https://pages.dev"),
            entry("app", "androidapp://com.example.bank"),
            entry(
                "app_pinned",
                &format!("androidapp://com.example.pinned?sha256={CERT_A}"),
            ),
            entry(
                "app_pinned_frag",
                &format!("androidapp://com.example.frag#sha256={CERT_B}"),
            ),
            entry("ftp", "ftp://github.com"),
            entry("tld", "https://com"),
        ]
    }

    #[test]
    fn pages_match_their_host_and_subdomains_over_https() {
        let m = |d: &str| {
            names(&autofill_matches(
                all(),
                Some(d.into()),
                Some("https".into()),
                None,
                vec![],
            ))
            .join(",")
        };
        assert_eq!(m("github.com"), "github");
        assert_eq!(m("www.github.com"), "github");
        assert_eq!(m("gist.github.com"), "github");
        assert_eq!(m("GITHUB.COM."), "github");
        assert_eq!(m("https://github.com/x"), "github");
        // http saved login upgrades safely to standard https page.
        assert_eq!(m("example.org"), "plain");
    }

    #[test]
    fn blocks_https_to_http_downgrade_and_unknown_or_bad_schemes() {
        let m = |d: &str, s: Option<&str>| {
            names(&autofill_matches(
                all(),
                Some(d.into()),
                s.map(str::to_owned),
                Some("com.android.chrome".into()),
                vec![CERT_A.into()],
            ))
        };
        // Plain http page MUST NOT match https://github.com!
        assert_eq!(m("github.com", Some("http")), Vec::<String>::new());
        // Plain http page matches http://example.org.
        assert_eq!(m("example.org", Some("http")), ["plain"]);
        // Missing scheme fails closed (never falls back to browser package).
        assert_eq!(m("github.com", None), Vec::<String>::new());
        // Non-http(s) scheme fails closed.
        assert_eq!(m("github.com", Some("file")), Vec::<String>::new());
        assert_eq!(m("github.com", Some("data")), Vec::<String>::new());
    }

    #[test]
    fn psl_blocks_public_and_multi_tenant_suffixes() {
        let m = |d: &str| {
            names(&autofill_matches(
                all(),
                Some(d.into()),
                Some("https".into()),
                None,
                vec![],
            ))
        };
        assert_eq!(m("bob.github.io"), Vec::<String>::new());
        assert_eq!(m("github.io"), Vec::<String>::new());
        assert_eq!(m("docs.alice.github.io"), ["alice_gh"]);
        assert_eq!(m("bank.co.uk"), Vec::<String>::new());
        assert_eq!(m("co.uk"), Vec::<String>::new());
        assert_eq!(m("evil.pages.dev"), Vec::<String>::new());
        assert_eq!(m("pages.dev"), Vec::<String>::new());
        assert_eq!(m("example.com"), Vec::<String>::new());
    }

    #[test]
    fn does_not_strip_www_to_widen_scope() {
        let m = |d: &str| {
            names(&autofill_matches(
                all(),
                Some(d.into()),
                Some("https".into()),
                None,
                vec![],
            ))
        };
        assert_eq!(m("www.example.com"), ["www_only"]);
        assert_eq!(m("sub.example.com"), Vec::<String>::new());
        assert_eq!(m("example.com"), Vec::<String>::new());
    }

    #[test]
    fn port_aware_matching_enforced() {
        let m = |d: &str, s: &str| {
            names(&autofill_matches(
                all(),
                Some(d.into()),
                Some(s.into()),
                None,
                vec![],
            ))
        };
        assert_eq!(m("app.example.net:8443", "https"), ["port_8443"]);
        assert_eq!(m("app.example.net", "https"), Vec::<String>::new());
        assert_eq!(m("app.example.net:9443", "https"), Vec::<String>::new());
        assert_eq!(m("localhost:8080", "http"), ["local_8080"]);
        assert_eq!(m("localhost:9090", "http"), Vec::<String>::new());
        assert_eq!(m("localhost", "https"), Vec::<String>::new());
    }

    #[test]
    fn lookalike_and_parent_domains_do_not_match() {
        let m = |d: &str| {
            names(&autofill_matches(
                all(),
                Some(d.into()),
                Some("https".into()),
                None,
                vec![],
            ))
        };
        assert_eq!(m("notgithub.com"), Vec::<String>::new());
        assert_eq!(m("github.com.evil.example"), ["evil"]);
        assert!(
            m("google.com").is_empty(),
            "a parent domain is not offered a subdomain's login"
        );
        assert_eq!(m("evil.example"), Vec::<String>::new());
    }

    #[test]
    fn apps_match_package_and_certificate_pins() {
        let m = |p: &str, certs: Vec<&str>| {
            names(&autofill_matches(
                all(),
                None,
                None,
                Some(p.into()),
                certs.into_iter().map(str::to_owned).collect(),
            ))
        };
        // An unpinned binding matches no app, whatever its certificate.
        assert_eq!(m("com.example.bank", vec![]), Vec::<String>::new());
        assert_eq!(m("com.example.bank", vec![CERT_A]), Vec::<String>::new());
        assert_eq!(m("com.example", vec![]), Vec::<String>::new());
        assert_eq!(m("com.github.android", vec![]), Vec::<String>::new());

        // Cert-pinned app matches only when APK SHA-256 matches.
        assert_eq!(m("com.example.pinned", vec![CERT_A]), ["app_pinned"]);
        assert_eq!(m("com.example.pinned", vec![CERT_B]), Vec::<String>::new());
        assert_eq!(m("com.example.pinned", vec![]), Vec::<String>::new());
        assert_eq!(
            m("com.example.frag", vec![&CERT_B.to_ascii_uppercase()]),
            ["app_pinned_frag"]
        );
    }

    #[test]
    fn unpinned_app_logins_are_listed_only_for_confirmation() {
        let m = |p: &str, certs: Vec<&str>| {
            names(&autofill_unpinned_app_matches(
                all(),
                p.into(),
                certs.into_iter().map(str::to_owned).collect(),
            ))
        };
        assert_eq!(m("com.example.bank", vec![]), ["app"]);
        assert_eq!(m("com.example.bank", vec![CERT_A]), ["app"]);
        assert_eq!(m("com.example", vec![]), Vec::<String>::new());
        assert_eq!(m(" ", vec![]), Vec::<String>::new());
        // Pinned bindings are never listed: they match or they do not.
        assert_eq!(m("com.example.pinned", vec![CERT_B]), Vec::<String>::new());

        // A login already pinned to this app is a match, not a candidate.
        let mut remembered = entry("remembered", "androidapp://com.example.bank");
        remembered.url_bindings = vec![UrlBindingEntry {
            url: format!("androidapp://com.example.bank?sha256={CERT_A}"),
            mode: "exact".into(),
            label: None,
        }];
        let found = autofill_unpinned_app_matches(
            vec![remembered.clone()],
            "com.example.bank".into(),
            vec![CERT_A.into()],
        );
        assert_eq!(names(&found), Vec::<String>::new());
        let found = autofill_unpinned_app_matches(
            vec![remembered],
            "com.example.bank".into(),
            vec![CERT_B.into()],
        );
        assert_eq!(names(&found), ["remembered"]);

        // A never-mode binding is not offered at all.
        let mut never = entry("never", "https://example.com");
        never.url_bindings = vec![UrlBindingEntry {
            url: "androidapp://com.example.bank".into(),
            mode: "never".into(),
            label: None,
        }];
        let found = autofill_unpinned_app_matches(vec![never], "com.example.bank".into(), vec![]);
        assert_eq!(names(&found), Vec::<String>::new());
    }

    #[test]
    fn a_browser_page_wins_over_the_browser_package() {
        let found = autofill_matches(
            all(),
            Some("github.com".into()),
            Some("https".into()),
            Some("com.example.bank".into()),
            vec![],
        );
        assert_eq!(names(&found), ["github"]);
    }

    #[test]
    fn nothing_matches_without_a_target() {
        assert_eq!(
            autofill_matches(all(), None, None, None, vec![]),
            Vec::<LoginEntry>::new()
        );
        assert_eq!(
            autofill_matches(all(), Some(" ".into()), None, Some(String::new()), vec![]),
            Vec::<LoginEntry>::new()
        );
    }

    #[test]
    fn save_targets_preserve_scheme_www_port_and_cert_pin() {
        assert_eq!(
            autofill_save_target(
                Some("www.GitHub.com".into()),
                Some("https".into()),
                Some("com.android.chrome".into()),
                Some(CERT_A.into()),
            ),
            SaveTarget {
                name: "www.github.com".into(),
                url: "https://www.github.com".into()
            }
        );
        assert_eq!(
            autofill_save_target(
                Some("example.org".into()),
                Some("http".into()),
                Some("com.android.chrome".into()),
                None,
            ),
            SaveTarget {
                name: "example.org".into(),
                url: "http://example.org".into()
            }
        );
        assert_eq!(
            autofill_save_target(
                None,
                None,
                Some("com.example.bank".into()),
                Some(CERT_A.into()),
            ),
            SaveTarget {
                name: "com.example.bank".into(),
                url: format!("androidapp://com.example.bank?sha256={CERT_A}"),
            }
        );
        assert_eq!(
            autofill_save_target(None, None, Some("com.example.bank".into()), None),
            SaveTarget {
                name: "com.example.bank".into(),
                url: String::new(),
            }
        );
        assert_eq!(
            autofill_save_target(
                None,
                None,
                Some("com.example.bank".into()),
                Some("not-a-digest".into()),
            )
            .url,
            ""
        );
    }

    #[test]
    fn primary_url_does_not_widen_its_own_binding_mode() {
        let with = |url: &str, mode: &str| LoginEntry {
            url_bindings: vec![UrlBindingEntry {
                url: url.into(),
                mode: mode.into(),
                label: None,
            }],
            ..entry("imported", url)
        };
        let m = |e: &LoginEntry, domain: &str| {
            names(&autofill_matches(
                vec![e.clone()],
                Some(domain.into()),
                Some("https".into()),
                None,
                vec![],
            ))
        };
        // A never binding copied into `url` is never offered.
        let never = with("https://intranet.example.com", "never");
        assert_eq!(m(&never, "intranet.example.com"), Vec::<String>::new());
        assert_eq!(m(&never, "evil.intranet.example.com"), Vec::<String>::new());
        // A host binding copied into `url` is not offered on subdomains.
        let host = with("https://auth.example.com/login", "host");
        assert_eq!(m(&host, "auth.example.com"), ["imported"]);
        assert_eq!(m(&host, "tenant.auth.example.com"), Vec::<String>::new());
        // The same origin with another path still follows the binding.
        let other_path = LoginEntry {
            url: Some("https://auth.example.com/".into()),
            ..host.clone()
        };
        assert_eq!(
            m(&other_path, "tenant.auth.example.com"),
            Vec::<String>::new()
        );
        // A primary url that no binding names keeps domain matching.
        let extra = LoginEntry {
            url: Some("https://primary.example.org".into()),
            ..host
        };
        assert_eq!(m(&extra, "www.primary.example.org"), ["imported"]);
    }

    #[test]
    fn url_bindings_respect_match_modes() {
        let e = LoginEntry {
            vault: "at:space/did:plc:aaaaaaaaaaaaaaaaaaaaaaaa/academy.rawkode.dern.vault/personal"
                .into(),
            vault_name: "Personal".into(),
            name: "multi".into(),
            username: Some("alice".into()),
            url: None,
            url_bindings: vec![
                UrlBindingEntry {
                    url: "https://never.example.com".into(),
                    mode: "never".into(),
                    label: None,
                },
                UrlBindingEntry {
                    url: "https://auth.example.com".into(),
                    mode: "host".into(),
                    label: Some("SSO".into()),
                },
                UrlBindingEntry {
                    url: "https://corp.org".into(),
                    mode: "domain".into(),
                    label: None,
                },
            ],
        };
        // Never mode does not match.
        assert_eq!(
            autofill_matches(
                vec![e.clone()],
                Some("never.example.com".into()),
                Some("https".into()),
                None,
                vec![],
            ),
            Vec::<LoginEntry>::new()
        );
        // Host mode matches exact host, not subdomains.
        assert_eq!(
            names(&autofill_matches(
                vec![e.clone()],
                Some("auth.example.com".into()),
                Some("https".into()),
                None,
                vec![],
            )),
            ["multi"]
        );
        assert_eq!(
            autofill_matches(
                vec![e.clone()],
                Some("sub.auth.example.com".into()),
                Some("https".into()),
                None,
                vec![],
            ),
            Vec::<LoginEntry>::new()
        );
        // Domain mode matches subdomains.
        assert_eq!(
            names(&autofill_matches(
                vec![e],
                Some("portal.corp.org".into()),
                Some("https".into()),
                None,
                vec![],
            )),
            ["multi"]
        );
    }

    #[tokio::test]
    #[allow(clippy::too_many_lines)] // full offline keyring + Turso snapshot setup for TOTP index
    async fn totp_entries_lists_items_with_totp_without_exposing_secrets() {
        use dern_core::crypto::VerifyingKey;
        use dern_core::device::{DeviceEvent, DeviceState};
        use dern_core::engine::{Engine, ItemInput, PERSONAL_SKEY};
        use dern_core::fsm::StateMachine as _;
        use dern_core::keys::{DeviceKind, LocalIdentity};
        use dern_core::nsid;
        use dern_core::ports::memory::{MemoryNetwork, MemoryTrust};
        use dern_core::ports::{Directory as _, SystemClock, VaultTransport as _};
        use dern_core::vault::VaultRef;
        use dern_store::{AccountProfile, OAuthSession, SessionConfig};
        use std::collections::BTreeMap;

        let dir = tempfile::tempdir().unwrap();
        let mem = MemoryNetwork::new();
        let did = "did:plc:alicetotpaaaaaaaaaaaaaaa";
        let (mem_engine, _) = Engine::test_account(
            mem.client(did, "alice.test"),
            MemoryTrust::default(),
            SystemClock,
            "iphone",
        )
        .await
        .unwrap();
        let device = mem_engine.identity().device.clone();
        let vref = VaultRef::parse(&format!(
            "at:space/{did}/{}/{PERSONAL_SKEY}",
            nsid::VAULT_SPACE
        ))
        .unwrap();
        mem_engine
            .put_item(
                &vref,
                ItemInput {
                    name: "GitHub".into(),
                    kind: ItemType::parse("#Login").unwrap(),
                    fields: BTreeMap::from([
                        ("username".into(), "alice".into()),
                        ("password".into(), "pw-1".into()),
                        ("url".into(), "https://github.com".into()),
                        ("totp".into(), "JBSWY3DPEHPK3PXP".into()),
                    ]),
                    notes: None,
                },
            )
            .await
            .unwrap();
        mem_engine
            .put_item(
                &vref,
                ItemInput {
                    name: "Plain Login".into(),
                    kind: ItemType::parse("#Login").unwrap(),
                    fields: BTreeMap::from([
                        ("username".into(), "bob".into()),
                        ("password".into(), "pw-2".into()),
                        ("url".into(), "https://example.org".into()),
                    ]),
                    notes: None,
                },
            )
            .await
            .unwrap();
        let _ = mem_engine.open_vault(&vref).await.unwrap();
        let snap = mem
            .client(did, "alice.test")
            .snapshot(&vref, None)
            .await
            .unwrap();
        let recs = mem
            .client(did, "alice.test")
            .account_records(did)
            .await
            .unwrap();
        let root_vk = VerifyingKey::from_bytes(&recs.root.as_ref().unwrap().root_key).unwrap();

        let client = DernClient::new(dir.path().to_string_lossy().into_owned());
        let prot = crate::Protection::Passphrase {
            passphrase: "pass".into(),
        };
        let mut contents = client.keyring(&prot).unwrap().load().unwrap();
        let state = DeviceState::Fresh
            .handle(DeviceEvent::InitAccount {
                did: did.into(),
                device: device.id(),
            })
            .unwrap()
            .0;
        let id = LocalIdentity {
            did: did.into(),
            device,
            kind: DeviceKind::Full,
            name: "iphone".into(),
            account: None,
        };
        let session = SessionConfig {
            pds: "https://pds.example".into(),
            identifier: "alice.test".into(),
            password: String::new(),
            plc: crate::PLC.into(),
            oauth: Some(OAuthSession {
                did: did.into(),
                pds: "https://pds.example".into(),
                issuer: "https://pds.example".into(),
                token_endpoint: "https://pds.example/oauth/token".into(),
                revocation_endpoint: None,
                client_id: "http://localhost".into(),
                dpop_key: "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE".into(),
                refresh_token: "rt".into(),
                access_token: None,
                expires_at: None,
            }),
        };
        contents
            .add_profile(AccountProfile::new(
                "Personal",
                did,
                Some(id),
                state,
                Some(session),
            ))
            .unwrap();
        contents.switch_profile(did).unwrap();
        {
            let store = client.store(&contents).await.unwrap();
            store.pin_root(did, &root_vk).await.unwrap();
            store.cache_account(did, &recs).await.unwrap();
            store.remember_vault(&vref).await.unwrap();
            store.cache_snapshot(&snap).await.unwrap();
        }
        client.keyring(&prot).unwrap().save(&contents).unwrap();
        client.unlock(prot).await.unwrap();

        let entries = client.totp_entries().await.unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "GitHub");
        assert_eq!(entries[0].username.as_deref(), Some("alice"));
    }
}
