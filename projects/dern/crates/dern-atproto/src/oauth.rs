//! atproto OAuth for a native client.
//!
//! atproto spaces refuse app-password tokens, so on a real PDS Dern signs in
//! with OAuth. Dern is a public "loopback" client: its client ID is
//! `http://localhost?…`, which every atproto authorization server accepts
//! without hosted metadata, and the authorization code comes back to a
//! listener on `127.0.0.1`.
//!
//! The flow follows the atproto OAuth profile: pushed authorization
//! requests, PKCE (S256), DPoP-bound tokens (ES256, with server nonces), and
//! checks that the token's subject is the requested account, its granted
//! scopes cover what Dern requested, and its PDS names the issuing
//! authorization server (`resource == pds`).

use std::collections::HashMap;
use std::fmt::Write as _;
use std::future::Future;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use dern_core::nsid;
use dern_core::{Error, Result};
use p256::ecdsa::signature::Signer as _;
use p256::ecdsa::{Signature, SigningKey};
use p256::elliptic_curve::Generate as _;
use rand::RngCore as _;
use rand::rngs::OsRng;
use reqwest::header::{HeaderMap, HeaderValue, WWW_AUTHENTICATE};
use reqwest::{StatusCode, Url};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::sync::{Mutex, RwLock};
use tokio::task::JoinSet;
use url::Host;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::endpoint::{
    MAX_IDENTITY_BODY_BYTES, MAX_XRPC_BODY_BYTES, checked_base_url, checked_endpoint,
    is_transient_status, transient_backoff,
};
use crate::identity::{DidResolver, validate_did};
use crate::xrpc::{BytesResponse, Response, Xrpc};

/// Margin before `expires_at` at which an access token is refreshed proactively.
const ACCESS_REFRESH_MARGIN_SECS: u64 = 30;
const MAX_TRANSIENT_RETRIES: u32 = 3;
const MAX_CALLBACK_HEAD_BYTES: usize = 16 * 1024;
const CALLBACK_READ_TIMEOUT: Duration = Duration::from_secs(10);
const CALLBACK_DRAIN_TIMEOUT: Duration = Duration::from_millis(250);
const MAX_CALLBACK_CONNS: usize = 16;
const CALLBACK_OK_HTML: &str = "<!doctype html><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>Dern</title><style>body{font-family:system-ui,sans-serif;max-width:32rem;margin:3rem auto;padding:0 1.25rem;line-height:1.5}</style><h2>Sign-in complete</h2><p>Dern has your authorization. You can close this tab and return to Dern.</p>";

/// Future returned by [`GrantSink`].
pub type GrantSinkFuture = Pin<Box<dyn Future<Output = Result<()>> + Send>>;

/// Called with every grant whose refresh token rotated, so it can be persisted.
pub type GrantSink = Arc<dyn Fn(OAuthGrant) -> GrantSinkFuture + Send + Sync>;

/// Future returned by the [`SharedGrant`] hooks.
pub type SharedGrantFuture<T> = Pin<Box<dyn Future<Output = Result<T>> + Send>>;

/// Lets processes that share one stored grant refresh it one at a time.
///
/// A refresh token is single-use. Two processes that loaded the same grant
/// and refresh at once both spend it, and the server ends the grant of the
/// one that loses, which then needs `dern login`. With a `SharedGrant`, a
/// refresh first takes `lock`, held until the rotated grant has gone to the
/// [`GrantSink`], and then reads the stored grant with `load`. If another
/// process already rotated it, this one adopts the stored grant instead of
/// spending its own stale refresh token.
#[derive(Clone)]
pub struct SharedGrant {
    /// Takes a lock that every process using the stored grant shares.
    /// Dropping the returned guard releases it.
    pub lock: Arc<dyn Fn() -> SharedGrantFuture<Box<dyn Send>> + Send + Sync>,
    /// Reads the stored grant, if there is one.
    pub load: Arc<dyn Fn() -> SharedGrantFuture<Option<OAuthGrant>> + Send + Sync>,
}

impl std::fmt::Debug for SharedGrant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SharedGrant")
    }
}

/// The OAuth scopes Dern asks for. The public repository is only ever
/// touched to delete records a client from before the identity space left
/// there, when the account is purged. `blob:` admits
/// `com.atproto.repo.uploadBlob` for encrypted attachment chunks, which Dern
/// always sends as `application/octet-stream`.
#[must_use]
pub fn scope() -> String {
    format!(
        "atproto repo:{root}?action=delete repo:{root_rotation}?action=delete \
         repo:{device}?action=delete repo:{revocation}?action=delete \
         blob:application/octet-stream \
         space:{identity}?authority=*&collection={root}&collection={root_rotation}\
         &collection={device}&collection={revocation}&collection={identity_head}\
         &manage=create&manage=update&manage=delete \
         space:{space}?authority=*&collection={envelope}&collection={item}\
         &collection={meta}&collection={passkey_recovery}&collection={blob}&collection={invite}\
         &collection={audit}&collection={recovery_share}\
         &manage=create&manage=update&manage=delete \
         space:{pairing}?collection={pairing_message}&manage=create&manage=delete \
         space:{introduction}?authority=*&collection={introduction_message}\
         &manage=create&manage=update&manage=delete",
        root = nsid::ROOT,
        root_rotation = nsid::ROOT_ROTATION,
        device = nsid::DEVICE,
        revocation = nsid::REVOCATION,
        identity = nsid::IDENTITY_SPACE,
        identity_head = nsid::IDENTITY_HEAD,
        space = nsid::VAULT_SPACE,
        envelope = nsid::ENVELOPE,
        item = nsid::ITEM,
        meta = nsid::META,
        passkey_recovery = nsid::PASSKEY_RECOVERY,
        blob = nsid::BLOB,
        invite = nsid::INVITE,
        audit = nsid::AUDIT_LOG,
        recovery_share = nsid::RECOVERY_SHARE,
        pairing = nsid::PAIRING_SPACE,
        pairing_message = nsid::PAIRING_MESSAGE,
        introduction = nsid::INTRODUCTION_SPACE,
        introduction_message = nsid::INTRODUCTION_MESSAGE,
    )
}

/// What a device keeps to resume an OAuth session. Secret: it holds the
/// refresh token and the DPoP key the tokens are bound to.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq, Zeroize, ZeroizeOnDrop)]
pub struct OAuthGrant {
    /// The signed-in account.
    pub did: String,
    /// The account's PDS, from its DID document.
    pub pds: String,
    /// The authorization server that issued the tokens.
    pub issuer: String,
    /// Its token endpoint.
    pub token_endpoint: String,
    /// Optional RFC 7009 revocation endpoint advertised by the server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revocation_endpoint: Option<String>,
    /// The loopback client ID the grant was issued to.
    pub client_id: String,
    /// The DPoP private key (P-256 scalar, base64url).
    pub dpop_key: String,
    /// The current, single-use refresh token.
    pub refresh_token: String,
    /// The current access token, stored encrypted so offline unlocks and
    /// consecutive CLI invocations avoid unnecessary token rotation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_token: Option<String>,
    /// Unix timestamp (seconds) when `access_token` expires, if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<u64>,
}

impl std::fmt::Debug for OAuthGrant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OAuthGrant")
            .field("did", &self.did)
            .field("pds", &self.pds)
            .field("issuer", &self.issuer)
            .field("has_access_token", &self.access_token.is_some())
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

fn random_b64() -> Zeroizing<String> {
    let mut bytes = Zeroizing::new([0u8; 32]);
    OsRng.fill_bytes(bytes.as_mut());
    Zeroizing::new(b64(bytes.as_ref()))
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Strips control characters and caps error text before displaying untrusted
/// authorization error details.
fn sanitize_detail(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control() || *c == ' ')
        .take(256)
        .collect()
}

/// Percent-encodes everything but RFC 3986 unreserved characters.
fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

fn origin(url: &Url) -> String {
    url.origin().ascii_serialization()
}

/// The loopback client ID for a redirect URI and scope.
#[must_use]
pub fn client_id(redirect_uri: &str, scope: &str) -> String {
    format!(
        "http://localhost?redirect_uri={}&scope={}",
        encode(redirect_uri),
        encode(scope)
    )
}

fn scope_from_client_id(client_id: &str) -> Option<String> {
    let url = Url::parse(client_id).ok()?;
    url.query_pairs()
        .find(|(k, _)| k == "scope")
        .map(|(_, v)| v.into_owned())
}

/// A DPoP key.
pub(crate) struct DpopKey(SigningKey);

impl DpopKey {
    fn generate() -> Self {
        Self(SigningKey::generate())
    }

    fn from_secret(secret: &str) -> Result<Self> {
        let bytes = Zeroizing::new(
            URL_SAFE_NO_PAD
                .decode(secret)
                .map_err(|e| Error::malformed("dpop key", e))?,
        );
        SigningKey::from_slice(&bytes)
            .map(Self)
            .map_err(|e| Error::malformed("dpop key", e))
    }

    fn secret(&self) -> Zeroizing<String> {
        let raw = Zeroizing::new(self.0.to_bytes());
        Zeroizing::new(b64(raw.as_slice()))
    }

    fn jwk(&self) -> Value {
        let point = self.0.verifying_key().to_sec1_point(false);
        let raw = point.as_bytes();
        json!({
            "kty": "EC",
            "crv": "P-256",
            "x": b64(&raw[1..33]),
            "y": b64(&raw[33..65]),
        })
    }

    /// A DPoP proof for one request (RFC 9449).
    fn proof(&self, htm: &str, url: &Url, nonce: Option<&str>, access: Option<&str>) -> String {
        let mut htu = url.clone();
        htu.set_query(None);
        htu.set_fragment(None);
        let header = json!({ "typ": "dpop+jwt", "alg": "ES256", "jwk": self.jwk() });
        let jti = random_b64();
        let mut claims = json!({
            "jti": jti.as_str(),
            "htm": htm,
            "htu": htu.as_str(),
            "iat": now(),
        });
        if let Some(n) = nonce {
            claims["nonce"] = json!(n);
        }
        if let Some(t) = access {
            claims["ath"] = json!(b64(&Sha256::digest(t.as_bytes())));
        }
        let input = format!(
            "{}.{}",
            b64(header.to_string().as_bytes()),
            b64(claims.to_string().as_bytes())
        );
        let sig: Signature = self.0.sign(input.as_bytes());
        format!("{input}.{}", b64(&sig.to_bytes()))
    }
}

/// DPoP nonces, per origin.
#[derive(Default)]
struct Nonces(std::sync::Mutex<HashMap<String, String>>);

impl Nonces {
    fn get(&self, url: &Url) -> Result<Option<String>> {
        let guard = self
            .0
            .lock()
            .map_err(|_| Error::port("oauth", "dpop nonce lock poisoned"))?;
        Ok(guard.get(&origin(url)).cloned())
    }

    /// Records a nonce the server sent; `true` if it changed.
    fn update(&self, url: &Url, res: &Response) -> Result<bool> {
        let Some(n) = res.headers.get("dpop-nonce").and_then(|v| v.to_str().ok()) else {
            return Ok(false);
        };
        let mut guard = self
            .0
            .lock()
            .map_err(|_| Error::port("oauth", "dpop nonce lock poisoned"))?;
        Ok(guard.insert(origin(url), n.to_owned()).as_deref() != Some(n))
    }
}

async fn get_json(xrpc: &Xrpc, url: &Url) -> Result<Value> {
    let mut attempts = 0u32;
    loop {
        let req = xrpc
            .client()?
            .get(url.clone())
            .build()
            .map_err(|e| Error::port("oauth", e))?;
        let res = xrpc
            .execute_bounded(url.as_str(), req, MAX_IDENTITY_BODY_BYTES)
            .await?;
        if res.status.is_success() {
            return serde_json::from_str(&res.text)
                .map_err(|e| Error::malformed("oauth metadata", e));
        }
        if is_transient_status(res.status) && attempts < MAX_TRANSIENT_RETRIES {
            tokio::time::sleep(transient_backoff(attempts, &res.headers)).await;
            attempts += 1;
            continue;
        }
        return Err(Error::port("oauth", format!("{url}: {}", res.status)));
    }
}

/// POSTs a form to an authorization server endpoint with a DPoP proof,
/// retrying on a fresh DPoP nonce challenge or transient `429`/`502`/`503`/`504`.
async fn dpop_form(
    xrpc: &Xrpc,
    key: &DpopKey,
    nonces: &Nonces,
    url: &Url,
    form: &[(&str, &str)],
    retry_on_500: bool,
) -> Result<Value> {
    let mut nonce_retries = 0u32;
    let mut transient_retries = 0u32;
    loop {
        let nonce = nonces.get(url)?;
        let proof = key.proof("POST", url, nonce.as_deref(), None);
        let req = xrpc
            .client()?
            .post(url.clone())
            .header("DPoP", proof)
            .form(form)
            .build()
            .map_err(|e| Error::port("oauth", e))?;
        let res = xrpc
            .execute_bounded(url.as_str(), req, MAX_IDENTITY_BODY_BYTES)
            .await?;
        let fresh = nonces.update(url, &res)?;
        let body: Value = serde_json::from_str(&res.text).unwrap_or(Value::Null);
        if res.status.is_success() {
            return Ok(body);
        }
        let wants_nonce =
            body["error"] == "use_dpop_nonce" || wants_dpop_nonce_headers(&res.headers);
        if wants_nonce && fresh && nonce_retries < 2 {
            nonce_retries += 1;
            continue;
        }
        let retriable = res.status == StatusCode::TOO_MANY_REQUESTS
            || matches!(res.status.as_u16(), 502..=504)
            || (retry_on_500 && res.status == StatusCode::INTERNAL_SERVER_ERROR);
        if retriable && transient_retries < MAX_TRANSIENT_RETRIES {
            tokio::time::sleep(transient_backoff(transient_retries, &res.headers)).await;
            transient_retries += 1;
            continue;
        }
        let reason = format!(
            "{url}: {} {}",
            sanitize_detail(body["error"].as_str().unwrap_or(res.status.as_str())),
            sanitize_detail(body["error_description"].as_str().unwrap_or_default())
        );
        // Only an OAuth error is the server's answer about the grant. A server
        // in trouble, or a page some other network put in its place, is not.
        return Err(
            if res.status.is_client_error() && !retriable && body["error"].is_string() {
                Error::NotAuthorized(reason)
            } else {
                Error::port("oauth", reason)
            },
        );
    }
}

/// Validates a loopback OAuth redirect URI (`http://127.0.0.1:<port>/...` or `http://[::1]:<port>/...`).
pub fn validate_loopback_redirect_uri(redirect_uri: &str) -> Result<Url> {
    let url = Url::parse(redirect_uri).map_err(|e| Error::malformed("redirect_uri", e))?;
    if url.scheme() != "http" {
        return Err(Error::Protocol(
            "loopback redirect_uri must use http://".into(),
        ));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(Error::Protocol(
            "redirect_uri must not contain userinfo".into(),
        ));
    }
    if url.fragment().is_some() {
        return Err(Error::Protocol(
            "redirect_uri must not contain a fragment".into(),
        ));
    }
    let is_loopback_ip = match url.host() {
        Some(Host::Ipv4(ip)) => ip == Ipv4Addr::LOCALHOST,
        Some(Host::Ipv6(ip)) => ip == Ipv6Addr::LOCALHOST,
        _ => false,
    };
    if !is_loopback_ip {
        return Err(Error::Protocol(
            "loopback redirect_uri host must be 127.0.0.1 or [::1]".into(),
        ));
    }
    if url.port().is_none_or(|p| p == 0) {
        return Err(Error::Protocol(
            "loopback redirect_uri must specify an explicit non-zero port".into(),
        ));
    }
    Ok(url)
}

/// Validates and extracts the authorization server issuer from protected resource metadata.
pub fn validate_protected_resource_meta(
    meta: &Value,
    expected_pds: &str,
    allow_insecure_local: bool,
) -> Result<String> {
    let expected = expected_pds.trim_end_matches('/');
    let resource = meta["resource"]
        .as_str()
        .map(|s| s.trim_end_matches('/'))
        .ok_or_else(|| Error::malformed("oauth-protected-resource", "missing resource"))?;
    if resource != expected {
        return Err(Error::Protocol(format!(
            "oauth-protected-resource resource {resource} does not match PDS {expected}"
        )));
    }
    let raw_issuer = meta["authorization_servers"][0]
        .as_str()
        .ok_or_else(|| Error::malformed("oauth-protected-resource", "no authorization server"))?;
    let allow_insecure_issuer = allow_insecure_local && expected.starts_with("http://");
    let issuer_url = checked_base_url(
        "authorization server issuer",
        raw_issuer,
        allow_insecure_issuer,
    )?;
    if issuer_url.path() != "/" {
        return Err(Error::Protocol(format!(
            "authorization server issuer must not include a path: {raw_issuer}"
        )));
    }
    Ok(issuer_url.as_str().trim_end_matches('/').to_owned())
}

/// The authorization server that protects `pds`.
async fn authorization_server(xrpc: &Xrpc, pds: &str) -> Result<String> {
    let allow_local = xrpc.allow_insecure_local();
    let pds_url = checked_base_url("pds", pds, allow_local)?;
    let pds_norm = pds_url.as_str().trim_end_matches('/');
    let url = checked_endpoint(
        "oauth-protected-resource",
        &format!("{pds_norm}/.well-known/oauth-protected-resource"),
        allow_local,
    )?;
    let meta = get_json(xrpc, &url).await?;
    validate_protected_resource_meta(&meta, pds_norm, allow_local)
}

fn json_string_array_contains(meta: &Value, key: &str, required: &str) -> bool {
    meta[key]
        .as_array()
        .is_some_and(|arr| arr.iter().any(|v| v.as_str() == Some(required)))
}

/// Validates authorization server metadata and extracts its PAR, authorization,
/// token, and optional revocation endpoints.
pub fn validate_as_metadata(
    meta: &Value,
    issuer: &str,
    allow_insecure_local: bool,
) -> Result<(Url, Url, Url, Option<Url>)> {
    if meta["issuer"].as_str().map(|s| s.trim_end_matches('/')) != Some(issuer) {
        return Err(Error::Protocol(format!(
            "authorization server metadata names another issuer than {issuer}"
        )));
    }
    if !json_string_array_contains(meta, "dpop_signing_alg_values_supported", "ES256") {
        return Err(Error::Protocol(
            "authorization server does not support ES256 DPoP".into(),
        ));
    }
    if meta["authorization_response_iss_parameter_supported"].as_bool() != Some(true) {
        return Err(Error::Protocol(
            "authorization server does not support RFC 9207 iss parameter".into(),
        ));
    }
    if !json_string_array_contains(meta, "code_challenge_methods_supported", "S256") {
        return Err(Error::Protocol(
            "authorization server does not support S256 PKCE".into(),
        ));
    }
    if meta["require_pushed_authorization_requests"].as_bool() != Some(true) {
        return Err(Error::Protocol(
            "authorization server does not require pushed authorization requests".into(),
        ));
    }
    let allow_insecure_endpoints = allow_insecure_local && issuer.starts_with("http://");
    let endpoint = |k: &'static str| {
        meta[k]
            .as_str()
            .ok_or_else(|| Error::malformed("oauth metadata", format!("missing {k}")))
            .and_then(|s| checked_endpoint(k, s, allow_insecure_endpoints))
    };
    let par = endpoint("pushed_authorization_request_endpoint")?;
    let auth = endpoint("authorization_endpoint")?;
    let token = endpoint("token_endpoint")?;
    let revocation = match meta.get("revocation_endpoint") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let s = v
                .as_str()
                .ok_or_else(|| Error::malformed("oauth metadata", "bad revocation_endpoint"))?;
            Some(checked_endpoint(
                "revocation_endpoint",
                s,
                allow_insecure_endpoints,
            )?)
        }
    };
    Ok((par, auth, token, revocation))
}

fn parse_scope_token(tok: &str) -> (&str, Vec<(String, String)>) {
    match tok.split_once('?') {
        Some((base, query)) => {
            let mut pairs: Vec<(String, String)> = url::form_urlencoded::parse(query.as_bytes())
                .into_owned()
                .collect();
            pairs.sort();
            (base, pairs)
        }
        None => (tok, Vec::new()),
    }
}

fn scopes_cover(granted: &str, requested: &str) -> bool {
    let granted_tokens: Vec<(&str, Vec<(String, String)>)> = granted
        .split_ascii_whitespace()
        .map(parse_scope_token)
        .collect();
    for req in requested.split_ascii_whitespace() {
        let (req_base, req_params) = parse_scope_token(req);
        let covered = granted_tokens.iter().any(|(g_base, g_params)| {
            *g_base == req_base && req_params.iter().all(|p| g_params.contains(p))
        });
        if !covered {
            return false;
        }
    }
    true
}

/// Checks a token response and returns `(access_token, refresh_token, expires_at)`.
fn accept_tokens(
    res: &Value,
    did: &str,
    expected_scope: &str,
) -> Result<(String, String, Option<u64>)> {
    let field = |k: &str| -> Result<String> {
        res[k]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| Error::malformed("token response", format!("missing {k}")))
    };
    if !field("token_type")?.eq_ignore_ascii_case("DPoP") {
        return Err(Error::Protocol("token is not DPoP-bound".into()));
    }
    if field("sub")? != did {
        return Err(Error::NotAuthorized(format!(
            "authorization server issued a token for another account than {did}"
        )));
    }
    let granted_scope = field("scope")?;
    if !granted_scope
        .split_ascii_whitespace()
        .any(|s| s == "atproto")
        || !scopes_cover(&granted_scope, expected_scope)
    {
        return Err(Error::NotAuthorized(
            "token scope does not cover requested Dern permissions".into(),
        ));
    }
    let expires_at = res["expires_in"]
        .as_u64()
        .map(|secs| now().saturating_add(secs));
    Ok((field("access_token")?, field("refresh_token")?, expires_at))
}

/// An authorization in progress: send the user to [`Authorization::url`],
/// wait on [`Loopback::wait`] with [`Authorization::state`], then pass the
/// callback's query string to [`Authorization::complete`].
pub struct Authorization {
    url: String,
    state: Zeroizing<String>,
    verifier: Zeroizing<String>,
    key: DpopKey,
    nonces: Nonces,
    did: String,
    pds: String,
    issuer: String,
    token_endpoint: Url,
    revocation_endpoint: Option<Url>,
    client_id: String,
    redirect_uri: String,
    scope: String,
}

impl std::fmt::Debug for Authorization {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Authorization")
            .field("did", &self.did)
            .field("issuer", &self.issuer)
            .finish_non_exhaustive()
    }
}

/// Starts signing in `did` with a pushed authorization request.
pub async fn authorize(
    xrpc: &Xrpc,
    resolver: &dyn DidResolver,
    did: &str,
    login_hint: Option<&str>,
    redirect_uri: &str,
) -> Result<Authorization> {
    let allow_local = xrpc.allow_insecure_local();
    validate_did(did, allow_local)?;
    validate_loopback_redirect_uri(redirect_uri)?;

    let pds_raw = resolver.pds_endpoint(did).await?;
    let pds = checked_base_url("pds", &pds_raw, allow_local)?
        .as_str()
        .trim_end_matches('/')
        .to_owned();
    let issuer = authorization_server(xrpc, &pds).await?;
    let meta_url = checked_endpoint(
        "authorization server",
        &format!("{issuer}/.well-known/oauth-authorization-server"),
        allow_local,
    )?;
    let meta = get_json(xrpc, &meta_url).await?;
    let (par, mut url, token_endpoint, revocation_endpoint) =
        validate_as_metadata(&meta, &issuer, allow_local)?;

    let scope = scope();
    let client_id = client_id(redirect_uri, &scope);
    let key = DpopKey::generate();
    let nonces = Nonces::default();
    let verifier = random_b64();
    let challenge = b64(&Sha256::digest(verifier.as_bytes()));
    let state = random_b64();
    let mut form = vec![
        ("client_id", client_id.as_str()),
        ("response_type", "code"),
        ("redirect_uri", redirect_uri),
        ("scope", scope.as_str()),
        ("state", state.as_str()),
        ("code_challenge", challenge.as_str()),
        ("code_challenge_method", "S256"),
    ];
    if let Some(hint) = login_hint {
        form.push(("login_hint", hint));
    }
    let res = dpop_form(xrpc, &key, &nonces, &par, &form, true).await?;
    let request_uri = res["request_uri"]
        .as_str()
        .filter(|s| !s.is_empty() && !s.bytes().any(|b| b.is_ascii_control() || b == b' '))
        .ok_or_else(|| Error::malformed("par response", "missing or invalid request_uri"))?;
    url.query_pairs_mut()
        .append_pair("client_id", &client_id)
        .append_pair("request_uri", request_uri);
    Ok(Authorization {
        url: url.into(),
        state,
        verifier,
        key,
        nonces,
        did: did.into(),
        pds,
        issuer,
        token_endpoint,
        revocation_endpoint,
        client_id,
        redirect_uri: redirect_uri.into(),
        scope,
    })
}

impl Authorization {
    /// Where to send the user to approve Dern.
    #[must_use]
    pub fn url(&self) -> &str {
        &self.url
    }

    /// The expected CSRF `state` value to pass to [`Loopback::wait`].
    #[must_use]
    pub fn state(&self) -> &str {
        &self.state
    }

    /// Exchanges the callback's query string for tokens, returning the grant
    /// (including the initial access token and expiry) to persist.
    pub async fn complete(self, xrpc: &Xrpc, callback_query: &str) -> Result<OAuthGrant> {
        let params = parse_callback_query(callback_query)?;
        let got_state = params
            .get("state")
            .ok_or_else(|| Error::NotAuthorized("missing OAuth state".into()))?;
        if !ct_eq(got_state.as_bytes(), self.state.as_bytes()) {
            return Err(Error::NotAuthorized("OAuth state mismatch".into()));
        }
        // RFC 9207: verify the issuer before inspecting error or exchanging code.
        if params.get("iss").map(|s| s.trim_end_matches('/')) != Some(self.issuer.as_str()) {
            return Err(Error::NotAuthorized("OAuth issuer mismatch".into()));
        }
        if let Some(err) = params.get("error") {
            let err_clean = sanitize_detail(err);
            let desc_clean = params
                .get("error_description")
                .map_or_else(String::new, |d| sanitize_detail(d));
            return Err(Error::NotAuthorized(format!(
                "authorization refused: {err_clean} {desc_clean}"
            )));
        }
        let code = params
            .get("code")
            .filter(|c| !c.is_empty())
            .ok_or_else(|| Error::malformed("oauth callback", "missing code"))?;
        let res = dpop_form(
            xrpc,
            &self.key,
            &self.nonces,
            &self.token_endpoint,
            &[
                ("grant_type", "authorization_code"),
                ("code", code),
                ("redirect_uri", &self.redirect_uri),
                ("client_id", &self.client_id),
                ("code_verifier", self.verifier.as_str()),
            ],
            false,
        )
        .await?;
        let (access, refresh, expires_at) = accept_tokens(&res, &self.did, &self.scope)?;
        let dpop_key = self.key.secret();
        Ok(OAuthGrant {
            did: self.did,
            pds: self.pds,
            issuer: self.issuer,
            token_endpoint: self.token_endpoint.into(),
            revocation_endpoint: self.revocation_endpoint.map(Into::into),
            client_id: self.client_id,
            dpop_key: (*dpop_key).clone(),
            refresh_token: refresh,
            access_token: Some(access),
            expires_at,
        })
    }
}

/// Parses and validates an OAuth callback query string, rejecting fragments,
/// control characters, and duplicate parameters.
pub fn parse_callback_query(query: &str) -> Result<HashMap<String, String>> {
    if query.contains('#') || query.bytes().any(|b| b.is_ascii_control()) {
        return Err(Error::malformed(
            "oauth callback",
            "invalid characters in callback query",
        ));
    }
    let trimmed = query.trim_start_matches('?');
    let url = Url::parse(&format!("http://callback/?{trimmed}"))
        .map_err(|e| Error::malformed("oauth callback", e))?;
    let mut map = HashMap::new();
    for (k, v) in url.query_pairs() {
        let key = k.into_owned();
        if map.insert(key.clone(), v.into_owned()).is_some() {
            return Err(Error::malformed(
                "oauth callback",
                format!("duplicate query parameter: {key}"),
            ));
        }
    }
    Ok(map)
}

/// Revokes an [`OAuthGrant`]'s refresh token via RFC 7009 at the
/// authorization server's revocation endpoint.
pub async fn revoke(xrpc: &Xrpc, grant: &OAuthGrant) -> Result<()> {
    let allow_local = xrpc.allow_insecure_local();
    let key = DpopKey::from_secret(&grant.dpop_key)?;
    let nonces = Nonces::default();
    let rev_url = if let Some(u) = &grant.revocation_endpoint {
        checked_endpoint("revocation_endpoint", u, allow_local)?
    } else {
        let issuer = checked_base_url("issuer", &grant.issuer, allow_local)?;
        let meta_url = checked_endpoint(
            "authorization server",
            &format!(
                "{}/.well-known/oauth-authorization-server",
                issuer.as_str().trim_end_matches('/')
            ),
            allow_local,
        )?;
        let meta = get_json(xrpc, &meta_url).await?;
        let raw = meta["revocation_endpoint"].as_str().ok_or_else(|| {
            Error::Protocol("authorization server has no revocation_endpoint".into())
        })?;
        checked_endpoint("revocation_endpoint", raw, allow_local)?
    };
    revoke_with(xrpc, &key, &nonces, grant, &rev_url).await
}

async fn revoke_with(
    xrpc: &Xrpc,
    key: &DpopKey,
    nonces: &Nonces,
    grant: &OAuthGrant,
    revocation_endpoint: &Url,
) -> Result<()> {
    dpop_form(
        xrpc,
        key,
        nonces,
        revocation_endpoint,
        &[
            ("token", &grant.refresh_token),
            ("token_type_hint", "refresh_token"),
            ("client_id", &grant.client_id),
        ],
        true,
    )
    .await
    .map(|_| ())
}

fn wants_dpop_nonce_headers(headers: &HeaderMap) -> bool {
    headers
        .get_all(WWW_AUTHENTICATE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .any(|v| v.to_ascii_lowercase().contains("use_dpop_nonce"))
}

fn is_expired_token_text(text: &str) -> bool {
    serde_json::from_str::<Value>(text)
        .ok()
        .and_then(|v| v["error"].as_str().map(str::to_owned))
        .is_some_and(|e| e == "ExpiredToken" || e == "invalid_token")
}

fn is_expired_token_parts(status: StatusCode, headers: &HeaderMap, text: &str) -> bool {
    if status == StatusCode::UNAUTHORIZED {
        let mut saw_insufficient_scope = false;
        let mut saw_invalid_token = false;
        for hv in headers.get_all(WWW_AUTHENTICATE) {
            if let Ok(s) = hv.to_str() {
                let lower = s.to_ascii_lowercase();
                if lower.contains("insufficient_scope") {
                    saw_insufficient_scope = true;
                }
                if lower.contains("error=\"invalid_token\"")
                    || lower.contains("error=invalid_token")
                    || lower.contains("expiredtoken")
                {
                    saw_invalid_token = true;
                }
            }
        }
        if saw_insufficient_scope {
            return false;
        }
        return saw_invalid_token || is_expired_token_text(text);
    }
    status == StatusCode::BAD_REQUEST && is_expired_token_text(text)
}

struct GrantState {
    grant: OAuthGrant,
    epoch: u64,
}

#[derive(Clone)]
struct AccessState {
    token: Zeroizing<String>,
    expires_at: Option<u64>,
    epoch: u64,
}

impl AccessState {
    fn needs_refresh(&self) -> bool {
        self.token.is_empty()
            || self
                .expires_at
                .is_some_and(|exp| now().saturating_add(ACCESS_REFRESH_MARGIN_SECS) >= exp)
    }
}

/// The live OAuth state of a [`crate::Session`].
pub(crate) struct OAuthAuth {
    key: DpopKey,
    state: Mutex<GrantState>,
    access: RwLock<AccessState>,
    nonces: Nonces,
    token_endpoint: Url,
    revocation_endpoint: Option<Url>,
    expected_scope: String,
    sink: Option<GrantSink>,
    shared: Option<SharedGrant>,
}

impl OAuthAuth {
    pub(crate) fn new(
        grant: OAuthGrant,
        sink: Option<GrantSink>,
        shared: Option<SharedGrant>,
        allow_insecure_local: bool,
    ) -> Result<Self> {
        validate_did(&grant.did, allow_insecure_local)?;
        let pds_url = checked_base_url("pds", &grant.pds, allow_insecure_local)?;
        let allow_insecure_issuer = allow_insecure_local && pds_url.scheme() == "http";
        let issuer_url = checked_base_url("issuer", &grant.issuer, allow_insecure_issuer)?;
        let allow_insecure_endpoints = allow_insecure_local && issuer_url.scheme() == "http";
        let token_endpoint = checked_endpoint(
            "token endpoint",
            &grant.token_endpoint,
            allow_insecure_endpoints,
        )?;
        let revocation_endpoint = grant
            .revocation_endpoint
            .as_deref()
            .map(|u| checked_endpoint("revocation endpoint", u, allow_insecure_endpoints))
            .transpose()?;
        let expected_scope = scope_from_client_id(&grant.client_id).unwrap_or_else(scope);
        let initial_access = AccessState {
            token: Zeroizing::new(grant.access_token.clone().unwrap_or_default()),
            expires_at: grant.expires_at,
            epoch: 0,
        };
        Ok(Self {
            key: DpopKey::from_secret(&grant.dpop_key)?,
            token_endpoint,
            revocation_endpoint,
            expected_scope,
            state: Mutex::new(GrantState { grant, epoch: 0 }),
            access: RwLock::new(initial_access),
            nonces: Nonces::default(),
            sink,
            shared,
        })
    }

    pub(crate) async fn grant(&self) -> OAuthGrant {
        self.state.lock().await.grant.clone()
    }

    /// Singleflight refresh: coalesces concurrent refresh callers that saw `seen_epoch`.
    async fn refresh_if_needed(&self, xrpc: &Xrpc, seen_epoch: u64) -> Result<()> {
        let mut guard = self.state.lock().await;
        if guard.epoch != seen_epoch {
            return Ok(());
        }
        // Held until the rotated grant is persisted, so no other process
        // spends the same refresh token meanwhile.
        let _shared_lock = match &self.shared {
            Some(shared) => Some((shared.lock)().await?),
            None => None,
        };
        if let Some(shared) = &self.shared
            && let Some(stored) = (shared.load)().await?
            && stored.did == guard.grant.did
            && stored.client_id == guard.grant.client_id
            && stored.refresh_token != guard.grant.refresh_token
        {
            // Another process rotated the grant first: take its tokens.
            let access = AccessState {
                token: Zeroizing::new(stored.access_token.clone().unwrap_or_default()),
                expires_at: stored.expires_at,
                epoch: guard.epoch + 1,
            };
            let usable = !access.needs_refresh();
            guard.grant.refresh_token.zeroize();
            guard.grant.refresh_token.clone_from(&stored.refresh_token);
            guard.grant.access_token.clone_from(&stored.access_token);
            guard.grant.expires_at = stored.expires_at;
            guard.epoch += 1;
            *self.access.write().await = access;
            if usable {
                return Ok(());
            }
        }
        let res = dpop_form(
            xrpc,
            &self.key,
            &self.nonces,
            &self.token_endpoint,
            &[
                ("grant_type", "refresh_token"),
                ("refresh_token", &guard.grant.refresh_token),
                ("client_id", &guard.grant.client_id),
            ],
            false,
        )
        .await
        .map_err(|e| match e {
            Error::NotAuthorized(reason) => Error::NotAuthorized(format!(
                "{reason}; the OAuth session has ended, sign in again with `dern login`"
            )),
            // Not reached, or not answered: the grant may still be good.
            e => e,
        })?;
        let (access, refresh, expires_at) =
            accept_tokens(&res, &guard.grant.did, &self.expected_scope)?;
        guard.grant.refresh_token = refresh;
        guard.grant.access_token = Some(access.clone());
        guard.grant.expires_at = expires_at;
        guard.epoch += 1;
        let next_epoch = guard.epoch;
        *self.access.write().await = AccessState {
            token: Zeroizing::new(access),
            expires_at,
            epoch: next_epoch,
        };
        if let Some(sink) = &self.sink {
            sink(guard.grant.clone()).await?;
        }
        Ok(())
    }

    /// Forces a token refresh using the current epoch.
    pub(crate) async fn refresh(&self, xrpc: &Xrpc) -> Result<()> {
        let epoch = self.access.read().await.epoch;
        self.refresh_if_needed(xrpc, epoch).await
    }

    /// Revokes the grant's refresh token (RFC 7009) and clears in-memory tokens.
    pub(crate) async fn revoke(&self, xrpc: &Xrpc) -> Result<()> {
        let mut guard = self.state.lock().await;
        let result = match &self.revocation_endpoint {
            Some(url) => revoke_with(xrpc, &self.key, &self.nonces, &guard.grant, url).await,
            None => revoke(xrpc, &guard.grant).await,
        };
        guard.grant.refresh_token.zeroize();
        if let Some(tok) = &mut guard.grant.access_token {
            tok.zeroize();
        }
        guard.grant.access_token = None;
        guard.grant.expires_at = None;
        guard.epoch += 1;
        *self.access.write().await = AccessState {
            token: Zeroizing::new(String::new()),
            expires_at: None,
            epoch: guard.epoch,
        };
        result
    }

    /// Sends a resource request with DPoP returning raw bounded bytes.
    pub(crate) async fn send_bytes_bounded(
        &self,
        xrpc: &Xrpc,
        what: &str,
        max_bytes: usize,
        build: impl Fn(&Xrpc) -> Result<reqwest::RequestBuilder>,
    ) -> Result<BytesResponse> {
        let initial = self.access.read().await.clone();
        if initial.needs_refresh() {
            self.refresh_if_needed(xrpc, initial.epoch).await?;
        }

        let mut refreshed = false;
        let mut nonce_retries = 0u32;
        let mut transient_retries = 0u32;
        let mut res = None;
        for _ in 0..8 {
            let mut req = build(xrpc)?
                .build()
                .map_err(|e| Error::port("network", format!("{what}: {e}")))?;
            let url = req.url().clone();
            let access = self.access.read().await.clone();
            let nonce = self.nonces.get(&url)?;
            let proof = self.key.proof(
                req.method().as_str(),
                &url,
                nonce.as_deref(),
                Some(access.token.as_str()),
            );
            let h = req.headers_mut();
            h.insert(
                reqwest::header::AUTHORIZATION,
                HeaderValue::from_str(&format!("DPoP {}", access.token.as_str()))
                    .map_err(|e| Error::malformed("access token", e))?,
            );
            h.insert(
                "DPoP",
                HeaderValue::from_str(&proof)
                    .map_err(|e| Error::malformed("dpop proof header", e))?,
            );
            let r = xrpc.execute_bounded_bytes(what, req, max_bytes).await?;
            let fresh =
                if let Some(n_str) = r.headers.get("dpop-nonce").and_then(|v| v.to_str().ok()) {
                    let mut guard = self
                        .nonces
                        .0
                        .lock()
                        .map_err(|_| Error::port("oauth", "dpop nonce lock poisoned"))?;
                    guard.insert(origin(&url), n_str.to_owned()).as_deref() != Some(n_str)
                } else {
                    false
                };
            if r.status == StatusCode::UNAUTHORIZED
                && wants_dpop_nonce_headers(&r.headers)
                && fresh
                && nonce_retries < 2
            {
                nonce_retries += 1;
                res = Some(r);
                continue;
            }
            let text_preview = if r.status.is_success() {
                ""
            } else {
                std::str::from_utf8(&r.bytes).unwrap_or_default()
            };
            if is_expired_token_parts(r.status, &r.headers, text_preview) && !refreshed {
                refreshed = true;
                self.refresh_if_needed(xrpc, access.epoch).await?;
                res = Some(r);
                continue;
            }
            if is_transient_status(r.status) && transient_retries < MAX_TRANSIENT_RETRIES {
                tokio::time::sleep(transient_backoff(transient_retries, &r.headers)).await;
                transient_retries += 1;
                res = Some(r);
                continue;
            }
            return Ok(r);
        }
        res.ok_or_else(|| Error::port("network", what.to_owned()))
    }

    /// Sends a resource request with DPoP, refreshing singleflight when needed
    /// and retrying on DPoP nonce challenges and transient `429`/`5xx`.
    pub(crate) async fn send(
        &self,
        xrpc: &Xrpc,
        what: &str,
        build: impl Fn(&Xrpc) -> Result<reqwest::RequestBuilder>,
    ) -> Result<Response> {
        let r = self
            .send_bytes_bounded(xrpc, what, MAX_XRPC_BODY_BYTES, build)
            .await?;
        let text =
            String::from_utf8(r.bytes).map_err(|e| Error::malformed("http response body", e))?;
        Ok(Response {
            status: r.status,
            headers: r.headers,
            text,
        })
    }
}

/// Outcome delivered externally (e.g. pasted redirect URL or user cancellation)
/// while [`Loopback::wait_with_manual`] is listening on `127.0.0.1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManualCallback {
    /// Validated callback query string (without leading `?`).
    CallbackQuery(String),
    /// User cancelled the in-flight sign-in.
    Cancelled,
}

/// Validates a manually pasted OAuth redirect URL against the active loopback
/// listener's port and CSRF `state`, returning its query string (without `?`).
pub fn validate_manual_callback_url(
    raw: &str,
    expected_port: u16,
    expected_state: &str,
) -> Result<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err(Error::malformed(
            "oauth callback",
            "paste the redirect URL from your browser",
        ));
    }
    if raw.contains('#') || raw.bytes().any(|b| b.is_ascii_control()) {
        return Err(Error::malformed(
            "oauth callback",
            "redirect URL contains invalid characters or a fragment",
        ));
    }
    let url = Url::parse(raw).map_err(|e| Error::malformed("oauth callback", e))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(Error::malformed(
            "oauth callback",
            "redirect URL must use http:// or https://",
        ));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(Error::malformed(
            "oauth callback",
            "redirect URL must not contain userinfo",
        ));
    }
    if !matches!(url.host(), Some(Host::Ipv4(ip)) if ip == Ipv4Addr::LOCALHOST) {
        return Err(Error::malformed(
            "oauth callback",
            "redirect URL host must be 127.0.0.1",
        ));
    }
    if url.port() != Some(expected_port) {
        return Err(Error::malformed(
            "oauth callback",
            format!(
                "redirect URL port does not match active sign-in listener (expected {expected_port})"
            ),
        ));
    }
    if url.path() != "/callback" {
        return Err(Error::malformed(
            "oauth callback",
            "redirect URL path must be /callback",
        ));
    }
    let query = url.query().unwrap_or("");
    let params = parse_callback_query(query)?;
    let got_state = params
        .get("state")
        .ok_or_else(|| Error::NotAuthorized("missing OAuth state in redirect URL".into()))?;
    if !ct_eq(got_state.as_bytes(), expected_state.as_bytes()) {
        return Err(Error::NotAuthorized(
            "OAuth state in redirect URL does not match active sign-in".into(),
        ));
    }
    Ok(query.to_owned())
}

/// A one-shot native async listener for the OAuth redirect on `127.0.0.1`.
pub struct Loopback {
    listener: std::net::TcpListener,
    port: u16,
    redirect_uri: String,
}

impl Loopback {
    /// Binds an ephemeral port on `127.0.0.1`.
    pub fn bind() -> Result<Self> {
        let listener = std::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))
            .map_err(|e| Error::port("oauth callback", e))?;
        listener
            .set_nonblocking(true)
            .map_err(|e| Error::port("oauth callback", e))?;
        let port = listener
            .local_addr()
            .map_err(|e| Error::port("oauth callback", e))?
            .port();
        Ok(Self {
            listener,
            port,
            redirect_uri: format!("http://127.0.0.1:{port}/callback"),
        })
    }

    /// The bound local TCP port on `127.0.0.1`.
    #[must_use]
    pub fn port(&self) -> u16 {
        self.port
    }

    /// The redirect URI to register.
    #[must_use]
    pub fn redirect_uri(&self) -> &str {
        &self.redirect_uri
    }

    /// Waits asynchronously for the browser to reach `/callback` with a valid
    /// `Host` header and matching `state`, returning its query string.
    ///
    /// Unrelated requests and mismatched `state` callbacks receive an error
    /// response without terminating the listener.
    pub async fn wait(self, expected_state: &str, timeout: Duration) -> Result<String> {
        self.wait_with_manual(expected_state, timeout, None).await
    }

    /// Waits asynchronously for either the browser to reach `/callback` on
    /// `127.0.0.1` or an external [`ManualCallback`] completion/cancellation
    /// signal on `manual_rx`, returning the validated callback query string.
    ///
    /// Unrelated requests and mismatched `state` callbacks receive an error
    /// response without terminating the listener. Dropping the `manual_rx`
    /// sender disables the manual channel without aborting the TCP listener.
    pub async fn wait_with_manual(
        self,
        expected_state: &str,
        timeout: Duration,
        mut manual_rx: Option<tokio::sync::oneshot::Receiver<ManualCallback>>,
    ) -> Result<String> {
        let expected_host = Arc::new(format!("127.0.0.1:{}", self.port));
        let expected_state = Arc::new(Zeroizing::new(expected_state.to_owned()));
        let listener = tokio::net::TcpListener::from_std(self.listener)
            .map_err(|e| Error::port("oauth callback", e))?;
        tokio::time::timeout(timeout, async move {
            let mut conns = JoinSet::new();
            loop {
                tokio::select! {
                    accepted = listener.accept(), if conns.len() < MAX_CALLBACK_CONNS => {
                        let (stream, _) = accepted.map_err(|e| Error::port("oauth callback", e))?;
                        let host = Arc::clone(&expected_host);
                        let state = Arc::clone(&expected_state);
                        conns.spawn(async move {
                            handle_callback_conn(stream, &host, state.as_str()).await
                        });
                    }
                    Some(res) = conns.join_next(), if !conns.is_empty() => {
                        if let Ok(Some(query)) = res {
                            return Ok(query);
                        }
                    }
                    manual = async { manual_rx.as_mut().expect("guarded").await }, if manual_rx.is_some() => {
                        match manual {
                            Ok(ManualCallback::CallbackQuery(q)) => return Ok(q),
                            Ok(ManualCallback::Cancelled) => {
                                return Err(Error::port("oauth callback", "sign-in cancelled"));
                            }
                            Err(_) => {
                                manual_rx = None;
                            }
                        }
                    }
                }
            }
        })
        .await
        .map_err(|_| Error::port("oauth callback", "timed out waiting for sign-in"))?
    }
}

async fn drain_peer_fin(stream: &mut tokio::net::TcpStream) {
    let mut sink = [0u8; 256];
    let mut drained = 0usize;
    let _ = tokio::time::timeout(CALLBACK_DRAIN_TIMEOUT, async {
        while drained < MAX_CALLBACK_HEAD_BYTES {
            match stream.read(&mut sink).await {
                Ok(0) | Err(_) => break,
                Ok(n) => drained += n,
            }
        }
    })
    .await;
}

async fn handle_callback_conn(
    mut stream: tokio::net::TcpStream,
    expected_host: &str,
    expected_state: &str,
) -> Option<String> {
    let head = tokio::time::timeout(CALLBACK_READ_TIMEOUT, read_http_head(&mut stream))
        .await
        .ok()??;
    match evaluate_callback_request(&head, expected_host, expected_state) {
        CallbackDisposition::Accepted(query) => {
            let resp = format!(
                "HTTP/1.1 200 OK\r\n\
                 content-type: text/html; charset=utf-8\r\n\
                 content-length: {}\r\n\
                 cache-control: no-store\r\n\
                 referrer-policy: no-referrer\r\n\
                 x-content-type-options: nosniff\r\n\
                 connection: close\r\n\r\n\
                 {CALLBACK_OK_HTML}",
                CALLBACK_OK_HTML.len()
            );
            let _ = stream.write_all(resp.as_bytes()).await;
            let _ = stream.flush().await;
            let _ = stream.shutdown().await;
            drain_peer_fin(&mut stream).await;
            Some(query)
        }
        CallbackDisposition::NotFound => {
            let _ = stream
                .write_all(
                    b"HTTP/1.1 404 Not Found\r\n\
                      cache-control: no-store\r\n\
                      referrer-policy: no-referrer\r\n\
                      x-content-type-options: nosniff\r\n\
                      connection: close\r\n\
                      content-length: 0\r\n\r\n",
                )
                .await;
            let _ = stream.flush().await;
            let _ = stream.shutdown().await;
            None
        }
        CallbackDisposition::BadRequest => {
            let _ = stream
                .write_all(
                    b"HTTP/1.1 400 Bad Request\r\n\
                      cache-control: no-store\r\n\
                      referrer-policy: no-referrer\r\n\
                      x-content-type-options: nosniff\r\n\
                      connection: close\r\n\
                      content-length: 0\r\n\r\n",
                )
                .await;
            let _ = stream.flush().await;
            let _ = stream.shutdown().await;
            None
        }
    }
}

async fn read_http_head(stream: &mut tokio::net::TcpStream) -> Option<Vec<u8>> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") && buf.len() < MAX_CALLBACK_HEAD_BYTES {
        let n = stream.read(&mut chunk).await.ok()?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    Some(buf)
}

/// Outcome of validating a raw loopback HTTP callback request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallbackDisposition {
    /// Callback matched host, path, and state; carries the query string.
    Accepted(String),
    /// Request targeted another path.
    NotFound,
    /// Malformed HTTP request, mismatched host/state, or duplicate headers.
    BadRequest,
}

/// Validates a raw HTTP request received on the OAuth loopback callback listener.
#[must_use]
pub fn evaluate_callback_request(
    raw: &[u8],
    expected_host: &str,
    expected_state: &str,
) -> CallbackDisposition {
    let text = String::from_utf8_lossy(raw);
    let mut lines = text.split("\r\n");
    let Some(req_line) = lines.next() else {
        return CallbackDisposition::BadRequest;
    };
    let Some(rest) = req_line.strip_prefix("GET ") else {
        return CallbackDisposition::BadRequest;
    };
    let Some((target, version)) = rest.split_once(' ') else {
        return CallbackDisposition::BadRequest;
    };
    if !version.starts_with("HTTP/1.") {
        return CallbackDisposition::BadRequest;
    }

    // Validate exact single Host header matching `127.0.0.1:<port>`.
    let mut host_value: Option<&str> = None;
    for line in lines {
        if line.is_empty() {
            break;
        }
        if let Some((name, val)) = line.split_once(':')
            && name.trim().eq_ignore_ascii_case("host")
        {
            if host_value.is_some() {
                return CallbackDisposition::BadRequest;
            }
            host_value = Some(val.trim());
        }
    }
    if host_value != Some(expected_host) {
        return CallbackDisposition::BadRequest;
    }

    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    if path != "/callback" {
        return CallbackDisposition::NotFound;
    }
    let Ok(params) = parse_callback_query(query) else {
        return CallbackDisposition::BadRequest;
    };
    let Some(got_state) = params.get("state") else {
        return CallbackDisposition::BadRequest;
    };
    if !ct_eq(got_state.as_bytes(), expected_state.as_bytes()) {
        return CallbackDisposition::BadRequest;
    }
    CallbackDisposition::Accepted(query.to_owned())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    const DID_A: &str = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";
    const DID_B: &str = "did:plc:bbbbbbbbbbbbbbbbbbbbbbbb";

    #[test]
    fn scope_names_only_dern_collections() {
        let s = scope();
        assert!(s.starts_with("atproto "));
        for identity_nsid in [
            nsid::ROOT,
            nsid::ROOT_ROTATION,
            nsid::DEVICE,
            nsid::REVOCATION,
        ] {
            // Identity records live in the identity space; the public repo
            // scope only lets purge delete what older clients left there.
            assert!(
                s.contains(&format!("repo:{identity_nsid}?action=delete ")),
                "missing delete-only repo scope for {identity_nsid}: {s}"
            );
            assert!(
                s.contains(&format!("collection={identity_nsid}&")),
                "missing identity space collection {identity_nsid}: {s}"
            );
        }
        assert!(
            !s.split_ascii_whitespace()
                .any(|t| t.starts_with("repo:") && !t.ends_with("?action=delete")),
            "the public repo is never written: {s}"
        );
        assert!(s.contains(&format!(
            "space:{}?authority=*&collection={}",
            nsid::IDENTITY_SPACE,
            nsid::ROOT
        )));
        assert!(s.contains(&format!("collection={}&manage=create", nsid::IDENTITY_HEAD)));
        assert!(s.contains("space:academy.rawkode.dern.vault?authority=*"));
        for space_coll in [
            nsid::ENVELOPE,
            nsid::ITEM,
            nsid::META,
            nsid::PASSKEY_RECOVERY,
            nsid::BLOB,
            nsid::INVITE,
            nsid::AUDIT_LOG,
            nsid::RECOVERY_SHARE,
        ] {
            assert!(
                s.contains(&format!("collection={space_coll}")),
                "missing vault space collection {space_coll}: {s}"
            );
        }
        assert!(s.contains("manage=create&manage=update&manage=delete"));
        assert!(s.contains(
            "space:academy.rawkode.dern.pairing?collection=academy.rawkode.dern.pairingMessage\
             &manage=create&manage=delete"
        ));
        assert!(s.contains(
            "space:academy.rawkode.dern.introduction?authority=*\
             &collection=academy.rawkode.dern.introductionMessage"
        ));
        assert!(
            s.split_ascii_whitespace()
                .any(|t| t == "blob:application/octet-stream"),
            "missing blob upload scope: {s}"
        );
        assert!(
            !s.contains("blob:*/*"),
            "blob scope names only octet-stream"
        );
        assert!(!s.contains("transition:"), "no blanket grants");
    }

    #[test]
    fn loopback_client_id_encodes_its_parameters() {
        let id = client_id("http://127.0.0.1:1234/callback", "atproto repo:a.b.c");
        assert_eq!(
            id,
            "http://localhost?redirect_uri=http%3A%2F%2F127.0.0.1%3A1234%2Fcallback\
             &scope=atproto%20repo%3Aa.b.c"
        );
    }

    #[test]
    fn dpop_key_round_trips_and_signs_a_valid_proof() {
        use p256::ecdsa::signature::Verifier as _;

        let key = DpopKey::generate();
        let again = DpopKey::from_secret(&key.secret()).unwrap();
        assert_eq!(key.jwk(), again.jwk());

        let url = Url::parse("https://pds.example/xrpc/x?y=1#z").unwrap();
        let jwt = key.proof("GET", &url, Some("n1"), Some("tok"));
        let parts: Vec<&str> = jwt.split('.').collect();
        assert_eq!(parts.len(), 3);
        let claims: Value =
            serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[1]).unwrap()).unwrap();
        assert_eq!(claims["htu"], "https://pds.example/xrpc/x");
        assert_eq!(claims["htm"], "GET");
        assert_eq!(claims["nonce"], "n1");
        assert_eq!(claims["ath"], b64(&Sha256::digest(b"tok")));
        let sig = Signature::from_slice(&URL_SAFE_NO_PAD.decode(parts[2]).unwrap()).unwrap();
        key.0
            .verifying_key()
            .verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &sig)
            .unwrap();
    }

    #[test]
    fn token_responses_must_be_dpop_for_right_account_and_scopes() {
        let req_scope = scope();
        let ok = json!({
            "token_type": "DPoP",
            "sub": DID_A,
            "scope": req_scope,
            "access_token": "at",
            "refresh_token": "rt",
            "expires_in": 300,
        });
        let (at, rt, exp) = accept_tokens(&ok, DID_A, &req_scope).unwrap();
        assert_eq!(at, "at");
        assert_eq!(rt, "rt");
        assert!(exp.is_some());

        assert!(accept_tokens(&ok, DID_B, &req_scope).is_err());

        let mut bearer = ok.clone();
        bearer["token_type"] = json!("Bearer");
        assert!(accept_tokens(&bearer, DID_A, &req_scope).is_err());

        let mut narrow = ok.clone();
        narrow["scope"] = json!("atproto repo:academy.rawkode.dern.root");
        assert!(accept_tokens(&narrow, DID_A, &req_scope).is_err());

        let mut missing_delete = ok.clone();
        missing_delete["scope"] = json!(req_scope.replace("&manage=delete", ""));
        assert!(accept_tokens(&missing_delete, DID_A, &req_scope).is_err());

        // Reordered scope tokens and query parameters still verify.
        let mut reordered = ok;
        reordered["scope"] = json!(format!(
            "space:{}?manage=delete&manage=create&collection={} \
             repo:{}?action=delete repo:{}?action=delete blob:application/octet-stream repo:{}?action=delete repo:{}?action=delete \
             space:{}?manage=delete&manage=update&manage=create&collection={}&collection={}&collection={}&collection={}&collection={}&authority=* \
             space:{}?manage=delete&manage=update&manage=create&collection={}&collection={}&collection={}&collection={}&collection={}&collection={}&collection={}&collection={}&authority=* \
             space:{}?manage=update&manage=delete&manage=create&authority=*&collection={} \
             atproto",
            nsid::PAIRING_SPACE,
            nsid::PAIRING_MESSAGE,
            nsid::REVOCATION,
            nsid::DEVICE,
            nsid::ROOT_ROTATION,
            nsid::ROOT,
            nsid::IDENTITY_SPACE,
            nsid::IDENTITY_HEAD,
            nsid::REVOCATION,
            nsid::DEVICE,
            nsid::ROOT_ROTATION,
            nsid::ROOT,
            nsid::VAULT_SPACE,
            nsid::RECOVERY_SHARE,
            nsid::AUDIT_LOG,
            nsid::INVITE,
            nsid::BLOB,
            nsid::PASSKEY_RECOVERY,
            nsid::META,
            nsid::ITEM,
            nsid::ENVELOPE,
            nsid::INTRODUCTION_SPACE,
            nsid::INTRODUCTION_MESSAGE,
        ));
        assert!(accept_tokens(&reordered, DID_A, &req_scope).is_ok());
    }

    #[test]
    fn validates_redirect_uris_and_as_metadata() {
        assert!(validate_loopback_redirect_uri("http://127.0.0.1:4321/callback").is_ok());
        assert!(validate_loopback_redirect_uri("http://[::1]:4321/callback").is_ok());
        assert!(validate_loopback_redirect_uri("https://127.0.0.1:4321/callback").is_err());
        assert!(validate_loopback_redirect_uri("http://evil.com:4321/callback").is_err());
        assert!(validate_loopback_redirect_uri("http://127.0.0.1/callback").is_err());

        let pr_meta = json!({
            "resource": "https://pds.example",
            "authorization_servers": ["https://as.example"],
        });
        assert_eq!(
            validate_protected_resource_meta(&pr_meta, "https://pds.example", false).unwrap(),
            "https://as.example"
        );
        // Mix-up defense: wrong resource must fail.
        assert!(
            validate_protected_resource_meta(&pr_meta, "https://other.example", false).is_err()
        );
        // Issuer with path/query must fail.
        let bad_iss = json!({
            "resource": "https://pds.example",
            "authorization_servers": ["https://as.example/tenant"],
        });
        assert!(validate_protected_resource_meta(&bad_iss, "https://pds.example", false).is_err());

        let as_meta = json!({
            "issuer": "https://as.example",
            "dpop_signing_alg_values_supported": ["ES256"],
            "authorization_response_iss_parameter_supported": true,
            "code_challenge_methods_supported": ["S256"],
            "require_pushed_authorization_requests": true,
            "pushed_authorization_request_endpoint": "https://as.example/oauth/par",
            "authorization_endpoint": "https://as.example/oauth/authorize",
            "token_endpoint": "https://as.example/oauth/token",
            "revocation_endpoint": "https://as.example/oauth/revoke",
        });
        assert!(validate_as_metadata(&as_meta, "https://as.example", false).is_ok());

        for missing_flag in [
            "dpop_signing_alg_values_supported",
            "authorization_response_iss_parameter_supported",
            "code_challenge_methods_supported",
            "require_pushed_authorization_requests",
        ] {
            let mut bad = as_meta.clone();
            bad.as_object_mut().unwrap().remove(missing_flag);
            assert!(
                validate_as_metadata(&bad, "https://as.example", false).is_err(),
                "{missing_flag} must be required"
            );
        }
    }

    #[tokio::test]
    async fn complete_checks_state_and_iss_before_error_and_rejects_duplicates() {
        let auth = Authorization {
            url: "https://as.example/auth".into(),
            state: Zeroizing::new("expected-state".into()),
            verifier: Zeroizing::new("verifier".into()),
            key: DpopKey::generate(),
            nonces: Nonces::default(),
            did: DID_A.into(),
            pds: "https://pds.example".into(),
            issuer: "https://as.example".into(),
            token_endpoint: Url::parse("https://as.example/token").unwrap(),
            revocation_endpoint: None,
            client_id: client_id("http://127.0.0.1:1234/callback", &scope()),
            redirect_uri: "http://127.0.0.1:1234/callback".into(),
            scope: scope(),
        };
        let xrpc = Xrpc::new();

        // Duplicate query parameter must be rejected.
        assert!(parse_callback_query("state=a&state=b&code=c&iss=https://as.example").is_err());

        // Wrong state with `error=access_denied` must report state mismatch, NOT authorization refused!
        let err = Authorization {
            url: auth.url.clone(),
            state: auth.state.clone(),
            verifier: auth.verifier.clone(),
            key: DpopKey::generate(),
            nonces: Nonces::default(),
            did: auth.did.clone(),
            pds: auth.pds.clone(),
            issuer: auth.issuer.clone(),
            token_endpoint: auth.token_endpoint.clone(),
            revocation_endpoint: None,
            client_id: auth.client_id.clone(),
            redirect_uri: auth.redirect_uri.clone(),
            scope: auth.scope.clone(),
        }
        .complete(
            &xrpc,
            "error=access_denied&state=wrong&iss=https%3A%2F%2Fas.example",
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("state mismatch"), "{err}");

        // Wrong iss with `error=access_denied` must report issuer mismatch!
        let err = Authorization {
            url: auth.url.clone(),
            state: auth.state.clone(),
            verifier: auth.verifier.clone(),
            key: DpopKey::generate(),
            nonces: Nonces::default(),
            did: auth.did.clone(),
            pds: auth.pds.clone(),
            issuer: auth.issuer.clone(),
            token_endpoint: auth.token_endpoint.clone(),
            revocation_endpoint: None,
            client_id: auth.client_id.clone(),
            redirect_uri: auth.redirect_uri.clone(),
            scope: auth.scope.clone(),
        }
        .complete(
            &xrpc,
            "error=access_denied&state=expected-state&iss=https%3A%2F%2Fevil.example",
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("issuer mismatch"), "{err}");

        // Matching state + iss reports authorization refused.
        let err = auth
            .complete(
                &xrpc,
                "error=access_denied&state=expected-state&iss=https%3A%2F%2Fas.example",
            )
            .await
            .unwrap_err();
        assert!(err.to_string().contains("authorization refused"), "{err}");
    }

    #[tokio::test]
    async fn loopback_validates_host_and_ignores_wrong_state() {
        let lb = Loopback::bind().unwrap();
        let uri = Url::parse(lb.redirect_uri()).unwrap();
        let port = uri.port().unwrap();
        let addr = format!("127.0.0.1:{port}");
        let wait_task = tokio::spawn(lb.wait("good-state", Duration::from_secs(5)));

        // 1. Wrong Host header gets 400 and does NOT terminate wait.
        let mut s1 = tokio::net::TcpStream::connect(&addr).await.unwrap();
        s1.write_all(b"GET /callback?code=c&state=good-state HTTP/1.1\r\nHost: evil.com\r\n\r\n")
            .await
            .unwrap();
        let mut r1 = vec![0u8; 512];
        let n1 = s1.read(&mut r1).await.unwrap();
        assert!(String::from_utf8_lossy(&r1[..n1]).contains("400 Bad Request"));

        // 2. Wrong state gets 400 and does NOT terminate wait.
        let mut s2 = tokio::net::TcpStream::connect(&addr).await.unwrap();
        s2.write_all(
            format!("GET /callback?code=evil&state=wrong HTTP/1.1\r\nHost: {addr}\r\n\r\n")
                .as_bytes(),
        )
        .await
        .unwrap();
        let mut r2 = vec![0u8; 512];
        let n2 = s2.read(&mut r2).await.unwrap();
        assert!(String::from_utf8_lossy(&r2[..n2]).contains("400 Bad Request"));

        // 3. Valid callback completes with security headers.
        let mut s3 = tokio::net::TcpStream::connect(&addr).await.unwrap();
        s3.write_all(
            format!(
                "GET /callback?code=real&state=good-state&iss=https%3A%2F%2Fas.example HTTP/1.1\r\n\
                 Host: {addr}\r\n\r\n"
            )
            .as_bytes(),
        )
        .await
        .unwrap();
        let mut r3 = Vec::new();
        s3.read_to_end(&mut r3).await.unwrap();
        let resp = String::from_utf8_lossy(&r3);
        assert!(resp.contains("200 OK"), "{resp}");
        assert!(resp.contains("cache-control: no-store"), "{resp}");
        assert!(resp.contains("referrer-policy: no-referrer"), "{resp}");
        assert!(resp.contains("x-content-type-options: nosniff"), "{resp}");

        let query = wait_task.await.unwrap().unwrap();
        assert_eq!(
            query,
            "code=real&state=good-state&iss=https%3A%2F%2Fas.example"
        );
    }

    async fn spawn_mock_token_server(req_scope: String) -> (u16, Arc<AtomicUsize>) {
        let refresh_calls = Arc::new(AtomicUsize::new(0));
        let token_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let token_port = token_listener.local_addr().unwrap().port();
        let refresh_calls_srv = Arc::clone(&refresh_calls);
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = token_listener.accept().await else {
                    break;
                };
                let calls = Arc::clone(&refresh_calls_srv);
                let scope = req_scope.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let _ = s.read(&mut buf).await;
                    let n = calls.fetch_add(1, Ordering::SeqCst) + 1;
                    let body = serde_json::json!({
                        "token_type": "DPoP",
                        "sub": DID_A,
                        "scope": scope,
                        "access_token": format!("fresh-at-{n}"),
                        "refresh_token": format!("fresh-rt-{n}"),
                        "expires_in": 3600,
                    })
                    .to_string();
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = s.write_all(resp.as_bytes()).await;
                });
            }
        });
        (token_port, refresh_calls)
    }

    async fn spawn_mock_api_server() -> u16 {
        let api_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api_port = api_listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = api_listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let n = s.read(&mut buf).await.unwrap_or(0);
                    let req_str = String::from_utf8_lossy(&buf[..n]);
                    let resp = if req_str.contains("/xrpc/permDenied") {
                        let b = r#"{"error":"NotAuthorized","message":"forbidden"}"#;
                        format!(
                            "HTTP/1.1 401 Unauthorized\r\nwww-authenticate: DPoP error=\"insufficient_scope\"\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                            b.len(),
                            b
                        )
                    } else if req_str.contains("authorization: DPoP old-at")
                        || req_str.contains("Authorization: DPoP old-at")
                    {
                        let b = r#"{"error":"ExpiredToken","message":"expired"}"#;
                        format!(
                            "HTTP/1.1 401 Unauthorized\r\nwww-authenticate: DPoP error=\"invalid_token\"\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                            b.len(),
                            b
                        )
                    } else {
                        let b = r#"{"ok":true}"#;
                        format!(
                            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                            b.len(),
                            b
                        )
                    };
                    let _ = s.write_all(resp.as_bytes()).await;
                });
            }
        });
        api_port
    }

    /// What a refresh fails with when the token endpoint answers `response`,
    /// or cannot be reached.
    async fn failed_refresh(response: Option<&'static str>) -> Error {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        match response {
            Some(response) => {
                tokio::spawn(async move {
                    while let Ok((mut s, _)) = listener.accept().await {
                        let mut buf = [0u8; 4096];
                        let _ = s.read(&mut buf).await;
                        let _ = s.write_all(response.as_bytes()).await;
                    }
                });
            }
            None => drop(listener),
        }
        let grant = OAuthGrant {
            did: DID_A.into(),
            pds: "http://localhost:9".into(),
            issuer: format!("http://localhost:{port}"),
            token_endpoint: format!("http://localhost:{port}/token"),
            revocation_endpoint: None,
            client_id: client_id("http://127.0.0.1:9999/callback", &scope()),
            dpop_key: DpopKey::generate().secret().to_string(),
            refresh_token: "rt-0".into(),
            access_token: None,
            expires_at: None,
        };
        let auth = OAuthAuth::new(grant, None, None, true).unwrap();
        let err = auth
            .refresh(&Xrpc::new().with_insecure_local(true))
            .await
            .unwrap_err();
        assert_eq!(auth.grant().await.refresh_token, "rt-0");
        err
    }

    #[tokio::test]
    async fn only_an_oauth_error_ends_the_session() {
        const REFUSED: &str = "HTTP/1.1 400 Bad Request\r\ncontent-type: application/json\r\ncontent-length: 25\r\nconnection: close\r\n\r\n{\"error\":\"invalid_grant\"}";
        const BROKEN: &str =
            "HTTP/1.1 500 Internal Server Error\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
        const PORTAL: &str = "HTTP/1.1 403 Forbidden\r\ncontent-type: text/html\r\ncontent-length: 5\r\nconnection: close\r\n\r\nLogin";

        let ended = failed_refresh(Some(REFUSED)).await;
        assert!(
            matches!(&ended, Error::NotAuthorized(d) if d.contains("OAuth session has ended")),
            "{ended}"
        );
        for response in [None, Some(BROKEN), Some(PORTAL)] {
            let kept = failed_refresh(response).await;
            assert!(matches!(kept, Error::Port { .. }), "{response:?}: {kept}");
        }
    }

    #[tokio::test]
    async fn processes_sharing_a_stored_grant_spend_its_refresh_token_once() {
        let req_scope = scope();
        let (token_port, refresh_calls) = spawn_mock_token_server(req_scope.clone()).await;
        let grant = OAuthGrant {
            did: DID_A.into(),
            pds: "http://localhost:9".into(),
            issuer: format!("http://localhost:{token_port}"),
            token_endpoint: format!("http://localhost:{token_port}/token"),
            revocation_endpoint: None,
            client_id: client_id("http://127.0.0.1:9999/callback", &req_scope),
            dpop_key: DpopKey::generate().secret().to_string(),
            refresh_token: "rt-0".into(),
            access_token: Some("old-at".into()),
            expires_at: Some(now() + 600),
        };
        // The keyring both processes load from, and the lock file they share.
        let stored = Arc::new(std::sync::Mutex::new(Some(grant.clone())));
        let file_lock = Arc::new(Mutex::new(()));
        let process = |grant: OAuthGrant| {
            let sink_store = Arc::clone(&stored);
            let sink: GrantSink = Arc::new(move |g| {
                *sink_store.lock().unwrap() = Some(g);
                Box::pin(async { Ok(()) })
            });
            let lock = Arc::clone(&file_lock);
            let load_store = Arc::clone(&stored);
            let shared = SharedGrant {
                lock: Arc::new(move || {
                    let lock = Arc::clone(&lock);
                    Box::pin(async move {
                        let guard: Box<dyn Send> = Box::new(lock.lock_owned().await);
                        Ok(guard)
                    })
                }),
                load: Arc::new(move || {
                    let g = load_store.lock().unwrap().clone();
                    Box::pin(async move { Ok(g) })
                }),
            };
            OAuthAuth::new(grant, Some(sink), Some(shared), true).unwrap()
        };
        // Both processes loaded the same grant before either refreshed.
        let (a, b) = (process(grant.clone()), process(grant));
        let xrpc = Xrpc::new().with_insecure_local(true);
        let (ra, rb) = tokio::join!(a.refresh(&xrpc), b.refresh(&xrpc));
        ra.unwrap();
        rb.unwrap();
        assert_eq!(refresh_calls.load(Ordering::SeqCst), 1);
        let (ga, gb) = (a.grant().await, b.grant().await);
        assert_eq!(ga.refresh_token, "fresh-rt-1");
        assert_eq!(gb.refresh_token, "fresh-rt-1");
        assert_eq!(gb.access_token.as_deref(), Some("fresh-at-1"));
        assert_eq!(
            stored.lock().unwrap().as_ref().unwrap().refresh_token,
            "fresh-rt-1"
        );
    }

    #[tokio::test]
    async fn singleflight_refresh_coalesces_concurrent_401s_and_ignores_permission_401() {
        let sink_calls = Arc::new(AtomicUsize::new(0));
        let req_scope = scope();
        let (token_port, refresh_calls) = spawn_mock_token_server(req_scope.clone()).await;
        let api_port = spawn_mock_api_server().await;

        let grant = OAuthGrant {
            did: DID_A.into(),
            pds: format!("http://localhost:{api_port}"),
            issuer: format!("http://localhost:{token_port}"),
            token_endpoint: format!("http://localhost:{token_port}/token"),
            revocation_endpoint: None,
            client_id: client_id("http://127.0.0.1:9999/callback", &req_scope),
            dpop_key: DpopKey::generate().secret().to_string(),
            refresh_token: "rt-0".into(),
            access_token: Some("old-at".into()),
            expires_at: Some(now() + 600),
        };
        let sink_counter = Arc::clone(&sink_calls);
        let sink: GrantSink = Arc::new(move |_| {
            let c = Arc::clone(&sink_counter);
            Box::pin(async move {
                c.fetch_add(1, Ordering::SeqCst);
                Ok(())
            })
        });
        let xrpc = Xrpc::new().with_insecure_local(true);
        let auth = Arc::new(OAuthAuth::new(grant, Some(sink), None, true).unwrap());

        // 1. Permission 401 does NOT refresh.
        let r = auth
            .send(&xrpc, "perm", |x| {
                Ok(x.client()?
                    .get(format!("http://localhost:{api_port}/xrpc/permDenied")))
            })
            .await
            .unwrap();
        assert_eq!(r.status, StatusCode::UNAUTHORIZED);
        assert_eq!(refresh_calls.load(Ordering::SeqCst), 0);

        // 2. 12 concurrent expired-token 401s coalesce into ONE refresh.
        let mut tasks = Vec::new();
        for _ in 0..12 {
            let a = Arc::clone(&auth);
            let x = xrpc.clone();
            tasks.push(tokio::spawn(async move {
                a.send(&x, "test", |c| {
                    Ok(c.client()?
                        .get(format!("http://localhost:{api_port}/xrpc/ok")))
                })
                .await
                .unwrap()
            }));
        }
        for t in tasks {
            assert_eq!(t.await.unwrap().status, StatusCode::OK);
        }
        assert_eq!(refresh_calls.load(Ordering::SeqCst), 1);
        assert_eq!(sink_calls.load(Ordering::SeqCst), 1);
        assert_eq!(auth.grant().await.refresh_token, "fresh-rt-1");
    }

    #[tokio::test]
    async fn revoke_posts_rfc7009_form_and_clears_tokens() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen_body = Arc::new(tokio::sync::Mutex::new(String::new()));
        let seen_srv = Arc::clone(&seen_body);
        tokio::spawn(async move {
            if let Ok((mut s, _)) = listener.accept().await {
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).await.unwrap_or(0);
                *seen_srv.lock().await = String::from_utf8_lossy(&buf[..n]).into_owned();
                let _ = s
                    .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
                    .await;
            }
        });

        let grant = OAuthGrant {
            did: DID_A.into(),
            pds: format!("http://localhost:{port}"),
            issuer: format!("http://localhost:{port}"),
            token_endpoint: format!("http://localhost:{port}/oauth/token"),
            revocation_endpoint: Some(format!("http://localhost:{port}/oauth/revoke")),
            client_id: client_id("http://127.0.0.1:9999/callback", &scope()),
            dpop_key: DpopKey::generate().secret().to_string(),
            refresh_token: "rt-secret".into(),
            access_token: Some("at-secret".into()),
            expires_at: Some(now() + 600),
        };
        let xrpc = Xrpc::new().with_insecure_local(true);
        let auth = OAuthAuth::new(grant, None, None, true).unwrap();
        auth.revoke(&xrpc).await.unwrap();
        let req = seen_body.lock().await.clone();
        assert!(req.contains("POST /oauth/revoke"), "{req}");
        assert!(req.contains("token=rt-secret"), "{req}");
        assert!(req.contains("token_type_hint=refresh_token"), "{req}");
        let post_grant = auth.grant().await;
        assert_eq!(post_grant.refresh_token, "");
        assert!(post_grant.access_token.is_none());
    }

    #[tokio::test]
    async fn loopback_tcp_callback_returns_content_length_and_clean_eof() {
        let lb = Loopback::bind().unwrap();
        let port = lb.port();
        assert_eq!(Url::parse(lb.redirect_uri()).unwrap().port().unwrap(), port);
        let addr = format!("127.0.0.1:{port}");
        let wait_task = tokio::spawn(lb.wait("state-123", Duration::from_secs(5)));

        let mut s = tokio::net::TcpStream::connect(&addr).await.unwrap();
        s.write_all(
            format!(
                "GET /callback?code=c1&state=state-123&iss=https%3A%2F%2Fas.example HTTP/1.1\r\n\
                 Host: {addr}\r\n\r\n"
            )
            .as_bytes(),
        )
        .await
        .unwrap();

        let mut raw = Vec::new();
        s.read_to_end(&mut raw).await.unwrap();
        let resp = String::from_utf8(raw).unwrap();
        let (head, body) = resp.split_once("\r\n\r\n").unwrap();
        assert!(head.starts_with("HTTP/1.1 200 OK\r\n"), "{head}");
        let content_length: usize = head
            .lines()
            .find_map(|line| {
                let (k, v) = line.split_once(':')?;
                k.eq_ignore_ascii_case("content-length")
                    .then(|| v.trim().parse().ok())
                    .flatten()
            })
            .expect("missing content-length header");
        assert_eq!(content_length, body.len());
        assert_eq!(body, CALLBACK_OK_HTML);
        assert!(body.contains("Sign-in complete"));

        let query = wait_task.await.unwrap().unwrap();
        assert_eq!(
            query,
            "code=c1&state=state-123&iss=https%3A%2F%2Fas.example"
        );
    }

    #[test]
    fn validate_manual_callback_url_validates_scheme_host_port_path_and_state() {
        let port = 37769;
        let state = "state-xyz";
        let expected_query =
            "code=01c581e3b1d74c5eb53fdecfa17a9a8c&state=state-xyz&iss=https%3A%2F%2Frawkode.dev";

        let plain_http = format!("http://127.0.0.1:{port}/callback?{expected_query}");
        assert_eq!(
            validate_manual_callback_url(&plain_http, port, state).unwrap(),
            expected_query
        );

        let upgraded_https = format!("  https://127.0.0.1:{port}/callback?{expected_query}\n");
        assert_eq!(
            validate_manual_callback_url(&upgraded_https, port, state).unwrap(),
            expected_query
        );

        // Wrong/missing state returns NotAuthorized.
        assert!(matches!(
            validate_manual_callback_url(
                &format!("http://127.0.0.1:{port}/callback?code=a&state=wrong"),
                port,
                state
            ),
            Err(Error::NotAuthorized(_))
        ));
        assert!(matches!(
            validate_manual_callback_url(
                &format!("http://127.0.0.1:{port}/callback?code=a"),
                port,
                state
            ),
            Err(Error::NotAuthorized(_))
        ));

        // Wrong port, wrong host, wrong path, scheme, fragments, duplicates, control chars, empty.
        let malformed_cases = [
            "",
            "   \n\t ",
            "not a url",
            "ftp://127.0.0.1:37769/callback?code=a&state=state-xyz",
            "http://user:pass@127.0.0.1:37769/callback?code=a&state=state-xyz",
            "http://localhost:37769/callback?code=a&state=state-xyz",
            "http://127.0.0.2:37769/callback?code=a&state=state-xyz",
            "http://[::1]:37769/callback?code=a&state=state-xyz",
            "https://evil.example:37769/callback?code=a&state=state-xyz",
            "http://127.0.0.1:37770/callback?code=a&state=state-xyz",
            "http://127.0.0.1/callback?code=a&state=state-xyz",
            "http://127.0.0.1:37769/other?code=a&state=state-xyz",
            "http://127.0.0.1:37769/callback/extra?code=a&state=state-xyz",
            "http://127.0.0.1:37769/callback?code=a&state=state-xyz#frag",
            "http://127.0.0.1:37769/callback?code=a&state=state-xyz#",
            "http://127.0.0.1:37769/callback?code=1&code=2&state=state-xyz",
            "http://127.0.0.1:37769/callback?code=a\x00&state=state-xyz",
            "http://127.0.0.1:37769/callback?code=a\n&state=state-xyz",
        ];
        for bad in malformed_cases {
            assert!(
                validate_manual_callback_url(bad, port, state).is_err(),
                "expected error for {bad:?}"
            );
        }
    }

    #[tokio::test]
    async fn loopback_wait_with_manual_supports_query_cancel_and_dropped_sender() {
        // 1. ManualCallback::CallbackQuery resolves wait_with_manual.
        let lb1 = Loopback::bind().unwrap();
        let (tx1, rx1) = tokio::sync::oneshot::channel();
        let t1 = tokio::spawn(lb1.wait_with_manual("s1", Duration::from_secs(5), Some(rx1)));
        tx1.send(ManualCallback::CallbackQuery("code=c1&state=s1".into()))
            .unwrap();
        assert_eq!(t1.await.unwrap().unwrap(), "code=c1&state=s1");

        // 2. ManualCallback::Cancelled returns cancellation error.
        let lb2 = Loopback::bind().unwrap();
        let (tx2, rx2) = tokio::sync::oneshot::channel();
        let t2 = tokio::spawn(lb2.wait_with_manual("s2", Duration::from_secs(5), Some(rx2)));
        tx2.send(ManualCallback::Cancelled).unwrap();
        let err = t2.await.unwrap().unwrap_err();
        assert!(err.to_string().contains("cancelled"), "{err}");

        // 3. Dropped sender disables manual branch without preventing TCP callback.
        let lb3 = Loopback::bind().unwrap();
        let port3 = lb3.port();
        let addr3 = format!("127.0.0.1:{port3}");
        let (tx3, rx3) = tokio::sync::oneshot::channel();
        drop(tx3);
        let t3 = tokio::spawn(lb3.wait_with_manual("s3", Duration::from_secs(5), Some(rx3)));
        tokio::task::yield_now().await;
        let mut s = tokio::net::TcpStream::connect(&addr3).await.unwrap();
        s.write_all(
            format!("GET /callback?code=tcp&state=s3 HTTP/1.1\r\nHost: {addr3}\r\n\r\n").as_bytes(),
        )
        .await
        .unwrap();
        let mut resp = Vec::new();
        s.read_to_end(&mut resp).await.unwrap();
        assert!(String::from_utf8_lossy(&resp).contains("200 OK"));
        assert_eq!(t3.await.unwrap().unwrap(), "code=tcp&state=s3");
    }

    #[test]
    fn https_pds_and_issuer_cannot_downgrade_to_loopback_http_endpoints_even_when_local() {
        let protected = serde_json::json!({
            "resource": "https://pds.example",
            "authorization_servers": ["http://127.0.0.1:2583"]
        });
        assert!(validate_protected_resource_meta(&protected, "https://pds.example", true).is_err());

        let as_meta = serde_json::json!({
            "issuer": "https://auth.example",
            "dpop_signing_alg_values_supported": ["ES256"],
            "authorization_response_iss_parameter_supported": true,
            "code_challenge_methods_supported": ["S256"],
            "require_pushed_authorization_requests": true,
            "pushed_authorization_request_endpoint": "http://127.0.0.1:2583/par",
            "authorization_endpoint": "https://auth.example/authorize",
            "token_endpoint": "https://auth.example/token"
        });
        assert!(validate_as_metadata(&as_meta, "https://auth.example", true).is_err());
    }
}
