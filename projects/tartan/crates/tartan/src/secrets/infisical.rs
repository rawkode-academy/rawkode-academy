//! Infisical backend.
//!
//! Tartan signs in as an Infisical machine identity with OIDC Auth: it fetches a JWT from its
//! identity source and logs in with it, getting a short-lived access token. No Infisical token or
//! client secret is stored anywhere. Values are stored base64-encoded, because Infisical secrets
//! are text, under `<prefix><name>` (escaped to letters, digits, `_` and `-`) in one project,
//! environment and folder.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use tartan_forge::oidc_source::OidcTokenSource;
use tartan_telemetry::HttpCall;
use zeroize::Zeroizing;

use super::cache::CredentialCache;
use super::names::escape_restricted;
use super::{SecretStore, check_name, http_client};

/// Settings of the Infisical backend.
#[derive(Clone, Debug)]
pub struct InfisicalOptions {
    /// The Infisical instance, such as `https://eu.infisical.com`.
    pub url: String,
    /// The id of the machine identity with OIDC Auth that Tartan logs in as.
    pub identity_id: String,
    /// The slug of the organization to log in to, when not the identity's own.
    pub organization: Option<String>,
    /// The id of the project the secrets live in.
    pub project_id: String,
    /// The slug of the environment, such as `prod`.
    pub environment: String,
    /// The folder, such as `/tartan`; it must exist.
    pub path: String,
    /// Prefixed to every secret name.
    pub prefix: String,
    /// The audience of the OIDC token handed to Infisical.
    pub audience: String,
}

/// Secrets in Infisical.
pub struct Infisical {
    options: InfisicalOptions,
    base: reqwest::Url,
    identity: Arc<dyn OidcTokenSource>,
    http: reqwest::Client,
    token: CredentialCache<String>,
}

impl fmt::Debug for Infisical {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Infisical")
            .field("options", &self.options)
            .field("identity", &self.identity.kind())
            .finish_non_exhaustive()
    }
}

impl Infisical {
    /// A backend logging in through `identity`.
    pub fn new(options: InfisicalOptions, identity: Arc<dyn OidcTokenSource>) -> Result<Self> {
        let base = reqwest::Url::parse(&options.url)
            .with_context(|| format!("Infisical url {}", options.url))?;
        if base.cannot_be_a_base() {
            bail!("Infisical url {} cannot be a base URL", options.url);
        }
        Ok(Self {
            options,
            base,
            identity,
            http: http_client()?,
            token: CredentialCache::new(),
        })
    }

    fn url(&self, segments: &[&str]) -> reqwest::Url {
        let mut url = self.base.clone();
        url.path_segments_mut()
            .expect("checked in new")
            .pop_if_empty()
            .extend(segments);
        url
    }

    async fn access_token(&self) -> Result<String> {
        self.token
            .get(|| async {
                let jwt = self
                    .identity
                    .fetch_token(&self.options.audience)
                    .await
                    .context("fetch the OIDC token for Infisical")?;
                let mut body = json!({
                    "identityId": self.options.identity_id,
                    "jwt": jwt.token,
                });
                if let Some(organization) = &self.options.organization {
                    body["organizationSlug"] = json!(organization);
                }
                let request = self
                    .http
                    .post(self.url(&["api", "v1", "auth", "oidc-auth", "login"]))
                    .json(&body)
                    .send();
                let response = HttpCall::post("infisical")
                    .send(request, |response| response.status().as_u16())
                    .await
                    .context("call Infisical OIDC login")?;
                let login = json_or_error(response, "Infisical OIDC login").await?;
                let token = login
                    .get("accessToken")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow!("Infisical login returned no accessToken"))?
                    .to_owned();
                let lifetime = login.get("expiresIn").and_then(Value::as_u64).unwrap_or(0);
                Ok((token, Duration::from_secs(lifetime)))
            })
            .await
    }

    /// Calls the secret `name`. Returns `None` for a 404.
    async fn call(&self, method: Method, name: &str, body: Option<Value>) -> Result<Option<Value>> {
        check_name(name)?;
        let token = self.access_token().await?;
        let key = escape_restricted(&format!("{}{name}", self.options.prefix));
        let mut url = self.url(&["api", "v4", "secrets", &key]);
        let mut request = if let Some(mut body) = body {
            body["projectId"] = json!(self.options.project_id);
            body["environment"] = json!(self.options.environment);
            body["secretPath"] = json!(self.options.path);
            self.http.request(method.clone(), url).json(&body)
        } else {
            url.query_pairs_mut()
                .append_pair("projectId", &self.options.project_id)
                .append_pair("environment", &self.options.environment)
                .append_pair("secretPath", &self.options.path)
                .append_pair("viewSecretValue", "true")
                .append_pair("expandSecretReferences", "false")
                .append_pair("includeImports", "false");
            self.http.request(method.clone(), url)
        };
        request = request.bearer_auth(token);
        let response = HttpCall::new("infisical", &method)
            .send(request.send(), |response| response.status().as_u16())
            .await
            .with_context(|| format!("call Infisical {method} secret {key}"))?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let value = json_or_error(response, &format!("Infisical {method} secret {key}")).await?;
        if value.get("approval").is_some() {
            bail!(
                "Infisical holds the change to secret {key} for approval; Tartan's folder must \
                 not have a change approval policy"
            );
        }
        Ok(Some(value))
    }
}

#[async_trait]
impl SecretStore for Infisical {
    fn kind(&self) -> &'static str {
        "infisical"
    }

    async fn put(&self, name: &str, value: &[u8]) -> Result<()> {
        let body = json!({
            "secretValue": STANDARD.encode(value),
            "skipMultilineEncoding": true,
            "type": "shared",
        });
        if self
            .call(Method::PATCH, name, Some(body.clone()))
            .await?
            .is_some()
        {
            return Ok(());
        }
        let mut create = body;
        create["secretComment"] = json!("Managed by Tartan");
        self.call(Method::POST, name, Some(create))
            .await?
            .map(|_| ())
            .ok_or_else(|| {
                anyhow!(
                    "Infisical could not create secret {name}: does project {} have environment \
                     {} and folder {}?",
                    self.options.project_id,
                    self.options.environment,
                    self.options.path
                )
            })
    }

    async fn get(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>> {
        let Some(found) = self.call(Method::GET, name, None).await? else {
            return Ok(None);
        };
        let text = found
            .pointer("/secret/secretValue")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("Infisical returned secret {name} with no value"))?;
        let bytes = STANDARD.decode(text.trim()).with_context(|| {
            format!("Infisical secret {name} is not base64; was it written by Tartan?")
        })?;
        Ok(Some(Zeroizing::new(bytes)))
    }

    async fn delete(&self, name: &str) -> Result<()> {
        self.call(Method::DELETE, name, Some(json!({ "type": "shared" })))
            .await?;
        Ok(())
    }
}

/// The JSON body of a successful response, or an error with Infisical's message.
async fn json_or_error(response: reqwest::Response, what: &str) -> Result<Value> {
    let status = response.status();
    let text = response.text().await?;
    let value: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    if status.is_success() {
        return Ok(value);
    }
    let message = value
        .get("message")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| text.trim().to_owned());
    bail!("{what} returned {status}: {message}")
}
