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
//! a check that the token's subject is the account that was asked for and
//! that its PDS names the issuing authorization server.
//!
//! The scopes ask only for Dern's own public records, Dern vaults and the
//! account's own pairing mailboxes (`authority` defaults to the user). The
//! space collections are listed explicitly, so issuing a token never depends
//! on resolving the `academy.rawkode.dern.vault` lexicon.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::Write as _;
use std::net::{SocketAddr, TcpListener};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use dern_core::nsid;
use dern_core::{Error, Result};
use p256::ecdsa::signature::Signer as _;
use p256::ecdsa::{Signature, SigningKey};
use p256::elliptic_curve::Generate as _;
use reqwest::header::{HeaderValue, WWW_AUTHENTICATE};
use reqwest::{StatusCode, Url};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use tokio::sync::{Mutex, RwLock};

use crate::identity::DidResolver;
use crate::xrpc::{Response, Xrpc};

/// Called with every grant whose refresh token rotated, so it can be saved.
pub type GrantSink = Arc<dyn Fn(&OAuthGrant) + Send + Sync>;

/// The OAuth scopes Dern asks for.
#[must_use]
pub fn scope() -> String {
    format!(
        "atproto repo:{root} repo:{device} repo:{revocation} \
         space:{space}?authority=*&collection={envelope}&collection={item}\
         &collection={meta}&manage=create&manage=update \
         space:{pairing}?collection={pairing_message}&manage=create&manage=delete",
        root = nsid::ROOT,
        device = nsid::DEVICE,
        revocation = nsid::REVOCATION,
        space = nsid::VAULT_SPACE,
        envelope = nsid::ENVELOPE,
        item = nsid::ITEM,
        meta = nsid::META,
        pairing = nsid::PAIRING_SPACE,
        pairing_message = nsid::PAIRING_MESSAGE,
    )
}

/// What a device keeps to resume an OAuth session. Secret: it holds the
/// refresh token and the DPoP key the tokens are bound to.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OAuthGrant {
    /// The signed-in account.
    pub did: String,
    /// The account's PDS, from its DID document.
    pub pds: String,
    /// The authorization server that issued the tokens.
    pub issuer: String,
    /// Its token endpoint.
    pub token_endpoint: String,
    /// The loopback client ID the grant was issued to.
    pub client_id: String,
    /// The DPoP private key (P-256 scalar, base64url).
    pub dpop_key: String,
    /// The current, single-use refresh token.
    pub refresh_token: String,
}

impl std::fmt::Debug for OAuthGrant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OAuthGrant")
            .field("did", &self.did)
            .field("pds", &self.pds)
            .field("issuer", &self.issuer)
            .finish_non_exhaustive()
    }
}

fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

fn random_b64() -> String {
    b64(&rand::random::<[u8; 32]>())
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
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

/// A DPoP key.
pub(crate) struct DpopKey(SigningKey);

impl DpopKey {
    fn generate() -> Self {
        Self(SigningKey::generate())
    }

    fn from_secret(secret: &str) -> Result<Self> {
        let bytes = URL_SAFE_NO_PAD
            .decode(secret)
            .map_err(|e| Error::malformed("dpop key", e))?;
        SigningKey::from_slice(&bytes)
            .map(Self)
            .map_err(|e| Error::malformed("dpop key", e))
    }

    fn secret(&self) -> String {
        b64(&self.0.to_bytes())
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
        let mut claims = json!({
            "jti": random_b64(),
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
    fn get(&self, url: &Url) -> Option<String> {
        self.0.lock().expect("lock").get(&origin(url)).cloned()
    }

    /// Records a nonce the server sent; true if it changed.
    fn update(&self, url: &Url, res: &Response) -> bool {
        let Some(n) = res.headers.get("dpop-nonce").and_then(|v| v.to_str().ok()) else {
            return false;
        };
        self.0
            .lock()
            .expect("lock")
            .insert(origin(url), n.to_owned())
            .as_deref()
            != Some(n)
    }
}

fn parse_url(what: &'static str, s: &str) -> Result<Url> {
    Url::parse(s).map_err(|e| Error::malformed(what, e))
}

/// Endpoints must be HTTPS, except on a local test network.
fn checked_endpoint(what: &'static str, s: &str) -> Result<Url> {
    let url = parse_url(what, s)?;
    let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    if url.scheme() == "https" || (url.scheme() == "http" && local) {
        Ok(url)
    } else {
        Err(Error::Protocol(format!("{what} must use https: {s}")))
    }
}

async fn get_json(xrpc: &Xrpc, url: &Url) -> Result<Value> {
    let res = Xrpc::send(url.as_str(), xrpc.http().get(url.clone())).await?;
    if !res.status.is_success() {
        return Err(Error::port("oauth", format!("{url}: {}", res.status)));
    }
    serde_json::from_str(&res.text).map_err(|e| Error::malformed("oauth metadata", e))
}

/// POSTs a form to an authorization server endpoint with a DPoP proof,
/// retrying once with a fresh nonce.
async fn dpop_form(
    xrpc: &Xrpc,
    key: &DpopKey,
    nonces: &Nonces,
    url: &Url,
    form: &[(&str, &str)],
) -> Result<Value> {
    for _ in 0..2 {
        let proof = key.proof("POST", url, nonces.get(url).as_deref(), None);
        let req = xrpc
            .http()
            .post(url.clone())
            .header("DPoP", proof)
            .form(form);
        let res = Xrpc::send(url.as_str(), req).await?;
        let fresh = nonces.update(url, &res);
        let body: Value = serde_json::from_str(&res.text).unwrap_or(Value::Null);
        if res.status.is_success() {
            return Ok(body);
        }
        if body["error"] == "use_dpop_nonce" && fresh {
            continue;
        }
        return Err(Error::NotAuthorized(format!(
            "{url}: {} {}",
            body["error"].as_str().unwrap_or(res.status.as_str()),
            body["error_description"].as_str().unwrap_or_default()
        )));
    }
    Err(Error::NotAuthorized(format!("{url}: DPoP nonce refused")))
}

/// The authorization server that protects `pds`.
async fn authorization_server(xrpc: &Xrpc, pds: &str) -> Result<String> {
    let url = parse_url(
        "pds",
        &format!("{pds}/.well-known/oauth-protected-resource"),
    )?;
    let meta = get_json(xrpc, &url).await?;
    meta["authorization_servers"][0]
        .as_str()
        .map(|s| s.trim_end_matches('/').to_owned())
        .ok_or_else(|| Error::malformed("oauth-protected-resource", "no authorization server"))
}

/// Checks a token response and returns the access token.
fn accept_tokens(res: &Value, did: &str) -> Result<(String, String)> {
    let field = |k: &str| {
        res[k]
            .as_str()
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
    if !field("scope")?.split(' ').any(|s| s == "atproto") {
        return Err(Error::NotAuthorized("token lacks the atproto scope".into()));
    }
    Ok((field("access_token")?, field("refresh_token")?))
}

/// An authorization in progress: send the user to [`Authorization::url`],
/// then pass the callback's query string to [`Authorization::complete`].
pub struct Authorization {
    url: String,
    state: String,
    verifier: String,
    key: DpopKey,
    nonces: Nonces,
    did: String,
    pds: String,
    issuer: String,
    token_endpoint: Url,
    client_id: String,
    redirect_uri: String,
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
    let pds = resolver.pds_endpoint(did).await?;
    let issuer = authorization_server(xrpc, &pds).await?;
    let meta_url = checked_endpoint(
        "authorization server",
        &format!("{issuer}/.well-known/oauth-authorization-server"),
    )?;
    let meta = get_json(xrpc, &meta_url).await?;
    if meta["issuer"].as_str().map(|s| s.trim_end_matches('/')) != Some(issuer.as_str()) {
        return Err(Error::Protocol(format!(
            "authorization server metadata names another issuer than {issuer}"
        )));
    }
    let endpoint = |k: &'static str| {
        meta[k]
            .as_str()
            .ok_or_else(|| Error::malformed("oauth metadata", format!("missing {k}")))
            .and_then(|s| checked_endpoint(k, s))
    };
    let par = endpoint("pushed_authorization_request_endpoint")?;
    let mut url = endpoint("authorization_endpoint")?;
    let token_endpoint = endpoint("token_endpoint")?;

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
    let res = dpop_form(xrpc, &key, &nonces, &par, &form).await?;
    let request_uri = res["request_uri"]
        .as_str()
        .ok_or_else(|| Error::malformed("par response", "missing request_uri"))?;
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
        client_id,
        redirect_uri: redirect_uri.into(),
    })
}

impl Authorization {
    /// Where to send the user to approve Dern.
    #[must_use]
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Exchanges the callback's query string for tokens. Returns the grant
    /// to keep and a first access token.
    pub async fn complete(self, xrpc: &Xrpc, callback_query: &str) -> Result<(OAuthGrant, String)> {
        let params: HashMap<String, String> = url_query(callback_query);
        if let Some(err) = params.get("error") {
            return Err(Error::NotAuthorized(format!(
                "authorization refused: {err} {}",
                params.get("error_description").map_or("", String::as_str)
            )));
        }
        if params.get("state") != Some(&self.state) {
            return Err(Error::NotAuthorized("OAuth state mismatch".into()));
        }
        // RFC 9207: the response must name the issuer we started with.
        if params.get("iss").map(|s| s.trim_end_matches('/')) != Some(self.issuer.as_str()) {
            return Err(Error::NotAuthorized("OAuth issuer mismatch".into()));
        }
        let code = params
            .get("code")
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
                ("code_verifier", &self.verifier),
            ],
        )
        .await?;
        let (access, refresh) = accept_tokens(&res, &self.did)?;
        Ok((
            OAuthGrant {
                did: self.did,
                pds: self.pds,
                issuer: self.issuer,
                token_endpoint: self.token_endpoint.into(),
                client_id: self.client_id,
                dpop_key: self.key.secret(),
                refresh_token: refresh,
            },
            access,
        ))
    }
}

fn url_query(query: &str) -> HashMap<String, String> {
    Url::parse(&format!(
        "http://callback/?{}",
        query.trim_start_matches('?')
    ))
    .map(|u| u.query_pairs().into_owned().collect())
    .unwrap_or_default()
}

/// The live OAuth state of a [`crate::Session`].
pub(crate) struct OAuthAuth {
    key: DpopKey,
    grant: Mutex<OAuthGrant>,
    access: RwLock<String>,
    nonces: Nonces,
    token_endpoint: Url,
    sink: Option<GrantSink>,
}

impl OAuthAuth {
    pub(crate) fn new(grant: OAuthGrant, sink: Option<GrantSink>) -> Result<Self> {
        Ok(Self {
            key: DpopKey::from_secret(&grant.dpop_key)?,
            token_endpoint: checked_endpoint("token endpoint", &grant.token_endpoint)?,
            grant: Mutex::new(grant),
            access: RwLock::new(String::new()),
            nonces: Nonces::default(),
            sink,
        })
    }

    pub(crate) async fn set_access(&self, token: String) {
        *self.access.write().await = token;
    }

    pub(crate) async fn grant(&self) -> OAuthGrant {
        self.grant.lock().await.clone()
    }

    /// Trades the refresh token for new tokens and reports the rotation.
    pub(crate) async fn refresh(&self, xrpc: &Xrpc) -> Result<()> {
        let mut grant = self.grant.lock().await;
        let res = dpop_form(
            xrpc,
            &self.key,
            &self.nonces,
            &self.token_endpoint,
            &[
                ("grant_type", "refresh_token"),
                ("refresh_token", &grant.refresh_token),
                ("client_id", &grant.client_id),
            ],
        )
        .await
        .map_err(|e| {
            Error::NotAuthorized(format!(
                "{e}; the OAuth session has ended, sign in again with `dern login`"
            ))
        })?;
        let (access, refresh) = accept_tokens(&res, &grant.did)?;
        grant.refresh_token = refresh;
        *self.access.write().await = access;
        if let Some(sink) = &self.sink {
            sink(&grant);
        }
        Ok(())
    }

    /// Sends a resource request with DPoP, retrying on a new nonce and
    /// refreshing once on an expired token.
    pub(crate) async fn send(
        &self,
        xrpc: &Xrpc,
        what: &str,
        build: impl Fn(&Xrpc) -> reqwest::RequestBuilder,
    ) -> Result<Response> {
        let mut refreshed = false;
        let mut res = None;
        for _ in 0..4 {
            let mut req = build(xrpc)
                .build()
                .map_err(|e| Error::port("network", format!("{what}: {e}")))?;
            let url = req.url().clone();
            let access = self.access.read().await.clone();
            let proof = self.key.proof(
                req.method().as_str(),
                &url,
                self.nonces.get(&url).as_deref(),
                Some(&access),
            );
            let h = req.headers_mut();
            h.insert(
                reqwest::header::AUTHORIZATION,
                HeaderValue::from_str(&format!("DPoP {access}"))
                    .map_err(|e| Error::malformed("access token", e))?,
            );
            h.insert(
                "DPoP",
                HeaderValue::from_str(&proof).expect("proof is ascii"),
            );
            let r = xrpc.execute(what, req).await?;
            let fresh = self.nonces.update(&url, &r);
            if r.status == StatusCode::UNAUTHORIZED {
                let wants_nonce = r
                    .headers
                    .get(WWW_AUTHENTICATE)
                    .and_then(|v| v.to_str().ok())
                    .is_some_and(|v| v.contains("use_dpop_nonce"));
                if wants_nonce && fresh {
                    res = Some(r);
                    continue;
                }
                if !refreshed {
                    refreshed = true;
                    self.refresh(xrpc).await?;
                    res = Some(r);
                    continue;
                }
            }
            return Ok(r);
        }
        res.ok_or_else(|| Error::port("network", what.to_owned()))
    }
}

/// A one-shot listener for the OAuth redirect on `127.0.0.1`.
pub struct Loopback {
    listener: TcpListener,
    redirect_uri: String,
}

impl Loopback {
    /// Binds an ephemeral port on `127.0.0.1`.
    pub fn bind() -> Result<Self> {
        let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))
            .map_err(|e| Error::port("oauth callback", e))?;
        let port = listener
            .local_addr()
            .map_err(|e| Error::port("oauth callback", e))?
            .port();
        Ok(Self {
            listener,
            redirect_uri: format!("http://127.0.0.1:{port}/callback"),
        })
    }

    /// The redirect URI to register.
    #[must_use]
    pub fn redirect_uri(&self) -> &str {
        &self.redirect_uri
    }

    /// Waits for the browser to reach `/callback`, and returns its query
    /// string.
    pub async fn wait(self, timeout: Duration) -> Result<String> {
        tokio::task::spawn_blocking(move || self.accept_until(Instant::now() + timeout))
            .await
            .map_err(|e| Error::port("oauth callback", e))?
    }

    fn accept_until(self, deadline: Instant) -> Result<String> {
        self.listener
            .set_nonblocking(true)
            .map_err(|e| Error::port("oauth callback", e))?;
        loop {
            match self.listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                    if let Some(query) = read_callback(&mut stream) {
                        let _ = stream.write_all(
                            b"HTTP/1.1 200 OK\r\ncontent-type: text/html; charset=utf-8\r\n\
                              connection: close\r\n\r\n<!doctype html><title>Dern</title>\
                              <p>Dern has your answer. You can close this tab.</p>",
                        );
                        return Ok(query);
                    }
                    let _ = stream.write_all(
                        b"HTTP/1.1 404 Not Found\r\nconnection: close\r\ncontent-length: 0\r\n\r\n",
                    );
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    if Instant::now() > deadline {
                        return Err(Error::port(
                            "oauth callback",
                            "timed out waiting for sign-in",
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(e) => return Err(Error::port("oauth callback", e)),
            }
        }
    }
}

/// Reads one request and returns its query if it is `GET /callback`.
fn read_callback(stream: &mut impl std::io::Read) -> Option<String> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") && buf.len() < 16 * 1024 {
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let text = String::from_utf8_lossy(&buf);
    let target = text
        .lines()
        .next()?
        .strip_prefix("GET ")?
        .split(' ')
        .next()?;
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    (path == "/callback").then(|| query.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_names_only_dern_collections() {
        let s = scope();
        assert!(s.starts_with("atproto "));
        assert!(s.contains("repo:academy.rawkode.dern.root"));
        assert!(s.contains("space:academy.rawkode.dern.vault?authority=*"));
        assert!(s.contains("manage=create&manage=update"));
        assert!(s.contains(
            "space:academy.rawkode.dern.pairing?collection=academy.rawkode.dern.pairingMessage\
             &manage=create&manage=delete"
        ));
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
    fn token_responses_must_be_dpop_for_the_right_account() {
        let ok = json!({
            "token_type": "DPoP", "sub": "did:plc:a", "scope": "atproto repo:x",
            "access_token": "at", "refresh_token": "rt",
        });
        assert_eq!(
            accept_tokens(&ok, "did:plc:a").unwrap(),
            ("at".into(), "rt".into())
        );
        assert!(accept_tokens(&ok, "did:plc:b").is_err());
        let mut bearer = ok.clone();
        bearer["token_type"] = json!("Bearer");
        assert!(accept_tokens(&bearer, "did:plc:a").is_err());
        let mut narrow = ok;
        narrow["scope"] = json!("repo:x");
        assert!(accept_tokens(&narrow, "did:plc:a").is_err());
    }

    #[test]
    fn endpoints_must_be_https_off_localhost() {
        assert!(checked_endpoint("e", "https://a.example/x").is_ok());
        assert!(checked_endpoint("e", "http://localhost:2583/x").is_ok());
        assert!(checked_endpoint("e", "http://a.example/x").is_err());
    }

    #[test]
    fn reads_only_the_callback_path() {
        let mut req = &b"GET /callback?code=c&state=s HTTP/1.1\r\nHost: x\r\n\r\n"[..];
        assert_eq!(read_callback(&mut req).as_deref(), Some("code=c&state=s"));
        let mut other = &b"GET /favicon.ico HTTP/1.1\r\n\r\n"[..];
        assert_eq!(read_callback(&mut other), None);
        let q = url_query("code=c%2B1&state=s&iss=https%3A%2F%2Fas.example");
        assert_eq!(q["code"], "c+1");
        assert_eq!(q["iss"], "https://as.example");
    }
}
