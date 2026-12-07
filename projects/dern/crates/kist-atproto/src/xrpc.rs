//! Minimal XRPC client and password session.

use std::sync::Arc;

use kist_core::{Error, Result};
use reqwest::header::HeaderMap;
use serde::Deserialize;
use serde_json::Value;
use tokio::sync::RwLock;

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

impl Xrpc {
    /// Creates a client.
    #[must_use]
    pub fn new() -> Self {
        Self {
            http: reqwest::Client::builder()
                .user_agent(concat!("kist/", env!("CARGO_PKG_VERSION")))
                .build()
                .expect("reqwest client builds"),
        }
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
            .http
            .get(format!("{base}/xrpc/{nsid}"))
            .query(params)
            .headers(headers);
        Self::finish(nsid, req).await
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
            .http
            .post(format!("{base}/xrpc/{nsid}"))
            .json(body)
            .headers(headers);
        Self::finish(nsid, req).await
    }

    async fn finish(nsid: &str, req: reqwest::RequestBuilder) -> Result<Value> {
        let res = req
            .send()
            .await
            .map_err(|e| Error::port("network", format!("{nsid}: {e}")))?;
        let status = res.status();
        let text = res
            .text()
            .await
            .map_err(|e| Error::port("network", format!("{nsid}: {e}")))?;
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
        let detail = format!("{nsid}: {code} {}", err.message.unwrap_or_default());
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
}

#[derive(Debug, Clone)]
struct Tokens {
    access: String,
    refresh: String,
}

/// A password session with one PDS.
#[derive(Clone)]
pub struct Session {
    xrpc: Xrpc,
    pds: String,
    did: String,
    identifier: String,
    password: Arc<String>,
    tokens: Arc<RwLock<Tokens>>,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("pds", &self.pds)
            .field("did", &self.did)
            .finish_non_exhaustive()
    }
}

impl Session {
    /// Signs in with a handle (or DID) and an app password.
    pub async fn login(xrpc: Xrpc, pds: &str, identifier: &str, password: &str) -> Result<Self> {
        let pds = pds.trim_end_matches('/').to_owned();
        let res = xrpc
            .procedure(
                &pds,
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
        Ok(Self {
            did: field("did")?,
            tokens: Arc::new(RwLock::new(Tokens {
                access: field("accessJwt")?,
                refresh: field("refreshJwt")?,
            })),
            xrpc,
            pds,
            identifier: identifier.into(),
            password: Arc::new(password.into()),
        })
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

    async fn auth_headers(&self) -> HeaderMap {
        let mut h = HeaderMap::new();
        let token = self.tokens.read().await.access.clone();
        h.insert(
            reqwest::header::AUTHORIZATION,
            format!("Bearer {token}").parse().expect("valid header"),
        );
        h
    }

    async fn refresh(&self) -> Result<()> {
        let refresh = self.tokens.read().await.refresh.clone();
        let mut h = HeaderMap::new();
        h.insert(
            reqwest::header::AUTHORIZATION,
            format!("Bearer {refresh}").parse().expect("valid header"),
        );
        let refreshed = self
            .xrpc
            .procedure(
                &self.pds,
                "com.atproto.server.refreshSession",
                &Value::Null,
                h,
            )
            .await;
        let tokens = if let Ok(res) = refreshed {
            Tokens {
                access: res["accessJwt"].as_str().unwrap_or_default().to_owned(),
                refresh: res["refreshJwt"].as_str().unwrap_or_default().to_owned(),
            }
        } else {
            // The refresh token expired too: sign in again.
            let fresh = Self::login(
                self.xrpc.clone(),
                &self.pds,
                &self.identifier,
                &self.password,
            )
            .await?;
            fresh.tokens.read().await.clone()
        };
        *self.tokens.write().await = tokens;
        Ok(())
    }

    /// Authenticated query against the session's PDS, refreshing once on expiry.
    pub async fn query(&self, nsid: &str, params: &[(&str, &str)]) -> Result<Value> {
        match self
            .xrpc
            .query(&self.pds, nsid, params, self.auth_headers().await)
            .await
        {
            Err(Error::Port {
                port: "session-expired",
                ..
            }) => {
                self.refresh().await?;
                self.xrpc
                    .query(&self.pds, nsid, params, self.auth_headers().await)
                    .await
            }
            other => other,
        }
    }

    /// Authenticated procedure against the session's PDS, refreshing once on expiry.
    pub async fn procedure(&self, nsid: &str, body: &Value) -> Result<Value> {
        match self
            .xrpc
            .procedure(&self.pds, nsid, body, self.auth_headers().await)
            .await
        {
            Err(Error::Port {
                port: "session-expired",
                ..
            }) => {
                self.refresh().await?;
                self.xrpc
                    .procedure(&self.pds, nsid, body, self.auth_headers().await)
                    .await
            }
            other => other,
        }
    }
}
