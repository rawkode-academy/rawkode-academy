//! Which logins fit the app or web page asking, and when a secret may be
//! released to it.
//!
//! Matching decides which credentials an app is offered, so it is strict:
//!
//! * A web page is only trusted when the platform verified the caller as a
//!   known browser; the page's scheme (`http` or `https`) is required,
//!   preventing HTTPS-to-HTTP credential downgrades.
//! * Subdomain matching checks both hosts against the Public Suffix List
//!   (`psl`) so public or multi-tenant suffixes (`co.uk`, `github.io`,
//!   `pages.dev`) never match sibling sites, requires matching ports, and
//!   never strips `www.` to widen scope.
//! * An app matches only a login whose `url` names it as
//!   `androidapp://<package>` pinned with `?sha256=<64-hex>` or
//!   `#sha256=<64-hex>`. A package name is never mapped to a website, and an
//!   unpinned binding never matches: it is offered only behind a
//!   confirmation that pins it. The user can also always allow an app a
//!   login does not fit ([`app_pin`]), which adds such a pinned binding to
//!   that login; a browser is never allowed this way.
//!
//! [`release_allowed`] applies the same rules when a secret is about to be
//! filled, so the release check and the list the user saw cannot diverge.

use std::net::{Ipv4Addr, Ipv6Addr};

pub use dern_core::item::UrlMatchMode;
use url::{Host, Url};

use crate::browsers::trusted_browser;

/// The scheme that names an Android app in a `url` field.
pub const APP_SCHEME: &str = "androidapp://";

/// One of a login's URL bindings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UrlBinding<'a> {
    /// The bound URL or app URI.
    pub url: &'a str,
    /// Its match mode, or `None` when the stored mode is not one Dern
    /// knows; such a binding never matches.
    pub mode: Option<UrlMatchMode>,
}

/// The addresses of one login, without its secrets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoginUrls<'a> {
    /// The login's primary `url` field.
    pub primary: Option<&'a str>,
    /// Its URL bindings.
    pub bindings: &'a [UrlBinding<'a>],
}

/// Whether `login` fits `target`.
///
/// The primary `url` field matches in domain mode only when no binding
/// names it: importers copy the first binding's URL into the field, and
/// that binding's own mode (host, exact, never) must not be widened to
/// domain.
#[must_use]
pub fn login_matches(target: &AutofillTarget, login: &LoginUrls<'_>) -> bool {
    let primary = login.primary.is_some_and(|url| {
        !primary_url_is_bound(url, login.bindings)
            && target.accepts_with_mode(url, UrlMatchMode::Domain)
    });
    let bound = login.bindings.iter().any(|b| {
        b.mode
            .is_some_and(|mode| target.accepts_with_mode(b.url, mode))
    });
    primary || bound
}

/// Whether `login` names the app `app_package` only through an
/// `androidapp://` binding with no signing-certificate pin, as importers
/// from other password managers create them, and does not already match
/// the app. [`login_matches`] never accepts these, since any app can claim
/// a package name: a caller may offer them only behind a confirmation that
/// then pins the binding to the app's certificate.
#[must_use]
pub fn login_matches_unpinned_app(
    app_package: &str,
    app_cert_sha256s: &[String],
    login: &LoginUrls<'_>,
) -> bool {
    let package = app_package.trim();
    if package.is_empty() {
        return false;
    }
    let certs = normalize_certs(app_cert_sha256s);
    let unpinned_for_package = |url: &str| {
        parse_app_binding(url).is_some_and(|(pkg, pins)| pkg == package && pins.is_empty())
    };
    let usable = |b: &UrlBinding<'_>| b.mode.is_some_and(|mode| mode != UrlMatchMode::Never);
    let primary = login
        .primary
        .is_some_and(|url| !primary_url_is_bound(url, login.bindings) && unpinned_for_package(url));
    let bound = login
        .bindings
        .iter()
        .any(|b| usable(b) && unpinned_for_package(b.url));
    let pinned = login
        .bindings
        .iter()
        .any(|b| usable(b) && app_matches(package, &certs, b.url))
        || login
            .primary
            .is_some_and(|url| app_matches(package, &certs, url));
    (primary || bound) && !pinned
}

/// Why an app cannot be always allowed to receive a login.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinRefusal {
    /// The target is a web page, or names no valid app package.
    NotAnApp,
    /// Dern cannot see the app's signing certificate, so it could not tell
    /// the app from another that reuses its package name.
    NoCertificate,
    /// The app is a browser: allowing it would allow every site it shows.
    Browser,
}

impl std::fmt::Display for PinRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NotAnApp => "only an app can be always allowed",
            Self::NoCertificate => "the app's signing certificate is not known",
            Self::Browser => "a browser can show any website, so it cannot be always allowed",
        })
    }
}

impl std::error::Error for PinRefusal {}

/// The binding that always allows the app `target` to receive a login:
/// `androidapp://<package>?sha256=<cert>`, which [`login_matches`] then
/// accepts for that app and for no other that reuses the package name.
///
/// A browser is refused, since the binding would let every site it shows
/// have the login: any package on the trusted-browser table, whatever its
/// certificate, and any app the platform reports as one
/// (`opens_any_website`).
pub fn app_pin(target: &AutofillTarget, opens_any_website: bool) -> Result<String, PinRefusal> {
    let AutofillTarget::App { package, certs } = target else {
        return Err(PinRefusal::NotAnApp);
    };
    if !is_valid_app_package(package) {
        return Err(PinRefusal::NotAnApp);
    }
    if opens_any_website || trusted_browser(package).is_some() {
        return Err(PinRefusal::Browser);
    }
    let cert = certs.first().ok_or(PinRefusal::NoCertificate)?;
    Ok(format!("{APP_SCHEME}{package}?sha256={cert}"))
}

/// Where a new login is saved from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveTarget {
    /// A name for the item.
    pub name: String,
    /// Its `url`.
    pub url: String,
}

/// A suggested item name and `url` for saving a login from `web_domain` /
/// `web_scheme` or `app_package` pinned to `app_cert_sha256`. Without a
/// valid certificate the app gets a name but no `url`: an unpinned
/// `androidapp://` binding would never match, and would name any app that
/// reuses the package.
#[must_use]
pub fn save_target(
    web_domain: Option<&str>,
    web_scheme: Option<&str>,
    app_package: Option<&str>,
    app_cert_sha256: Option<&str>,
) -> SaveTarget {
    if let Some(domain) = web_domain.map(str::trim).filter(|d| !d.is_empty()) {
        return match parse_save_origin(domain, web_scheme) {
            Some(origin) => SaveTarget {
                name: origin.display_host(),
                url: origin.format_origin(),
            },
            None => SaveTarget {
                name: String::new(),
                url: String::new(),
            },
        };
    }
    let package = app_package.map_or_default(str::trim);
    if !is_valid_app_package(package) {
        return SaveTarget {
            name: String::new(),
            url: String::new(),
        };
    }
    let url = app_cert_sha256
        .and_then(normalize_sha256)
        .map_or_else(String::new, |sha| {
            format!("{APP_SCHEME}{package}?sha256={sha}")
        });
    SaveTarget {
        name: package.to_owned(),
        url,
    }
}

pub(crate) fn is_valid_app_package(package: &str) -> bool {
    !package.is_empty()
        && !package.starts_with('.')
        && !package.ends_with('.')
        && !package.contains("..")
        && package
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.')
}

/// A confirmation the user gave in the client to release a login that does
/// not match the target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OverrideConfirmation {
    /// The user picked this login by hand for the target in front of them
    /// and confirmed filling it there.
    ManualFill,
    /// The user confirmed returning the value to the app that asked through
    /// process-text, which has no verified target.
    ProcessText,
    /// The user confirmed filling a payment card into a page served over
    /// plain `http`, where the number travels unencrypted.
    InsecurePage,
}

/// Why a login was not released.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// There is no verified target to fill, and no process-text
    /// confirmation.
    NoTarget,
    /// The login does not fit the target, and the user has not confirmed
    /// filling it anyway.
    ConfirmationRequired,
    /// The target is a page served over plain `http`, and the user has not
    /// confirmed filling a card into it.
    InsecurePage,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NoTarget => "no verified app or site to fill",
            Self::ConfirmationRequired => "this login is not saved for this app or site",
            Self::InsecurePage => "this page is not encrypted (http)",
        })
    }
}

impl std::error::Error for Refusal {}

/// Whether the secret of `login` may be released to `target`. It may when
/// the login fits the target by the rules the client used to list it; a
/// login that does not fit needs the user's confirmation, which the caller
/// records.
pub fn release_allowed(
    login: &LoginUrls<'_>,
    target: Option<&AutofillTarget>,
    confirmation: Option<OverrideConfirmation>,
) -> Result<(), Refusal> {
    match (target, confirmation) {
        (_, Some(OverrideConfirmation::ProcessText)) => Ok(()),
        (Some(target), _) if login_matches(target, login) => Ok(()),
        (Some(_), Some(OverrideConfirmation::ManualFill)) => Ok(()),
        (Some(_), None | Some(OverrideConfirmation::InsecurePage)) => {
            Err(Refusal::ConfirmationRequired)
        }
        (None, _) => Err(Refusal::NoTarget),
    }
}

/// Whether a payment card may be released to `target`. Cards carry no
/// address, so any verified target may receive one, but a page served over
/// plain `http` needs the user's [`OverrideConfirmation::InsecurePage`]. With
/// no verified target only a process-text confirmation releases it.
pub fn card_release_allowed(
    target: Option<&AutofillTarget>,
    confirmation: Option<OverrideConfirmation>,
) -> Result<(), Refusal> {
    match (target, confirmation) {
        (_, Some(OverrideConfirmation::ProcessText)) => Ok(()),
        (None, _) => Err(Refusal::NoTarget),
        (Some(target), confirmation) => {
            if target.is_insecure_page() && confirmation != Some(OverrideConfirmation::InsecurePage)
            {
                Err(Refusal::InsecurePage)
            } else {
                Ok(())
            }
        }
    }
}

/// Whether an identity (an address, passport or driving licence) may be
/// released to `target`: to any verified target, or with no verified
/// target only after a process-text confirmation.
pub fn identity_release_allowed(
    target: Option<&AutofillTarget>,
    confirmation: Option<OverrideConfirmation>,
) -> Result<(), Refusal> {
    match (target, confirmation) {
        (_, Some(OverrideConfirmation::ProcessText)) | (Some(_), _) => Ok(()),
        (None, _) => Err(Refusal::NoTarget),
    }
}

/// Whether `url` is the URL (or the web origin) of one of `bindings`, so the
/// binding's match mode governs it rather than domain mode.
fn primary_url_is_bound(url: &str, bindings: &[UrlBinding<'_>]) -> bool {
    let url = url.trim();
    let origin = parse_saved_origin(url);
    bindings.iter().any(|binding| {
        let bound = binding.url.trim();
        bound == url || (origin.is_some() && parse_saved_origin(bound) == origin)
    })
}

/// The valid certificate digests in `certs`, normalised.
fn normalize_certs(certs: &[String]) -> Vec<String> {
    certs.iter().filter_map(|c| normalize_sha256(c)).collect()
}

/// Who is asking for a login.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AutofillTarget {
    /// A page in a browser Android verified, at this origin.
    Web(WebOrigin),
    /// An app, by package and its signing-certificate SHA-256 digests.
    App {
        /// The package name.
        package: String,
        /// Its signing certificates, normalised to lower-case hex.
        certs: Vec<String>,
    },
}

impl AutofillTarget {
    /// The target of a request: the page `web_scheme://web_domain` when a
    /// verified browser gives one (it wins, and never falls back to the
    /// browser's package), else the app `app_package` with its
    /// certificates. `None` when neither is usable; nothing matches then.
    #[must_use]
    pub fn from_request(
        web_domain: Option<&str>,
        web_scheme: Option<&str>,
        app_package: Option<&str>,
        app_cert_sha256s: &[String],
    ) -> Option<Self> {
        if web_domain.is_some_and(|d| !d.trim().is_empty()) {
            let origin = parse_page_origin(web_domain.unwrap_or_default(), web_scheme)?;
            return Some(Self::Web(origin));
        }
        let package = app_package.map(str::trim).filter(|p| !p.is_empty())?;
        Some(Self::App {
            package: package.to_owned(),
            certs: normalize_certs(app_cert_sha256s),
        })
    }

    /// Whether the target is a page served over plain `http`.
    #[must_use]
    pub fn is_insecure_page(&self) -> bool {
        matches!(self, Self::Web(origin) if origin.scheme == "http")
    }

    /// The target as the user should see it: the page's origin, or the
    /// app's package name.
    #[must_use]
    pub fn display(&self) -> String {
        match self {
            Self::Web(origin) => origin.format_origin(),
            Self::App { package, .. } => package.clone(),
        }
    }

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

/// The host of a web origin.
#[derive(Debug, Clone, PartialEq, Eq)]
enum WebHost {
    Domain(String),
    Ipv4(Ipv4Addr),
    Ipv6(Ipv6Addr),
}

/// A web page's origin: scheme, host and port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebOrigin {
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

    fn web(domain: &str) -> AutofillTarget {
        AutofillTarget::from_request(Some(domain), Some("https"), None, &[]).unwrap()
    }

    fn primary(url: &str) -> LoginUrls<'_> {
        LoginUrls {
            primary: Some(url),
            bindings: &[],
        }
    }

    #[test]
    fn a_page_target_wins_and_never_falls_back_to_the_browser_package() {
        let certs = vec![CERT_A.to_owned()];
        assert!(matches!(
            AutofillTarget::from_request(Some("github.com"), Some("https"), Some("x"), &certs),
            Some(AutofillTarget::Web(_))
        ));
        assert_eq!(
            AutofillTarget::from_request(Some("github.com"), None, Some("x"), &certs),
            None
        );
        assert!(matches!(
            AutofillTarget::from_request(Some("  "), None, Some(" com.example "), &certs),
            Some(AutofillTarget::App { package, .. }) if package == "com.example"
        ));
        assert_eq!(AutofillTarget::from_request(None, None, None, &certs), None);
    }

    #[test]
    fn release_follows_the_match_rules() {
        let github = web("github.com");
        let login = primary("https://github.com/login");
        assert_eq!(release_allowed(&login, Some(&github), None), Ok(()));
        // A downgrade, another site or a lookalike is refused unless the
        // user confirmed it.
        for target in [
            AutofillTarget::from_request(Some("github.com"), Some("http"), None, &[]).unwrap(),
            web("gitlab.com"),
            web("github.com.evil.example"),
            web("github.com:8443"),
        ] {
            assert_eq!(
                release_allowed(&login, Some(&target), None),
                Err(Refusal::ConfirmationRequired),
                "{target:?}"
            );
            assert_eq!(
                release_allowed(
                    &login,
                    Some(&target),
                    Some(OverrideConfirmation::ManualFill)
                ),
                Ok(())
            );
        }
        assert_eq!(release_allowed(&login, None, None), Err(Refusal::NoTarget));
        assert_eq!(
            release_allowed(&login, None, Some(OverrideConfirmation::ManualFill)),
            Err(Refusal::NoTarget)
        );
        assert_eq!(
            release_allowed(&login, None, Some(OverrideConfirmation::ProcessText)),
            Ok(())
        );
    }

    #[test]
    fn an_unpinned_app_binding_is_never_released_without_confirmation() {
        let bank = AutofillTarget::from_request(
            None,
            None,
            Some("com.example.bank"),
            &[CERT_A.to_owned()],
        )
        .unwrap();
        let unpinned = primary("androidapp://com.example.bank");
        assert_eq!(
            release_allowed(&unpinned, Some(&bank), None),
            Err(Refusal::ConfirmationRequired)
        );
        assert!(login_matches_unpinned_app(
            "com.example.bank",
            &[CERT_A.to_owned()],
            &unpinned
        ));
        let pinned_url = format!("androidapp://com.example.bank?sha256={CERT_A}");
        let pinned = primary(&pinned_url);
        assert_eq!(release_allowed(&pinned, Some(&bank), None), Ok(()));
        assert!(!login_matches_unpinned_app(
            "com.example.bank",
            &[CERT_A.to_owned()],
            &pinned
        ));
    }

    #[test]
    fn an_app_pin_fits_only_that_app_and_leaves_the_website_as_it_was() {
        let certs = vec![CERT_A.to_uppercase()];
        let app = |package: &str, certs: &[String]| {
            AutofillTarget::from_request(None, None, Some(package), certs).unwrap()
        };
        let bank = app("com.example.bank", &certs);
        let pin = app_pin(&bank, false).unwrap();
        assert_eq!(
            pin,
            format!("androidapp://com.example.bank?sha256={CERT_A}")
        );

        let bindings = [UrlBinding {
            url: &pin,
            mode: Some(UrlMatchMode::Exact),
        }];
        let login = LoginUrls {
            primary: Some("https://bank.example"),
            bindings: &bindings,
        };
        assert_eq!(release_allowed(&login, Some(&bank), None), Ok(()));
        assert!(login_matches(&web("bank.example"), &login));
        for lookalike in [
            app("com.example.bank", &["ab".repeat(32)]),
            app("com.example.bank", &[]),
            app("com.example.bank.evil", &certs),
            app("com.example.other", &certs),
        ] {
            assert_eq!(
                release_allowed(&login, Some(&lookalike), None),
                Err(Refusal::ConfirmationRequired),
                "{lookalike:?}"
            );
        }
    }

    #[test]
    fn a_browser_a_page_or_an_app_with_no_certificate_is_never_pinned() {
        let certs = vec![CERT_A.to_owned()];
        let app = |package: &str, certs: &[String]| {
            AutofillTarget::from_request(None, None, Some(package), certs).unwrap()
        };
        assert_eq!(
            app_pin(&web("bank.example"), false),
            Err(PinRefusal::NotAnApp)
        );
        for package in [
            "com.example.bank?sha256=00",
            "com.example/bank",
            "..",
            "a b",
        ] {
            assert_eq!(
                app_pin(&app(package, &certs), false),
                Err(PinRefusal::NotAnApp),
                "{package}"
            );
        }
        for bad in [vec![], vec!["not a digest".to_owned()]] {
            assert_eq!(
                app_pin(&app("com.example.bank", &bad), false),
                Err(PinRefusal::NoCertificate)
            );
        }
        // On the table by name, whoever signed it, or a browser the
        // platform reports.
        let other = vec!["ab".repeat(32)];
        for (package, certs, reported) in [
            ("com.android.chrome", &certs, false),
            ("com.android.chrome", &other, false),
            ("com.example.browser", &certs, true),
        ] {
            assert_eq!(
                app_pin(&app(package, certs), reported),
                Err(PinRefusal::Browser),
                "{package}"
            );
        }
    }

    #[test]
    fn an_insecure_page_confirmation_never_releases_a_login() {
        let login = primary("https://github.com");
        assert_eq!(
            release_allowed(
                &login,
                Some(&web("gitlab.com")),
                Some(OverrideConfirmation::InsecurePage)
            ),
            Err(Refusal::ConfirmationRequired)
        );
    }

    #[test]
    fn a_card_needs_a_target_and_a_confirmation_for_an_http_page() {
        let secure = web("shop.example");
        let insecure =
            AutofillTarget::from_request(Some("shop.example"), Some("http"), None, &[]).unwrap();
        let app = AutofillTarget::from_request(None, None, Some("com.shop"), &[]).unwrap();
        assert!(insecure.is_insecure_page());
        assert!(!secure.is_insecure_page());
        assert!(!app.is_insecure_page());
        assert_eq!(card_release_allowed(Some(&secure), None), Ok(()));
        assert_eq!(card_release_allowed(Some(&app), None), Ok(()));
        assert_eq!(
            card_release_allowed(Some(&insecure), None),
            Err(Refusal::InsecurePage)
        );
        assert_eq!(
            card_release_allowed(Some(&insecure), Some(OverrideConfirmation::ManualFill)),
            Err(Refusal::InsecurePage)
        );
        assert_eq!(
            card_release_allowed(Some(&insecure), Some(OverrideConfirmation::InsecurePage)),
            Ok(())
        );
        assert_eq!(card_release_allowed(None, None), Err(Refusal::NoTarget));
        assert_eq!(
            card_release_allowed(None, Some(OverrideConfirmation::ProcessText)),
            Ok(())
        );
        assert_eq!(identity_release_allowed(Some(&insecure), None), Ok(()));
        assert_eq!(identity_release_allowed(None, None), Err(Refusal::NoTarget));
        assert_eq!(
            identity_release_allowed(None, Some(OverrideConfirmation::ManualFill)),
            Err(Refusal::NoTarget)
        );
        assert_eq!(
            identity_release_allowed(None, Some(OverrideConfirmation::ProcessText)),
            Ok(())
        );
        assert_eq!(insecure.display(), "http://shop.example");
        assert_eq!(app.display(), "com.shop");
    }

    #[test]
    fn a_binding_with_an_unknown_mode_never_matches() {
        let bindings = [UrlBinding {
            url: "https://github.com",
            mode: None,
        }];
        let login = LoginUrls {
            primary: Some("https://github.com"),
            bindings: &bindings,
        };
        assert!(!login_matches(&web("github.com"), &login));
    }

    #[test]
    fn save_target_never_falls_back_on_bad_web_domain_and_validates_package() {
        let cert = "ab".repeat(32);
        // Invalid web domain must return empty, never fall back to the browser package.
        let empty = save_target(
            Some("javascript:alert(1)"),
            None,
            Some("com.browser.app"),
            Some(&cert),
        );
        assert_eq!(empty.name, "");
        assert_eq!(empty.url, "");

        let scheme_mismatch = save_target(
            Some("https://bank.example"),
            Some("http"),
            Some("com.browser.app"),
            Some(&cert),
        );
        assert_eq!(scheme_mismatch.url, "");

        // Malformed package names are rejected instead of corrupting the URI.
        for bad_pkg in [
            "",
            "com.app?sha256=dead",
            "com.app#frag",
            "com/app",
            ".com.app",
        ] {
            let out = save_target(None, None, Some(bad_pkg), Some(&cert));
            assert_eq!(out.name, "", "{bad_pkg}");
            assert_eq!(out.url, "", "{bad_pkg}");
        }

        let valid = save_target(None, None, Some("com.example.bank_1"), Some(&cert));
        assert_eq!(valid.name, "com.example.bank_1");
        assert_eq!(
            valid.url,
            format!("androidapp://com.example.bank_1?sha256={cert}")
        );
    }
}
