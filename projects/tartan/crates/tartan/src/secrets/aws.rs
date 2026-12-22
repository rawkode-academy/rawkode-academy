//! AWS Secrets Manager backend.
//!
//! Tartan signs in with OIDC workload identity: it fetches a JWT from its identity source (Fly's
//! OIDC endpoint, a projected token file, ...) and exchanges it at STS
//! (`AssumeRoleWithWebIdentity`, which needs no AWS credentials) for temporary credentials of an
//! IAM role, renewed before they expire. No AWS key is stored anywhere. Secret values are stored
//! as `SecretBinary` under `<prefix><name>`.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};
use tartan_forge::Clock;
use tartan_forge::oidc_source::OidcTokenSource;
use tartan_telemetry::HttpCall;
use zeroize::Zeroizing;

use super::cache::CredentialCache;
use super::sigv4::{self, AwsCredentials, SigningScope, UnsignedRequest};
use super::{SecretStore, check_name, http_client};

/// How long the STS credentials last.
const SESSION_SECS: u64 = 3600;
/// The role session name Tartan's STS sessions carry, shown in CloudTrail.
const SESSION_NAME: &str = "tartan";
/// The largest value Secrets Manager stores.
const MAX_VALUE_BYTES: usize = 65_536;

/// Settings of the AWS Secrets Manager backend.
#[derive(Clone, Debug)]
pub struct AwsSecretsManagerOptions {
    /// The region, such as `eu-west-2`.
    pub region: String,
    /// The ARN of the IAM role Tartan assumes with its OIDC token.
    pub role_arn: String,
    /// Prefixed to every secret name, such as `tartan/`.
    pub prefix: String,
    /// The audience of the OIDC token handed to STS.
    pub audience: String,
    /// Secrets Manager's endpoint; `https://secretsmanager.<region>.amazonaws.com` when absent.
    pub endpoint: Option<String>,
    /// STS's endpoint; `https://sts.<region>.amazonaws.com` when absent.
    pub sts_endpoint: Option<String>,
}

/// Secrets in AWS Secrets Manager.
pub struct AwsSecretsManager {
    options: AwsSecretsManagerOptions,
    endpoint: reqwest::Url,
    sts_endpoint: reqwest::Url,
    identity: Arc<dyn OidcTokenSource>,
    clock: Arc<dyn Clock>,
    http: reqwest::Client,
    credentials: CredentialCache<AwsCredentials>,
}

impl fmt::Debug for AwsSecretsManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AwsSecretsManager")
            .field("options", &self.options)
            .field("identity", &self.identity.kind())
            .finish_non_exhaustive()
    }
}

impl AwsSecretsManager {
    /// A backend signing in through `identity`.
    pub fn new(
        options: AwsSecretsManagerOptions,
        identity: Arc<dyn OidcTokenSource>,
        clock: Arc<dyn Clock>,
    ) -> Result<Self> {
        let endpoint = options
            .endpoint
            .clone()
            .unwrap_or_else(|| format!("https://secretsmanager.{}.amazonaws.com/", options.region));
        let sts_endpoint = options
            .sts_endpoint
            .clone()
            .unwrap_or_else(|| format!("https://sts.{}.amazonaws.com/", options.region));
        Ok(Self {
            endpoint: reqwest::Url::parse(&endpoint)
                .with_context(|| format!("AWS Secrets Manager endpoint {endpoint}"))?,
            sts_endpoint: reqwest::Url::parse(&sts_endpoint)
                .with_context(|| format!("AWS STS endpoint {sts_endpoint}"))?,
            options,
            identity,
            clock,
            http: http_client()?,
            credentials: CredentialCache::new(),
        })
    }

    async fn credentials(&self) -> Result<AwsCredentials> {
        self.credentials
            .get(|| async {
                let token = self
                    .identity
                    .fetch_token(&self.options.audience)
                    .await
                    .context("fetch the OIDC token for AWS STS")?;
                let request = self
                    .http
                    .post(self.sts_endpoint.clone())
                    .header("accept", "application/xml")
                    .form(&[
                        ("Action", "AssumeRoleWithWebIdentity"),
                        ("Version", "2011-06-15"),
                        ("RoleArn", self.options.role_arn.as_str()),
                        ("RoleSessionName", SESSION_NAME),
                        ("DurationSeconds", &SESSION_SECS.to_string()),
                        ("WebIdentityToken", token.token.as_str()),
                    ])
                    .send();
                let response = HttpCall::post("aws-sts")
                    .send(request, |response| response.status().as_u16())
                    .await
                    .context("call AWS STS AssumeRoleWithWebIdentity")?;
                let status = response.status();
                let body = response.text().await?;
                if !status.is_success() {
                    bail!(
                        "AWS STS AssumeRoleWithWebIdentity for {} returned {status}: {}",
                        self.options.role_arn,
                        xml_text(&body, "Message").unwrap_or_else(|| body.trim().to_owned())
                    );
                }
                let field = |name: &str| {
                    xml_text(&body, name).ok_or_else(|| anyhow!("AWS STS response has no {name}"))
                };
                Ok((
                    AwsCredentials {
                        access_key_id: field("AccessKeyId")?,
                        secret_access_key: field("SecretAccessKey")?,
                        session_token: Some(field("SessionToken")?),
                    },
                    Duration::from_secs(SESSION_SECS),
                ))
            })
            .await
    }

    /// Calls a Secrets Manager action. Returns the error's type, such as
    /// `ResourceNotFoundException`, when AWS refuses it with one.
    async fn call(&self, action: &str, body: &Value) -> Result<Result<Value, AwsError>> {
        let result = self.call_once(action, body).await?;
        if let Err(error) = &result
            && error.kind == "ExpiredTokenException"
        {
            self.credentials.clear().await;
            return self.call_once(action, body).await;
        }
        Ok(result)
    }

    async fn call_once(&self, action: &str, body: &Value) -> Result<Result<Value, AwsError>> {
        let credentials = self.credentials().await?;
        let body = serde_json::to_vec(body)?;
        let host = host_header(&self.endpoint)?;
        let target = format!("secretsmanager.{action}");
        let amz_date = sigv4::amz_date(self.clock.now_ms());
        let headers = [
            ("content-type", "application/x-amz-json-1.1"),
            ("host", host.as_str()),
            ("x-amz-target", target.as_str()),
        ];
        let signed = sigv4::sign(
            &credentials,
            SigningScope {
                region: &self.options.region,
                service: "secretsmanager",
                amz_date: &amz_date,
            },
            UnsignedRequest {
                method: "POST",
                headers: &headers,
                body: &body,
            },
        );
        let mut request = self.http.post(self.endpoint.clone());
        for (name, value) in headers.iter().filter(|(name, _)| *name != "host") {
            request = request.header(*name, *value);
        }
        for (name, value) in signed {
            request = request.header(name, value);
        }
        let response = HttpCall::post("aws-secrets-manager")
            .send(request.body(body).send(), |response| {
                response.status().as_u16()
            })
            .await
            .with_context(|| format!("call AWS Secrets Manager {action}"))?;
        let status = response.status();
        let text = response.text().await?;
        let value: Value = if text.trim().is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&text).with_context(|| {
                format!("AWS Secrets Manager {action} returned {status} and no JSON")
            })?
        };
        if status.is_success() {
            return Ok(Ok(value));
        }
        let kind = value
            .get("__type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        // The type may be qualified, as in `com.amazonaws.secretsmanager#ResourceNotFoundException`.
        let kind = kind.rsplit('#').next().unwrap_or(kind).to_owned();
        let message = value
            .get("message")
            .or_else(|| value.get("Message"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        Ok(Err(AwsError {
            action: action.to_owned(),
            status: status.as_u16(),
            kind,
            message,
        }))
    }

    fn secret_id(&self, name: &str) -> Result<String> {
        check_name(name)?;
        Ok(format!("{}{name}", self.options.prefix))
    }
}

#[async_trait]
impl SecretStore for AwsSecretsManager {
    fn kind(&self) -> &'static str {
        "aws"
    }

    async fn put(&self, name: &str, value: &[u8]) -> Result<()> {
        if value.len() > MAX_VALUE_BYTES {
            bail!("AWS Secrets Manager stores at most {MAX_VALUE_BYTES} bytes per secret");
        }
        let id = self.secret_id(name)?;
        let binary = STANDARD.encode(value);
        match self
            .call(
                "PutSecretValue",
                &json!({ "SecretId": id, "SecretBinary": binary }),
            )
            .await?
        {
            Ok(_) => Ok(()),
            Err(error) if error.kind == "ResourceNotFoundException" => self
                .call(
                    "CreateSecret",
                    &json!({
                        "Name": id,
                        "SecretBinary": binary,
                        "Description": "Managed by Tartan",
                    }),
                )
                .await?
                .map(|_| ())
                .map_err(Into::into),
            Err(error) => Err(error.into()),
        }
    }

    async fn get(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>> {
        match self
            .call(
                "GetSecretValue",
                &json!({ "SecretId": self.secret_id(name)? }),
            )
            .await?
        {
            Ok(value) => {
                if let Some(binary) = value.get("SecretBinary").and_then(Value::as_str) {
                    let bytes = STANDARD
                        .decode(binary)
                        .context("AWS Secrets Manager returned invalid SecretBinary")?;
                    Ok(Some(Zeroizing::new(bytes)))
                } else if let Some(text) = value.get("SecretString").and_then(Value::as_str) {
                    Ok(Some(Zeroizing::new(text.as_bytes().to_vec())))
                } else {
                    bail!("AWS Secrets Manager returned a secret with no value")
                }
            }
            Err(error) if error.kind == "ResourceNotFoundException" => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    async fn delete(&self, name: &str) -> Result<()> {
        match self
            .call(
                "DeleteSecret",
                &json!({
                    "SecretId": self.secret_id(name)?,
                    "ForceDeleteWithoutRecovery": true,
                }),
            )
            .await?
        {
            Ok(_) => Ok(()),
            Err(error) if error.kind == "ResourceNotFoundException" => Ok(()),
            Err(error) => Err(error.into()),
        }
    }
}

/// An error AWS answered a call with.
#[derive(Debug, thiserror::Error)]
#[error("AWS Secrets Manager {action} returned {status} {kind}: {message}")]
struct AwsError {
    action: String,
    status: u16,
    kind: String,
    message: String,
}

/// The `Host` header reqwest sends for `url`, which SigV4 signs.
fn host_header(url: &reqwest::Url) -> Result<String> {
    let host = url
        .host_str()
        .ok_or_else(|| anyhow!("endpoint {url} has no host"))?;
    Ok(match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    })
}

/// The text of the first `<name>` element of an STS response, unescaped.
fn xml_text(xml: &str, name: &str) -> Option<String> {
    let open = format!("<{name}>");
    let start = xml.find(&open)? + open.len();
    let end = start + xml[start..].find(&format!("</{name}>"))?;
    Some(
        xml[start..end]
            .trim()
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&amp;", "&"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_sts_credentials() {
        let xml = r#"<AssumeRoleWithWebIdentityResponse xmlns="https://sts.amazonaws.com/doc/2011-06-15/">
  <AssumeRoleWithWebIdentityResult>
    <Credentials>
      <SessionToken>FwoG&amp;token</SessionToken>
      <SecretAccessKey>secret</SecretAccessKey>
      <AccessKeyId>ASIA1</AccessKeyId>
    </Credentials>
  </AssumeRoleWithWebIdentityResult>
</AssumeRoleWithWebIdentityResponse>"#;
        assert_eq!(xml_text(xml, "SessionToken").as_deref(), Some("FwoG&token"));
        assert_eq!(xml_text(xml, "AccessKeyId").as_deref(), Some("ASIA1"));
        assert_eq!(xml_text(xml, "Expiration"), None);
    }

    #[test]
    fn host_header_keeps_non_default_ports() {
        let url = reqwest::Url::parse("http://127.0.0.1:4566/").expect("test step");
        assert_eq!(host_header(&url).expect("test step"), "127.0.0.1:4566");
        let url = reqwest::Url::parse("https://secretsmanager.eu-west-2.amazonaws.com/")
            .expect("test step");
        assert_eq!(
            host_header(&url).expect("test step"),
            "secretsmanager.eu-west-2.amazonaws.com"
        );
    }
}
