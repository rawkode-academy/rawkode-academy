//! Google Cloud Secret Manager backend.
//!
//! Tartan signs in with workload identity federation: it fetches a JWT from its identity source
//! and exchanges it at Google's Security Token Service for a federated access token, optionally
//! impersonating a service account with it. No service account key is stored anywhere. Each
//! secret is a Secret Manager secret whose latest version holds the value; Tartan destroys the
//! older versions when it writes a new one.

use std::fmt;
use std::sync::Arc;

use anyhow::{Context, Result, anyhow, bail};
use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use tartan_forge::oidc_source::OidcTokenSource;
use tartan_telemetry::HttpCall;
use zeroize::Zeroizing;

use super::google::{GoogleSession, json_or_error, string_field};
use super::names::escape_restricted;
use super::{SecretStore, check_name};
use tartan_config::secret_backends::GoogleFederation;

/// The largest value Secret Manager stores.
const MAX_VALUE_BYTES: usize = 65_536;

/// Settings of the Google Cloud Secret Manager backend.
#[derive(Clone, Debug)]
pub struct GcpSecretManagerOptions {
    /// The id of the project the secrets live in.
    pub project: String,
    /// The workload identity pool provider, as
    /// `//iam.googleapis.com/projects/<number>/locations/global/workloadIdentityPools/<pool>/providers/<provider>`.
    pub workload_identity_provider: String,
    /// The service account to impersonate, if the pool's principal is not granted access itself.
    pub service_account: Option<String>,
    /// Prefixed to every secret name.
    pub prefix: String,
    /// The audience of the OIDC token handed to Google's STS.
    pub audience: String,
    /// Overrides Google's endpoints, for tests.
    pub endpoints: GcpEndpoints,
}

/// The Google APIs the backend calls.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GcpEndpoints {
    /// Security Token Service.
    pub sts: String,
    /// IAM Service Account Credentials API.
    pub iam_credentials: String,
    /// Secret Manager API.
    pub secret_manager: String,
}

impl Default for GcpEndpoints {
    fn default() -> Self {
        Self {
            sts: "https://sts.googleapis.com".to_owned(),
            iam_credentials: "https://iamcredentials.googleapis.com".to_owned(),
            secret_manager: "https://secretmanager.googleapis.com".to_owned(),
        }
    }
}

/// The audience Google expects by default for a workload identity pool provider:
/// `https:` followed by the provider's resource name.
pub fn default_audience(workload_identity_provider: &str) -> String {
    format!("https:{workload_identity_provider}")
}

/// Secrets in Google Cloud Secret Manager.
pub struct GcpSecretManager {
    options: GcpSecretManagerOptions,
    session: GoogleSession,
}

impl fmt::Debug for GcpSecretManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GcpSecretManager")
            .field("options", &self.options)
            .field("identity", &self.session.identity_kind())
            .finish_non_exhaustive()
    }
}

impl GcpSecretManager {
    /// A backend signing in through `identity`.
    pub fn new(
        options: GcpSecretManagerOptions,
        identity: Arc<dyn OidcTokenSource>,
    ) -> Result<Self> {
        let session = GoogleSession::new(
            GoogleFederation {
                workload_identity_provider: options.workload_identity_provider.clone(),
                service_account: options.service_account.clone(),
                audience: options.audience.clone(),
            },
            identity,
            options.endpoints.sts.clone(),
            options.endpoints.iam_credentials.clone(),
        )?;
        Ok(Self { options, session })
    }

    /// Calls Secret Manager. Returns `None` for a 404.
    async fn call(&self, method: Method, path: &str, body: Option<Value>) -> Result<Option<Value>> {
        let token = self.session.access_token().await?;
        let url = format!(
            "{}/v1/projects/{}/{path}",
            self.options.endpoints.secret_manager, self.options.project
        );
        let mut request = self
            .session
            .http
            .request(method.clone(), &url)
            .bearer_auth(token);
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = HttpCall::new("google-secret-manager", &method)
            .send(request.send(), |response| response.status().as_u16())
            .await
            .with_context(|| format!("call Google Secret Manager {method} {path}"))?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        json_or_error(response, &format!("Google Secret Manager {method} {path}"))
            .await
            .map(Some)
    }

    fn secret_id(&self, name: &str) -> Result<String> {
        check_name(name)?;
        Ok(escape_restricted(&format!("{}{name}", self.options.prefix)))
    }

    async fn add_version(&self, id: &str, value: &[u8]) -> Result<Option<Value>> {
        self.call(
            Method::POST,
            &format!("secrets/{id}:addVersion"),
            Some(json!({ "payload": { "data": STANDARD.encode(value) } })),
        )
        .await
    }

    /// Destroys every enabled version of secret `id` but `keep`, so old values are gone.
    async fn destroy_older_versions(&self, id: &str, keep: &str) -> Result<()> {
        let Some(list) = self
            .call(
                Method::GET,
                &format!("secrets/{id}/versions?filter=state%3AENABLED&pageSize=100"),
                None,
            )
            .await?
        else {
            return Ok(());
        };
        let versions = list
            .get("versions")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for version in versions {
            let Some(name) = version.get("name").and_then(Value::as_str) else {
                continue;
            };
            if name == keep {
                continue;
            }
            let Some(number) = name.rsplit('/').next() else {
                continue;
            };
            self.call(
                Method::POST,
                &format!("secrets/{id}/versions/{number}:destroy"),
                Some(json!({})),
            )
            .await?;
        }
        Ok(())
    }
}

#[async_trait]
impl SecretStore for GcpSecretManager {
    fn kind(&self) -> &'static str {
        "gcp"
    }

    async fn put(&self, name: &str, value: &[u8]) -> Result<()> {
        if value.len() > MAX_VALUE_BYTES {
            bail!("Google Secret Manager stores at most {MAX_VALUE_BYTES} bytes per secret");
        }
        let id = self.secret_id(name)?;
        let added = match self.add_version(&id, value).await? {
            Some(added) => added,
            None => {
                self.create_secret(&id).await?;
                self.add_version(&id, value).await?.ok_or_else(|| {
                    anyhow!("Google Secret Manager lost secret {id} after creating it")
                })?
            }
        };
        let keep = string_field(&added, "name")?;
        if let Err(error) = self.destroy_older_versions(&id, &keep).await {
            tracing::warn!(secret = %id, error = %format!("{error:#}"), "could not destroy older secret versions");
        }
        Ok(())
    }

    async fn get(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>> {
        let id = self.secret_id(name)?;
        let Some(version) = self
            .call(
                Method::GET,
                &format!("secrets/{id}/versions/latest:access"),
                None,
            )
            .await?
        else {
            return Ok(None);
        };
        let data = version
            .pointer("/payload/data")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("Google Secret Manager returned a version with no payload"))?;
        let bytes = STANDARD
            .decode(data)
            .context("Google Secret Manager returned invalid payload data")?;
        Ok(Some(Zeroizing::new(bytes)))
    }

    async fn delete(&self, name: &str) -> Result<()> {
        let id = self.secret_id(name)?;
        self.call(Method::DELETE, &format!("secrets/{id}"), None)
            .await?;
        Ok(())
    }
}

impl GcpSecretManager {
    async fn create_secret(&self, id: &str) -> Result<()> {
        let token = self.session.access_token().await?;
        let request = self
            .session
            .http
            .post(format!(
                "{}/v1/projects/{}/secrets?secretId={id}",
                self.options.endpoints.secret_manager, self.options.project
            ))
            .bearer_auth(token)
            .json(&json!({
                "replication": { "automatic": {} },
                "labels": { "managed-by": "tartan" },
            }))
            .send();
        let response = HttpCall::post("google-secret-manager")
            .send(request, |response| response.status().as_u16())
            .await
            .context("call Google Secret Manager create secret")?;
        // Another writer may have created it meanwhile.
        if response.status() == StatusCode::CONFLICT {
            return Ok(());
        }
        json_or_error(
            response,
            &format!("Google Secret Manager create secret {id}"),
        )
        .await?;
        Ok(())
    }
}
