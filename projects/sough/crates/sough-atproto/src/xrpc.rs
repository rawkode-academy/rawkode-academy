//! Minimal XRPC client and sessions signed in by OAuth (`DPoP`) or password (devnet).

use std::sync::Arc;

use reqwest::StatusCode;
use reqwest::header::{HeaderMap, HeaderValue};
use serde::Deserialize;
use serde_json::Value;
use sough_core::{Error, Result};
use tokio::sync::{Mutex, RwLock};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::endpoint::{
    MAX_XRPC_BODY_BYTES, build_http_client, checked_base_url, checked_url, is_transient_status,
    read_bounded, read_bounded_bytes, transient_backoff,
};
use crate::identity::validate_did;
use crate::oauth::{GrantSink, OAuthAuth, OAuthGrant};

const MAX_TRANSIENT_RETRIES: u32 = 3;

/// Hardened XRPC HTTP client with SSRF, redirect, timeout and body-size guards.
#[derive(Clone)]
pub struct Xrpc {
    http: std::result::Result<reqwest::Client, String>,
    allow_insecure_local: bool,
}

impl Default for Xrpc {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Deserialize)]
struct XrpcError {
    error: Option<String>,
    message: Option<String>,
}

/// A raw HTTP response, before XRPC error mapping.
pub(crate) struct Response {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub text: String,
}

/// A raw binary HTTP response.
pub(crate) struct BytesResponse {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub bytes: Vec<u8>,
}

fn validate_nsid(nsid: &str) -> Result<()> {
    if nsid.is_empty()
        || nsid.len() > 256
        || nsid.contains("..")
        || nsid
            .bytes()
            .any(|b| b.is_ascii_control() || matches!(b, b'/' | b'\\' | b'?' | b'#' | b' '))
    {
        return Err(Error::malformed(
            "nsid",
            format!("invalid XRPC NSID: {nsid}"),
        ));
    }
    Ok(())
}

impl Xrpc {
    /// Creates a hardened client requiring HTTPS on non-private hosts.
    #[must_use]
    pub fn new() -> Self {
        Self {
            http: build_http_client(false),
            allow_insecure_local: false,
        }
    }

    /// Permits `http://` access to explicit loopback endpoints (`localhost`, `127.0.0.1`, `[::1]`).
    #[must_use]
    pub fn with_insecure_local(mut self, allow: bool) -> Self {
        self.allow_insecure_local = allow;
        self.http = build_http_client(allow);
        self
    }

    /// Returns whether explicit local-loopback `http://` endpoints are permitted.
    #[must_use]
    pub fn allow_insecure_local(&self) -> bool {
        self.allow_insecure_local
    }

    pub(crate) fn client(&self) -> Result<&reqwest::Client> {
        self.http
            .as_ref()
            .map_err(|e| Error::port("network", format!("http client: {e}")))
    }

    pub(crate) fn request(
        &self,
        base: &str,
        nsid: &str,
        params: &[(&str, &str)],
        body: Option<&Value>,
    ) -> Result<reqwest::RequestBuilder> {
        validate_nsid(nsid)?;
        let base_url = checked_base_url("pds", base, self.allow_insecure_local)?;
        let url = format!("{}/xrpc/{nsid}", base_url.as_str().trim_end_matches('/'));
        let client = self.client()?;
        Ok(match body {
            None => client.get(url).query(params),
            Some(body) => client.post(url).json(body),
        })
    }

    pub(crate) async fn execute_bounded_bytes(
        &self,
        what: &str,
        req: reqwest::Request,
        max_bytes: usize,
    ) -> Result<BytesResponse> {
        checked_url("xrpc endpoint", req.url(), self.allow_insecure_local)?;
        let res = self
            .client()?
            .execute(req)
            .await
            .map_err(|e| Error::port("network", format!("{what}: {e}")))?;
        let (status, headers, bytes) = read_bounded_bytes(what, res, max_bytes).await?;
        Ok(BytesResponse {
            status,
            headers,
            bytes,
        })
    }

    pub(crate) async fn execute_bounded(
        &self,
        what: &str,
        req: reqwest::Request,
        max_bytes: usize,
    ) -> Result<Response> {
        checked_url("xrpc endpoint", req.url(), self.allow_insecure_local)?;
        let res = self
            .client()?
            .execute(req)
            .await
            .map_err(|e| Error::port("network", format!("{what}: {e}")))?;
        read_bounded(what, res, max_bytes).await
    }

    pub(crate) async fn send_bytes_with_retry(
        &self,
        what: &str,
        req: reqwest::Request,
        max_bytes: usize,
        retry_on_500: bool,
    ) -> Result<BytesResponse> {
        let mut attempts = 0u32;
        let mut current = Some(req);
        while let Some(r) = current.take() {
            let backup = r.try_clone();
            let res = self.execute_bounded_bytes(what, r, max_bytes).await?;
            let retriable = res.status == StatusCode::TOO_MANY_REQUESTS
                || matches!(res.status.as_u16(), 502..=504)
                || (retry_on_500 && is_transient_status(res.status));
            if retriable
                && attempts < MAX_TRANSIENT_RETRIES
                && let Some(cloned) = backup
            {
                tokio::time::sleep(transient_backoff(attempts, &res.headers)).await;
                attempts += 1;
                current = Some(cloned);
                continue;
            }
            return Ok(res);
        }
        Err(Error::port("network", what.to_owned()))
    }

    pub(crate) async fn send_with_retry(
        &self,
        what: &str,
        req: reqwest::Request,
        max_bytes: usize,
        retry_on_500: bool,
    ) -> Result<Response> {
        let res = self
            .send_bytes_with_retry(what, req, max_bytes, retry_on_500)
            .await?;
        let text =
            String::from_utf8(res.bytes).map_err(|e| Error::malformed("http response body", e))?;
        Ok(Response {
            status: res.status,
            headers: res.headers,
            text,
        })
    }

    /// Sends an XRPC GET query.
    pub async fn query(
        &self,
        base: &str,
        nsid: &str,
        params: &[(&str, &str)],
        headers: HeaderMap,
    ) -> Result<Value> {
        let req = self
            .request(base, nsid, params, None)?
            .headers(headers)
            .build()
            .map_err(|e| Error::port("network", format!("{nsid}: {e}")))?;
        let res = self
            .send_with_retry(nsid, req, MAX_XRPC_BODY_BYTES, true)
            .await?;
        parse(nsid, res)
    }

    /// Sends an XRPC POST procedure.
    pub async fn procedure(
        &self,
        base: &str,
        nsid: &str,
        body: &Value,
        headers: HeaderMap,
    ) -> Result<Value> {
        let req = self
            .request(base, nsid, &[], Some(body))?
            .headers(headers)
            .build()
            .map_err(|e| Error::port("network", format!("{nsid}: {e}")))?;
        let res = self
            .send_with_retry(nsid, req, MAX_XRPC_BODY_BYTES, false)
            .await?;
        parse(nsid, res)
    }
}

fn map_error_response(nsid: &str, status: StatusCode, text: &str) -> Error {
    let err: XrpcError = serde_json::from_str(text).unwrap_or(XrpcError {
        error: None,
        message: Some(text.to_owned()),
    });
    let code = err.error.unwrap_or_default();
    let message = err.message.unwrap_or_default();
    let detail = format!("{nsid}: {code} {message}");
    match (status.as_u16(), code.as_str()) {
        (_, "ExpiredToken") => Error::Port {
            port: "session-expired",
            detail,
        },
        (401 | 403, _) | (_, "NotAuthorized" | "AccountNotAuthorized" | "AuthRequired") => {
            Error::NotAuthorized(detail)
        }
        (404, _) | (_, "RecordNotFound" | "SpaceNotFound" | "RepoNotFound") => {
            Error::NotFound(detail)
        }
        (409, _) | (_, "InvalidSwap") => Error::Conflict(detail),
        (400, _) => Error::Protocol(detail),
        _ => Error::port("pds", detail),
    }
}

pub(crate) fn parse(nsid: &str, res: Response) -> Result<Value> {
    let Response {
        status,
        text,
        headers,
    } = res;
    if status.is_success() {
        // A fast phone must not advance the account through future publications.
        if nsid == "com.atproto.space.listRecords"
            && let Some(server) = headers
                .get(reqwest::header::DATE)
                .and_then(|v| v.to_str().ok())
                .and_then(sough_core::feed_parser::parse_feed_date)
            && server.abs_diff(sough_core::ports::Clock::now_secs(
                &sough_core::ports::SystemClock,
            )) > 60
        {
            return Err(Error::Conflict("Device and PDS clocks differ by over a minute. Check automatic time before syncing.".into()));
        }
        return if text.is_empty() {
            Ok(Value::Null)
        } else {
            serde_json::from_str(&text).map_err(|e| Error::malformed("xrpc response", e))
        };
    }
    Err(map_error_response(nsid, status, &text))
}

#[derive(Clone, Zeroize, ZeroizeOnDrop)]
struct Tokens {
    access: String,
    refresh: String,
}

struct PasswordAuth {
    identifier: String,
    password: Zeroizing<String>,
    tokens: RwLock<(Tokens, u64)>,
    refresh_lock: Mutex<()>,
}

enum Auth {
    Password(PasswordAuth),
    OAuth(Box<OAuthAuth>),
}

/// A signed-in session with one PDS.
#[derive(Clone)]
pub struct Session {
    xrpc: Xrpc,
    pds: String,
    did: String,
    auth: Arc<Auth>,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("pds", &self.pds)
            .field("did", &self.did)
            .finish_non_exhaustive()
    }
}

/// Validates and extracts `#atproto_pds` from a DID document.
pub fn pds_from_did_doc(
    did: &str,
    doc: &Value,
    allow_insecure_local: bool,
) -> Result<Option<String>> {
    let Some(services) = doc["service"].as_array() else {
        return Ok(None);
    };
    let full_id = format!("{did}#atproto_pds");
    let Some(svc) = services.iter().find(|s| {
        s["id"]
            .as_str()
            .is_some_and(|id| id == "#atproto_pds" || id == full_id)
            && s["type"].as_str() == Some("AtprotoPersonalDataServer")
    }) else {
        return Ok(None);
    };
    let Some(raw) = svc["serviceEndpoint"].as_str() else {
        return Err(Error::malformed(
            "did document",
            "missing atproto_pds serviceEndpoint",
        ));
    };
    let url = checked_base_url("atproto_pds", raw, allow_insecure_local)?;
    Ok(Some(url.as_str().trim_end_matches('/').to_owned()))
}

impl Session {
    /// Signs in with handle (or DID) and account password (for local devnets).
    pub async fn login(xrpc: Xrpc, pds: &str, identifier: &str, password: &str) -> Result<Self> {
        let allow_local = xrpc.allow_insecure_local();
        let entry = checked_base_url("pds", pds, allow_local)?
            .as_str()
            .trim_end_matches('/')
            .to_owned();
        let body = Zeroizing::new(
            serde_json::json!({ "identifier": identifier, "password": password }).to_string(),
        );
        let body_val: Value =
            serde_json::from_str(&body).map_err(|e| Error::malformed("createSession body", e))?;
        let res = xrpc
            .procedure(
                &entry,
                "com.atproto.server.createSession",
                &body_val,
                HeaderMap::new(),
            )
            .await?;
        let field = |k: &str| -> Result<String> {
            res[k]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .ok_or_else(|| Error::malformed("createSession", format!("missing {k}")))
        };
        let did = field("did")?;
        validate_did(&did, allow_local)?;
        let pds = match res.get("didDoc") {
            Some(doc) if !doc.is_null() => {
                if let Some(doc_id) = doc["id"].as_str()
                    && doc_id != did
                {
                    return Err(Error::Protocol(format!(
                        "createSession didDoc id {doc_id} does not match {did}"
                    )));
                }
                pds_from_did_doc(&did, doc, allow_local)?.unwrap_or(entry)
            }
            _ => entry,
        };
        Ok(Self {
            did,
            auth: Arc::new(Auth::Password(PasswordAuth {
                tokens: RwLock::new((
                    Tokens {
                        access: field("accessJwt")?,
                        refresh: field("refreshJwt")?,
                    },
                    0,
                )),
                identifier: identifier.into(),
                password: Zeroizing::new(password.into()),
                refresh_lock: Mutex::new(()),
            })),
            xrpc,
            pds,
        })
    }

    /// Resumes an OAuth grant lazily without immediate network I/O.
    pub fn oauth(xrpc: Xrpc, grant: OAuthGrant, on_rotate: Option<GrantSink>) -> Result<Self> {
        let allow_local = xrpc.allow_insecure_local();
        let did = grant.did.clone();
        let pds = checked_base_url("pds", &grant.pds, allow_local)?
            .as_str()
            .trim_end_matches('/')
            .to_owned();
        let auth = OAuthAuth::new(grant, on_rotate, allow_local)?;
        Ok(Self {
            xrpc,
            pds,
            did,
            auth: Arc::new(Auth::OAuth(Box::new(auth))),
        })
    }

    pub(crate) fn ensure_library_scope(&self) -> Result<()> {
        if let Auth::OAuth(o) = self.auth.as_ref()
            && !crate::oauth::scopes_cover(&o.expected_scope, &crate::oauth::scope())
        {
            return Err(Error::NotAuthorized(
                "Sign out and reconnect Sough to grant access to saved items and catch-up.".into(),
            ));
        }
        Ok(())
    }

    /// Revokes session tokens and wipes in-memory secrets.
    pub async fn revoke(&self) -> Result<()> {
        match self.auth.as_ref() {
            Auth::OAuth(o) => o.revoke(&self.xrpc).await,
            Auth::Password(p) => {
                let (headers, _) = Self::bearer(&p.tokens, true).await?;
                let res = self
                    .xrpc
                    .procedure(
                        &self.pds,
                        "com.atproto.server.deleteSession",
                        &Value::Null,
                        headers,
                    )
                    .await;
                let mut guard = p.tokens.write().await;
                guard.0.access.zeroize();
                guard.0.refresh.zeroize();
                guard.1 += 1;
                res.map(|_| ())
            }
        }
    }

    /// Signed-in account DID.
    #[must_use]
    pub fn did(&self) -> &str {
        &self.did
    }

    /// PDS base URL.
    #[must_use]
    pub fn pds(&self) -> &str {
        &self.pds
    }

    /// Underlying XRPC client.
    #[must_use]
    pub fn xrpc(&self) -> &Xrpc {
        &self.xrpc
    }

    async fn bearer(tokens: &RwLock<(Tokens, u64)>, refresh: bool) -> Result<(HeaderMap, u64)> {
        let (t, epoch) = &*tokens.read().await;
        let token = if refresh { &t.refresh } else { &t.access };
        let val = HeaderValue::from_str(&format!("Bearer {token}"))
            .map_err(|e| Error::malformed("session token header", e))?;
        let mut h = HeaderMap::new();
        h.insert(reqwest::header::AUTHORIZATION, val);
        Ok((h, *epoch))
    }

    async fn refresh_password(&self, p: &PasswordAuth, failed_epoch: u64) -> Result<()> {
        let _guard = p.refresh_lock.lock().await;
        if p.tokens.read().await.1 != failed_epoch {
            return Ok(());
        }
        let refresh_headers = Self::bearer(&p.tokens, true).await?.0;
        let refreshed = self
            .xrpc
            .procedure(
                &self.pds,
                "com.atproto.server.refreshSession",
                &Value::Null,
                refresh_headers,
            )
            .await;
        let tokens = if let Ok(res) = refreshed
            && let Some(access) = res["accessJwt"].as_str().filter(|s| !s.is_empty())
            && let Some(refresh) = res["refreshJwt"].as_str().filter(|s| !s.is_empty())
        {
            Tokens {
                access: access.to_owned(),
                refresh: refresh.to_owned(),
            }
        } else {
            let fresh = Self::login(
                self.xrpc.clone(),
                &self.pds,
                &p.identifier,
                p.password.as_str(),
            )
            .await?;
            let Auth::Password(f) = fresh.auth.as_ref() else {
                unreachable!("login creates password session")
            };
            f.tokens.read().await.0.clone()
        };
        let mut guard = p.tokens.write().await;
        guard.0 = tokens;
        guard.1 = failed_epoch + 1;
        Ok(())
    }

    async fn call(
        &self,
        nsid: &str,
        params: &[(&str, &str)],
        body: Option<&Value>,
    ) -> Result<Value> {
        match self.auth.as_ref() {
            Auth::Password(p) => {
                let send = || async {
                    let (headers, epoch) = Self::bearer(&p.tokens, false).await?;
                    let req = self
                        .xrpc
                        .request(&self.pds, nsid, params, body)?
                        .headers(headers)
                        .build()
                        .map_err(|e| Error::port("network", format!("{nsid}: {e}")))?;
                    let retry_500 = body.is_none();
                    let res = self
                        .xrpc
                        .send_with_retry(nsid, req, MAX_XRPC_BODY_BYTES, retry_500)
                        .await?;
                    Ok((parse(nsid, res), epoch))
                };
                let (first, epoch) = send().await?;
                match first {
                    Err(Error::Port {
                        port: "session-expired",
                        ..
                    }) => {
                        self.refresh_password(p, epoch).await?;
                        send().await?.0
                    }
                    other => other,
                }
            }
            Auth::OAuth(o) => {
                let res = o
                    .send(&self.xrpc, nsid, |x| {
                        x.request(&self.pds, nsid, params, body)
                    })
                    .await?;
                parse(nsid, res)
            }
        }
    }

    /// Sends an authenticated GET query.
    pub async fn query(&self, nsid: &str, params: &[(&str, &str)]) -> Result<Value> {
        self.call(nsid, params, None).await
    }

    /// Sends an authenticated POST procedure.
    pub async fn procedure(&self, nsid: &str, body: &Value) -> Result<Value> {
        self.call(nsid, &[], Some(body)).await
    }
}
