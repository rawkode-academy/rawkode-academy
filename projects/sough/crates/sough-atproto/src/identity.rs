//! DID and handle resolution with strict validation and SSRF guards.

use std::collections::HashMap;
use std::sync::Mutex;

use async_trait::async_trait;
use reqwest::header::HeaderMap;
use sough_core::{Error, Result};
use url::{Host, Url};

use crate::endpoint::{
    MAX_ATPROTO_DID_BYTES, MAX_IDENTITY_BODY_BYTES, build_http_client, checked_base_url,
    checked_endpoint, is_forbidden_hostname, read_bounded,
};
use crate::xrpc::{Xrpc, pds_from_did_doc};

const MAX_DID_LEN: usize = 2048;
const MAX_CACHE_ENTRIES: usize = 4096;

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
}

/// Resolves `did:plc` through a PLC directory and `did:web` over HTTPS.
pub struct PlcResolver {
    plc: String,
    allow_insecure_local: bool,
    http: std::result::Result<reqwest::Client, String>,
    cache: Mutex<HashMap<String, CachedDidDoc>>,
}

impl PlcResolver {
    /// Uses the given PLC directory, e.g. `https://plc.directory`.
    #[must_use]
    pub fn new(plc: &str) -> Self {
        Self {
            plc: plc.trim_end_matches('/').to_owned(),
            allow_insecure_local: false,
            http: build_http_client(false),
            cache: Mutex::new(HashMap::new()),
        }
    }

    /// Enables `http://` access to local loopback endpoints for devnet tests.
    #[must_use]
    pub fn with_insecure_local(mut self, allow: bool) -> Self {
        self.allow_insecure_local = allow;
        self.http = build_http_client(allow);
        self
    }

    fn client(&self) -> Result<&reqwest::Client> {
        self.http
            .as_ref()
            .map_err(|e| Error::port("did", format!("http client: {e}")))
    }

    fn doc_url(&self, did: &str) -> Result<Url> {
        validate_did(did, self.allow_insecure_local)?;
        if did.starts_with("did:plc:") {
            let base = checked_base_url("plc directory", &self.plc, self.allow_insecure_local)?;
            let raw = format!("{}/{did}", base.as_str().trim_end_matches('/'));
            checked_endpoint("did document", &raw, self.allow_insecure_local)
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
            .cloned()
        {
            return Ok(hit);
        }
        let url = self.doc_url(did)?;
        let res = self
            .client()?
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
        let cached = CachedDidDoc { pds, handles };
        let mut guard = self
            .cache
            .lock()
            .map_err(|_| Error::port("did", "resolver cache lock poisoned"))?;
        if guard.len() >= MAX_CACHE_ENTRIES {
            guard.clear();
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

async fn resolve_handle(xrpc: &Xrpc, pds: &str, handle: &str) -> Result<String> {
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

async fn resolve_handle_well_known(xrpc: &Xrpc, handle: &str) -> Result<String> {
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

async fn verify_handle_did(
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
    let handle = identifier.strip_prefix('@').unwrap_or(identifier);
    validate_handle(handle)?;
    if let Some(pds) = pds {
        let pds = pds.trim_end_matches('/');
        if let Ok(did) = resolve_handle(xrpc, pds, handle).await {
            return verify_handle_did(resolver, handle, &did, allow_local).await;
        }
    }
    if let Ok(did) = resolve_handle_well_known(xrpc, handle).await {
        return verify_handle_did(resolver, handle, &did, allow_local).await;
    }
    let did = resolve_handle(xrpc, "https://public.api.bsky.app", handle).await?;
    verify_handle_did(resolver, handle, &did, allow_local).await
}
