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

/// The image types an icon may be. SVG is left out: it is a document that
/// can carry scripts and external references.
pub const ICON_CONTENT_TYPES: [&str; 6] = [
    "image/png",
    "image/jpeg",
    "image/gif",
    "image/webp",
    "image/x-icon",
    "image/vnd.microsoft.icon",
];

/// One response to an icon request, as the transport read it. The
/// transport reads at most [`MAX_ICON_BYTES`] + 1 bytes of the body, so an
/// oversized body is seen as one.
#[derive(Debug, Clone, Copy)]
pub struct IconResponse<'a> {
    /// The HTTP status code.
    pub status: u16,
    /// The `Location` header, if any.
    pub location: Option<&'a str>,
    /// The `Content-Type` header, if any.
    pub content_type: Option<&'a str>,
    /// The body, or its first [`MAX_ICON_BYTES`] + 1 bytes.
    pub body: &'a [u8],
}

/// Why an icon fetch ended without an icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconRefusal {
    /// A redirect named a host off [`ICON_REDIRECT_HOSTS`], or was not
    /// `https`.
    RedirectNotAllowed,
    /// More than [`MAX_ICON_REDIRECTS`] redirects.
    TooManyRedirects,
    /// The service did not answer with an icon.
    NotFound,
    /// The answer was not one of [`ICON_CONTENT_TYPES`], or its bytes are
    /// not that image type.
    NotAnImage,
    /// The body was larger than [`MAX_ICON_BYTES`].
    TooLarge,
}

/// What to do after a response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IconStep {
    /// Request this address next: an allowed redirect.
    Follow(Url),
    /// The icon's bytes.
    Done(Vec<u8>),
    /// Stop; there is no icon.
    Refused(IconRefusal),
}

/// One icon fetch, sans IO: the facade sends a `GET` for [`IconFetch::url`]
/// with no cookies, no proxy and no automatic redirects, and hands each
/// response to [`IconFetch::on_response`] until it returns
/// [`IconStep::Done`] or [`IconStep::Refused`]. It only ever asks for the
/// icon service and the redirect hosts.
#[derive(Debug, Clone)]
pub struct IconFetch {
    url: Url,
    redirects: usize,
}

impl IconFetch {
    /// A fetch of the icon service's icon for `host`.
    #[must_use]
    pub fn new(host: &IconHost) -> Self {
        Self {
            url: Url::parse(&icon_service_url(host)).expect("the service URL is valid"),
            redirects: 0,
        }
    }

    /// The address to request now.
    #[must_use]
    pub fn url(&self) -> &Url {
        &self.url
    }

    /// The next step after `response` to a request for [`IconFetch::url`].
    pub fn on_response(&mut self, response: IconResponse<'_>) -> IconStep {
        match response.status {
            301 | 302 | 303 | 307 | 308 => {
                let Some(next) = response
                    .location
                    .and_then(|location| self.url.join(location.trim()).ok())
                else {
                    return IconStep::Refused(IconRefusal::NotFound);
                };
                if !icon_redirect_allowed(&next) {
                    return IconStep::Refused(IconRefusal::RedirectNotAllowed);
                }
                if self.redirects >= MAX_ICON_REDIRECTS {
                    return IconStep::Refused(IconRefusal::TooManyRedirects);
                }
                self.redirects += 1;
                self.url = next;
                IconStep::Follow(self.url.clone())
            }
            200 => match icon_body(response.content_type, response.body) {
                Ok(body) => IconStep::Done(body.to_vec()),
                Err(refusal) => IconStep::Refused(refusal),
            },
            _ => IconStep::Refused(IconRefusal::NotFound),
        }
    }
}

/// `body` if it is an icon of an allowed type and size.
fn icon_body<'a>(content_type: Option<&str>, body: &'a [u8]) -> Result<&'a [u8], IconRefusal> {
    if body.len() > MAX_ICON_BYTES {
        return Err(IconRefusal::TooLarge);
    }
    let media_type = content_type
        .and_then(|value| value.split(';').next())
        .map(|value| value.trim().to_ascii_lowercase())
        .ok_or(IconRefusal::NotAnImage)?;
    if !ICON_CONTENT_TYPES.contains(&media_type.as_str()) || !looks_like_image(body) {
        return Err(IconRefusal::NotAnImage);
    }
    Ok(body)
}

/// Whether `body` starts like a PNG, JPEG, GIF, WebP or ICO image.
fn looks_like_image(body: &[u8]) -> bool {
    body.starts_with(b"\x89PNG\r\n\x1a\n")
        || body.starts_with(&[0xff, 0xd8, 0xff])
        || body.starts_with(b"GIF87a")
        || body.starts_with(b"GIF89a")
        || (body.len() >= 12 && body.starts_with(b"RIFF") && &body[8..12] == b"WEBP")
        || body.starts_with(&[0, 0, 1, 0])
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";

    fn ok(content_type: &str, body: &[u8]) -> IconStep {
        let host = icon_host(["https://example.com"]).unwrap();
        IconFetch::new(&host).on_response(IconResponse {
            status: 200,
            location: None,
            content_type: Some(content_type),
            body,
        })
    }

    fn redirect(fetch: &mut IconFetch, location: &str) -> IconStep {
        fetch.on_response(IconResponse {
            status: 302,
            location: Some(location),
            content_type: None,
            body: &[],
        })
    }

    #[test]
    fn an_icon_is_an_allowed_image_type_within_the_size_limit() {
        assert_eq!(ok("image/png", PNG), IconStep::Done(PNG.to_vec()));
        assert_eq!(
            ok("IMAGE/PNG; charset=binary", PNG),
            IconStep::Done(PNG.to_vec())
        );
        assert_eq!(
            ok("image/svg+xml", b"<svg/>"),
            IconStep::Refused(IconRefusal::NotAnImage)
        );
        assert_eq!(
            ok("text/html", PNG),
            IconStep::Refused(IconRefusal::NotAnImage)
        );
        // The declared type must match the bytes.
        assert_eq!(
            ok("image/png", b"<html>"),
            IconStep::Refused(IconRefusal::NotAnImage)
        );
        let mut oversized = PNG.to_vec();
        oversized.resize(MAX_ICON_BYTES + 1, 0);
        assert_eq!(
            ok("image/png", &oversized),
            IconStep::Refused(IconRefusal::TooLarge)
        );
        let host = icon_host(["https://example.com"]).unwrap();
        assert_eq!(
            IconFetch::new(&host).on_response(IconResponse {
                status: 404,
                location: None,
                content_type: Some("image/png"),
                body: PNG,
            }),
            IconStep::Refused(IconRefusal::NotFound)
        );
    }

    #[test]
    fn redirects_follow_only_the_allowlist_and_at_most_three_times() {
        let host = icon_host(["https://example.com"]).unwrap();
        let mut fetch = IconFetch::new(&host);
        assert_eq!(
            fetch.url().as_str(),
            "https://www.google.com/s2/favicons?domain=example.com&sz=128"
        );
        for _ in 0..MAX_ICON_REDIRECTS {
            assert!(matches!(
                redirect(&mut fetch, "https://t1.gstatic.com/faviconV2?url=x"),
                IconStep::Follow(_)
            ));
        }
        assert_eq!(
            redirect(&mut fetch, "https://t2.gstatic.com/faviconV2"),
            IconStep::Refused(IconRefusal::TooManyRedirects)
        );

        for refused in [
            "https://example.com/favicon.ico",
            "http://t0.gstatic.com/faviconV2",
            "https://169.254.169.254/latest",
            "//evil.example/icon.png",
        ] {
            let mut fetch = IconFetch::new(&host);
            assert_eq!(
                redirect(&mut fetch, refused),
                IconStep::Refused(IconRefusal::RedirectNotAllowed),
                "{refused}"
            );
        }
        // A relative redirect stays on the service.
        let mut fetch = IconFetch::new(&host);
        assert_eq!(
            redirect(&mut fetch, "/s2/favicons?domain=example.com&sz=64"),
            IconStep::Follow(
                Url::parse("https://www.google.com/s2/favicons?domain=example.com&sz=64").unwrap()
            )
        );
    }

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
