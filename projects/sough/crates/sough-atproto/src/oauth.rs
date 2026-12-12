//! `ATProto` loopback OAuth (`PAR`, `PKCE S256`, `ES256 DPoP`, `Loopback` + manual paste).

use std::collections::HashMap;
use std::fmt::Write as _;
use std::future::Future;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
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
use sough_core::nsid;
use sough_core::{Error, Result};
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

const ACCESS_REFRESH_MARGIN_SECS: u64 = 30;
const MAX_TRANSIENT_RETRIES: u32 = 3;
const MAX_CALLBACK_HEAD_BYTES: usize = 16 * 1024;
const CALLBACK_READ_TIMEOUT: Duration = Duration::from_secs(10);
const CALLBACK_DRAIN_TIMEOUT: Duration = Duration::from_millis(250);
const MAX_CALLBACK_CONNS: usize = 16;
const CALLBACK_OK_HTML: &str = "<!doctype html><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>Sough</title><style>body{font-family:system-ui,sans-serif;max-width:32rem;margin:3rem auto;padding:0 1.25rem;line-height:1.5}</style><h2>Sign-in complete</h2><p>Sough has your authorisation. You can close this tab and return to Sough.</p>";

/// Future returned by [`GrantSink`].
pub type GrantSinkFuture = Pin<Box<dyn Future<Output = Result<()>> + Send>>;

/// Callback invoked whenever an OAuth refresh rotates tokens.
pub type GrantSink = Arc<dyn Fn(OAuthGrant) -> GrantSinkFuture + Send + Sync>;

/// The OAuth permissions Sough requests for the user's personal library space.
///
/// `authority=*` is required so the grant covers the `listSpaces` filter: the
/// PDS lists spaces the caller holds a repo in under any authority, and only
/// answers when the grant covers that. It stays limited to the library space type.
#[must_use]
pub fn scope() -> String {
    format!(
        "atproto space:{space}?authority=*&collection={sub}&collection={folder}\
         &collection={catchup}&collection={saved}&collection={item_state}&collection={queue}&collection={prefs}\
         &manage=create&manage=update&manage=delete",
        space = nsid::LIBRARY_SPACE,
        sub = nsid::SUBSCRIPTION,
        folder = nsid::FOLDER,
        catchup = nsid::CATCHUP,
        saved = nsid::SAVED,
        item_state = nsid::ITEM_STATE,
        queue = nsid::QUEUE,
        prefs = nsid::PREFERENCES,
    )
}

/// Persisted `OAuthGrant` holding the DPoP private scalar and refresh token.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq, Zeroize, ZeroizeOnDrop)]
pub struct OAuthGrant {
    /// Signed-in account DID.
    pub did: String,
    /// Account PDS URL.
    pub pds: String,
    /// Authorisation server issuer URL.
    pub issuer: String,
    /// Token endpoint URL.
    pub token_endpoint: String,
    /// Optional RFC 7009 revocation endpoint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revocation_endpoint: Option<String>,
    /// Loopback client ID used during authorisation.
    pub client_id: String,
    /// DPoP private key (P-256 scalar, base64url).
    pub dpop_key: String,
    /// Current single-use refresh token.
    pub refresh_token: String,
    /// Current access token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_token: Option<String>,
    /// Unix timestamp when `access_token` expires.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<u64>,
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

fn sanitize_detail(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control() || *c == ' ')
        .take(256)
        .collect()
}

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

/// Loopback OAuth client ID encoding `redirect_uri` and `scope`.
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

struct DpopKey(SigningKey);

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
        return Err(Error::NotAuthorized(format!(
            "{url}: {} {}",
            sanitize_detail(body["error"].as_str().unwrap_or(res.status.as_str())),
            sanitize_detail(body["error_description"].as_str().unwrap_or_default())
        )));
    }
}

/// Validates a loopback redirect URI (`http://127.0.0.1:<port>/...` or `[::1]`).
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

fn validate_protected_resource_meta(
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
    let issuer_url = checked_base_url(
        "authorization server issuer",
        raw_issuer,
        allow_insecure_local,
    )?;
    if issuer_url.path() != "/" {
        return Err(Error::Protocol(format!(
            "authorization server issuer must not include a path: {raw_issuer}"
        )));
    }
    Ok(issuer_url.as_str().trim_end_matches('/').to_owned())
}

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

fn validate_as_metadata(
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
    let endpoint = |k: &'static str| {
        meta[k]
            .as_str()
            .ok_or_else(|| Error::malformed("oauth metadata", format!("missing {k}")))
            .and_then(|s| checked_endpoint(k, s, allow_insecure_local))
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
                allow_insecure_local,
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

pub(crate) fn scopes_cover(granted: &str, requested: &str) -> bool {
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
            "token scope does not cover requested Sough permissions".into(),
        ));
    }
    let expires_at = res["expires_in"]
        .as_u64()
        .map(|secs| now().saturating_add(secs));
    Ok((field("access_token")?, field("refresh_token")?, expires_at))
}

/// An in-flight OAuth pushed authorisation request.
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

/// Starts signing in `did` with PAR + PKCE + DPoP.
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
    /// Authorisation URL to open in a browser / Custom Tab.
    #[must_use]
    pub fn url(&self) -> &str {
        &self.url
    }

    /// CSRF `state` expected on loopback callback.
    #[must_use]
    pub fn state(&self) -> &str {
        &self.state
    }

    /// Exchanges the validated callback query string for an [`OAuthGrant`].
    pub async fn complete(self, xrpc: &Xrpc, callback_query: &str) -> Result<OAuthGrant> {
        let params = parse_callback_query(callback_query)?;
        let got_state = params
            .get("state")
            .ok_or_else(|| Error::NotAuthorized("missing OAuth state".into()))?;
        if !ct_eq(got_state.as_bytes(), self.state.as_bytes()) {
            return Err(Error::NotAuthorized("OAuth state mismatch".into()));
        }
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

/// Parses an OAuth callback query string while rejecting fragments and duplicate keys.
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

pub(crate) struct OAuthAuth {
    key: DpopKey,
    state: Mutex<GrantState>,
    access: RwLock<AccessState>,
    nonces: Nonces,
    token_endpoint: Url,
    revocation_endpoint: Option<Url>,
    pub(crate) expected_scope: String,
    sink: Option<GrantSink>,
}

impl OAuthAuth {
    pub(crate) fn new(
        grant: OAuthGrant,
        sink: Option<GrantSink>,
        allow_insecure_local: bool,
    ) -> Result<Self> {
        validate_did(&grant.did, allow_insecure_local)?;
        let _ = checked_base_url("pds", &grant.pds, allow_insecure_local)?;
        let _ = checked_base_url("issuer", &grant.issuer, allow_insecure_local)?;
        let token_endpoint = checked_endpoint(
            "token endpoint",
            &grant.token_endpoint,
            allow_insecure_local,
        )?;
        let revocation_endpoint = grant
            .revocation_endpoint
            .as_deref()
            .map(|u| checked_endpoint("revocation endpoint", u, allow_insecure_local))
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
        })
    }

    async fn refresh_if_needed(&self, xrpc: &Xrpc, seen_epoch: u64) -> Result<()> {
        let mut guard = self.state.lock().await;
        if guard.epoch != seen_epoch {
            return Ok(());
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
        .map_err(|_| Error::Port {
            port: "session-expired",
            detail: "OAuth session has ended; sign in again".into(),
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

    pub(crate) async fn revoke(&self, xrpc: &Xrpc) -> Result<()> {
        let mut guard = self.state.lock().await;
        let result = if let Some(url) = &self.revocation_endpoint {
            revoke_with(xrpc, &self.key, &self.nonces, &guard.grant, url).await
        } else {
            Ok(())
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

/// External completion/cancellation delivered to [`Loopback::wait_with_manual`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManualCallback {
    /// Validated callback query string (without `?`).
    CallbackQuery(String),
    /// Sign-in cancelled by user.
    Cancelled,
}

/// Validates a manually pasted OAuth redirect URL against the active loopback port and CSRF `state`.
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

/// One-shot loopback TCP listener on `127.0.0.1` for OAuth redirects.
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

    /// Bound TCP port on `127.0.0.1`.
    #[must_use]
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Loopback redirect URI (`http://127.0.0.1:<port>/callback`).
    #[must_use]
    pub fn redirect_uri(&self) -> &str {
        &self.redirect_uri
    }

    /// Waits for either a browser redirect on `127.0.0.1` or a manual fallback/cancel signal.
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

enum CallbackDisposition {
    Accepted(String),
    NotFound,
    BadRequest,
}

fn evaluate_callback_request(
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
    use super::*;

    #[test]
    fn scope_requests_only_sough_library_space() {
        let s = scope();
        assert!(s.starts_with("atproto "));
        assert!(s.contains("space:academy.rawkode.sough.library?authority=*&"));
        for coll in [
            nsid::SUBSCRIPTION,
            nsid::FOLDER,
            nsid::ITEM_STATE,
            nsid::CATCHUP,
            nsid::SAVED,
            nsid::QUEUE,
            nsid::PREFERENCES,
        ] {
            assert!(s.contains(&format!("collection={coll}")));
        }
        assert!(s.contains("manage=create&manage=update&manage=delete"));
    }

    #[test]
    fn validates_manual_callback_url_matching_port_and_state() {
        let ok = validate_manual_callback_url(
            "http://127.0.0.1:43210/callback?code=abc&state=xyz&iss=https%3A%2F%2Fpds.example",
            43210,
            "xyz",
        )
        .unwrap();
        assert!(ok.contains("code=abc"));
        assert!(
            validate_manual_callback_url(
                "http://127.0.0.1:9999/callback?code=abc&state=xyz",
                43210,
                "xyz"
            )
            .is_err()
        );
        assert!(
            validate_manual_callback_url(
                "http://127.0.0.1:43210/callback?code=abc&state=wrong",
                43210,
                "xyz"
            )
            .is_err()
        );
    }
}
