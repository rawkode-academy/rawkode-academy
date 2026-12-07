//! DID resolution.

use std::collections::HashMap;
use std::sync::Mutex;

use async_trait::async_trait;
use dern_core::{Error, Result};
use reqwest::header::HeaderMap;

use crate::xrpc::Xrpc;

/// Resolves an account's DID to its PDS.
#[async_trait]
pub trait DidResolver: Send + Sync {
    /// The PDS base URL for `did`.
    async fn pds_endpoint(&self, did: &str) -> Result<String>;
}

/// Resolves `did:plc` through a PLC directory and `did:web` over HTTPS.
pub struct PlcResolver {
    plc: String,
    http: reqwest::Client,
    cache: Mutex<HashMap<String, String>>,
}

impl PlcResolver {
    /// Uses the given PLC directory, e.g. `https://plc.directory`.
    #[must_use]
    pub fn new(plc: &str) -> Self {
        Self {
            plc: plc.trim_end_matches('/').to_owned(),
            http: reqwest::Client::new(),
            cache: Mutex::new(HashMap::new()),
        }
    }

    fn doc_url(&self, did: &str) -> Result<String> {
        if did.starts_with("did:plc:") {
            Ok(format!("{}/{did}", self.plc))
        } else if let Some(host) = did.strip_prefix("did:web:") {
            Ok(format!(
                "https://{}/.well-known/did.json",
                host.replace("%3A", ":")
            ))
        } else {
            Err(Error::malformed(
                "did",
                format!("unsupported method: {did}"),
            ))
        }
    }
}

#[async_trait]
impl DidResolver for PlcResolver {
    async fn pds_endpoint(&self, did: &str) -> Result<String> {
        if let Some(hit) = self.cache.lock().expect("lock").get(did) {
            return Ok(hit.clone());
        }
        let doc: serde_json::Value = self
            .http
            .get(self.doc_url(did)?)
            .headers(HeaderMap::new())
            .send()
            .await
            .map_err(|e| Error::port("did", e))?
            .error_for_status()
            .map_err(|e| Error::NotFound(format!("did document for {did}: {e}")))?
            .json()
            .await
            .map_err(|e| Error::malformed("did document", e))?;
        let endpoint = crate::xrpc::pds_from_did_doc(&doc)
            .ok_or_else(|| Error::NotFound(format!("PDS endpoint of {did}")))?;
        self.cache
            .lock()
            .expect("lock")
            .insert(did.into(), endpoint.clone());
        Ok(endpoint)
    }
}

/// Resolves a handle to a DID through a PDS.
pub(crate) async fn resolve_handle(xrpc: &Xrpc, pds: &str, handle: &str) -> Result<String> {
    let res = xrpc
        .query(
            pds,
            "com.atproto.identity.resolveHandle",
            &[("handle", handle)],
            HeaderMap::new(),
        )
        .await?;
    res["did"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| Error::NotFound(format!("handle {handle}")))
}

/// Resolves a handle to a DID through `https://<handle>/.well-known/atproto-did`.
pub(crate) async fn resolve_handle_well_known(handle: &str) -> Result<String> {
    let body = reqwest::get(format!("https://{handle}/.well-known/atproto-did"))
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| Error::NotFound(format!("handle {handle}: {e}")))?
        .text()
        .await
        .map_err(|e| Error::port("handle", e))?;
    let did = body.trim();
    if did.starts_with("did:") {
        Ok(did.to_owned())
    } else {
        Err(Error::NotFound(format!("handle {handle}")))
    }
}

/// Resolves a handle or DID to a DID: through `pds` when given, then
/// `https://<handle>/.well-known/atproto-did`, then the public Bluesky
/// resolver (which covers DNS TXT handles).
pub async fn resolve_identity(xrpc: &Xrpc, pds: Option<&str>, identifier: &str) -> Result<String> {
    let handle = identifier.trim_start_matches('@');
    if handle.starts_with("did:") {
        return Ok(handle.to_owned());
    }
    if let Some(pds) = pds
        && let Ok(did) = resolve_handle(xrpc, pds.trim_end_matches('/'), handle).await
    {
        return Ok(did);
    }
    if let Ok(did) = resolve_handle_well_known(handle).await {
        return Ok(did);
    }
    resolve_handle(xrpc, "https://public.api.bsky.app", handle).await
}
