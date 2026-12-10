//! Endpoint validation, SSRF protection and hardened HTTP client helpers.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use rand::RngCore as _;
use rand::rngs::OsRng;
use reqwest::header::HeaderMap;
use sough_core::{Error, Result};
use url::{Host, Url};

/// Maximum response body size for DID documents and OAuth metadata/tokens (1 MiB).
pub(crate) const MAX_IDENTITY_BODY_BYTES: usize = 1024 * 1024;
/// Maximum response body size for `/.well-known/atproto-did` (16 KiB).
pub(crate) const MAX_ATPROTO_DID_BYTES: usize = 16 * 1024;
/// Maximum response body size for XRPC queries and procedures (16 MiB).
pub(crate) const MAX_XRPC_BODY_BYTES: usize = 16 * 1024 * 1024;
/// Maximum RSS/Atom feed body size (10 MiB).
pub(crate) const MAX_FEED_BODY_BYTES: usize = 10 * 1024 * 1024;
/// Maximum downloaded podcast episode size (512 MiB).
pub(crate) const MAX_AUDIO_DOWNLOAD_BYTES: u64 = 512 * 1024 * 1024;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);
const MAX_RETRY_AFTER: Duration = Duration::from_secs(5);

/// Returns `true` if `url` is an explicit local-loopback `http://` URL
/// (`localhost`, `127.0.0.1`, or `[::1]`) without userinfo.
#[must_use]
pub fn is_loopback_http(url: &str) -> bool {
    let Ok(parsed) = Url::parse(url) else {
        return false;
    };
    parsed.scheme() == "http"
        && parsed.username().is_empty()
        && parsed.password().is_none()
        && is_loopback_host(&parsed)
}

fn is_loopback_host(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(ip)) => ip == Ipv4Addr::LOCALHOST,
        Some(Host::Ipv6(ip)) => ip == Ipv6Addr::LOCALHOST,
        None => false,
    }
}

/// Returns `true` if `ip` belongs to a non-public, loopback, private,
/// link-local, metadata, or reserved address range.
#[must_use]
pub(crate) fn is_forbidden_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_forbidden_ipv4(v4),
        IpAddr::V6(v6) => is_forbidden_ipv6(v6),
    }
}

fn is_forbidden_ipv4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    ip.is_unspecified()
        || o[0] == 0
        || ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_multicast()
        || ip.is_broadcast()
        || ip.is_documentation()
        || (o[0] == 100 && (o[1] & 0b1100_0000) == 64)
        || (o[0] == 192 && o[1] == 0 && o[2] == 0)
        || (o[0] == 198 && (o[1] & 0b1111_1110) == 18)
        || o[0] >= 240
}

fn is_forbidden_ipv6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_forbidden_ipv4(v4);
    }
    if let Some(v4) = ip.to_ipv4() {
        return is_forbidden_ipv4(v4);
    }
    let s = ip.segments();
    ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_multicast()
        || (s[0] & 0xfe00) == 0xfc00
        || (s[0] & 0xffc0) == 0xfe80
        || (s[0] & 0xffc0) == 0xfec0
        || (s[0] == 0x2001 && s[1] == 0x0db8)
        || (s[0] == 0x2001 && s[1] == 0x0002 && s[2] == 0)
        || (s[0] == 0x2001 && s[1] == 0)
        || s[0] == 0x2002
        || (s[0] == 0x0100 && s[1] == 0 && s[2] == 0 && s[3] == 0)
        || (s[0] == 0x0064 && s[1] == 0xff9b)
}

/// Returns `true` if `host` is a reserved local or internal hostname.
#[must_use]
pub(crate) fn is_forbidden_hostname(host: &str) -> bool {
    let trimmed = host.trim_end_matches('.');
    if trimmed.is_empty() || trimmed.bytes().any(|b| b.is_ascii_control() || b == b' ') {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    lower == "localhost"
        || lower == "metadata"
        || (lower.contains('.')
            && matches!(
                lower.rsplit('.').next(),
                Some("localhost" | "local" | "internal" | "arpa" | "home" | "lan")
            ))
}

fn check_host_ssrf(what: &'static str, url: &Url, allow_insecure_local: bool) -> Result<()> {
    let Some(host) = url.host() else {
        return Err(Error::malformed(what, "missing host"));
    };
    match host {
        Host::Ipv4(ip) => {
            if !(allow_insecure_local && ip == Ipv4Addr::LOCALHOST)
                && is_forbidden_ip(IpAddr::V4(ip))
            {
                return Err(Error::Protocol(format!(
                    "{what} points to a forbidden IP address"
                )));
            }
        }
        Host::Ipv6(ip) => {
            if !(allow_insecure_local && ip == Ipv6Addr::LOCALHOST)
                && is_forbidden_ip(IpAddr::V6(ip))
            {
                return Err(Error::Protocol(format!(
                    "{what} points to a forbidden IP address"
                )));
            }
        }
        Host::Domain(domain) => {
            if !(allow_insecure_local && domain.eq_ignore_ascii_case("localhost"))
                && is_forbidden_hostname(domain)
            {
                return Err(Error::Protocol(format!(
                    "{what} points to a forbidden local hostname"
                )));
            }
        }
    }
    Ok(())
}

/// Validates an ATProto service/XRPC URL against HTTPS, userinfo, fragment and SSRF rules.
pub(crate) fn checked_url(what: &'static str, url: &Url, allow_insecure_local: bool) -> Result<()> {
    if !url.username().is_empty() || url.password().is_some() {
        return Err(Error::Protocol(format!("{what} must not include userinfo")));
    }
    if url.fragment().is_some() {
        return Err(Error::Protocol(format!(
            "{what} must not include a fragment"
        )));
    }
    let loopback = is_loopback_host(url);
    match url.scheme() {
        "https" => {}
        "http" if allow_insecure_local && loopback => {}
        _ => {
            return Err(Error::Protocol(format!("{what} must use https: {url}")));
        }
    }
    check_host_ssrf(what, url, allow_insecure_local)
}

/// Validates a public RSS/podcast feed or audio enclosure URL (`http` or `https`
/// on non-private hosts, preventing SSRF).
pub fn checked_feed_url(raw: &str, allow_insecure_local: bool) -> Result<Url> {
    let url = Url::parse(raw.trim()).map_err(|e| Error::malformed("feed url", e))?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(Error::Protocol("feed url must not include userinfo".into()));
    }
    match url.scheme() {
        "https" | "http" => {}
        _ => return Err(Error::Protocol("feed url must use http or https".into())),
    }
    check_host_ssrf("feed url", &url, allow_insecure_local)?;
    Ok(url)
}

/// Parses and validates an endpoint URL against HTTPS and SSRF rules.
pub fn checked_endpoint(what: &'static str, s: &str, allow_insecure_local: bool) -> Result<Url> {
    let url = Url::parse(s).map_err(|e| Error::malformed(what, e))?;
    checked_url(what, &url, allow_insecure_local)?;
    Ok(url)
}

/// Parses and validates a base service URL (no query string or dot-segments).
pub fn checked_base_url(what: &'static str, s: &str, allow_insecure_local: bool) -> Result<Url> {
    let url = checked_endpoint(what, s, allow_insecure_local)?;
    if url.query().is_some() {
        return Err(Error::Protocol(format!(
            "{what} base URL must not include a query"
        )));
    }
    if url
        .path_segments()
        .is_some_and(|mut segs| segs.any(|s| s == ".." || s == "."))
    {
        return Err(Error::Protocol(format!(
            "{what} base URL must not contain dot path segments"
        )));
    }
    Ok(url)
}

pub(crate) struct SsrfDnsResolver {
    pub(crate) allow_insecure_local: bool,
}

impl SsrfDnsResolver {
    async fn resolve_checked_port(
        &self,
        host: &str,
        port: u16,
    ) -> std::result::Result<Vec<SocketAddr>, String> {
        let allow_local = self.allow_insecure_local;
        if allow_local && host.eq_ignore_ascii_case("localhost") {
            let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host, port))
                .await
                .map_err(|e| format!("dns lookup failed for {host}: {e}"))?
                .filter(|a| a.ip().is_loopback())
                .collect();
            if addrs.is_empty() {
                return Err("localhost did not resolve to a loopback address".into());
            }
            return Ok(addrs);
        }
        if is_forbidden_hostname(host) {
            return Err(format!("refusing forbidden local hostname: {host}"));
        }
        let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host, port))
            .await
            .map_err(|e| format!("dns lookup failed for {host}: {e}"))?
            .collect();
        if addrs.is_empty() {
            return Err(format!("dns lookup returned no addresses for {host}"));
        }
        if !allow_local && addrs.iter().any(|a| is_forbidden_ip(a.ip())) {
            return Err(format!("refusing forbidden IP address resolved for {host}"));
        }
        Ok(addrs)
    }

    async fn resolve_checked(
        &self,
        host: String,
    ) -> std::result::Result<reqwest::dns::Addrs, String> {
        let addrs = self.resolve_checked_port(&host, 0).await?;
        let iter: reqwest::dns::Addrs = Box::new(addrs.into_iter());
        Ok(iter)
    }
}

impl reqwest::dns::Resolve for SsrfDnsResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_owned();
        let allow_insecure_local = self.allow_insecure_local;
        Box::pin(async move {
            let resolver = SsrfDnsResolver {
                allow_insecure_local,
            };
            resolver.resolve_checked(host).await.map_err(
                |e| -> Box<dyn std::error::Error + Send + Sync> {
                    std::io::Error::new(std::io::ErrorKind::PermissionDenied, e).into()
                },
            )
        })
    }
}

/// Builds a hardened `reqwest::Client` with no redirects, timeouts and SSRF DNS guard.
pub(crate) fn build_http_client(
    allow_insecure_local: bool,
) -> std::result::Result<reqwest::Client, String> {
    build_http_client_with_timeout(allow_insecure_local, REQUEST_TIMEOUT)
}

pub(crate) fn build_download_client(
    allow_insecure_local: bool,
) -> std::result::Result<reqwest::Client, String> {
    build_http_client_with_timeout(allow_insecure_local, DOWNLOAD_TIMEOUT)
}

fn build_http_client_with_timeout(
    allow_insecure_local: bool,
    timeout: Duration,
) -> std::result::Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(concat!(
            "Sough/",
            env!("CARGO_PKG_VERSION"),
            " (+https://sough.rawkode.academy)"
        ))
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(timeout)
        .dns_resolver(Arc::new(SsrfDnsResolver {
            allow_insecure_local,
        }))
        .build()
        .map_err(|e| e.to_string())
}

pub(crate) async fn read_bounded_bytes(
    what: &str,
    mut res: reqwest::Response,
    max_bytes: usize,
) -> Result<(reqwest::StatusCode, HeaderMap, Vec<u8>)> {
    let status = res.status();
    let headers = res.headers().clone();
    if let Some(len) = res.content_length()
        && usize::try_from(len).is_ok_and(|n| n > max_bytes)
    {
        return Err(Error::port(
            "network",
            format!("{what}: response body exceeds {max_bytes} bytes"),
        ));
    }
    let mut buf = Vec::new();
    while let Some(chunk) = res
        .chunk()
        .await
        .map_err(|e| Error::port("network", format!("{what}: {e}")))?
    {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err(Error::port(
                "network",
                format!("{what}: response body exceeds {max_bytes} bytes"),
            ));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok((status, headers, buf))
}

pub(crate) async fn read_bounded(
    what: &str,
    res: reqwest::Response,
    max_bytes: usize,
) -> Result<crate::xrpc::Response> {
    let (status, headers, buf) = read_bounded_bytes(what, res, max_bytes).await?;
    let text = String::from_utf8(buf).map_err(|e| Error::malformed("http response body", e))?;
    Ok(crate::xrpc::Response {
        status,
        headers,
        text,
    })
}

#[must_use]
pub(crate) fn is_transient_status(status: reqwest::StatusCode) -> bool {
    status == reqwest::StatusCode::TOO_MANY_REQUESTS
        || matches!(status.as_u16(), 500 | 502 | 503 | 504)
}

#[must_use]
pub(crate) fn transient_backoff(attempt: u32, headers: &HeaderMap) -> Duration {
    if let Some(retry_after) = headers
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
    {
        return Duration::from_secs(retry_after).min(MAX_RETRY_AFTER);
    }
    let exp = 100u64.saturating_mul(1u64.checked_shl(attempt.min(4)).unwrap_or(16));
    let jitter = u64::from(OsRng.next_u32() % 100);
    Duration::from_millis(exp.min(2_000) + jitter)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_private_and_metadata_ips() {
        for bad in [
            "http://127.0.0.1/feed.xml",
            "http://10.0.0.5/feed.xml",
            "http://169.254.169.254/latest/meta-data",
            "http://192.168.1.1/feed.xml",
            "http://metadata.google.internal/",
        ] {
            assert!(checked_feed_url(bad, false).is_err(), "{bad} should fail");
        }
        assert!(checked_feed_url("https://rawkode.academy/rss.xml", false).is_ok());
        assert!(checked_feed_url("http://feeds.example.com/pod.xml", false).is_ok());
    }
}
