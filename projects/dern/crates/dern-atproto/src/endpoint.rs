//! Endpoint validation, SSRF protection, and hardened HTTP client helpers.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use dern_core::{Error, Result};
use rand::RngCore as _;
use rand::rngs::OsRng;
use reqwest::header::HeaderMap;
use url::{Host, Url};

/// Maximum response body size for DID documents and OAuth metadata/tokens (1 MiB).
pub(crate) const MAX_IDENTITY_BODY_BYTES: usize = 1024 * 1024;
/// Maximum response body size for `/.well-known/atproto-did` (16 KiB).
pub(crate) const MAX_ATPROTO_DID_BYTES: usize = 16 * 1024;
/// Maximum response body size for XRPC queries and procedures (16 MiB).
pub(crate) const MAX_XRPC_BODY_BYTES: usize = 16 * 1024 * 1024;
/// Maximum encrypted blob payload size on upload or download (64 MiB).
pub(crate) const MAX_BLOB_BYTES: usize = 64 * 1024 * 1024;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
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
        || o[0] == 0 // 0.0.0.0/8 ("this network")
        || ip.is_loopback() // 127.0.0.0/8
        || ip.is_private() // 10/8, 172.16/12, 192.168/16
        || ip.is_link_local() // 169.254.0.0/16 (includes cloud metadata 169.254.169.254)
        || ip.is_multicast() // 224.0.0.0/4
        || ip.is_broadcast() // 255.255.255.255
        || ip.is_documentation() // 192.0.2/24, 198.51.100/24, 203.0.113/24
        || (o[0] == 100 && (o[1] & 0b1100_0000) == 64) // 100.64.0.0/10 CGNAT / Alibaba metadata
        || (o[0] == 192 && o[1] == 0 && o[2] == 0) // 192.0.0.0/24 IETF protocol assignments
        || (o[0] == 198 && (o[1] & 0b1111_1110) == 18) // 198.18.0.0/15 benchmarking
        || o[0] >= 240 // 240.0.0.0/4 reserved
}

fn is_forbidden_ipv6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_forbidden_ipv4(v4);
    }
    if let Some(v4) = ip.to_ipv4() {
        return is_forbidden_ipv4(v4);
    }
    let s = ip.segments();
    // ::ffff:0:0/96 is the SIIT IPv4-translated form (::ffff:0:a.b.c.d). Neither
    // `to_ipv4_mapped` nor `to_ipv4` recognises it, yet a stateless translator
    // routes it to the embedded IPv4 address, so judge that address instead.
    if s[..4] == [0, 0, 0, 0] && s[4] == 0xffff && s[5] == 0 {
        let [high, low] = [s[6].to_be_bytes(), s[7].to_be_bytes()];
        return is_forbidden_ipv4(Ipv4Addr::new(high[0], high[1], low[0], low[1]));
    }
    ip.is_unspecified()
        || ip.is_loopback() // ::1
        || ip.is_multicast() // ff00::/8
        || (s[0] & 0xfe00) == 0xfc00 // fc00::/7 unique local (includes fd00:ec2::254)
        || (s[0] & 0xffc0) == 0xfe80 // fe80::/10 link-local
        || (s[0] & 0xffc0) == 0xfec0 // fec0::/10 deprecated site-local
        || (s[0] == 0x2001 && s[1] == 0x0db8) // 2001:db8::/32 documentation
        || (s[0] == 0x2001 && s[1] == 0x0002 && s[2] == 0) // 2001:2::/48 benchmarking
        || (s[0] == 0x2001 && s[1] == 0) // 2001::/32 Teredo
        || s[0] == 0x2002 // 2002::/16 6to4
        || (s[0] == 0x0100 && s[1] == 0 && s[2] == 0 && s[3] == 0) // 100::/64 discard
        || (s[0] == 0x0064 && s[1] == 0xff9b) // 64:ff9b::/96 & 64:ff9b:1::/48 NAT64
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

/// Validates an already-parsed URL against HTTPS, userinfo, fragment, and SSRF rules.
pub(crate) fn checked_url(what: &'static str, url: &Url, allow_insecure_local: bool) -> Result<()> {
    if !url.username().is_empty() || url.password().is_some() {
        return Err(Error::Protocol(format!("{what} must not include userinfo")));
    }
    if url.fragment().is_some() {
        return Err(Error::Protocol(format!(
            "{what} must not include a fragment"
        )));
    }
    let Some(host) = url.host() else {
        return Err(Error::malformed(what, "missing host"));
    };
    let loopback = is_loopback_host(url);
    match url.scheme() {
        "https" => {}
        "http" if allow_insecure_local && loopback => {}
        _ => {
            return Err(Error::Protocol(format!("{what} must use https: {url}")));
        }
    }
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

/// Parses and validates a WebSocket URL (`wss://`, or `ws://` on explicit loopback
/// when `allow_insecure_local` is enabled) against SSRF rules.
pub(crate) fn checked_ws_url(
    what: &'static str,
    s: &str,
    allow_insecure_local: bool,
) -> Result<Url> {
    let url = Url::parse(s).map_err(|e| Error::malformed(what, e))?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(Error::Protocol(format!("{what} must not include userinfo")));
    }
    if url.fragment().is_some() {
        return Err(Error::Protocol(format!(
            "{what} must not include a fragment"
        )));
    }
    let Some(host) = url.host() else {
        return Err(Error::malformed(what, "missing host"));
    };
    let loopback = is_loopback_host(&url);
    match url.scheme() {
        "wss" => {}
        "ws" if allow_insecure_local && loopback => {}
        _ => {
            return Err(Error::Protocol(format!("{what} must use wss: {url}")));
        }
    }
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
    Ok(url)
}

/// DNS resolver for `reqwest` that blocks SSRF targets at resolution time,
/// preventing DNS rebinding and private/metadata IP access.
pub(crate) struct SsrfDnsResolver {
    pub(crate) allow_insecure_local: bool,
}

impl SsrfDnsResolver {
    pub(crate) async fn resolve_checked_port(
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
        if addrs.iter().any(|a| is_forbidden_ip(a.ip())) {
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

/// Builds a hardened `reqwest::Client` with no redirects, timeouts, and SSRF DNS guard.
pub(crate) fn build_http_client(
    allow_insecure_local: bool,
) -> std::result::Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(concat!("dern/", env!("CARGO_PKG_VERSION")))
        // Never follow redirects: OAuth and XRPC endpoints are fixed
        // by metadata, and a redirect could leak a DPoP-bound token or bypass SSRF guards.
        .redirect(reqwest::redirect::Policy::none())
        // Ignore HTTP(S)_PROXY and ALL_PROXY: a proxy resolves the target name
        // itself, so the SSRF DNS guard below would only ever see the proxy.
        .no_proxy()
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(REQUEST_TIMEOUT)
        .dns_resolver(Arc::new(SsrfDnsResolver {
            allow_insecure_local,
        }))
        .build()
        .map_err(|e| e.to_string())
}

/// The hardened client for requests to public hosts outside atproto, such
/// as the website-icon service: it follows no redirect (the caller checks
/// each one itself), ignores proxy variables, has timeouts, and its
/// resolver refuses loopback, private, link-local and IPv4-mapped or
/// translated addresses, so a name that resolves into the local network is
/// never contacted.
pub fn public_http_client() -> std::result::Result<reqwest::Client, String> {
    build_http_client(false)
}

/// Reads an HTTP response body up to `max_bytes` as raw bytes to prevent OOM `DoS`.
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

/// Reads an HTTP response body up to `max_bytes` to prevent OOM `DoS`.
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

/// Returns `true` if `status` is a transient rate-limit or server error worth retrying.
#[must_use]
pub(crate) fn is_transient_status(status: reqwest::StatusCode) -> bool {
    status == reqwest::StatusCode::TOO_MANY_REQUESTS
        || matches!(status.as_u16(), 500 | 502 | 503 | 504)
}

/// Bounded exponential backoff with OS-RNG jitter, respecting a capped `Retry-After`.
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

/// How long and how often to keep retrying a request the host rate limits
/// (HTTP 429). Bulk writes, such as an import, can run into the host's
/// write limits for a minute or more, so this is far more patient than the
/// retries for other transient failures, but still bounded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RateLimitPolicy {
    /// Most retries after a 429.
    pub max_retries: u32,
    /// Most time to spend waiting across all of one request's retries.
    pub max_total_wait: Duration,
    /// First backoff when the host gives no hint.
    pub base: Duration,
    /// Longest single wait, hinted or not.
    pub max_wait: Duration,
}

impl Default for RateLimitPolicy {
    fn default() -> Self {
        Self {
            max_retries: 12,
            max_total_wait: Duration::from_secs(120),
            base: Duration::from_millis(500),
            max_wait: Duration::from_secs(60),
        }
    }
}

impl RateLimitPolicy {
    /// The wait before retry number `attempt` (0-based), or `None` when the
    /// request should give up: out of retries, or the wait would not fit in
    /// what is left of the budget after `waited` so far.
    ///
    /// A `Retry-After` (delta seconds) or `RateLimit-Reset` (Unix seconds, as
    /// atproto hosts send it, or delta seconds) hint is honoured as the
    /// minimum wait. Otherwise the wait grows exponentially from `base`.
    /// Either way `jitter_permille` (0..1000) adds up to half again, so many
    /// clients limited at once do not retry in lockstep.
    #[must_use]
    pub(crate) fn delay(
        &self,
        attempt: u32,
        waited: Duration,
        headers: &HeaderMap,
        now_unix: u64,
        jitter_permille: u32,
    ) -> Option<Duration> {
        if attempt >= self.max_retries {
            return None;
        }
        let jitter = jitter_permille.min(999);
        let wait = if let Some(hint) = rate_limit_hint(headers, now_unix) {
            if hint > self.max_wait {
                return None;
            }
            // Up to 10% extra past the reset, so retries spread out.
            hint + hint * jitter / 10_000
        } else {
            let exp = self
                .base
                .saturating_mul(1u32.checked_shl(attempt.min(16)).unwrap_or(u32::MAX))
                .min(self.max_wait);
            // Equal jitter: between half and the full exponential wait.
            exp / 2 + exp / 2 * jitter / 1_000
        }
        .min(self.max_wait);
        (waited + wait <= self.max_total_wait).then_some(wait)
    }

    /// [`Self::delay`] with OS randomness and the system clock.
    #[must_use]
    pub(crate) fn next_delay(
        &self,
        attempt: u32,
        waited: Duration,
        headers: &HeaderMap,
    ) -> Option<Duration> {
        self.delay(
            attempt,
            waited,
            headers,
            unix_now(),
            OsRng.next_u32() % 1_000,
        )
    }
}

/// The current time in Unix seconds.
pub(crate) fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Values at or above this are Unix timestamps, below it delta seconds
/// (about 1973; no host asks for a wait that long).
const UNIX_SECONDS_FLOOR: u64 = 100_000_000;

/// The wait a 429 response asks for, from `Retry-After` (delta seconds) or
/// `RateLimit-Reset` (Unix or delta seconds).
pub(crate) fn rate_limit_hint(headers: &HeaderMap, now_unix: u64) -> Option<Duration> {
    let number = |name: &str| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok())
    };
    if let Some(secs) = number(reqwest::header::RETRY_AFTER.as_str()) {
        return Some(Duration::from_secs(secs));
    }
    let reset = number("ratelimit-reset")?;
    let secs = if reset >= UNIX_SECONDS_FLOOR {
        reset.saturating_sub(now_unix)
    } else {
        reset
    };
    Some(Duration::from_secs(secs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_private_loopback_link_local_and_metadata_ips() {
        for forbidden in [
            "0.0.0.0",
            "0.1.2.3",
            "127.0.0.1",
            "127.255.0.1",
            "10.0.0.1",
            "172.16.0.1",
            "172.31.255.254",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "100.100.100.200",
            "192.0.0.1",
            "198.18.0.1",
            "224.0.0.1",
            "240.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "::ffff:127.0.0.1",
            "::ffff:169.254.169.254",
            "::ffff:10.0.0.1",
            "::ffff:0:127.0.0.1",
            "::ffff:0:7f00:1",
            "::ffff:0:169.254.169.254",
            "::ffff:0:10.0.0.1",
            "::ffff:0:0.0.0.0",
            "fe80::1",
            "fc00::1",
            "fd00:ec2::254",
            "2001:db8::1",
            "64:ff9b::1",
            "2002::1",
        ] {
            let ip: IpAddr = forbidden.parse().unwrap();
            assert!(is_forbidden_ip(ip), "{forbidden} must be forbidden");
        }
        for allowed in [
            "1.1.1.1",
            "8.8.8.8",
            "93.184.216.34",
            "2606:4700:4700::1111",
            "::ffff:0:1.1.1.1",
        ] {
            let ip: IpAddr = allowed.parse().unwrap();
            assert!(!is_forbidden_ip(ip), "{allowed} should be allowed");
        }
    }

    #[test]
    fn checked_endpoint_gates_loopback_and_rejects_ssrf() {
        assert!(checked_endpoint("e", "https://pds.example/x", false).is_ok());
        assert!(checked_endpoint("e", "http://localhost:2583/x", false).is_err());
        assert!(checked_endpoint("e", "http://127.0.0.1:2583/x", false).is_err());
        assert!(checked_endpoint("e", "http://[::1]:2583/x", false).is_err());
        assert!(checked_endpoint("e", "http://localhost:2583/x", true).is_ok());
        assert!(checked_endpoint("e", "http://127.0.0.1:2583/x", true).is_ok());
        assert!(checked_endpoint("e", "http://[::1]:2583/x", true).is_ok());

        for bad in [
            "http://example.com/x",
            "http://169.254.169.254/latest/meta-data",
            "https://169.254.169.254/latest/meta-data",
            "https://127.0.0.1/x",
            "https://10.0.0.1/x",
            "https://192.168.1.1/x",
            "https://[::1]/x",
            "https://[::ffff:169.254.169.254]/x",
            "https://[::ffff:0:7f00:1]/x",
            "https://user:pass@pds.example/x",
            "https://pds.example/x#frag",
            "https://metadata.google.internal/x",
            "https://printer.local/x",
        ] {
            assert!(
                checked_endpoint("e", bad, false).is_err(),
                "{bad} must be rejected in production"
            );
        }
        // Even in devnet mode, non-loopback HTTP and metadata/private IPs stay blocked.
        assert!(checked_endpoint("e", "http://169.254.169.254/x", true).is_err());
        assert!(checked_endpoint("e", "http://10.0.0.1/x", true).is_err());
        assert!(checked_endpoint("e", "https://169.254.169.254/x", true).is_err());
        assert!(checked_endpoint("e", "http://example.com/x", true).is_err());
    }

    #[tokio::test]
    async fn dns_resolver_blocks_localhost_unless_insecure_local() {
        let strict = SsrfDnsResolver {
            allow_insecure_local: false,
        };
        assert!(strict.resolve_checked("localhost".into()).await.is_err());
        assert!(
            strict
                .resolve_checked("metadata.google.internal".into())
                .await
                .is_err()
        );
        let devnet = SsrfDnsResolver {
            allow_insecure_local: true,
        };
        let addrs: Vec<SocketAddr> = devnet
            .resolve_checked("localhost".into())
            .await
            .unwrap()
            .collect();
        assert_ne!(addrs, [] as [SocketAddr; 0]);
        assert!(addrs.iter().all(|a| a.ip().is_loopback()));
    }

    /// Set in the child process that [`client_ignores_proxy_environment`] starts.
    const PROXY_PROBE_VARIABLE: &str = "DERN_TEST_PROXY_PROBE";

    /// The client must connect directly, never through a proxy named in the
    /// environment: a proxy resolves names itself and bypasses the SSRF DNS
    /// guard. reqwest reads the proxy variables once per process, so the
    /// request runs in a child test process with the variables set.
    #[tokio::test]
    async fn client_ignores_proxy_environment() {
        if std::env::var_os(PROXY_PROBE_VARIABLE).is_some() {
            let client = build_http_client(false).unwrap();
            // The guard refuses this name before any connection. Through a
            // proxy, the name would be sent to the proxy unchecked.
            let request = client.get("https://metadata.google.internal/").send();
            let _ = tokio::time::timeout(Duration::from_secs(5), request).await;
            return;
        }
        let proxy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        proxy.set_nonblocking(true).unwrap();
        let proxy_url = format!("http://{}", proxy.local_addr().unwrap());
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "endpoint::tests::client_ignores_proxy_environment",
                "--test-threads=1",
            ])
            .env(PROXY_PROBE_VARIABLE, "1")
            .env("HTTPS_PROXY", &proxy_url)
            .env("https_proxy", &proxy_url)
            .env("HTTP_PROXY", &proxy_url)
            .env("ALL_PROXY", &proxy_url)
            .env_remove("NO_PROXY")
            .env_remove("no_proxy")
            .status()
            .unwrap();
        assert!(status.success(), "probe process failed: {status}");
        match proxy.accept() {
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
            Ok(_) => panic!("the client sent a request through the environment proxy"),
            Err(error) => panic!("proxy listener failed: {error}"),
        }
    }

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.insert(*k, v.parse().unwrap());
        }
        h
    }

    #[test]
    fn rate_limit_backoff_grows_exponentially_with_bounded_jitter() {
        let policy = RateLimitPolicy::default();
        let none = HeaderMap::new();
        let mut previous_max = Duration::ZERO;
        for attempt in 0..6 {
            let low = policy.delay(attempt, Duration::ZERO, &none, 0, 0).unwrap();
            let high = policy
                .delay(attempt, Duration::ZERO, &none, 0, 999)
                .unwrap();
            let full = (policy.base * 2u32.pow(attempt)).min(policy.max_wait);
            assert_eq!(low, full / 2);
            assert!(high > low && high <= full);
            assert!(high > previous_max || full == policy.max_wait);
            previous_max = high;
        }
        // Never longer than the per-wait cap, however many attempts.
        let late = policy.delay(11, Duration::ZERO, &none, 0, 999).unwrap();
        assert!(late <= policy.max_wait);
        // Out of retries.
        assert_eq!(policy.delay(12, Duration::ZERO, &none, 0, 0), None);
    }

    #[test]
    fn rate_limit_backoff_honours_retry_after_and_ratelimit_reset() {
        let policy = RateLimitPolicy::default();
        let now = 1_800_000_000;
        let retry_after = headers(&[("retry-after", "7")]);
        assert_eq!(
            policy.delay(0, Duration::ZERO, &retry_after, now, 0),
            Some(Duration::from_secs(7))
        );
        let jittered = policy
            .delay(0, Duration::ZERO, &retry_after, now, 999)
            .unwrap();
        assert!(jittered >= Duration::from_secs(7) && jittered < Duration::from_secs(8));

        // atproto hosts send the reset as a Unix timestamp.
        let reset_at = headers(&[("ratelimit-reset", &(now + 20).to_string())]);
        assert_eq!(
            policy.delay(3, Duration::ZERO, &reset_at, now, 0),
            Some(Duration::from_secs(20))
        );
        // A reset already passed retries straight away.
        let passed = headers(&[("ratelimit-reset", &(now - 5).to_string())]);
        assert_eq!(
            policy.delay(0, Duration::ZERO, &passed, now, 0),
            Some(Duration::ZERO)
        );
        // Delta seconds are accepted too.
        let delta = headers(&[("ratelimit-reset", "3")]);
        assert_eq!(
            policy.delay(0, Duration::ZERO, &delta, now, 0),
            Some(Duration::from_secs(3))
        );
        // Retry-After wins when both are sent.
        let both = headers(&[("retry-after", "2"), ("ratelimit-reset", "30")]);
        assert_eq!(
            policy.delay(0, Duration::ZERO, &both, now, 0),
            Some(Duration::from_secs(2))
        );
    }

    #[test]
    fn rate_limit_backoff_stops_at_the_total_budget() {
        let policy = RateLimitPolicy::default();
        // A reset further away than any single wait is not waited for.
        let far = headers(&[("retry-after", "600")]);
        assert_eq!(policy.delay(0, Duration::ZERO, &far, 0, 0), None);
        // Nor is one that would overrun what is left of the budget.
        let soon = headers(&[("retry-after", "30")]);
        assert_eq!(policy.delay(1, Duration::from_secs(100), &soon, 0, 0), None);
        assert_eq!(
            policy.delay(1, Duration::from_secs(90), &soon, 0, 0),
            Some(Duration::from_secs(30))
        );
        // Summing the worst-case schedule never passes the budget.
        let none = HeaderMap::new();
        let mut waited = Duration::ZERO;
        let mut attempt = 0;
        while let Some(wait) = policy.delay(attempt, waited, &none, 0, 999) {
            waited += wait;
            attempt += 1;
        }
        assert!(waited <= policy.max_total_wait);
        assert!(
            waited >= Duration::from_secs(60),
            "waits long enough to ride out a limit"
        );
    }
}
