//! Talking to a forge's HTTP API with the stored forge credential (`tartan_cli_` from
//! `tt login`, or `tartan_pat_` from `tt login --with-token`).

use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow, bail};
use reqwest::{Method, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::Config;
use crate::ctx::Ctx;
use crate::state;

/// A forge credential as stored.
#[derive(Clone, Serialize, Deserialize)]
pub struct ForgeCredential {
    /// `cli` or `token`.
    pub kind: String,
    /// The secret.
    pub secret: String,
}

impl std::fmt::Debug for ForgeCredential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ForgeCredential")
            .field("kind", &self.kind)
            .field("secret", &"[REDACTED]")
            .finish()
    }
}

impl ForgeCredential {
    /// Whether this is an access token, which cannot manage tokens or withdraw signatures.
    pub fn is_token(&self) -> bool {
        self.kind == "token"
    }
}

/// Reads the stored credential for `forge`.
pub fn credential(ctx: &Ctx, forge: &str) -> Result<Option<ForgeCredential>> {
    let Some(text) = ctx.store.get(forge)? else {
        return Ok(None);
    };
    serde_json::from_str(&text)
        .map(Some)
        .with_context(|| format!("the stored credential for {forge} is unreadable"))
}

/// The forge a command talks to: `--forge`, else `TT_FORGE`, else the default forge.
pub fn choose(ctx: &Ctx, flag: Option<&str>, config: &Config) -> Result<Option<String>> {
    let chosen = flag
        .map(str::to_owned)
        .or_else(|| {
            std::env::var("TT_FORGE")
                .ok()
                .filter(|value| !value.is_empty())
        })
        .or_else(|| config.file.default_forge.clone());
    chosen.map(|forge| ctx.forge_origin(&forge)).transpose()
}

/// A forge client.
pub struct Forge {
    /// The forge's origin.
    pub origin: String,
    http: reqwest::Client,
    credential: Option<ForgeCredential>,
}

/// A forge answer that was not a success.
#[derive(Debug)]
pub struct ForgeError {
    /// The status, or `None` when the forge could not be reached.
    pub status: Option<StatusCode>,
    /// What went wrong.
    pub message: String,
    /// `Retry-After`, in seconds.
    pub retry_after: Option<u64>,
}

impl std::fmt::Display for ForgeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ForgeError {}

/// The default response body limit for forge API calls (16 MiB).
pub const DEFAULT_RESPONSE_LIMIT: usize = 16 * 1024 * 1024;

impl Forge {
    /// A client for `origin` with its stored credential, if any.
    pub fn new(ctx: &Ctx, origin: &str) -> Result<Self> {
        let credential = credential(ctx, origin)?;
        Self::with_credential(origin, credential)
    }

    /// A client for `origin` with `credential`.
    pub fn with_credential(origin: &str, credential: Option<ForgeCredential>) -> Result<Self> {
        let http = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(30))
            .connect_timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(format!("tt/{}", env!("CARGO_PKG_VERSION")))
            .build()
            .context("building the HTTP client")?;
        Ok(Forge {
            origin: origin.to_owned(),
            http,
            credential,
        })
    }

    /// The credential.
    pub fn credential(&self) -> Option<&ForgeCredential> {
        self.credential.as_ref()
    }

    /// Fails unless a credential is stored, naming `tt login`.
    pub fn require_credential(&self) -> Result<&ForgeCredential> {
        self.credential.as_ref().ok_or_else(|| {
            anyhow!(
                "not signed in to {}; run `tt login --forge {}`",
                self.origin,
                self.origin
            )
        })
    }

    /// Sends a request to `path` (absolute, starting with `/-/`), with the credential,
    /// capping the response body at [`DEFAULT_RESPONSE_LIMIT`].
    pub async fn send(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value, ForgeError> {
        self.send_bounded(method, path, body, DEFAULT_RESPONSE_LIMIT)
            .await
    }

    /// As `send`, with a byte limit for untrusted responses sent over stdio.
    #[tracing::instrument(skip(self, body), fields(http.request.method = %method, url.path = path))]
    pub async fn send_bounded(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
        limit: usize,
    ) -> Result<Value, ForgeError> {
        let method_str = method.as_str().to_owned();
        let mut trace_headers = reqwest::header::HeaderMap::new();
        tartan_telemetry::inject_http_context(&mut trace_headers);
        let mut request = self
            .http
            .request(method, format!("{}{path}", self.origin))
            .header("Accept", "application/json")
            .headers(trace_headers);
        if let Some(credential) = &self.credential {
            request = request.bearer_auth(&credential.secret);
        }
        if let Some(body) = body {
            request = request.json(body);
        }
        let started = Instant::now();
        let mut response = request.send().await.map_err(|error| {
            tartan_telemetry::metrics().record_http_client(
                "forge",
                &method_str,
                None,
                started.elapsed(),
            );
            ForgeError {
                status: None,
                message: format!(
                    "the forge {} could not be reached: {}",
                    self.origin,
                    without_url(&error)
                ),
                retry_after: None,
            }
        })?;
        let status = response.status();
        tartan_telemetry::metrics().record_http_client(
            "forge",
            &method_str,
            Some(status.as_u16()),
            started.elapsed(),
        );
        let retry_after = response
            .headers()
            .get("retry-after")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.trim().parse().ok());
        if let Some(declared) = response
            .headers()
            .get(reqwest::header::CONTENT_LENGTH)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.trim().parse::<usize>().ok())
            && declared > limit
        {
            return Err(ForgeError {
                status: Some(status),
                message: "forge response too large; narrow the request".to_owned(),
                retry_after,
            });
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| ForgeError {
            status: Some(status),
            message: "incomplete forge response".to_owned(),
            retry_after,
        })? {
            if chunk.len() > limit - bytes.len() {
                return Err(ForgeError {
                    status: Some(status),
                    message: "forge response too large; narrow the request".to_owned(),
                    retry_after,
                });
            }
            bytes.extend_from_slice(&chunk);
        }
        let value: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        if status.is_success() {
            return Ok(value);
        }
        let detail = value
            .get("message")
            .or_else(|| value.get("error"))
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| String::from_utf8_lossy(&bytes).trim().to_owned());
        let message = if status == StatusCode::UNAUTHORIZED {
            format!(
                "the forge {} refused the stored credential (it ended, expired or was revoked){}; \
                 run `tt login --forge {}`",
                self.origin,
                if detail.is_empty() {
                    String::new()
                } else {
                    format!(": {detail}")
                },
                self.origin
            )
        } else if detail.is_empty() {
            format!("the forge answered {status}")
        } else {
            format!("the forge answered {status}: {detail}")
        };
        Err(ForgeError {
            status: Some(status),
            message,
            retry_after,
        })
    }

    /// Exchanges the stored CLI session for a Git token for the repository cloned from `url`
    /// (RFC 8693), to read it or also to push to it.
    pub async fn git_token(&self, url: &str, push: bool) -> Result<GitToken, ExchangeError> {
        const ACCESS: &str = "urn:ietf:params:oauth:token-type:access_token";
        let session = self.require_credential().map_err(ExchangeError::Failed)?;
        let body = [
            (
                "grant_type",
                "urn:ietf:params:oauth:grant-type:token-exchange",
            ),
            ("subject_token", &session.secret),
            ("subject_token_type", ACCESS),
            ("resource", url),
            (
                "scope",
                if push {
                    "repo:read repo:write"
                } else {
                    "repo:read"
                },
            ),
        ];
        let response = self
            .http
            .post(format!("{}/-/oauth/token", self.origin))
            .form(&body)
            .send()
            .await
            .map_err(|error| {
                ExchangeError::Failed(anyhow!(
                    "the forge {} could not be reached: {}",
                    self.origin,
                    without_url(&error)
                ))
            })?;
        let status = response.status();
        let answer: Value = response.json().await.unwrap_or(Value::Null);
        if status.is_success() {
            return serde_json::from_value(answer).map_err(|error| {
                ExchangeError::Failed(anyhow!(
                    "the forge's token answer is not understood: {error}"
                ))
            });
        }
        if answer["error"] == "invalid_grant" {
            return Err(ExchangeError::Ended);
        }
        let detail = ["error_description", "message", "error"]
            .iter()
            .find_map(|key| answer[key].as_str())
            .unwrap_or("no reason given");
        Err(ExchangeError::Failed(anyhow!(
            "the forge {} gave no Git token ({status}): {detail}",
            self.origin
        )))
    }

    /// `GET /-/api/me`.
    pub async fn me(&self) -> Result<Me, ForgeError> {
        let value = self.send(Method::GET, "/-/api/me", None).await?;
        serde_json::from_value(value).map_err(|error| ForgeError {
            status: None,
            message: format!("the forge's /-/api/me answer is not understood: {error}"),
            retry_after: None,
        })
    }
}

/// A Git token for one repository.
#[derive(Deserialize)]
pub struct GitToken {
    /// The secret.
    #[serde(rename = "access_token")]
    pub secret: String,
    /// Its lifetime in seconds.
    pub expires_in: i64,
}

/// Why there is no Git token.
#[derive(Debug)]
pub enum ExchangeError {
    /// The sign-in has ended: signing in again helps.
    Ended,
    /// Anything else.
    Failed(anyhow::Error),
}

fn without_url(error: &reqwest::Error) -> String {
    let mut text = error.to_string();
    if let Some(url) = error.url() {
        text = text.replace(url.as_str(), "");
    }
    let mut source = std::error::Error::source(error);
    while let Some(inner) = source {
        text = format!("{text}: {inner}");
        source = inner.source();
    }
    text
}

/// `GET /-/api/me`'s answer.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Me {
    /// The forge account, unless anonymous.
    #[serde(default)]
    pub account: Option<String>,
    /// The account's display name, if known.
    #[serde(default)]
    pub name: Option<String>,
    /// The ATProto DID linked to the account, if any.
    #[serde(default)]
    pub did: Option<String>,
    /// The handle.
    #[serde(default)]
    pub handle: Option<String>,
    /// Whether the account is an owner's.
    #[serde(default)]
    pub owner: bool,
    /// The rights.
    #[serde(default)]
    pub rights: Vec<String>,
}

/// Stores `credential` for `forge` and indexes it.
pub fn store(
    ctx: &Ctx,
    forge: &str,
    credential: &ForgeCredential,
    me: &Me,
    expires_at: Option<i64>,
) -> Result<crate::credentials::Written> {
    let text = serde_json::to_string(credential).context("encoding the forge credential")?;
    let written = ctx.store.set(forge, &text)?;
    let entry = state::ForgeEntry {
        kind: credential.kind.clone(),
        account: me.account.clone().unwrap_or_default(),
        did: me.did.clone().unwrap_or_default(),
        handle: me.handle.clone(),
        expires_at,
    };
    state::update_index(&ctx.dirs, |index| {
        index.forges.insert(forge.to_owned(), entry);
    })?;
    Ok(written)
}

impl Me {
    /// How to name the account to its person: the linked handle or DID, else the name, else
    /// the account id.
    pub fn describe(&self) -> String {
        let account = self.account.clone().unwrap_or_default();
        match (&self.handle, &self.did, &self.name) {
            (Some(handle), Some(did), _) => format!("@{handle} ({did})"),
            (None, Some(did), _) => did.clone(),
            (_, None, Some(name)) => format!("{name} ({account})"),
            (_, None, None) => account,
        }
    }
}

/// Deletes the stored credential for `forge`.
pub fn forget(ctx: &Ctx, forge: &str) -> Result<()> {
    ctx.store.delete(forge)?;
    state::update_index(&ctx.dirs, |index| {
        index.forges.remove(forge);
    })
}

/// Fails with a message when `credential` is an access token, which cannot manage tokens.
pub fn require_session(credential: &ForgeCredential) -> Result<()> {
    if credential.is_token() {
        bail!(
            "signed in with an access token (`tt login --with-token`), which cannot manage access \
             tokens; a session is needed: run `tt login`"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_redacts_forge_secret() {
        let cred = ForgeCredential {
            kind: "cli".to_owned(),
            secret: "tartan_cli_super_secret_token".to_owned(),
        };
        let rendered = format!("{cred:?}");
        assert!(!rendered.contains("tartan_cli_super_secret_token"));
        assert!(rendered.contains("[REDACTED]"));
        assert!(rendered.contains("cli"));
    }
}
