//! Minimal XRPC client, and sessions signed in by password or by OAuth.

use std::sync::Arc;

use dern_core::{Error, Result};
use reqwest::StatusCode;
use reqwest::header::HeaderMap;
use serde::Deserialize;
use serde_json::Value;
use tokio::sync::RwLock;

use crate::oauth::{OAuthAuth, OAuthGrant};

/// A thin XRPC client.
#[derive(Clone)]
pub struct Xrpc {
    http: reqwest::Client,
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

impl Xrpc {
    /// Creates a client.
    #[must_use]
    pub fn new() -> Self {
        Self {
            http: reqwest::Client::builder()
                .user_agent(concat!("dern/", env!("CARGO_PKG_VERSION")))
                // Never follow redirects: OAuth and XRPC endpoints are fixed
                // by metadata, and a redirect could leak a DPoP-bound token.
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .expect("reqwest client builds"),
        }
    }

    pub(crate) fn http(&self) -> &reqwest::Client {
        &self.http
    }

    /// Builds an XRPC request: a query (GET) when `body` is `None`, else a
    /// procedure (POST with a JSON body).
    pub(crate) fn request(
        &self,
        base: &str,
        nsid: &str,
        params: &[(&str, &str)],
        body: Option<&Value>,
    ) -> reqwest::RequestBuilder {
        let url = format!("{base}/xrpc/{nsid}");
        match body {
            None => self.http.get(url).query(params),
            Some(body) => self.http.post(url).json(body),
        }
    }

    pub(crate) async fn send(what: &str, req: reqwest::RequestBuilder) -> Result<Response> {
        let res = req
            .send()
            .await
            .map_err(|e| Error::port("network", format!("{what}: {e}")))?;
        Self::read(what, res).await
    }

    pub(crate) async fn execute(&self, what: &str, req: reqwest::Request) -> Result<Response> {
        let res = self
            .http
            .execute(req)
            .await
            .map_err(|e| Error::port("network", format!("{what}: {e}")))?;
        Self::read(what, res).await
    }

    async fn read(what: &str, res: reqwest::Response) -> Result<Response> {
        let status = res.status();
        let headers = res.headers().clone();
        let text = res
            .text()
            .await
            .map_err(|e| Error::port("network", format!("{what}: {e}")))?;
        Ok(Response {
            status,
            headers,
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
        let req = self.request(base, nsid, params, None).headers(headers);
        parse(nsid, Self::send(nsid, req).await?)
    }

    /// Sends a procedure (POST with a JSON body).
    pub async fn procedure(
        &self,
        base: &str,
        nsid: &str,
        body: &Value,
        headers: HeaderMap,
    ) -> Result<Value> {
        let req = self.request(base, nsid, &[], Some(body)).headers(headers);
        parse(nsid, Self::send(nsid, req).await?)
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
    let err: XrpcError = serde_json::from_str(&text).unwrap_or(XrpcError {
        error: None,
        message: Some(text.clone()),
    });
    let code = err.error.unwrap_or_default();
    let message = err.message.unwrap_or_default();
    let mut detail = format!("{nsid}: {code} {message}");
    if message.contains("Bad token scope") {
        detail.push_str(
            " (atproto spaces refuse app passwords: sign in with OAuth, \
             or with the account password on a test network; if you signed \
             in before Dern last widened its scopes, run `dern login` again)",
        );
    }
    Err(match (status.as_u16(), code.as_str()) {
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
        (400, _) => Error::Protocol(detail),
        _ => Error::port("pds", detail),
    })
}

#[derive(Debug, Clone)]
struct Tokens {
    access: String,
    refresh: String,
}

struct PasswordAuth {
    identifier: String,
    password: String,
    tokens: RwLock<Tokens>,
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

/// The PDS named by the `#atproto_pds` service of a DID document.
pub(crate) fn pds_from_did_doc(doc: &Value) -> Option<String> {
    doc["service"]
        .as_array()?
        .iter()
        .find(|s| {
            s["id"]
                .as_str()
                .is_some_and(|id| id.ends_with("#atproto_pds"))
        })
        .and_then(|s| s["serviceEndpoint"].as_str())
        .map(|e| e.trim_end_matches('/').to_owned())
}

impl Session {
    /// Signs in with a handle (or DID) and the account password.
    ///
    /// atproto spaces refuse app-password tokens, so this only works with
    /// the account's main password. Use it for test networks; on a real
    /// PDS prefer [`Session::oauth`].
    pub async fn login(xrpc: Xrpc, pds: &str, identifier: &str, password: &str) -> Result<Self> {
        let entry = pds.trim_end_matches('/').to_owned();
        let res = xrpc
            .procedure(
                &entry,
                "com.atproto.server.createSession",
                &serde_json::json!({ "identifier": identifier, "password": password }),
                HeaderMap::new(),
            )
            .await?;
        let field = |k: &str| -> Result<String> {
            res[k]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| Error::malformed("createSession", format!("missing {k}")))
        };
        // Behind an entryway such as bsky.social the account lives on another
        // host, named in its DID document; spaces are served only there.
        let pds = pds_from_did_doc(&res["didDoc"]).unwrap_or(entry);
        Ok(Self {
            did: field("did")?,
            auth: Arc::new(Auth::Password(PasswordAuth {
                tokens: RwLock::new(Tokens {
                    access: field("accessJwt")?,
                    refresh: field("refreshJwt")?,
                }),
                identifier: identifier.into(),
                password: password.into(),
            })),
            xrpc,
            pds,
        })
    }

    /// Resumes an OAuth grant. Obtains a fresh access token unless one is
    /// given, and hands every rotated grant to `on_rotate` so the caller
    /// can persist it: refresh tokens are single use.
    pub async fn oauth(
        xrpc: Xrpc,
        grant: OAuthGrant,
        access: Option<String>,
        on_rotate: Option<crate::oauth::GrantSink>,
    ) -> Result<Self> {
        let did = grant.did.clone();
        let pds = grant.pds.clone();
        let auth = OAuthAuth::new(grant, on_rotate)?;
        match access {
            Some(token) => auth.set_access(token).await,
            None => auth.refresh(&xrpc).await?,
        }
        Ok(Self {
            xrpc,
            pds,
            did,
            auth: Arc::new(Auth::OAuth(Box::new(auth))),
        })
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

    async fn bearer(tokens: &RwLock<Tokens>, refresh: bool) -> HeaderMap {
        let t = tokens.read().await;
        let token = if refresh { &t.refresh } else { &t.access };
        let mut h = HeaderMap::new();
        h.insert(
            reqwest::header::AUTHORIZATION,
            format!("Bearer {token}").parse().expect("valid header"),
        );
        h
    }

    async fn refresh_password(&self, p: &PasswordAuth) -> Result<()> {
        let refreshed = self
            .xrpc
            .procedure(
                &self.pds,
                "com.atproto.server.refreshSession",
                &Value::Null,
                Self::bearer(&p.tokens, true).await,
            )
            .await;
        let tokens = if let Ok(res) = refreshed {
            Tokens {
                access: res["accessJwt"].as_str().unwrap_or_default().to_owned(),
                refresh: res["refreshJwt"].as_str().unwrap_or_default().to_owned(),
            }
        } else {
            // The refresh token expired too: sign in again.
            let fresh =
                Self::login(self.xrpc.clone(), &self.pds, &p.identifier, &p.password).await?;
            let Auth::Password(f) = fresh.auth.as_ref() else {
                unreachable!("login makes a password session")
            };
            f.tokens.read().await.clone()
        };
        *p.tokens.write().await = tokens;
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
                    let req = self
                        .xrpc
                        .request(&self.pds, nsid, params, body)
                        .headers(Self::bearer(&p.tokens, false).await);
                    parse(nsid, Xrpc::send(nsid, req).await?)
                };
                match send().await {
                    Err(Error::Port {
                        port: "session-expired",
                        ..
                    }) => {
                        self.refresh_password(p).await?;
                        send().await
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_pds_in_a_did_document() {
        let doc = serde_json::json!({ "service": [
            { "id": "#other", "serviceEndpoint": "https://x.example" },
            { "id": "#atproto_pds", "type": "AtprotoPersonalDataServer",
              "serviceEndpoint": "https://pds.example/" },
        ]});
        assert_eq!(
            pds_from_did_doc(&doc).as_deref(),
            Some("https://pds.example")
        );
        assert_eq!(pds_from_did_doc(&Value::Null), None);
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
}
