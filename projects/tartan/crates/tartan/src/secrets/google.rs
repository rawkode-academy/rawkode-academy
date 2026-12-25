//! Workload identity federation and cached impersonation for Google Cloud APIs.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use tartan_config::secret_backends::GoogleFederation;
use tartan_forge::oidc_source::OidcTokenSource;
use tartan_telemetry::HttpCall;

use super::cache::CredentialCache;
use super::http_client;

const CLOUD_PLATFORM_SCOPE: &str = "https://www.googleapis.com/auth/cloud-platform";
/// How long an impersonated service account token lasts.
const IMPERSONATION_SECS: u64 = 3600;

/// Keep each workload's token cache separate, even when services share a provider.
pub(crate) struct GoogleSession {
    options: GoogleFederation,
    identity: Arc<dyn OidcTokenSource>,
    pub(crate) http: reqwest::Client,
    sts: String,
    iam_credentials: String,
    token: CredentialCache<String>,
}

impl GoogleSession {
    pub(crate) fn new(
        options: GoogleFederation,
        identity: Arc<dyn OidcTokenSource>,
        sts: String,
        iam_credentials: String,
    ) -> Result<Self> {
        Ok(Self {
            options,
            identity,
            http: http_client()?,
            sts,
            iam_credentials,
            token: CredentialCache::new(),
        })
    }

    pub(crate) fn identity_kind(&self) -> &'static str {
        self.identity.kind()
    }

    pub(crate) async fn access_token(&self) -> Result<String> {
        self.token
            .get(|| async {
                let jwt = self
                    .identity
                    .fetch_token(&self.options.audience)
                    .await
                    .context("fetch the OIDC token for Google STS")?;
                let request = self
                    .http
                    .post(format!("{}/v1/token", self.sts))
                    .json(&json!({
                        "grantType": "urn:ietf:params:oauth:grant-type:token-exchange",
                        "audience": self.options.workload_identity_provider,
                        "scope": CLOUD_PLATFORM_SCOPE,
                        "requestedTokenType": "urn:ietf:params:oauth:token-type:access_token",
                        "subjectTokenType": "urn:ietf:params:oauth:token-type:jwt",
                        "subjectToken": jwt.token,
                    }))
                    .send();
                let response = HttpCall::post("google-sts")
                    .send(request, |response| response.status().as_u16())
                    .await
                    .context("call Google STS token exchange")?;
                let federated = json_or_error(response, "Google STS token exchange").await?;
                let access_token = string_field(&federated, "access_token")?;
                let lifetime = federated
                    .get("expires_in")
                    .and_then(Value::as_u64)
                    .unwrap_or(IMPERSONATION_SECS);

                let Some(account) = &self.options.service_account else {
                    return Ok((
                        access_token,
                        Duration::from_secs(lifetime.min(IMPERSONATION_SECS)),
                    ));
                };
                let request = self
                    .http
                    .post(format!(
                        "{}/v1/projects/-/serviceAccounts/{account}:generateAccessToken",
                        self.iam_credentials
                    ))
                    .bearer_auth(&access_token)
                    .json(&json!({
                        "scope": [CLOUD_PLATFORM_SCOPE],
                        "lifetime": format!("{IMPERSONATION_SECS}s"),
                    }))
                    .send();
                let response = HttpCall::post("google-iam")
                    .send(request, |response| response.status().as_u16())
                    .await
                    .context("call Google IAM generateAccessToken")?;
                let impersonated = json_or_error(
                    response,
                    &format!("Google IAM generateAccessToken for {account}"),
                )
                .await?;
                Ok((
                    string_field(&impersonated, "accessToken")?,
                    Duration::from_secs(IMPERSONATION_SECS),
                ))
            })
            .await
    }
}

/// The JSON body of a successful response, or an error with Google's message.
pub(super) async fn json_or_error(response: reqwest::Response, what: &str) -> Result<Value> {
    let status = response.status();
    let text = response.text().await?;
    let value: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    if status.is_success() {
        return Ok(value);
    }
    let message = value
        .pointer("/error/message")
        .or_else(|| value.get("error_description"))
        .and_then(Value::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| text.trim().to_owned());
    bail!("{what} returned {status}: {message}")
}

pub(super) fn string_field(value: &Value, field: &str) -> Result<String> {
    value
        .get(field)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| anyhow!("Google response has no {field}"))
}
