//! The cloud secret backends of the deployment's `secrets` block: AWS Secrets Manager, Google
//! Cloud Secret Manager and Infisical. Each signs in with OIDC workload identity: `identity` is a
//! token source as in `ci.backend.auth.provider` (`fly`, `file`, `http` or `self_issuer`), and the
//! forge exchanges its token for short-lived cloud credentials, so no cloud key, token or client
//! secret appears in the configuration or the environment.
//!
//! Without a `secrets` block, or with `secrets: kind: "local"`, the forge keeps its secrets in its
//! own object store instead (see the `tartan` crate's `secrets` module).
//!
//! ```cue
//! secrets: {
//!     kind:     "aws"
//!     region:   "eu-west-2"
//!     role_arn: "arn:aws:iam::123456789012:role/tartan"
//!     identity: kind: "fly"
//! }
//! ```

use serde_json::{Map, Value};

use crate::ci_deployment::{
    parse_https_url, parse_non_empty_token, parse_oidc_provider, refuse_secret_fields,
    required_field,
};
use crate::deployment::{DeploymentError, OidcTokenProviderConfig};

/// The audience AWS STS expects by default.
pub const DEFAULT_AWS_AUDIENCE: &str = "sts.amazonaws.com";
/// The default prefix of secret names in AWS Secrets Manager.
pub const DEFAULT_AWS_PREFIX: &str = "tartan/";
/// The default prefix of secret ids in Google Cloud Secret Manager.
pub const DEFAULT_GCP_PREFIX: &str = "tartan-";

/// A cloud secret backend (`secrets: kind: "aws" | "gcp" | "infisical"`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CloudSecretBackend {
    /// AWS Secrets Manager.
    Aws(AwsSecretsConfig),
    /// Google Cloud Secret Manager.
    Gcp(GcpSecretsConfig),
    /// Infisical.
    Infisical(InfisicalSecretsConfig),
}

impl CloudSecretBackend {
    /// The workload identity token source the backend signs in with.
    pub fn identity(&self) -> &OidcTokenProviderConfig {
        match self {
            Self::Aws(config) => &config.identity,
            Self::Gcp(config) => &config.identity,
            Self::Infisical(config) => &config.identity,
        }
    }
}

/// `secrets: kind: "aws"`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AwsSecretsConfig {
    /// The region, such as `eu-west-2`.
    pub region: String,
    /// The IAM role assumed with the OIDC token (`arn:aws:iam::<account>:role/<name>`).
    pub role_arn: String,
    /// Prefixed to secret names (default `tartan/`).
    pub prefix: String,
    /// The OIDC token's audience (default `sts.amazonaws.com`).
    pub audience: String,
    /// Where the OIDC token comes from.
    pub identity: OidcTokenProviderConfig,
    /// Overrides the Secrets Manager endpoint, such as LocalStack's.
    pub endpoint: Option<String>,
    /// Overrides the STS endpoint.
    pub sts_endpoint: Option<String>,
}

/// `secrets: kind: "gcp"`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GcpSecretsConfig {
    /// The project id the secrets live in.
    pub project: String,
    /// The workload identity pool provider's full resource name, starting
    /// `//iam.googleapis.com/projects/`.
    pub workload_identity_provider: String,
    /// A service account to impersonate, if any.
    pub service_account: Option<String>,
    /// Prefixed to secret ids (default `tartan-`).
    pub prefix: String,
    /// The OIDC token's audience (default `https:` followed by the provider's name).
    pub audience: String,
    /// Where the OIDC token comes from.
    pub identity: OidcTokenProviderConfig,
}

/// `secrets: kind: "infisical"`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InfisicalSecretsConfig {
    /// The Infisical instance, such as `https://eu.infisical.com`.
    pub url: String,
    /// The machine identity with OIDC Auth the forge logs in as.
    pub identity_id: String,
    /// The organization slug to log in to, when not the identity's own.
    pub organization: Option<String>,
    /// The project id.
    pub project_id: String,
    /// The environment slug.
    pub environment: String,
    /// The folder secrets are kept in (default `/`).
    pub path: String,
    /// Prefixed to secret names (default empty).
    pub prefix: String,
    /// The OIDC token's audience (default the instance's `url`).
    pub audience: String,
    /// Where the OIDC token comes from.
    pub identity: OidcTokenProviderConfig,
}

/// Parses the deployment's `secrets` block: `None` for `kind: "local"`.
pub(crate) fn parse_secrets(value: Value) -> Result<Option<CloudSecretBackend>, DeploymentError> {
    let Value::Object(mut fields) = value else {
        return invalid(format!("secrets is {value}, not a struct"));
    };
    let kind = match fields.remove("kind") {
        Some(Value::String(kind)) => kind,
        Some(other) => {
            return invalid(format!(
                "secrets.kind is {other}, expected \"local\", \"aws\", \"gcp\" or \"infisical\""
            ));
        }
        None => {
            return invalid(
                "secrets.kind is required (\"local\", \"aws\", \"gcp\" or \"infisical\")"
                    .to_owned(),
            );
        }
    };
    if let Some(backend) = parse_cloud_backend("secrets", &kind, &mut fields)? {
        return Ok(Some(backend));
    }
    if kind != "local" {
        return invalid(format!(
            "secrets.kind is {kind:?}, expected \"local\", \"aws\", \"gcp\" or \"infisical\""
        ));
    }
    if let Some(key) = fields.keys().next() {
        return invalid(format!(
            "secrets.{key} is not a setting: the local secrets backend has only kind"
        ));
    }
    Ok(None)
}

/// Parses the fields of a `secrets` block whose `kind` (already removed) is `kind`. Returns
/// `Ok(None)` for a kind that is not a cloud backend, leaving `fields` untouched.
fn parse_cloud_backend(
    prefix: &str,
    kind: &str,
    fields: &mut Map<String, Value>,
) -> Result<Option<CloudSecretBackend>, DeploymentError> {
    if !matches!(kind, "aws" | "gcp" | "infisical") {
        return Ok(None);
    }
    refuse_secret_fields(prefix, fields)?;
    let identity = parse_oidc_provider(
        &format!("{prefix}.identity"),
        required_field(fields, prefix, "identity")?,
    )?;
    let backend = match kind {
        "aws" => {
            let region = token(fields, prefix, "region")?;
            if !region
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
            {
                return invalid(format!("{prefix}.region {region:?} is not an AWS region"));
            }
            let role_arn = token(fields, prefix, "role_arn")?;
            if !role_arn.starts_with("arn:") || !role_arn.contains(":role/") {
                return invalid(format!(
                    "{prefix}.role_arn {role_arn:?} is not an IAM role ARN"
                ));
            }
            CloudSecretBackend::Aws(AwsSecretsConfig {
                region,
                role_arn,
                prefix: name_prefix(fields, prefix, DEFAULT_AWS_PREFIX)?,
                audience: optional_token(fields, prefix, "audience")?
                    .unwrap_or_else(|| DEFAULT_AWS_AUDIENCE.to_owned()),
                identity,
                endpoint: optional_url(fields, prefix, "endpoint")?,
                sts_endpoint: optional_url(fields, prefix, "sts_endpoint")?,
            })
        }
        "gcp" => {
            let project = token(fields, prefix, "project")?;
            let google = parse_google_federation(prefix, fields)?;
            let name_prefix = name_prefix(fields, prefix, DEFAULT_GCP_PREFIX)?;
            CloudSecretBackend::Gcp(GcpSecretsConfig {
                project,
                audience: google.audience,
                workload_identity_provider: google.workload_identity_provider,
                service_account: google.service_account,
                prefix: name_prefix,
                identity,
            })
        }
        _ => {
            let url = parse_https_url(
                &format!("{prefix}.url"),
                required_field(fields, prefix, "url")?,
                false,
            )?;
            let path = optional_token(fields, prefix, "path")?.unwrap_or_else(|| "/".to_owned());
            if !path.starts_with('/') {
                return invalid(format!("{prefix}.path {path:?} must start with /"));
            }
            CloudSecretBackend::Infisical(InfisicalSecretsConfig {
                identity_id: token(fields, prefix, "identity_id")?,
                organization: optional_token(fields, prefix, "organization")?,
                project_id: token(fields, prefix, "project_id")?,
                environment: token(fields, prefix, "environment")?,
                path,
                prefix: name_prefix(fields, prefix, "")?,
                audience: optional_token(fields, prefix, "audience")?
                    .unwrap_or_else(|| url.trim_end_matches('/').to_owned()),
                url,
                identity,
            })
        }
    };
    if let Some(key) = fields.keys().next() {
        return invalid(format!(
            "{prefix}.{key} is not a setting of the {kind} secrets backend"
        ));
    }
    Ok(Some(backend))
}

/// Workload identity federation parameters shared by Secret Manager and Cloud KMS.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GoogleFederation {
    /// Full provider resource starting with //iam.googleapis.com/projects/.
    pub workload_identity_provider: String,
    /// Service account to impersonate if the federated principal has no direct access.
    pub service_account: Option<String>,
    /// Audience of the subject token.
    pub audience: String,
}

pub(crate) fn parse_google_federation(
    prefix: &str,
    fields: &mut Map<String, Value>,
) -> Result<GoogleFederation, DeploymentError> {
    let workload_identity_provider = token(fields, prefix, "workload_identity_provider")?;
    if !workload_identity_provider.starts_with("//iam.googleapis.com/projects/")
        || !workload_identity_provider.contains("/workloadIdentityPools/")
        || !workload_identity_provider.contains("/providers/")
    {
        return invalid(format!(
            "{prefix}.workload_identity_provider {workload_identity_provider:?} is not \
             //iam.googleapis.com/projects/<number>/locations/global/\
             workloadIdentityPools/<pool>/providers/<provider>"
        ));
    }
    let service_account = optional_token(fields, prefix, "service_account")?;
    if let Some(account) = &service_account
        && !account.contains('@')
    {
        return invalid(format!(
            "{prefix}.service_account {account:?} is not a service account email"
        ));
    }
    Ok(GoogleFederation {
        audience: optional_token(fields, prefix, "audience")?
            .unwrap_or_else(|| format!("https:{workload_identity_provider}")),
        workload_identity_provider,
        service_account,
    })
}

fn invalid<T>(message: String) -> Result<T, DeploymentError> {
    Err(DeploymentError::Invalid(message))
}

fn token(
    fields: &mut Map<String, Value>,
    prefix: &str,
    name: &str,
) -> Result<String, DeploymentError> {
    parse_non_empty_token(
        &format!("{prefix}.{name}"),
        required_field(fields, prefix, name)?,
    )
}

fn optional_token(
    fields: &mut Map<String, Value>,
    prefix: &str,
    name: &str,
) -> Result<Option<String>, DeploymentError> {
    fields
        .remove(name)
        .map(|value| parse_non_empty_token(&format!("{prefix}.{name}"), value))
        .transpose()
}

fn optional_url(
    fields: &mut Map<String, Value>,
    prefix: &str,
    name: &str,
) -> Result<Option<String>, DeploymentError> {
    fields
        .remove(name)
        .map(|value| parse_https_url(&format!("{prefix}.{name}"), value, false))
        .transpose()
}

/// A name prefix: letters, digits and `_ . / -`, possibly empty.
fn name_prefix(
    fields: &mut Map<String, Value>,
    prefix: &str,
    default: &str,
) -> Result<String, DeploymentError> {
    match fields.remove("prefix") {
        None => Ok(default.to_owned()),
        Some(Value::String(text))
            if text
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '/' | '-')) =>
        {
            Ok(text)
        }
        Some(other) => invalid(format!(
            "{prefix}.prefix is {other}, expected letters, digits, _ . / and -"
        )),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn parse(value: Value) -> Result<Option<CloudSecretBackend>, DeploymentError> {
        parse_secrets(value)
    }

    #[test]
    fn aws_defaults() {
        let parsed = parse(json!({
            "kind": "aws",
            "region": "eu-west-2",
            "role_arn": "arn:aws:iam::123456789012:role/tartan",
            "identity": {"kind": "fly"},
        }))
        .expect("parses")
        .expect("parses");
        assert_eq!(
            parsed,
            CloudSecretBackend::Aws(AwsSecretsConfig {
                region: "eu-west-2".to_owned(),
                role_arn: "arn:aws:iam::123456789012:role/tartan".to_owned(),
                prefix: "tartan/".to_owned(),
                audience: "sts.amazonaws.com".to_owned(),
                identity: OidcTokenProviderConfig::Fly {
                    socket: "/.fly/api".to_owned()
                },
                endpoint: None,
                sts_endpoint: None,
            })
        );
    }

    #[test]
    fn gcp_audience_defaults_to_the_provider() {
        let provider = "//iam.googleapis.com/projects/42/locations/global/workloadIdentityPools/p/providers/fly";
        let Some(CloudSecretBackend::Gcp(parsed)) = parse(json!({
            "kind": "gcp",
            "project": "proj",
            "workload_identity_provider": provider,
            "identity": {"kind": "file", "path": "/var/run/token"},
        }))
        .expect("parses") else {
            panic!("not gcp")
        };
        assert_eq!(parsed.audience, format!("https:{provider}"));
        assert_eq!(parsed.prefix, "tartan-");
        assert_eq!(parsed.service_account, None);
    }

    #[test]
    fn infisical_defaults() {
        let Some(CloudSecretBackend::Infisical(parsed)) = parse(json!({
            "kind": "infisical",
            "url": "https://eu.infisical.com/",
            "identity_id": "id-1",
            "project_id": "p-1",
            "environment": "prod",
            "identity": {"kind": "fly"},
        }))
        .expect("parses") else {
            panic!("not infisical")
        };
        assert_eq!(parsed.audience, "https://eu.infisical.com");
        assert_eq!(parsed.path, "/");
        assert_eq!(parsed.prefix, "");
    }

    #[test]
    fn refuses_mistakes() {
        for (value, needle) in [
            (
                json!({"kind": "aws", "region": "eu-west-2", "role_arn": "arn:aws:iam::1:user/x", "identity": {"kind": "fly"}}),
                "role_arn",
            ),
            (
                json!({"kind": "aws", "region": "eu-west-2", "role_arn": "arn:aws:iam::1:role/x", "identity": {"kind": "fly"}, "secret_access_key": "x"}),
                "literal secrets are forbidden",
            ),
            (
                json!({"kind": "aws", "region": "eu-west-2", "role_arn": "arn:aws:iam::1:role/x", "identity": {"kind": "fly"}, "colour": "x"}),
                "secrets.colour is not a setting",
            ),
            (
                json!({"kind": "aws", "region": "eu-west-2", "role_arn": "arn:aws:iam::1:role/x"}),
                "secrets.identity is required",
            ),
            (
                json!({"kind": "gcp", "project": "p", "workload_identity_provider": "projects/1", "identity": {"kind": "fly"}}),
                "workload_identity_provider",
            ),
            (
                json!({"kind": "infisical", "url": "http://infisical.example", "identity_id": "i", "project_id": "p", "environment": "e", "identity": {"kind": "fly"}}),
                "must use https",
            ),
        ] {
            let error = parse(value).expect_err("refused").to_string();
            assert!(error.contains(needle), "{error}");
        }
        assert_eq!(parse(json!({"kind": "local"})).expect("local"), None);
        for (value, needle) in [
            (json!({"kind": "vault"}), "expected \"local\""),
            (
                json!({"kind": "local", "path": "x"}),
                "secrets.path is not a setting",
            ),
            (json!({}), "secrets.kind is required"),
            (json!("aws"), "not a struct"),
        ] {
            let error = parse(value).expect_err("refused").to_string();
            assert!(error.contains(needle), "{error}");
        }
    }
}
