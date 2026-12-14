//! Website icons: which host an item's icon may be fetched for, and from
//! where.
//!
//! Icons are off until the user opts in. When on, the host comes only from
//! the item's URL bindings, which other members of a shared vault can
//! write, so it is never contacted itself: only the one icon service is,
//! which would otherwise let a vault member see this device's address or
//! point it at hosts on its local network. Private, loopback, `.local` and
//! IP hosts are refused outright, so their names never leave the device.

use url::{Host, Url};

/// The icon service's host. Nothing else is contacted for an icon, apart
/// from the redirect targets in [`ICON_REDIRECT_HOSTS`].
pub const ICON_SERVICE_HOST: &str = "www.google.com";

/// Hosts the icon service may redirect to.
pub const ICON_REDIRECT_HOSTS: [&str; 5] = [
    ICON_SERVICE_HOST,
    "t0.gstatic.com",
    "t1.gstatic.com",
    "t2.gstatic.com",
    "t3.gstatic.com",
];

/// The most redirects an icon fetch follows.
pub const MAX_ICON_REDIRECTS: usize = 3;

/// The largest icon kept, in bytes.
pub const MAX_ICON_BYTES: usize = 256 * 1024;

/// Top-level names that only resolve on the device, a local or private
/// network, or not on the public internet at all.
const PRIVATE_TOP_LEVEL_NAMES: [&str; 7] = [
    "localhost",
    "local",
    "internal",
    "lan",
    "home",
    "arpa",
    "onion",
];

/// A public host name an icon may be fetched for.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct IconHost(String);

impl IconHost {
    /// The host name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for IconHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// The host to show an icon for, from an item's URL bindings: the first
/// binding with a public `https` host name, without a leading `www.`. Never
/// the item's own fields, and never a private, local or IP host.
pub fn icon_host<'a>(bindings: impl IntoIterator<Item = &'a str>) -> Option<IconHost> {
    bindings.into_iter().find_map(binding_host)
}

fn binding_host(raw: &str) -> Option<IconHost> {
    let url = Url::parse(raw.trim()).ok()?;
    if url.scheme() != "https" {
        return None;
    }
    // IPv4, IPv6 and IPv4-mapped IPv6 literals all parse as addresses.
    let Some(Host::Domain(domain)) = url.host() else {
        return None;
    };
    let mut host = domain.trim_end_matches('.').to_ascii_lowercase();
    if host.len() > 4 && host.starts_with("www.") {
        host.drain(..4);
    }
    is_public_host_name(&host).then_some(IconHost(host))
}

/// Whether `host` (lower case, no trailing dot) is a plausible public host
/// name.
fn is_public_host_name(host: &str) -> bool {
    if host.is_empty()
        || !host
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-')
    {
        return false;
    }
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() < 2 || labels.iter().any(|label| label.is_empty()) {
        return false;
    }
    let top_level = labels[labels.len() - 1];
    !PRIVATE_TOP_LEVEL_NAMES.contains(&top_level)
        && top_level.len() >= 2
        && !top_level.bytes().all(|b| b.is_ascii_digit())
}

/// The icon service's address for `host`.
#[must_use]
pub fn icon_service_url(host: &IconHost) -> String {
    // The host is checked to be letters, digits, dots and hyphens, so it
    // needs no escaping.
    format!("https://{ICON_SERVICE_HOST}/s2/favicons?domain={host}&sz=128")
}

/// Whether an icon fetch may follow a redirect to `location`: https on the
/// default port, no credentials, and a host in [`ICON_REDIRECT_HOSTS`].
#[must_use]
pub fn icon_redirect_allowed(location: &Url) -> bool {
    location.scheme() == "https"
        && location.port().is_none()
        && location.username().is_empty()
        && location.password().is_none()
        && matches!(location.host(), Some(Host::Domain(domain))
            if ICON_REDIRECT_HOSTS.contains(&domain.to_ascii_lowercase().as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(urls: &[&str]) -> Option<String> {
        icon_host(urls.iter().copied()).map(|h| h.as_str().to_owned())
    }

    // Ported from Flutter's `extractPrimaryDomain` tests
    // (`ux_enhancements_test.dart`).
    #[test]
    fn flutter_extract_primary_domain_cases() {
        assert_eq!(
            host(&["https://www.github.com/login"]).as_deref(),
            Some("github.com")
        );
        assert_eq!(
            host(&["https://accounts.google.com:8443/o"]).as_deref(),
            Some("accounts.google.com")
        );
        assert_eq!(host(&["http://localhost:3000"]), None);
        assert_eq!(host(&["https://192.168.1.1"]), None);
        assert_eq!(host(&["vault.internal"]), None);
        assert_eq!(host(&["ssh://10.0.0.5"]), None);
    }

    #[test]
    fn only_https_public_names_are_used() {
        for refused in [
            "http://example.com",
            "androidapp://com.example.app?sha256=00",
            "example.com",
            "https://localhost",
            "https://dev.localhost",
            "https://printer.local",
            "https://nas.lan",
            "https://router.home",
            "https://intranet.internal",
            "https://1.168.192.in-addr.arpa",
            "https://abcdefghijklmnop.onion",
            "https://10.0.0.1",
            "https://[::1]",
            "https://[::ffff:10.0.0.1]",
            "https://intranet",
            "https://www.com",
            "https://example.123",
            "https://example.c",
            "https://exa_mple.com",
            "https://a..b.com",
        ] {
            assert_eq!(host(&[refused]), None, "{refused}");
        }
        assert_eq!(
            host(&["HTTPS://WWW.Example.COM./path"]).as_deref(),
            Some("example.com")
        );
        assert_eq!(
            host(&["https://bücher.example"]).as_deref(),
            Some("xn--bcher-kva.example")
        );
    }

    #[test]
    fn the_first_usable_binding_wins() {
        assert_eq!(
            host(&[
                "https://10.0.0.1",
                "https://example.org",
                "https://example.com"
            ])
            .as_deref(),
            Some("example.org")
        );
        assert_eq!(host(&[]), None);
    }

    #[test]
    fn the_service_url_and_redirects_are_pinned() {
        let host = icon_host(["https://example.com"]).unwrap();
        assert_eq!(
            icon_service_url(&host),
            "https://www.google.com/s2/favicons?domain=example.com&sz=128"
        );
        let allowed = |raw: &str| icon_redirect_allowed(&Url::parse(raw).unwrap());
        assert!(allowed(
            "https://t0.gstatic.com/faviconV2?url=https://example.com"
        ));
        assert!(allowed(
            "https://www.google.com/s2/favicons?domain=example.com"
        ));
        assert!(!allowed("http://t0.gstatic.com/faviconV2"));
        assert!(!allowed("https://t0.gstatic.com:8443/faviconV2"));
        assert!(!allowed("https://user@t0.gstatic.com/faviconV2"));
        assert!(!allowed("https://example.com/favicon.ico"));
        assert!(!allowed("https://169.254.169.254/latest"));
        assert!(!allowed("https://gstatic.com.evil.example/"));
    }
}
