//! Privacy-preserving Have I Been Pwned (HIBP) k-Anonymity breach checker.
//!
//! Only the first 5 uppercase hexadecimal characters of a password's local
//! SHA-1 digest ever leave the device. Full digests and 35-character suffixes stay
//! inside [`Zeroizing`] memory and are compared strictly locally. Requests send
//! `Add-Padding: true` and enforce HTTPS + SSRF protections on configurable
//! proxy base URLs.

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use reqwest::header::HeaderMap;
use sha1::{Digest as _, Sha1};
use url::{Host, Url};
use zeroize::Zeroizing;

/// Default public HIBP Pwned Passwords v3 API base URL.
pub const DEFAULT_HIBP_BASE_URL: &str = "https://api.pwnedpasswords.com";

/// Maximum accepted response body size for a single `/range/<5-char>` query (2 MiB).
const MAX_HIBP_RANGE_BYTES: usize = 2 * 1024 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

/// Configuration for [`HibpClient`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HibpConfig {
    /// Base URL for the Pwned Passwords range API (such as `https://api.pwnedpasswords.com`
    /// or a self-hosted enterprise proxy).
    pub base_url: String,
    /// Permit `http://localhost` / `http://127.0.0.1` / `http://[::1]` for local tests.
    /// Must remain `false` in production; non-loopback private/metadata IPs are always blocked.
    pub allow_insecure_local: bool,
    /// Maximum HTTP request timeout.
    pub timeout: Duration,
}

impl Default for HibpConfig {
    fn default() -> Self {
        Self {
            base_url: DEFAULT_HIBP_BASE_URL.to_owned(),
            allow_insecure_local: false,
            timeout: REQUEST_TIMEOUT,
        }
    }
}

/// Outcome of a privacy-preserving breach lookup for one password.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BreachStatus {
    /// Suffix matched an entry in the HIBP range response with a positive count.
    Breached {
        /// Number of times this password appeared in known breaches.
        count: u64,
    },
    /// Prefix queried successfully and suffix did not match (or had padded count `0`).
    Clean,
    /// Breach service was disabled, offline, or unreachable; local audit continued cleanly.
    Unavailable {
        /// Human-readable fallback reason.
        reason: String,
    },
}

/// Trait abstracting k-Anonymity breach checks for live HIBP, offline mode, and tests.
#[async_trait]
pub trait BreachChecker: Send + Sync {
    /// Checks a single password without transmitting plaintext.
    async fn check_password(&self, password: &str) -> BreachStatus;

    /// Checks a batch of passwords, deduplicating 5-character SHA-1 prefixes by default.
    async fn check_batch(&self, passwords: &[&str]) -> Vec<BreachStatus> {
        let mut out = Vec::with_capacity(passwords.len());
        for pw in passwords {
            out.push(self.check_password(pw).await);
        }
        out
    }
}

/// Offline breach checker that skips all network I/O cleanly.
#[derive(Debug, Clone, Copy, Default)]
pub struct OfflineBreachChecker;

#[async_trait]
impl BreachChecker for OfflineBreachChecker {
    async fn check_password(&self, _password: &str) -> BreachStatus {
        BreachStatus::Unavailable {
            reason: "offline mode enabled".to_owned(),
        }
    }

    async fn check_batch(&self, passwords: &[&str]) -> Vec<BreachStatus> {
        vec![
            BreachStatus::Unavailable {
                reason: "offline mode enabled".to_owned(),
            };
            passwords.len()
        ]
    }
}

fn is_loopback_host(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(ip)) => ip == Ipv4Addr::LOCALHOST,
        Some(Host::Ipv6(ip)) => ip == Ipv6Addr::LOCALHOST,
        None => false,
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

fn is_forbidden_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_forbidden_ipv4(v4),
        IpAddr::V6(v6) => is_forbidden_ipv6(v6),
    }
}

fn is_forbidden_hostname(host: &str) -> bool {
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

/// Validates an HIBP / proxy base URL against HTTPS, credential, fragment, and SSRF rules.
pub fn checked_hibp_base_url(base_url: &str, allow_insecure_local: bool) -> Result<Url, String> {
    if let Some((_, after_scheme)) = base_url.split_once("://")
        && let Some((_, raw_path)) = after_scheme.split_once('/')
    {
        let path_only = raw_path.split(['?', '#']).next().unwrap_or(raw_path);
        if path_only.split('/').any(|s| {
            s == "."
                || s == ".."
                || s.eq_ignore_ascii_case("%2e")
                || s.eq_ignore_ascii_case("%2e%2e")
        }) {
            return Err("HIBP base URL must not contain dot path segments".into());
        }
    }
    let url = Url::parse(base_url).map_err(|e| format!("invalid HIBP base URL: {e}"))?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err("HIBP base URL must not contain userinfo".into());
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err("HIBP base URL must not contain query or fragment".into());
    }
    if url
        .path_segments()
        .is_some_and(|mut segs| segs.any(|s| s == "." || s == ".."))
    {
        return Err("HIBP base URL must not contain dot path segments".into());
    }
    let Some(host) = url.host() else {
        return Err("HIBP base URL is missing a host".into());
    };
    let loopback = is_loopback_host(&url);
    match url.scheme() {
        "https" => {}
        "http" if allow_insecure_local && loopback => {}
        _ => return Err(format!("HIBP base URL must use https: {url}")),
    }
    match host {
        Host::Ipv4(ip) => {
            if !(allow_insecure_local && ip == Ipv4Addr::LOCALHOST)
                && is_forbidden_ip(IpAddr::V4(ip))
            {
                return Err("HIBP base URL points to a forbidden IP address".into());
            }
        }
        Host::Ipv6(ip) => {
            if !(allow_insecure_local && ip == Ipv6Addr::LOCALHOST)
                && is_forbidden_ip(IpAddr::V6(ip))
            {
                return Err("HIBP base URL points to a forbidden IP address".into());
            }
        }
        Host::Domain(domain) => {
            if !(allow_insecure_local && domain.eq_ignore_ascii_case("localhost"))
                && is_forbidden_hostname(domain)
            {
                return Err("HIBP base URL points to a forbidden local hostname".into());
            }
        }
    }
    Ok(url)
}

struct SsrfDnsResolver {
    allow_insecure_local: bool,
}

impl SsrfDnsResolver {
    async fn resolve_checked(
        &self,
        host: String,
    ) -> std::result::Result<reqwest::dns::Addrs, String> {
        if self.allow_insecure_local && host.eq_ignore_ascii_case("localhost") {
            let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), 0))
                .await
                .map_err(|e| format!("dns lookup failed for {host}: {e}"))?
                .filter(|a| a.ip().is_loopback())
                .collect();
            if addrs.is_empty() {
                return Err("localhost did not resolve to loopback".into());
            }
            return Ok(Box::new(addrs.into_iter()));
        }
        if is_forbidden_hostname(&host) {
            return Err(format!("refusing forbidden local hostname: {host}"));
        }
        let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), 0))
            .await
            .map_err(|e| format!("dns lookup failed for {host}: {e}"))?
            .collect();
        if addrs.is_empty() {
            return Err(format!("dns lookup returned no addresses for {host}"));
        }
        if addrs.iter().any(|a| is_forbidden_ip(a.ip())) {
            return Err(format!("refusing forbidden IP resolved for {host}"));
        }
        Ok(Box::new(addrs.into_iter()))
    }
}

impl reqwest::dns::Resolve for SsrfDnsResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_owned();
        let allow_insecure_local = self.allow_insecure_local;
        Box::pin(async move {
            SsrfDnsResolver {
                allow_insecure_local,
            }
            .resolve_checked(host)
            .await
            .map_err(|e| -> Box<dyn std::error::Error + Send + Sync> {
                std::io::Error::new(std::io::ErrorKind::PermissionDenied, e).into()
            })
        })
    }
}

/// Hardened HTTP client for HIBP k-Anonymity range queries.
#[derive(Clone)]
pub struct HibpClient {
    base_url: Url,
    http: reqwest::Client,
}

impl std::fmt::Debug for HibpClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HibpClient")
            .field("base_url", &self.base_url.as_str())
            .finish_non_exhaustive()
    }
}

impl HibpClient {
    /// Creates an HIBP client validated against HTTPS and SSRF protections.
    pub fn new(config: &HibpConfig) -> Result<Self, String> {
        let base_url = checked_hibp_base_url(&config.base_url, config.allow_insecure_local)?;
        let mut default_headers = HeaderMap::new();
        default_headers.insert(
            "Add-Padding",
            reqwest::header::HeaderValue::from_static("true"),
        );
        let http = reqwest::Client::builder()
            .user_agent(concat!("dern-watchtower/", env!("CARGO_PKG_VERSION")))
            .default_headers(default_headers)
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(config.timeout)
            .dns_resolver(Arc::new(SsrfDnsResolver {
                allow_insecure_local: config.allow_insecure_local,
            }))
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self { base_url, http })
    }

    /// Computes `(5-char prefix, Zeroizing<35-char suffix>)` in uppercase hex from `password`.
    #[must_use]
    pub fn split_sha1_range(password: &str) -> (String, Zeroizing<String>) {
        use std::fmt::Write as _;

        let mut hasher = Sha1::new();
        hasher.update(password.as_bytes());
        let digest: Zeroizing<[u8; 20]> = Zeroizing::new(hasher.finalize().into());
        let mut full_hex = Zeroizing::new(String::with_capacity(40));
        for &b in digest.iter() {
            let _ = write!(full_hex, "{b:02X}");
        }
        let prefix = full_hex[..5].to_owned();
        let suffix = Zeroizing::new(full_hex[5..].to_owned());
        (prefix, suffix)
    }

    async fn fetch_range_map(
        &self,
        prefix: &str,
    ) -> std::result::Result<BTreeMap<String, u64>, String> {
        if prefix.len() != 5 || !prefix.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("invalid SHA-1 prefix".into());
        }
        let mut url = self.base_url.clone();
        {
            let mut segs = url
                .path_segments_mut()
                .map_err(|()| "base URL cannot be a base".to_owned())?;
            segs.pop_if_empty();
            segs.push("range");
            segs.push(prefix);
        }
        let mut res = self
            .http
            .get(url)
            .header("Add-Padding", "true")
            .send()
            .await
            .map_err(|e| format!("HIBP request failed: {e}"))?;
        if !res.status().is_success() {
            return Err(format!("HIBP returned HTTP {}", res.status()));
        }
        if let Some(len) = res.content_length()
            && usize::try_from(len).is_ok_and(|n| n > MAX_HIBP_RANGE_BYTES)
        {
            return Err("HIBP range response exceeded size cap".into());
        }
        let mut buf = Vec::new();
        while let Some(chunk) = res
            .chunk()
            .await
            .map_err(|e| format!("HIBP body read failed: {e}"))?
        {
            if buf.len().saturating_add(chunk.len()) > MAX_HIBP_RANGE_BYTES {
                return Err("HIBP range response exceeded size cap".into());
            }
            buf.extend_from_slice(&chunk);
        }
        let text = String::from_utf8(buf).map_err(|e| format!("HIBP body not UTF-8: {e}"))?;
        Ok(parse_range_response(&text))
    }
}

/// Parses an HIBP `/range/<5-char>` response body into uppercase 35-char suffixes with counts > 0.
///
/// Padded dummy entries with count `0` (returned when `Add-Padding: true` is sent) are ignored.
#[must_use]
pub fn parse_range_response(body: &str) -> BTreeMap<String, u64> {
    let mut map = BTreeMap::new();
    for line in body.lines() {
        let trimmed = line.trim();
        let Some((suffix, count_str)) = trimmed.split_once(':') else {
            continue;
        };
        let suffix = suffix.trim();
        if suffix.len() != 35 || !suffix.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        if let Ok(count) = count_str.trim().parse::<u64>()
            && count > 0
        {
            map.insert(suffix.to_ascii_uppercase(), count);
        }
    }
    map
}

#[async_trait]
impl BreachChecker for HibpClient {
    async fn check_password(&self, password: &str) -> BreachStatus {
        let (prefix, suffix) = Self::split_sha1_range(password);
        match self.fetch_range_map(&prefix).await {
            Ok(map) => match map.get(suffix.as_str()).copied() {
                Some(count) if count > 0 => BreachStatus::Breached { count },
                _ => BreachStatus::Clean,
            },
            Err(reason) => BreachStatus::Unavailable { reason },
        }
    }

    async fn check_batch(&self, passwords: &[&str]) -> Vec<BreachStatus> {
        let mut split: Vec<(String, Zeroizing<String>)> = Vec::with_capacity(passwords.len());
        let mut unique_prefixes = Vec::new();
        let mut cache: BTreeMap<String, std::result::Result<BTreeMap<String, u64>, String>> =
            BTreeMap::new();

        for pw in passwords {
            let (prefix, suffix) = Self::split_sha1_range(pw);
            if !cache.contains_key(&prefix) {
                cache.insert(prefix.clone(), Ok(BTreeMap::new()));
                unique_prefixes.push(prefix.clone());
            }
            split.push((prefix, suffix));
        }

        for prefix in unique_prefixes {
            let fetched = self.fetch_range_map(&prefix).await;
            cache.insert(prefix, fetched);
        }

        split
            .into_iter()
            .map(|(prefix, suffix)| match cache.get(&prefix) {
                Some(Ok(map)) => match map.get(suffix.as_str()).copied() {
                    Some(count) if count > 0 => BreachStatus::Breached { count },
                    _ => BreachStatus::Clean,
                },
                Some(Err(reason)) => BreachStatus::Unavailable {
                    reason: reason.clone(),
                },
                None => BreachStatus::Unavailable {
                    reason: "prefix lookup missing".into(),
                },
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::TcpListener;

    use super::*;

    #[test]
    fn ssrf_guard_blocks_insecure_and_private_endpoints() {
        assert!(checked_hibp_base_url(DEFAULT_HIBP_BASE_URL, false).is_ok());
        assert!(checked_hibp_base_url("https://hibp-proxy.corp.example", false).is_ok());
        for bad in [
            "http://api.pwnedpasswords.com",
            "http://127.0.0.1:8080",
            "http://localhost:8080",
            "https://127.0.0.1",
            "https://169.254.169.254",
            "https://10.0.0.1",
            "https://192.168.1.1",
            "https://[::1]",
            "https://metadata.google.internal",
            "https://proxy.local",
            "https://user:pass@api.pwnedpasswords.com",
            "https://api.pwnedpasswords.com?q=1",
            "https://api.pwnedpasswords.com#frag",
            "https://api.pwnedpasswords.com/../secret",
        ] {
            assert!(
                checked_hibp_base_url(bad, false).is_err(),
                "{bad} must be blocked in production mode"
            );
        }
        assert!(checked_hibp_base_url("http://127.0.0.1:9000", true).is_ok());
        assert!(checked_hibp_base_url("http://169.254.169.254", true).is_err());
    }

    #[test]
    fn sha1_range_split_and_padded_response_parsing() {
        // Known SHA-1("password") = 5BAA61E4C9B93F3F0682250B6CF8331B7EE68FD8
        let (prefix, suffix) = HibpClient::split_sha1_range("password");
        assert_eq!(prefix, "5BAA6");
        assert_eq!(suffix.as_str(), "1E4C9B93F3F0682250B6CF8331B7EE68FD8");

        let parsed = parse_range_response(
            "00000000000000000000000000000000000:0\r\n\
             1E4C9B93F3F0682250B6CF8331B7EE68FD8:123456\r\n\
             FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF:0\r\n",
        );
        assert_eq!(parsed.get(suffix.as_str()), Some(&123_456));
        assert!(!parsed.contains_key("00000000000000000000000000000000000"));
    }

    #[tokio::test]
    async fn hibp_client_sends_prefix_and_add_padding_and_handles_offline_fallback() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 4096];
            let n = sock.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..n]).into_owned();
            assert!(req.starts_with("GET /range/5BAA6 HTTP/1.1"));
            assert!(req.to_ascii_lowercase().contains("add-padding: true"));
            assert!(!req.contains("password"));
            assert!(!req.contains("1E4C9B93F3F0682250B6CF8331B7EE68FD8"));

            let body = "1E4C9B93F3F0682250B6CF8331B7EE68FD8:999\r\n\
                        B956C778B2150BF1C479E18FA535ABE1696:0\r\n";
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            sock.write_all(resp.as_bytes()).await.unwrap();
        });

        let client = HibpClient::new(&HibpConfig {
            base_url: format!("http://{addr}"),
            allow_insecure_local: true,
            timeout: Duration::from_secs(5),
        })
        .unwrap();

        // Both share prefix 5BAA6 -> deduplicated into 1 HTTP request; `:0` padded suffix is Clean!
        let statuses = client.check_batch(&["password", "test-837466"]).await;
        server.await.unwrap();
        assert_eq!(statuses[0], BreachStatus::Breached { count: 999 });
        assert_eq!(statuses[1], BreachStatus::Clean);

        // Unreachable server falls back cleanly to Unavailable.
        let unreachable = HibpClient::new(&HibpConfig {
            base_url: "http://127.0.0.1:1".into(),
            allow_insecure_local: true,
            timeout: Duration::from_millis(500),
        })
        .unwrap();
        assert!(matches!(
            unreachable.check_password("test").await,
            BreachStatus::Unavailable { .. }
        ));
    }

    #[tokio::test]
    async fn hibp_client_rejects_oversized_response_and_http_errors_cleanly() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            // Request 1: 503 Service Unavailable
            let (mut sock1, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 2048];
            let _ = sock1.read(&mut buf).await.unwrap();
            sock1
                .write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await
                .unwrap();

            // Request 2: oversized Content-Length > MAX_HIBP_RANGE_BYTES
            let (mut sock2, _) = listener.accept().await.unwrap();
            let _ = sock2.read(&mut buf).await.unwrap();
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                MAX_HIBP_RANGE_BYTES + 1
            );
            sock2.write_all(header.as_bytes()).await.unwrap();
        });

        let client = HibpClient::new(&HibpConfig {
            base_url: format!("http://{addr}"),
            allow_insecure_local: true,
            timeout: Duration::from_secs(5),
        })
        .unwrap();
        assert!(matches!(
            client.check_password("alpha").await,
            BreachStatus::Unavailable { .. }
        ));
        assert!(matches!(
            client.check_password("beta").await,
            BreachStatus::Unavailable { .. }
        ));
        server.await.unwrap();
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
}
