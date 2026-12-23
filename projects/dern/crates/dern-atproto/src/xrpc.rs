//! Minimal XRPC client, and sessions signed in by password or by OAuth.

use std::sync::Arc;

use dern_core::{Error, Result};
use reqwest::StatusCode;
use reqwest::header::{HeaderMap, HeaderValue};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::{Mutex, RwLock};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::endpoint::{
    MAX_XRPC_BODY_BYTES, RateLimitPolicy, build_http_client, checked_base_url, checked_url,
    is_transient_status, rate_limit_hint, read_bounded, read_bounded_bytes, transient_backoff,
    unix_now,
};
use crate::identity::validate_did;
use crate::oauth::{GrantSink, OAuthAuth, OAuthGrant, SharedGrant};

const MAX_TRANSIENT_RETRIES: u32 = 3;

/// A thin XRPC client with SSRF, redirect, timeout, and body-size guards.
#[derive(Clone)]
pub struct Xrpc {
    http: std::result::Result<reqwest::Client, String>,
    allow_insecure_local: bool,
    rate_limit: RateLimitPolicy,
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

/// A raw HTTP response with unbounded UTF-8 requirements (for binary blobs).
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
    /// Creates a hardened client.
    ///
    /// Production defaults require HTTPS and reject private, loopback,
    /// link-local, and cloud-metadata addresses. Use
    /// [`Xrpc::with_insecure_local`] for local test networks.
    #[must_use]
    pub fn new() -> Self {
        Self {
            http: build_http_client(false),
            allow_insecure_local: false,
            rate_limit: RateLimitPolicy::default(),
        }
    }

    /// Enables or disables `http://` access to explicit loopback endpoints
    /// (`localhost`, `127.0.0.1`, `[::1]`) for local test networks.
    #[must_use]
    pub fn with_insecure_local(mut self, allow: bool) -> Self {
        self.allow_insecure_local = allow;
        self.http = build_http_client(allow);
        self
    }

    #[cfg(test)]
    pub(crate) fn with_rate_limit(mut self, policy: RateLimitPolicy) -> Self {
        self.rate_limit = policy;
        self
    }

    /// Whether explicit local-loopback `http://` endpoints are permitted.
    #[must_use]
    pub fn allow_insecure_local(&self) -> bool {
        self.allow_insecure_local
    }

    pub(crate) fn client(&self) -> Result<&reqwest::Client> {
        self.http
            .as_ref()
            .map_err(|e| Error::port("network", format!("http client: {e}")))
    }

    /// Builds an XRPC request: a query (GET) when `body` is `None`, else a
    /// procedure (POST with a JSON body).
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

    /// Builds a binary XRPC POST request (e.g. `com.atproto.repo.uploadBlob`).
    pub(crate) fn raw_post_request(
        &self,
        base: &str,
        nsid: &str,
        content_type: &str,
        body: Vec<u8>,
    ) -> Result<reqwest::RequestBuilder> {
        validate_nsid(nsid)?;
        let base_url = checked_base_url("pds", base, self.allow_insecure_local)?;
        let url = format!("{}/xrpc/{nsid}", base_url.as_str().trim_end_matches('/'));
        let client = self.client()?;
        Ok(client
            .post(url)
            .header(reqwest::header::CONTENT_TYPE, content_type)
            .body(body))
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

    #[cfg(test)]
    pub(crate) async fn execute(&self, what: &str, req: reqwest::Request) -> Result<Response> {
        self.execute_bounded(what, req, MAX_XRPC_BODY_BYTES).await
    }

    pub(crate) async fn send_bytes_with_retry(
        &self,
        what: &str,
        req: reqwest::Request,
        max_bytes: usize,
        retry_on_500: bool,
    ) -> Result<BytesResponse> {
        let mut attempts = 0u32;
        let mut limited = 0u32;
        let mut limited_wait = std::time::Duration::ZERO;
        let mut current = Some(req);
        while let Some(r) = current.take() {
            let backup = r.try_clone();
            let res = self.execute_bounded_bytes(what, r, max_bytes).await?;
            let Some(cloned) = backup else {
                return Ok(res);
            };
            // Rate limits get a long, bounded budget of their own: a bulk
            // write can stay limited for a minute or more.
            if res.status == StatusCode::TOO_MANY_REQUESTS {
                let Some(wait) = self
                    .rate_limit
                    .next_delay(limited, limited_wait, &res.headers)
                else {
                    return Ok(explain_rate_limit(res));
                };
                tokio::time::sleep(wait).await;
                limited += 1;
                limited_wait += wait;
                current = Some(cloned);
                continue;
            }
            let retriable = matches!(res.status.as_u16(), 502..=504)
                || (retry_on_500 && is_transient_status(res.status));
            if retriable && attempts < MAX_TRANSIENT_RETRIES {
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

    /// Sends a query (GET).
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

    /// Sends a bounded binary query (GET), returning raw bytes on 2xx.
    pub async fn get_bytes(
        &self,
        base: &str,
        nsid: &str,
        params: &[(&str, &str)],
        headers: HeaderMap,
        max_bytes: usize,
    ) -> Result<Vec<u8>> {
        let req = self
            .request(base, nsid, params, None)?
            .headers(headers)
            .build()
            .map_err(|e| Error::port("network", format!("{nsid}: {e}")))?;
        let res = self
            .send_bytes_with_retry(nsid, req, max_bytes, true)
            .await?;
        parse_bytes(nsid, res)
    }

    /// Sends a procedure (POST with a JSON body).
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

pub(crate) fn parse_bytes(nsid: &str, res: BytesResponse) -> Result<Vec<u8>> {
    if res.status.is_success() {
        return Ok(res.bytes);
    }
    let text = String::from_utf8_lossy(&res.bytes).into_owned();
    Err(map_error_response(nsid, res.status, &text))
}

/// `res`, a final 429, with an error that says when to try again.
fn explain_rate_limit(mut res: BytesResponse) -> BytesResponse {
    if let Some(wait) = rate_limit_hint(&res.headers, unix_now()) {
        let minutes = wait.as_secs().div_ceil(60).max(1);
        let message = format!(
            "the server's limit on how much this account may do in a period is used up. \
             Try again in {minutes} minute(s)"
        );
        res.bytes = json!({ "error": "RateLimitExceeded", "message": message })
            .to_string()
            .into_bytes();
    }
    res
}

fn map_error_response(nsid: &str, status: StatusCode, text: &str) -> Error {
    let err: XrpcError = serde_json::from_str(text).unwrap_or(XrpcError {
        error: None,
        message: Some(text.to_owned()),
    });
    let code = err.error.unwrap_or_default();
    let message = err.message.unwrap_or_default();
    let mut detail = format!("{nsid}: {code} {message}");
    if message.contains("Bad token scope") || message.contains("Missing required scope") {
        detail.push_str(
            " (atproto spaces refuse app passwords: sign in with OAuth, \
             or with the account password on a test network; if you signed \
             in before Dern last widened its scopes, run `dern login` again)",
        );
    }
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
        (409, _) | (_, "InvalidSwap" | "RecordAlreadyExists") => Error::Port {
            port: "conflict",
            detail,
        },
        (400, _) => Error::Protocol(detail),
        _ => Error::port("pds", detail),
    }
}

/// Maps an XRPC response to a value or to Dern's error kinds.
pub(crate) fn parse(nsid: &str, res: Response) -> Result<Value> {
    let Response { status, text, .. } = res;
    if status.is_success() {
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

impl std::fmt::Debug for Tokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tokens").finish_non_exhaustive()
    }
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

/// Validates and extracts the `#atproto_pds` service endpoint of `did` from `doc`.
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
    /// Signs in with a handle (or DID) and the account password.
    ///
    /// atproto spaces refuse app-password tokens, so this only works with
    /// the account's main password. Use it for test networks; on a real
    /// PDS prefer [`Session::oauth`].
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
        let entry_allows_insecure = allow_local && entry.starts_with("http://");
        // Behind an entryway such as bsky.social the account lives on another
        // host, named in its DID document; spaces are served only there.
        let pds = match res.get("didDoc") {
            Some(doc) if !doc.is_null() => {
                if let Some(doc_id) = doc["id"].as_str()
                    && doc_id != did
                {
                    return Err(Error::Protocol(format!(
                        "createSession didDoc id {doc_id} does not match {did}"
                    )));
                }
                pds_from_did_doc(&did, doc, entry_allows_insecure)?.unwrap_or(entry)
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

    /// Resumes an OAuth grant without performing network I/O on construction,
    /// so offline reads work immediately.
    ///
    /// Access tokens are refreshed lazily on the first network call when
    /// missing, expired, or rejected with an expired-token challenge, handing
    /// every rotated grant to `on_rotate` so the caller can persist it.
    pub fn oauth(xrpc: Xrpc, grant: OAuthGrant, on_rotate: Option<GrantSink>) -> Result<Self> {
        Self::oauth_shared(xrpc, grant, on_rotate, None)
    }

    /// Like [`Self::oauth`], for a grant stored where other processes also
    /// load it: refreshes go through `shared`, so two processes never spend
    /// the same single-use refresh token. See [`SharedGrant`].
    pub fn oauth_shared(
        xrpc: Xrpc,
        grant: OAuthGrant,
        on_rotate: Option<GrantSink>,
        shared: Option<SharedGrant>,
    ) -> Result<Self> {
        let allow_local = xrpc.allow_insecure_local();
        let did = grant.did.clone();
        let pds = checked_base_url("pds", &grant.pds, allow_local)?
            .as_str()
            .trim_end_matches('/')
            .to_owned();
        let auth = OAuthAuth::new(grant, on_rotate, shared, allow_local)?;
        Ok(Self {
            xrpc,
            pds,
            did,
            auth: Arc::new(Auth::OAuth(Box::new(auth))),
        })
    }

    /// Explicitly refreshes the OAuth tokens now, persisting via the grant sink.
    pub async fn refresh_oauth(&self) -> Result<()> {
        match self.auth.as_ref() {
            Auth::OAuth(o) => o.refresh(&self.xrpc).await,
            Auth::Password(p) => {
                let epoch = p.tokens.read().await.1;
                self.refresh_password(p, epoch).await
            }
        }
    }

    /// Revokes the session tokens (RFC 7009 for OAuth, `deleteSession` for password)
    /// and clears in-memory secrets.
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

    /// The current OAuth grant, for persisting; `None` for password sessions.
    pub async fn oauth_grant(&self) -> Option<OAuthGrant> {
        match self.auth.as_ref() {
            Auth::OAuth(o) => Some(o.grant().await),
            Auth::Password(_) => None,
        }
    }

    /// The signed-in account.
    #[must_use]
    pub fn did(&self) -> &str {
        &self.did
    }

    /// The PDS base URL.
    #[must_use]
    pub fn pds(&self) -> &str {
        &self.pds
    }

    /// The underlying client.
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
            // The refresh token expired too: sign in again.
            let fresh = Self::login(
                self.xrpc.clone(),
                &self.pds,
                &p.identifier,
                p.password.as_str(),
            )
            .await?;
            let Auth::Password(f) = fresh.auth.as_ref() else {
                unreachable!("login makes a password session")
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

    /// Authenticated query against the session's PDS, refreshing once on expiry.
    pub async fn query(&self, nsid: &str, params: &[(&str, &str)]) -> Result<Value> {
        self.call(nsid, params, None).await
    }

    /// Authenticated procedure against the session's PDS, refreshing once on expiry.
    pub async fn procedure(&self, nsid: &str, body: &Value) -> Result<Value> {
        self.call(nsid, &[], Some(body)).await
    }

    /// Uploads binary bytes to `com.atproto.repo.uploadBlob` on the session's PDS.
    pub async fn upload_blob(&self, data: &[u8]) -> Result<Value> {
        let nsid = "com.atproto.repo.uploadBlob";
        match self.auth.as_ref() {
            Auth::Password(p) => {
                let send = || async {
                    let (headers, epoch) = Self::bearer(&p.tokens, false).await?;
                    let req = self
                        .xrpc
                        .raw_post_request(
                            &self.pds,
                            nsid,
                            "application/octet-stream",
                            data.to_vec(),
                        )?
                        .headers(headers)
                        .build()
                        .map_err(|e| Error::port("network", format!("{nsid}: {e}")))?;
                    let res = self
                        .xrpc
                        .send_with_retry(nsid, req, MAX_XRPC_BODY_BYTES, false)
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
                let bytes = data.to_vec();
                let res = o
                    .send(&self.xrpc, nsid, |x| {
                        x.raw_post_request(
                            &self.pds,
                            nsid,
                            "application/octet-stream",
                            bytes.clone(),
                        )
                    })
                    .await?;
                parse(nsid, res)
            }
        }
    }

    /// Authenticated bounded binary query against the session's PDS.
    pub async fn get_bytes(
        &self,
        nsid: &str,
        params: &[(&str, &str)],
        max_bytes: usize,
    ) -> Result<Vec<u8>> {
        match self.auth.as_ref() {
            Auth::Password(p) => {
                let send = || async {
                    let (headers, epoch) = Self::bearer(&p.tokens, false).await?;
                    let req = self
                        .xrpc
                        .request(&self.pds, nsid, params, None)?
                        .headers(headers)
                        .build()
                        .map_err(|e| Error::port("network", format!("{nsid}: {e}")))?;
                    let res = self
                        .xrpc
                        .send_bytes_with_retry(nsid, req, max_bytes, true)
                        .await?;
                    Ok((parse_bytes(nsid, res), epoch))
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
                    .send_bytes_bounded(&self.xrpc, nsid, max_bytes, |x| {
                        x.request(&self.pds, nsid, params, None)
                    })
                    .await?;
                parse_bytes(nsid, res)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DID_A: &str = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";

    #[test]
    fn finds_only_valid_atproto_pds_in_a_did_document() {
        let doc = serde_json::json!({ "service": [
            { "id": "#other", "type": "AtprotoPersonalDataServer", "serviceEndpoint": "https://x.example" },
            { "id": "#evil_atproto_pds", "type": "AtprotoPersonalDataServer", "serviceEndpoint": "https://evil.example" },
            { "id": "#atproto_pds", "type": "OtherType", "serviceEndpoint": "https://wrong.example" },
            { "id": "#atproto_pds", "type": "AtprotoPersonalDataServer",
              "serviceEndpoint": "https://pds.example/" },
        ]});
        assert_eq!(
            pds_from_did_doc(DID_A, &doc, false).unwrap().as_deref(),
            Some("https://pds.example")
        );
        let full_id_doc = serde_json::json!({ "service": [
            { "id": format!("{DID_A}#atproto_pds"), "type": "AtprotoPersonalDataServer",
              "serviceEndpoint": "https://pds2.example" },
        ]});
        assert_eq!(
            pds_from_did_doc(DID_A, &full_id_doc, false)
                .unwrap()
                .as_deref(),
            Some("https://pds2.example")
        );
        let ssrf_doc = serde_json::json!({ "service": [
            { "id": "#atproto_pds", "type": "AtprotoPersonalDataServer",
              "serviceEndpoint": "http://169.254.169.254" },
        ]});
        assert!(pds_from_did_doc(DID_A, &ssrf_doc, false).is_err());
        assert_eq!(pds_from_did_doc(DID_A, &Value::Null, false).unwrap(), None);
    }

    #[test]
    fn explains_refused_app_passwords() {
        let res = Response {
            status: StatusCode::BAD_REQUEST,
            headers: HeaderMap::new(),
            text: r#"{"error":"InvalidToken","message":"Bad token scope"}"#.into(),
        };
        let err = parse("com.atproto.space.createSpace", res).unwrap_err();
        assert!(err.to_string().contains("refuse app passwords"), "{err}");
    }

    #[test]
    fn distinguishes_record_not_found_from_generic_400_and_maps_409() {
        let rnf = Response {
            status: StatusCode::BAD_REQUEST,
            headers: HeaderMap::new(),
            text: r#"{"error":"RecordNotFound","message":"Could not locate record"}"#.into(),
        };
        assert!(matches!(
            parse("com.atproto.repo.getRecord", rnf),
            Err(Error::NotFound(_))
        ));

        let bad = Response {
            status: StatusCode::BAD_REQUEST,
            headers: HeaderMap::new(),
            text: r#"{"error":"InvalidRequest","message":"bad repo"}"#.into(),
        };
        assert!(matches!(
            parse("com.atproto.repo.getRecord", bad),
            Err(Error::Protocol(_))
        ));

        let conflict = Response {
            status: StatusCode::CONFLICT,
            headers: HeaderMap::new(),
            text: r#"{"error":"SpaceAlreadyExists","message":"exists"}"#.into(),
        };
        assert!(matches!(
            parse("com.atproto.space.createSpace", conflict),
            Err(Error::Port {
                port: "conflict",
                ..
            })
        ));
    }

    #[tokio::test]
    async fn rejects_bearer_header_crlf_injection() {
        let tokens = RwLock::new((
            Tokens {
                access: "bad\r\nX-Injected: evil".into(),
                refresh: "ok".into(),
            },
            0,
        ));
        assert!(Session::bearer(&tokens, false).await.is_err());
    }

    #[tokio::test]
    async fn xrpc_blocks_redirects_and_oversized_bodies() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buf = [0u8; 1024];
                    let n = s.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    if req.contains("redirectTest") {
                        let resp = "HTTP/1.1 302 Found\r\nlocation: http://169.254.169.254/latest\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
                        let _ = s.write_all(resp.as_bytes()).await;
                    } else {
                        let big = "a".repeat(2048);
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\ncontent-type: text/plain\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                            big.len(),
                            big
                        );
                        let _ = s.write_all(resp.as_bytes()).await;
                    }
                });
            }
        });

        let xrpc = Xrpc::new().with_insecure_local(true);
        // Redirect must NOT be followed.
        let req = xrpc
            .client()
            .unwrap()
            .get(format!("http://localhost:{port}/xrpc/redirectTest"))
            .build()
            .unwrap();
        let res = xrpc.execute("redirect", req).await.unwrap();
        assert_eq!(res.status, StatusCode::FOUND);

        // Oversized body must fail before allocating unbounded memory.
        let req = xrpc
            .client()
            .unwrap()
            .get(format!("http://localhost:{port}/xrpc/bigTest"))
            .build()
            .unwrap();
        assert!(xrpc.execute_bounded("big", req, 512).await.is_err());
    }

    fn mock_pds_reply(
        req: &str,
        query_calls: &std::sync::atomic::AtomicUsize,
        refresh_calls: &std::sync::atomic::AtomicUsize,
    ) -> String {
        use std::sync::atomic::Ordering;

        if req.contains("createSession") {
            let body = serde_json::json!({
                "did": DID_A,
                "accessJwt": "at-0",
                "refreshJwt": "rt-0"
            })
            .to_string();
            format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                body.len(),
                body
            )
        } else if req.contains("refreshSession") {
            let count = refresh_calls.fetch_add(1, Ordering::SeqCst) + 1;
            let body = serde_json::json!({
                "accessJwt": format!("at-{count}"),
                "refreshJwt": format!("rt-{count}")
            })
            .to_string();
            format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                body.len(),
                body
            )
        } else if req.contains("retry429") {
            let attempt = query_calls.fetch_add(1, Ordering::SeqCst);
            if attempt == 0 {
                let body = r#"{"error":"RateLimitExceeded","message":"slow down"}"#;
                format!(
                    "HTTP/1.1 429 Too Many Requests\r\nretry-after: 0\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                    body.len(),
                    body
                )
            } else {
                let body = r#"{"ok":true}"#;
                format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                    body.len(),
                    body
                )
            }
        } else if req.contains("Bearer at-0") {
            let body = r#"{"error":"ExpiredToken","message":"expired"}"#;
            format!(
                "HTTP/1.1 400 Bad Request\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                body.len(),
                body
            )
        } else {
            let body = r#"{"ok":true}"#;
            format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                body.len(),
                body
            )
        }
    }

    #[tokio::test]
    async fn xrpc_retries_transient_429_and_serializes_password_refresh() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        let query_calls = Arc::new(AtomicUsize::new(0));
        let refresh_calls = Arc::new(AtomicUsize::new(0));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let q_srv = Arc::clone(&query_calls);
        let r_srv = Arc::clone(&refresh_calls);
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let q_cnt = Arc::clone(&q_srv);
                let r_cnt = Arc::clone(&r_srv);
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let len = stream.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..len]).into_owned();
                    let resp = mock_pds_reply(&req, &q_cnt, &r_cnt);
                    let _ = stream.write_all(resp.as_bytes()).await;
                });
            }
        });

        let base = format!("http://localhost:{port}");
        let xrpc = Xrpc::new().with_insecure_local(true);
        let res = xrpc
            .query(&base, "app.bsky.retry429", &[], HeaderMap::new())
            .await
            .unwrap();
        assert_eq!(res["ok"], true);
        assert_eq!(query_calls.load(Ordering::SeqCst), 2);

        let session = Session::login(xrpc, &base, "alice.test", "pw")
            .await
            .unwrap();
        let mut tasks = Vec::new();
        for _ in 0..8 {
            let sess = session.clone();
            tasks.push(tokio::spawn(async move {
                sess.query("app.bsky.ping", &[]).await.unwrap()
            }));
        }
        for task in tasks {
            assert_eq!(task.await.unwrap()["ok"], true);
        }
        assert_eq!(refresh_calls.load(Ordering::SeqCst), 1);
    }

    /// Serves `limited` rate-limited replies before answering, counting calls.
    async fn rate_limited_server(
        limited: usize,
        headers: &'static str,
    ) -> (u16, Arc<std::sync::atomic::AtomicUsize>) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        let calls = Arc::new(AtomicUsize::new(0));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let srv = Arc::clone(&calls);
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let calls = Arc::clone(&srv);
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let _ = stream.read(&mut buf).await;
                    let resp = if calls.fetch_add(1, Ordering::SeqCst) < limited {
                        let body = r#"{"error":"RateLimitExceeded","message":"slow down"}"#;
                        format!(
                            "HTTP/1.1 429 Too Many Requests\r\n{headers}content-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                            body.len()
                        )
                    } else {
                        let body = r#"{"ok":true}"#;
                        format!(
                            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                            body.len()
                        )
                    };
                    let _ = stream.write_all(resp.as_bytes()).await;
                });
            }
        });
        (port, calls)
    }

    #[tokio::test]
    async fn xrpc_rides_out_a_long_rate_limit_on_writes() {
        use std::sync::atomic::Ordering;

        // More 429s in a row than the old three retries allowed.
        let (port, calls) = rate_limited_server(6, "retry-after: 0\r\n").await;
        let base = format!("http://localhost:{port}");
        let xrpc = Xrpc::new().with_insecure_local(true);
        let res = xrpc
            .procedure(
                &base,
                "com.atproto.space.createRecord",
                &serde_json::json!({}),
                HeaderMap::new(),
            )
            .await
            .unwrap();
        assert_eq!(res["ok"], true);
        assert_eq!(calls.load(Ordering::SeqCst), 7);
    }

    #[tokio::test]
    async fn xrpc_backs_off_without_hints_and_gives_up_when_the_budget_runs_out() {
        use std::sync::atomic::Ordering;
        use std::time::{Duration, Instant};

        // No hint: exponential backoff from `base`.
        let policy = RateLimitPolicy {
            max_retries: 3,
            max_total_wait: Duration::from_secs(5),
            base: Duration::from_millis(20),
            max_wait: Duration::from_secs(1),
        };
        let (port, calls) = rate_limited_server(usize::MAX, "").await;
        let base = format!("http://localhost:{port}");
        let xrpc = Xrpc::new()
            .with_insecure_local(true)
            .with_rate_limit(policy);
        let started = Instant::now();
        let err = xrpc
            .query(&base, "app.bsky.limited", &[], HeaderMap::new())
            .await
            .unwrap_err();
        // At least half of 20 + 40 + 80 ms.
        assert!(started.elapsed() >= Duration::from_millis(70));
        assert!(matches!(err, Error::Port { port: "pds", .. }), "{err:?}");
        assert_eq!(calls.load(Ordering::SeqCst), 4);

        // A reset beyond the budget is not waited for at all.
        let (port, calls) = rate_limited_server(usize::MAX, "ratelimit-reset: 3600\r\n").await;
        let base = format!("http://localhost:{port}");
        let xrpc = Xrpc::new().with_insecure_local(true);
        let err = xrpc
            .query(&base, "app.bsky.limited", &[], HeaderMap::new())
            .await
            .unwrap_err();
        assert!(err.to_string().contains("in 60 minute(s)"), "{err}");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn https_pds_diddoc_cannot_redirect_to_loopback_http_even_in_local_mode() {
        let doc = serde_json::json!({
            "id": "did:plc:abcdefghijklmnopqrstuvwx",
            "service": [{
                "id": "#atproto_pds",
                "type": "AtprotoPersonalDataServer",
                "serviceEndpoint": "http://127.0.0.1:2583"
            }]
        });
        // Allowed for http:// local entrypoint, forbidden when gated for https:// entrypoint.
        assert!(pds_from_did_doc("did:plc:abcdefghijklmnopqrstuvwx", &doc, true).is_ok());
        assert!(pds_from_did_doc("did:plc:abcdefghijklmnopqrstuvwx", &doc, false).is_err());
    }
}
