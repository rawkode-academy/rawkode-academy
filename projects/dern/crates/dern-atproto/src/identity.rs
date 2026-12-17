//! DID and handle resolution with strict validation and SSRF guards.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use dern_core::bundle::TrustAnchor;
use dern_core::{Error, Result};
use reqwest::header::HeaderMap;
use url::{Host, Url};

use crate::endpoint::{
    MAX_ATPROTO_DID_BYTES, MAX_IDENTITY_BODY_BYTES, build_http_client, checked_base_url,
    checked_endpoint, is_forbidden_hostname, read_bounded,
};
use crate::xrpc::{Xrpc, pds_from_did_doc};

const MAX_DID_LEN: usize = 2048;
const MAX_CACHE_ENTRIES: usize = 4096;
/// How long a resolved DID document is trusted before it is fetched again, so
/// a PDS migration or a removed handle takes effect in long-running processes.
const DID_DOCUMENT_CACHE_TTL: Duration = Duration::from_mins(5);
const DEFAULT_DOH_ENDPOINT: &str = "https://cloudflare-dns.com/dns-query";

/// Resolves an account's DID to its PDS and verified handles.
#[async_trait]
pub trait DidResolver: Send + Sync {
    /// The PDS base URL for `did`.
    async fn pds_endpoint(&self, did: &str) -> Result<String>;

    /// Verified `at://` handles declared in `did`'s DID document (`alsoKnownAs`).
    async fn handles(&self, did: &str) -> Result<Vec<String>>;
}

#[derive(Clone)]
struct CachedDidDoc {
    pds: String,
    handles: Vec<String>,
    fetched_at: Instant,
}

/// Resolves `did:plc` through a PLC directory and `did:web` over HTTPS.
pub struct PlcResolver {
    plc: String,
    allow_insecure_local: bool,
    allow_insecure_plc: bool,
    http: std::result::Result<reqwest::Client, String>,
    plc_http: std::result::Result<reqwest::Client, String>,
    cache: Mutex<HashMap<String, CachedDidDoc>>,
    cache_ttl: Duration,
}

impl PlcResolver {
    /// Uses the given PLC directory, e.g. `https://plc.directory`.
    ///
    /// Production defaults require HTTPS and reject private/loopback/metadata
    /// endpoints. Use [`PlcResolver::with_insecure_local`] for local devnets or
    /// [`PlcResolver::with_insecure_plc`] when only the configured PLC
    /// directory runs on loopback HTTP.
    #[must_use]
    pub fn new(plc: &str) -> Self {
        Self {
            plc: plc.trim_end_matches('/').to_owned(),
            allow_insecure_local: false,
            allow_insecure_plc: false,
            http: build_http_client(false),
            plc_http: build_http_client(false),
            cache: Mutex::new(HashMap::new()),
            cache_ttl: DID_DOCUMENT_CACHE_TTL,
        }
    }

    /// Enables or disables `http://` access to explicit loopback endpoints
    /// (`localhost`, `127.0.0.1`, `[::1]`) for local test networks.
    #[must_use]
    pub fn with_insecure_local(mut self, allow: bool) -> Self {
        self.allow_insecure_local = allow;
        // Never narrows an earlier `with_insecure_plc(true)`, so the order of
        // the two builder calls does not matter.
        self.allow_insecure_plc |= allow;
        self.http = build_http_client(allow);
        self.plc_http = build_http_client(self.allow_insecure_plc);
        self
    }

    /// Enables or disables `http://` loopback access strictly for querying the
    /// configured `did:plc` directory URL (`self.plc`), without loosening
    /// HTTPS requirements for `did:web` or PDS endpoints inside DID documents.
    #[must_use]
    pub fn with_insecure_plc(mut self, allow: bool) -> Self {
        self.allow_insecure_plc = allow;
        self.plc_http = build_http_client(self.allow_insecure_local || allow);
        self
    }

    fn client(&self) -> Result<&reqwest::Client> {
        self.http
            .as_ref()
            .map_err(|e| Error::port("did", format!("http client: {e}")))
    }

    fn plc_client(&self) -> Result<&reqwest::Client> {
        self.plc_http
            .as_ref()
            .map_err(|e| Error::port("did", format!("http client: {e}")))
    }

    fn doc_url(&self, did: &str) -> Result<Url> {
        validate_did(did, self.allow_insecure_local)?;
        if did.starts_with("did:plc:") {
            let allow_plc = self.allow_insecure_plc || self.allow_insecure_local;
            let base = checked_base_url("plc directory", &self.plc, allow_plc)?;
            let raw = format!("{}/{did}", base.as_str().trim_end_matches('/'));
            checked_endpoint("did document", &raw, allow_plc)
        } else if let Some(host_part) = did.strip_prefix("did:web:") {
            let decoded = host_part.replace("%3A", ":").replace("%3a", ":");
            let scheme = if self.allow_insecure_local
                && (decoded == "localhost"
                    || decoded.starts_with("localhost:")
                    || decoded == "127.0.0.1"
                    || decoded.starts_with("127.0.0.1:"))
            {
                "http"
            } else {
                "https"
            };
            let raw = format!("{scheme}://{decoded}/.well-known/did.json");
            checked_endpoint("did document", &raw, self.allow_insecure_local)
        } else {
            Err(Error::malformed(
                "did",
                format!("unsupported method: {did}"),
            ))
        }
    }

    async fn resolve_doc(&self, did: &str) -> Result<CachedDidDoc> {
        validate_did(did, self.allow_insecure_local)?;
        if let Some(hit) = self
            .cache
            .lock()
            .map_err(|_| Error::port("did", "resolver cache lock poisoned"))?
            .get(did)
            .filter(|entry| entry.fetched_at.elapsed() < self.cache_ttl)
            .cloned()
        {
            return Ok(hit);
        }
        let url = self.doc_url(did)?;
        let http = if did.starts_with("did:plc:") {
            self.plc_client()?
        } else {
            self.client()?
        };
        let res = http
            .get(url)
            .headers(HeaderMap::new())
            .send()
            .await
            .map_err(|e| Error::port("did", e))?;
        let res = read_bounded("did document", res, MAX_IDENTITY_BODY_BYTES).await?;
        if !res.status.is_success() {
            return Err(Error::NotFound(format!(
                "did document for {did}: HTTP {}",
                res.status
            )));
        }
        let doc: serde_json::Value =
            serde_json::from_str(&res.text).map_err(|e| Error::malformed("did document", e))?;
        if doc["id"].as_str() != Some(did) {
            return Err(Error::Protocol(format!(
                "DID document id {:?} does not match {did}",
                doc["id"].as_str()
            )));
        }
        let pds = pds_from_did_doc(did, &doc, self.allow_insecure_local)?
            .ok_or_else(|| Error::NotFound(format!("PDS endpoint of {did}")))?;
        let handles = also_known_as_handles(&doc);
        let cached = CachedDidDoc {
            pds,
            handles,
            fetched_at: Instant::now(),
        };
        let mut guard = self
            .cache
            .lock()
            .map_err(|_| Error::port("did", "resolver cache lock poisoned"))?;
        if guard.len() >= MAX_CACHE_ENTRIES {
            let ttl = self.cache_ttl;
            guard.retain(|_, entry| entry.fetched_at.elapsed() < ttl);
            if guard.len() >= MAX_CACHE_ENTRIES {
                guard.clear();
            }
        }
        guard.insert(did.to_owned(), cached.clone());
        Ok(cached)
    }
}

#[async_trait]
impl DidResolver for PlcResolver {
    async fn pds_endpoint(&self, did: &str) -> Result<String> {
        Ok(self.resolve_doc(did).await?.pds)
    }

    async fn handles(&self, did: &str) -> Result<Vec<String>> {
        Ok(self.resolve_doc(did).await?.handles)
    }
}

fn also_known_as_handles(doc: &serde_json::Value) -> Vec<String> {
    doc["alsoKnownAs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str())
        .filter_map(|s| s.strip_prefix("at://"))
        .filter(|h| validate_handle(h).is_ok())
        .map(str::to_ascii_lowercase)
        .collect()
}

/// Strictly validates a `did:plc:` or `did:web:` identifier.
pub fn validate_did(did: &str, allow_insecure_local: bool) -> Result<()> {
    if did.is_empty() || did.len() > MAX_DID_LEN {
        return Err(Error::malformed("did", "invalid DID length"));
    }
    if let Some(id) = did.strip_prefix("did:plc:") {
        if id.len() == 24 && id.bytes().all(|b| matches!(b, b'a'..=b'z' | b'2'..=b'7')) {
            return Ok(());
        }
        return Err(Error::malformed("did", format!("invalid did:plc: {did}")));
    }
    if let Some(host_part) = did.strip_prefix("did:web:") {
        return validate_did_web_host(host_part, allow_insecure_local);
    }
    Err(Error::malformed(
        "did",
        format!("unsupported method: {did}"),
    ))
}

fn validate_did_web_host(host_part: &str, allow_insecure_local: bool) -> Result<()> {
    if host_part.is_empty()
        || !host_part.is_ascii()
        || host_part.bytes().any(|b| {
            b.is_ascii_control()
                || b.is_ascii_whitespace()
                || matches!(b, b'@' | b'/' | b'\\' | b'?' | b'#' | b':')
        })
    {
        return Err(Error::malformed("did", "invalid did:web host"));
    }

    let (host, port_opt) = if let Some(idx) = host_part.find('%') {
        let rest = &host_part[idx..];
        let after = rest
            .strip_prefix("%3A")
            .or_else(|| rest.strip_prefix("%3a"))
            .ok_or_else(|| Error::malformed("did", "invalid percent-encoding in did:web"))?;
        if after.is_empty() || after.contains('%') || !after.bytes().all(|b| b.is_ascii_digit()) {
            return Err(Error::malformed("did", "invalid port in did:web"));
        }
        if after.starts_with('0') {
            return Err(Error::malformed("did", "leading zero in did:web port"));
        }
        let port: u16 = after
            .parse()
            .map_err(|_| Error::malformed("did", "invalid port in did:web"))?;
        if port == 0 {
            return Err(Error::malformed("did", "zero port in did:web"));
        }
        if !allow_insecure_local {
            return Err(Error::malformed(
                "did",
                "ports in did:web are only allowed in local devnet mode",
            ));
        }
        (&host_part[..idx], Some(port))
    } else {
        (host_part, None)
    };

    if host.is_empty() || host.ends_with('.') {
        return Err(Error::malformed("did", "invalid did:web domain"));
    }
    let check_url = match port_opt {
        Some(p) => format!("https://{host}:{p}"),
        None => format!("https://{host}"),
    };
    let parsed = Url::parse(&check_url).map_err(|e| Error::malformed("did", e))?;
    if !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.path() != "/"
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err(Error::malformed("did", "invalid did:web authority"));
    }
    match parsed.host() {
        Some(Host::Ipv4(ip)) => {
            if allow_insecure_local && ip == std::net::Ipv4Addr::LOCALHOST {
                Ok(())
            } else {
                Err(Error::malformed(
                    "did",
                    "did:web must not use an IP address",
                ))
            }
        }
        Some(Host::Ipv6(_)) => Err(Error::malformed(
            "did",
            "did:web must not use an IPv6 literal",
        )),
        Some(Host::Domain(domain)) => {
            if allow_insecure_local && domain.eq_ignore_ascii_case("localhost") {
                return Ok(());
            }
            if is_forbidden_hostname(domain) || validate_dns_hostname(domain).is_err() {
                return Err(Error::malformed("did", "invalid did:web domain"));
            }
            Ok(())
        }
        None => Err(Error::malformed("did", "missing did:web host")),
    }
}

fn validate_dns_hostname(host: &str) -> Result<()> {
    if host.is_empty() || host.len() > 253 {
        return Err(Error::malformed("handle", "invalid hostname length"));
    }
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() < 2 {
        return Err(Error::malformed(
            "handle",
            "hostname needs at least two labels",
        ));
    }
    for label in &labels {
        if label.is_empty() || label.len() > 63 {
            return Err(Error::malformed("handle", "invalid hostname label length"));
        }
        let bytes = label.as_bytes();
        if bytes[0] == b'-' || bytes[bytes.len() - 1] == b'-' {
            return Err(Error::malformed(
                "handle",
                "hostname label must not start or end with '-'",
            ));
        }
        if !bytes
            .iter()
            .all(|b| matches!(b, b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-'))
        {
            return Err(Error::malformed("handle", "invalid characters in hostname"));
        }
    }
    let tld = labels[labels.len() - 1].as_bytes();
    if !tld[0].is_ascii_alphabetic() {
        return Err(Error::malformed(
            "handle",
            "TLD must start with an ASCII letter",
        ));
    }
    Ok(())
}

/// Strictly validates an `ATProto` handle.
pub fn validate_handle(handle: &str) -> Result<()> {
    if is_forbidden_hostname(handle) {
        return Err(Error::malformed("handle", "forbidden local hostname"));
    }
    validate_dns_hostname(handle)
}

/// Resolves a handle to a DID through a PDS (unverified against `alsoKnownAs`).
pub(crate) async fn resolve_handle(xrpc: &Xrpc, pds: &str, handle: &str) -> Result<String> {
    validate_handle(handle)?;
    checked_base_url("pds", pds, xrpc.allow_insecure_local())?;
    let res = xrpc
        .query(
            pds,
            "com.atproto.identity.resolveHandle",
            &[("handle", handle)],
            HeaderMap::new(),
        )
        .await?;
    let did = res["did"]
        .as_str()
        .ok_or_else(|| Error::NotFound(format!("handle {handle}")))?;
    validate_did(did, xrpc.allow_insecure_local())?;
    Ok(did.to_owned())
}

/// Resolves a handle to a DID through `https://<handle>/.well-known/atproto-did`
/// (unverified against `alsoKnownAs`).
pub(crate) async fn resolve_handle_well_known(xrpc: &Xrpc, handle: &str) -> Result<String> {
    validate_handle(handle)?;
    let url = checked_endpoint(
        "atproto-did",
        &format!("https://{handle}/.well-known/atproto-did"),
        xrpc.allow_insecure_local(),
    )?;
    let req = xrpc
        .client()?
        .get(url)
        .build()
        .map_err(|e| Error::port("handle", e))?;
    let res = xrpc
        .execute_bounded("atproto-did", req, MAX_ATPROTO_DID_BYTES)
        .await?;
    if !res.status.is_success() {
        return Err(Error::NotFound(format!(
            "handle {handle}: HTTP {}",
            res.status
        )));
    }
    let did = res.text.trim();
    validate_did(did, xrpc.allow_insecure_local())?;
    Ok(did.to_owned())
}

/// Verifies `ATProto` bidirectional handle resolution: `did`'s DID document
/// must contain `at://<handle>` in `alsoKnownAs`.
pub(crate) async fn verify_handle_did(
    resolver: &dyn DidResolver,
    handle: &str,
    did: &str,
    allow_insecure_local: bool,
) -> Result<String> {
    validate_handle(handle)?;
    validate_did(did, allow_insecure_local)?;
    let handles = resolver.handles(did).await?;
    if handles.iter().any(|h| h.eq_ignore_ascii_case(handle)) {
        Ok(did.to_owned())
    } else {
        Err(Error::NotAuthorized(format!(
            "handle {handle} is not listed in {did}'s DID document"
        )))
    }
}

/// Resolves a handle or DID to a verified DID.
///
/// Outside local devnet mode (`!xrpc.allow_insecure_local()`), handles are
/// resolved authoritatively from the handle domain itself via `_atproto.<handle>`
/// DNS TXT (`did=...`) and `https://<handle>/.well-known/atproto-did`, any PDS
/// `resolveHandle` result must agree with the domain proof, and the resolved DID
/// document must list `at://<handle>` in `alsoKnownAs`.
pub async fn resolve_identity(
    xrpc: &Xrpc,
    resolver: &dyn DidResolver,
    pds: Option<&str>,
    identifier: &str,
) -> Result<String> {
    let allow_local = xrpc.allow_insecure_local();
    if identifier.starts_with("did:") {
        validate_did(identifier, allow_local)?;
        resolver.pds_endpoint(identifier).await?;
        return Ok(identifier.to_owned());
    }
    resolve_handle_for_directory(xrpc, resolver, pds, identifier, DEFAULT_DOH_ENDPOINT).await
}

/// Resolves a handle cleanly via `pds` (local devnet only) or authoritative
/// domain-first proofs (`_atproto.<handle>` DNS TXT and `/.well-known/atproto-did`)
/// and verifies bidirectionality against `resolver`.
pub(crate) async fn resolve_handle_for_directory(
    xrpc: &Xrpc,
    resolver: &dyn DidResolver,
    pds: Option<&str>,
    identifier: &str,
    doh_endpoint: &str,
) -> Result<String> {
    let allow_local = xrpc.allow_insecure_local();
    let handle = identifier.strip_prefix('@').unwrap_or(identifier);
    validate_handle(handle)?;
    if !allow_local {
        return resolve_handle_strict(xrpc, xrpc, doh_endpoint, resolver, pds, handle).await;
    }
    if let Some(pds) = pds {
        let pds = pds.trim_end_matches('/');
        if let Ok(did) = resolve_handle(xrpc, pds, handle).await {
            return verify_handle_did(resolver, handle, &did, true).await;
        }
    }
    if let Ok(did) = resolve_handle_well_known(xrpc, handle).await {
        return verify_handle_did(resolver, handle, &did, true).await;
    }
    let did = resolve_handle(xrpc, "https://public.api.bsky.app", handle).await?;
    verify_handle_did(resolver, handle, &did, true).await
}

/// Strict domain-authoritative handle resolution (`!allow_insecure_local` policy).
pub(crate) async fn resolve_handle_strict(
    pds_xrpc: &Xrpc,
    doh_xrpc: &Xrpc,
    doh_endpoint: &str,
    resolver: &dyn DidResolver,
    pds: Option<&str>,
    handle: &str,
) -> Result<String> {
    validate_handle(handle)?;
    // Conflicting TXT records are a protocol error and stop resolution; a DoH
    // service that is down or blocked only means the DNS proof is unavailable,
    // so `.well-known` can still prove the handle.
    let dns_did = match resolve_handle_dns_at(doh_xrpc, doh_endpoint, handle).await {
        Ok(did) => did,
        Err(e @ Error::Protocol(_)) => return Err(e),
        Err(_) => None,
    };
    let http_did = resolve_handle_well_known(pds_xrpc, handle).await.ok();
    let domain_did = match (dns_did, http_did) {
        (Some(dns), Some(http)) if dns != http => {
            return Err(Error::Protocol(format!(
                "conflicting domain proofs for {handle}: _atproto TXT resolved {dns}, \
                 well-known resolved {http}"
            )));
        }
        (Some(dns), _) => dns,
        (None, Some(http)) => http,
        (None, None) => {
            return Err(Error::NotFound(format!(
                "no authoritative _atproto DNS TXT or .well-known/atproto-did record for {handle}"
            )));
        }
    };
    validate_did(&domain_did, false)?;
    if let Some(pds_url) = pds {
        let pds_url = pds_url.trim_end_matches('/');
        if let Ok(pds_did) = resolve_handle(pds_xrpc, pds_url, handle).await
            && pds_did != domain_did
        {
            return Err(Error::NotAuthorized(format!(
                "PDS resolveHandle returned {pds_did} for {handle}, contradicting domain proof {domain_did}"
            )));
        }
    }
    verify_handle_did(resolver, handle, &domain_did, false).await
}

/// Resolves an account handle from `_atproto.<handle>` TXT records using
/// DNS-over-HTTPS (`https://cloudflare-dns.com/dns-query`).
pub async fn resolve_handle_dns(xrpc: &Xrpc, handle: &str) -> Result<Option<String>> {
    resolve_handle_dns_at(xrpc, DEFAULT_DOH_ENDPOINT, handle).await
}

/// Resolves an account handle from `_atproto.<handle>` TXT records against an
/// explicit DNS-over-HTTPS JSON endpoint.
pub async fn resolve_handle_dns_at(
    xrpc: &Xrpc,
    doh_endpoint: &str,
    handle: &str,
) -> Result<Option<String>> {
    let handle = handle.strip_prefix('@').unwrap_or(handle);
    validate_handle(handle)?;
    let qname = format!("_atproto.{}", handle.to_ascii_lowercase());
    let answers = fetch_doh_txt_answers(xrpc, doh_endpoint, &qname).await?;
    let mut found: Option<String> = None;
    for data in answers {
        let txt = unquote_dns_txt(&data)?;
        let Some(did) = txt.trim().strip_prefix("did=") else {
            continue;
        };
        let did = did.trim();
        validate_did(did, false)?;
        if let Some(prev) = &found {
            if prev != did {
                return Err(Error::Protocol(format!(
                    "conflicting _atproto TXT records for {handle}"
                )));
            }
        } else {
            found = Some(did.to_owned());
        }
    }
    Ok(found)
}

fn unquote_dns_txt(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if !trimmed.starts_with('"') {
        return Ok(trimmed.to_owned());
    }
    let mut out = String::new();
    let mut chars = trimmed.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_ascii_whitespace() {
            continue;
        }
        if c != '"' {
            return Err(Error::malformed("dns txt", "unexpected unquoted segment"));
        }
        let mut closed = false;
        while let Some(inner) = chars.next() {
            if inner == '"' {
                closed = true;
                break;
            }
            if inner == '\\' {
                let esc = chars
                    .next()
                    .ok_or_else(|| Error::malformed("dns txt", "dangling escape"))?;
                out.push(esc);
            } else {
                out.push(inner);
            }
        }
        if !closed {
            return Err(Error::malformed("dns txt", "unterminated quoted string"));
        }
    }
    Ok(out)
}

/// Parses a `_dern.<handle>` DNS TXT record payload into a [`TrustAnchor`].
///
/// Accepts either bare `<did>#<fingerprint>` or key-value records such as
/// `v=dern1; anchor=<did>#<fingerprint>` (with optional DNS TXT chunk quoting).
pub fn parse_dns_anchor_txt(raw: &str) -> Result<TrustAnchor> {
    let text = unquote_dns_txt(raw)?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(Error::malformed("dns trust anchor", "empty TXT record"));
    }
    let anchor = if trimmed.contains('=') {
        let mut version: Option<&str> = None;
        let mut anchor_val: Option<&str> = None;
        let mut did_val: Option<&str> = None;
        let mut fp_val: Option<&str> = None;
        for part in trimmed
            .split([';', ' ', '\t'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let (k, v) = part
                .split_once('=')
                .ok_or_else(|| Error::malformed("dns trust anchor", "expected key=value pair"))?;
            let val = v.trim();
            match k.trim() {
                "v" => {
                    if version.is_some() || val != "dern1" {
                        return Err(Error::malformed(
                            "dns trust anchor",
                            format!("unsupported DNS anchor version {val:?}"),
                        ));
                    }
                    version = Some(val);
                }
                "anchor" | "dern" => {
                    if anchor_val.replace(val).is_some() {
                        return Err(Error::malformed(
                            "dns trust anchor",
                            "duplicate anchor field",
                        ));
                    }
                }
                "did" => {
                    if did_val.replace(val).is_some() {
                        return Err(Error::malformed("dns trust anchor", "duplicate did field"));
                    }
                }
                "fp" | "fingerprint" => {
                    if fp_val.replace(val).is_some() {
                        return Err(Error::malformed(
                            "dns trust anchor",
                            "duplicate fingerprint field",
                        ));
                    }
                }
                other => {
                    return Err(Error::malformed(
                        "dns trust anchor",
                        format!("unknown DNS anchor field {other:?}"),
                    ));
                }
            }
        }
        match (anchor_val, did_val, fp_val) {
            (Some(a), None, None) => TrustAnchor::parse(a)?,
            (None, Some(d), Some(fp)) => TrustAnchor::parse(&format!("{d}#{fp}"))?,
            _ => {
                return Err(Error::malformed(
                    "dns trust anchor",
                    "expected anchor=<did>#<fp> or did=<did>; fp=<fp>",
                ));
            }
        }
    } else {
        TrustAnchor::parse(trimmed)?
    };
    validate_did(&anchor.did, false)?;
    Ok(anchor)
}

/// Resolves an optional out-of-band root anchor from `_dern.<handle>` TXT
/// records using DNS-over-HTTPS (`https://cloudflare-dns.com/dns-query`).
pub async fn resolve_dns_anchor(xrpc: &Xrpc, handle: &str) -> Result<Option<TrustAnchor>> {
    resolve_dns_anchor_at(xrpc, DEFAULT_DOH_ENDPOINT, handle).await
}

async fn fetch_doh_txt_answers(
    xrpc: &Xrpc,
    doh_endpoint: &str,
    qname: &str,
) -> Result<Vec<String>> {
    let allow_local = xrpc.allow_insecure_local();
    let url = checked_endpoint("dns-over-https", doh_endpoint, allow_local)?;
    let req = xrpc
        .client()?
        .get(url)
        .query(&[("name", qname), ("type", "TXT")])
        .header(reqwest::header::ACCEPT, "application/dns-json")
        .build()
        .map_err(|e| Error::port("dns", e))?;
    let res = xrpc
        .send_with_retry("dns-txt", req, MAX_ATPROTO_DID_BYTES, true)
        .await?;
    if !res.status.is_success() {
        return Err(Error::port("dns", format!("DoH HTTP {}", res.status)));
    }
    let body: serde_json::Value =
        serde_json::from_str(&res.text).map_err(|e| Error::malformed("dns json", e))?;
    match body["Status"].as_u64() {
        Some(3) => return Ok(Vec::new()),
        Some(0) | None => {}
        Some(code) => {
            return Err(Error::port("dns", format!("DoH status {code}")));
        }
    }
    let Some(answers) = body["Answer"].as_array() else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for ans in answers {
        if ans["type"].as_u64() != Some(16) {
            continue;
        }
        let Some(name) = ans["name"].as_str() else {
            continue;
        };
        if !name.trim_end_matches('.').eq_ignore_ascii_case(qname) {
            continue;
        }
        let Some(data) = ans["data"].as_str() else {
            continue;
        };
        out.push(data.to_owned());
    }
    Ok(out)
}

/// Resolves an optional out-of-band root anchor from `_dern.<handle>` TXT
/// records against an explicit DNS-over-HTTPS JSON endpoint.
pub async fn resolve_dns_anchor_at(
    xrpc: &Xrpc,
    doh_endpoint: &str,
    handle: &str,
) -> Result<Option<TrustAnchor>> {
    let handle = handle.strip_prefix('@').unwrap_or(handle);
    validate_handle(handle)?;
    let qname = format!("_dern.{}", handle.to_ascii_lowercase());
    let answers = fetch_doh_txt_answers(xrpc, doh_endpoint, &qname).await?;
    let mut found: Option<TrustAnchor> = None;
    for data in answers {
        let anchor = parse_dns_anchor_txt(&data)?;
        if let Some(prev) = &found {
            if *prev != anchor {
                return Err(Error::Protocol(format!(
                    "conflicting _dern TXT anchors for {handle}"
                )));
            }
        } else {
            found = Some(anchor);
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MockResolver {
        pds: String,
        handles: Vec<String>,
    }

    #[async_trait]
    impl DidResolver for MockResolver {
        async fn pds_endpoint(&self, _did: &str) -> Result<String> {
            Ok(self.pds.clone())
        }

        async fn handles(&self, _did: &str) -> Result<Vec<String>> {
            Ok(self.handles.clone())
        }
    }

    #[test]
    fn validates_did_plc_strictly() {
        assert!(validate_did("did:plc:abcdefghijklmnopqrstuvwx", false).is_ok());
        assert!(validate_did("did:plc:234567abcdefghijklmnopqr", false).is_ok());
        for bad in [
            "did:plc:",
            "did:plc:abc",
            "did:plc:abcdefghijklmnopqrstuvwxy", // 25 chars
            "did:plc:abcdefghij1lmnopqrstuvwx",  // '1' invalid
            "did:plc:abcdefghij8lmnopqrstuvwx",  // '8' invalid
            "did:plc:Abcdefghijklmnopqrstuvwx",  // uppercase invalid
            "did:plc:abcdefghijklmnopqrstuvw/x",
            "did:key:zDna",
            "not-a-did",
        ] {
            assert!(validate_did(bad, false).is_err(), "{bad} must be invalid");
        }
    }

    #[test]
    fn validates_did_web_strictly() {
        assert!(validate_did("did:web:alice.example.com", false).is_ok());
        for bad in [
            "did:web:",
            "did:web:alice@evil.com",
            "did:web:example.com/path",
            "did:web:example.com:path",
            "did:web:example.com?q=1",
            "did:web:example.com#frag",
            "did:web:127.0.0.1",
            "did:web:127.0.0.2",
            "did:web:169.254.169.254",
            "did:web:10.0.0.1",
            "did:web:localhost",
            "did:web:localhost%3A8080",
            "did:web:printer.local",
            "did:web:metadata.google.internal",
            "did:web:example.com%2Fpath",
            "did:web:bücher.example",
        ] {
            assert!(
                validate_did(bad, false).is_err(),
                "{bad} must be rejected in prod"
            );
        }
        assert!(validate_did("did:web:localhost%3A8080", true).is_ok());
        assert!(validate_did("did:web:127.0.0.1%3A8080", true).is_ok());
        assert!(validate_did("did:web:127.0.0.2", true).is_err());
        assert!(validate_did("did:web:169.254.169.254", true).is_err());
        assert!(validate_did("did:web:10.0.0.1", true).is_err());
    }

    #[test]
    fn validates_handles() {
        assert!(validate_handle("alice.bsky.social").is_ok());
        assert!(validate_handle("alice.test").is_ok());
        assert!(validate_handle("bob.test2").is_ok());
        for bad in [
            "",
            "@alice.bsky.social",
            "localhost",
            "foo.localhost",
            "foo.local",
            "127.0.0.1",
            "alice.123",
            "-bad.example.com",
            "bad-.example.com",
            "evil.com/path",
            "evil@example.com",
            "a.b?x=1",
        ] {
            assert!(validate_handle(bad).is_err(), "{bad} must be invalid");
        }
    }

    #[tokio::test]
    async fn bidirectional_handle_verification_rejects_mismatch() {
        let did = "did:plc:abcdefghijklmnopqrstuvwx";
        let good = MockResolver {
            pds: "https://pds.example".into(),
            handles: vec!["alice.example".into()],
        };
        assert_eq!(
            verify_handle_did(&good, "Alice.Example", did, false)
                .await
                .unwrap(),
            did
        );
        let evil = MockResolver {
            pds: "https://pds.example".into(),
            handles: vec!["mallory.example".into()],
        };
        assert!(
            verify_handle_did(&evil, "alice.example", did, false)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn resolve_identity_rejects_unvalidated_dids() {
        let xrpc = Xrpc::new();
        let resolver = MockResolver {
            pds: "https://pds.example".into(),
            handles: vec!["alice.example".into()],
        };
        assert!(
            resolve_identity(&xrpc, &resolver, None, "did:plc:bad")
                .await
                .is_err()
        );
        assert!(
            resolve_identity(&xrpc, &resolver, None, "did:key:zDna")
                .await
                .is_err()
        );
        assert_eq!(
            resolve_identity(&xrpc, &resolver, None, "did:plc:abcdefghijklmnopqrstuvwx")
                .await
                .unwrap(),
            "did:plc:abcdefghijklmnopqrstuvwx"
        );
    }

    #[tokio::test]
    async fn plc_resolver_verifies_doc_id_and_pds_ssrf() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        async fn serve_once(body: String) -> String {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            tokio::spawn(async move {
                if let Ok((mut s, _)) = listener.accept().await {
                    let mut buf = [0u8; 1024];
                    let _ = s.read(&mut buf).await;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = s.write_all(resp.as_bytes()).await;
                }
            });
            format!("http://localhost:{port}")
        }

        let did = "did:plc:abcdefghijklmnopqrstuvwx";
        // Wrong doc["id"] must fail.
        let plc_bad_id = serve_once(
            serde_json::json!({
                "id": "did:plc:bbbbbbbbbbbbbbbbbbbbbbbb",
                "alsoKnownAs": ["at://alice.test"],
                "service": [{
                    "id": "#atproto_pds",
                    "type": "AtprotoPersonalDataServer",
                    "serviceEndpoint": "https://pds.example"
                }]
            })
            .to_string(),
        )
        .await;
        let resolver = PlcResolver::new(&plc_bad_id).with_insecure_local(true);
        assert!(resolver.pds_endpoint(did).await.is_err());

        // SSRF metadata endpoint in DID doc must fail even in devnet mode.
        let plc_ssrf = serve_once(
            serde_json::json!({
                "id": did,
                "alsoKnownAs": ["at://alice.test"],
                "service": [{
                    "id": "#atproto_pds",
                    "type": "AtprotoPersonalDataServer",
                    "serviceEndpoint": "http://169.254.169.254"
                }]
            })
            .to_string(),
        )
        .await;
        let resolver = PlcResolver::new(&plc_ssrf).with_insecure_local(true);
        assert!(resolver.pds_endpoint(did).await.is_err());

        // Valid doc passes.
        let plc_ok = serve_once(
            serde_json::json!({
                "id": did,
                "alsoKnownAs": ["at://alice.test"],
                "service": [{
                    "id": format!("{did}#atproto_pds"),
                    "type": "AtprotoPersonalDataServer",
                    "serviceEndpoint": "https://pds.example/"
                }]
            })
            .to_string(),
        )
        .await;
        let resolver = PlcResolver::new(&plc_ok).with_insecure_local(true);
        assert_eq!(
            resolver.pds_endpoint(did).await.unwrap(),
            "https://pds.example"
        );
        assert_eq!(resolver.handles(did).await.unwrap(), vec!["alice.test"]);
    }

    #[tokio::test]
    async fn plc_resolver_refetches_did_documents_after_the_cache_ttl() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        let did = "did:plc:abcdefghijklmnopqrstuvwx";
        let document = |pds: &str, handle: &str| {
            serde_json::json!({
                "id": did,
                "alsoKnownAs": [format!("at://{handle}")],
                "service": [{
                    "id": "#atproto_pds",
                    "type": "AtprotoPersonalDataServer",
                    "serviceEndpoint": pds
                }]
            })
            .to_string()
        };
        // The account migrates its PDS and drops its handle between fetches.
        let bodies = vec![
            document("https://old-pds.example", "old.test"),
            document("https://new-pds.example", "new.test"),
        ];
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            for body in bodies {
                let Ok((mut stream, _)) = listener.accept().await else {
                    return;
                };
                let mut buffer = [0u8; 1024];
                let _ = stream.read(&mut buffer).await;
                let response = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(response.as_bytes()).await;
            }
        });

        let mut resolver =
            PlcResolver::new(&format!("http://localhost:{port}")).with_insecure_local(true);
        assert_eq!(
            resolver.pds_endpoint(did).await.unwrap(),
            "https://old-pds.example"
        );
        // Within the TTL the cached document answers without a fetch.
        assert_eq!(resolver.handles(did).await.unwrap(), vec!["old.test"]);

        // Once the entry is older than the TTL, the new document is fetched.
        resolver.cache_ttl = Duration::ZERO;
        assert_eq!(
            resolver.pds_endpoint(did).await.unwrap(),
            "https://new-pds.example"
        );
        resolver.cache_ttl = DID_DOCUMENT_CACHE_TTL;
        assert_eq!(resolver.handles(did).await.unwrap(), vec!["new.test"]);
    }

    #[test]
    fn parses_dns_anchor_txt_formats_and_rejects_malformed() {
        let did = "did:plc:abcdefghijklmnopqrstuvwx";
        let fp = "ab".repeat(32);
        let raw = format!("{did}#{fp}");
        let expected = TrustAnchor::parse(&raw).unwrap();

        assert_eq!(parse_dns_anchor_txt(&raw).unwrap(), expected);
        assert_eq!(
            parse_dns_anchor_txt(&format!("\"v=dern1; anchor={raw}\"")).unwrap(),
            expected
        );
        assert_eq!(
            parse_dns_anchor_txt(&format!("\"v=dern1; \" \"did={did}; fp={fp}\"")).unwrap(),
            expected
        );

        for bad in [
            "",
            "\"\"",
            "\"unterminated",
            &format!("v=dern2; anchor={raw}"),
            &format!("v=dern1; anchor={raw}; unknown=1"),
            "v=dern1; anchor=did:web:localhost#ab",
            &format!("v=dern1; anchor=did:plc:bad#{fp}"),
        ] {
            assert!(parse_dns_anchor_txt(bad).is_err(), "{bad:?} must fail");
        }
    }

    #[tokio::test]
    async fn resolve_dns_anchor_at_verifies_txt_answers_and_conflicts() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        async fn serve_doh(body: String) -> String {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            tokio::spawn(async move {
                if let Ok((mut s, _)) = listener.accept().await {
                    let mut buf = [0u8; 2048];
                    let _ = s.read(&mut buf).await;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: application/dns-json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = s.write_all(resp.as_bytes()).await;
                }
            });
            format!("http://localhost:{port}/dns-query")
        }

        let xrpc = Xrpc::new().with_insecure_local(true);
        let did = "did:plc:abcdefghijklmnopqrstuvwx";
        let fp = "01".repeat(32);

        let url_ok = serve_doh(
            serde_json::json!({
                "Status": 0,
                "Answer": [
                    { "name": "other.example.", "type": 16, "data": "\"ignored\"" },
                    { "name": "_dern.alice.example.", "type": 16, "data": format!("\"v=dern1; anchor={did}#{fp}\"") },
                ]
            })
            .to_string(),
        )
        .await;
        let anchor = resolve_dns_anchor_at(&xrpc, &url_ok, "@alice.example")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(anchor, TrustAnchor::parse(&format!("{did}#{fp}")).unwrap());

        let url_nx = serve_doh(serde_json::json!({ "Status": 3 }).to_string()).await;
        assert!(
            resolve_dns_anchor_at(&xrpc, &url_nx, "alice.example")
                .await
                .unwrap()
                .is_none()
        );

        let fp2 = "02".repeat(32);
        let url_conflict = serve_doh(
            serde_json::json!({
                "Status": 0,
                "Answer": [
                    { "name": "_dern.alice.example.", "type": 16, "data": format!("\"{did}#{fp}\"") },
                    { "name": "_dern.alice.example.", "type": 16, "data": format!("\"{did}#{fp2}\"") },
                ]
            })
            .to_string(),
        )
        .await;
        assert!(
            resolve_dns_anchor_at(&xrpc, &url_conflict, "alice.example")
                .await
                .is_err()
        );
    }

    #[test]
    fn insecure_plc_survives_a_later_strict_insecure_local() {
        let resolver = PlcResolver::new("http://127.0.0.1:2582")
            .with_insecure_plc(true)
            .with_insecure_local(false);
        assert!(resolver.doc_url("did:plc:abcdefghijklmnopqrstuvwx").is_ok());
        assert!(resolver.doc_url("did:web:localhost%3A8080").is_err());
    }

    #[tokio::test]
    async fn insecure_plc_does_not_allow_http_pds_or_did_web_localhost() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let did = "did:plc:abcdefghijklmnopqrstuvwx";
        let doc = serde_json::json!({
            "id": did,
            "alsoKnownAs": ["at://alice.example"],
            "service": [{
                "id": "#atproto_pds",
                "type": "AtprotoPersonalDataServer",
                "serviceEndpoint": "http://127.0.0.1:2583"
            }]
        })
        .to_string();
        tokio::spawn(async move {
            if let Ok((mut s, _)) = listener.accept().await {
                let mut buf = [0u8; 1024];
                let _ = s.read(&mut buf).await;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                    doc.len(),
                    doc
                );
                let _ = s.write_all(resp.as_bytes()).await;
            }
        });
        let resolver =
            PlcResolver::new(&format!("http://127.0.0.1:{port}")).with_insecure_plc(true);
        assert!(resolver.pds_endpoint(did).await.is_err());
        assert!(
            resolver
                .pds_endpoint("did:web:localhost%3A8080")
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn strict_handle_resolution_rejects_lying_pds_against_atproto_dns_txt() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        async fn serve(body: String, content_type: &'static str) -> String {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            tokio::spawn(async move {
                loop {
                    let Ok((mut s, _)) = listener.accept().await else {
                        break;
                    };
                    let b = body.clone();
                    tokio::spawn(async move {
                        let mut buf = [0u8; 2048];
                        let _ = s.read(&mut buf).await;
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                            b.len(),
                            b
                        );
                        let _ = s.write_all(resp.as_bytes()).await;
                    });
                }
            });
            format!("http://localhost:{port}")
        }

        let victim_did = "did:plc:abcdefghijklmnopqrstuvwx";
        let attacker_did = "did:plc:bbbbbbbbbbbbbbbbbbbbbbbb";

        // Both DID documents claim `at://alice.example`, so without domain-first resolution
        // a lying PDS could spoof the victim handle to `attacker_did`.
        let resolver = MockResolver {
            pds: "https://pds.example".into(),
            handles: vec!["alice.example".into()],
        };
        let local_xrpc = Xrpc::new().with_insecure_local(true);
        let lying_pds = serve(
            serde_json::json!({ "did": attacker_did }).to_string(),
            "application/json",
        )
        .await;
        let doh_url = format!(
            "{}/dns-query",
            serve(
                serde_json::json!({
                    "Status": 0,
                    "Answer": [{
                        "name": "_atproto.alice.example.",
                        "type": 16,
                        "data": format!("\"did={victim_did}\"")
                    }]
                })
                .to_string(),
                "application/dns-json",
            )
            .await
        );

        let err = resolve_handle_strict(
            &local_xrpc,
            &local_xrpc,
            &doh_url,
            &resolver,
            Some(&lying_pds),
            "alice.example",
        )
        .await
        .unwrap_err();
        assert!(matches!(err, Error::NotAuthorized(_)), "{err:?}");

        // Without any authoritative domain proof, a lying PDS cannot resolve the handle in strict mode.
        let nx_doh = format!(
            "{}/dns-query",
            serve(
                serde_json::json!({ "Status": 3 }).to_string(),
                "application/dns-json"
            )
            .await
        );
        let err_missing = resolve_handle_strict(
            &local_xrpc,
            &local_xrpc,
            &nx_doh,
            &resolver,
            Some(&lying_pds),
            "alice.example",
        )
        .await
        .unwrap_err();
        assert!(matches!(err_missing, Error::NotFound(_)), "{err_missing:?}");

        // When PDS agrees with DNS proof (or returns no override), it resolves to victim_did.
        let honest_pds = serve(
            serde_json::json!({ "did": victim_did }).to_string(),
            "application/json",
        )
        .await;
        let matched_did = resolve_handle_strict(
            &local_xrpc,
            &local_xrpc,
            &doh_url,
            &resolver,
            Some(&honest_pds),
            "alice.example",
        )
        .await
        .unwrap();
        assert_eq!(matched_did, victim_did);
    }
}
