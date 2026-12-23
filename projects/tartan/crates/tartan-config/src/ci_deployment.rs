//! Deployment configuration for Tartan's native CI (`ci:` block in `package forge`).
//!
//! All validation is closed-schema: unknown keys are rejected, and literal secrets (tokens,
//! private keys, passwords) are never accepted in CUE — credentials come only from environment
//! variables, local workload identity sockets, or mounted projected files.

use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::deployment::DeploymentError;

/// Default maximum concurrent CI runner attempts forge-wide.
pub const DEFAULT_CI_MAX_CONCURRENT: u32 = 1;
/// Default per-attempt deadline in seconds (15 minutes).
pub const DEFAULT_CI_DEADLINE_SECS: u64 = 900;
/// Minimum allowed per-attempt deadline in seconds.
pub const MIN_CI_DEADLINE_SECS: u64 = 60;
/// Maximum allowed per-attempt deadline in seconds (1 hour).
pub const MAX_CI_DEADLINE_SECS: u64 = 3600;
/// Default OIDC federation audience for Namespace IAM.
pub const DEFAULT_NAMESPACE_OIDC_AUDIENCE: &str = "federation.namespaceapis.com";
/// Default Fly.io local API Unix domain socket path.
pub const DEFAULT_FLY_OIDC_SOCKET: &str = "/.fly/api";
/// Maximum allowed TTL for self-issued workload identity JWTs, in seconds.
pub const MAX_SELF_ISSUER_TTL_SECS: u64 = 300;

static ENV_VAR_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Z_][A-Z0-9_]*$").expect("valid regex"));
/// An image reference with an explicit tag, a `@sha256:` digest, or both.
static RUNNER_IMAGE_REF: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^[a-zA-Z0-9][a-zA-Z0-9._/-]*(:[0-9]+)?(/[a-zA-Z0-9._-]+)*(:[A-Za-z0-9_][A-Za-z0-9._-]{0,127})?(@sha256:[0-9a-f]{64})?$",
    )
    .expect("valid regex")
});

fn is_runner_image_ref(image: &str) -> bool {
    let last = image.rsplit('/').next().unwrap_or(image);
    RUNNER_IMAGE_REF.is_match(image) && (last.contains(':') || last.contains('@'))
}

/// Field names that suggest an operator tried to embed a literal secret in CUE.
const FORBIDDEN_SECRET_FIELDS: &[&str] = &[
    "token",
    "api_token",
    "static_token",
    "bearer",
    "bearer_token",
    "secret",
    "client_secret",
    "private_key",
    "key",
    "key_pem",
    "jwks",
    "password",
    "secret_access_key",
    "service_account_key",
    "authorization",
    "auth_header",
    "credentials",
];

/// Native CI deployment configuration (`ci` block of `package forge`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiDeploymentConfig {
    /// Forge-wide maximum concurrent CI attempts (>= 1, default 1).
    pub max_concurrent: u32,
    /// Default attempt deadline in seconds (`60..=3600`, default 900).
    pub default_deadline_secs: u64,
    /// Repositories allowed to run CI (exact `repo_id`, exact repo path, `<group>/*`, or `*`).
    pub allowed_repos: Vec<String>,
    /// Digest-pinned runner container image (`<ref>@sha256:<64 hex>`), required when enabled.
    pub runner_image: Option<String>,
    /// Pinned `cuenv` version or digest, required when enabled.
    pub cuenv_pin: Option<String>,
    /// Configured runner backend (`disabled` by default).
    pub backend: CiBackendConfig,
}

impl Default for CiDeploymentConfig {
    fn default() -> Self {
        Self {
            max_concurrent: DEFAULT_CI_MAX_CONCURRENT,
            default_deadline_secs: DEFAULT_CI_DEADLINE_SECS,
            allowed_repos: Vec::new(),
            runner_image: None,
            cuenv_pin: None,
            backend: CiBackendConfig::Disabled,
        }
    }
}

impl CiDeploymentConfig {
    /// Whether `allowed_repos` admits the repository `repo_id`.
    pub fn is_repo_allowed(&self, repo_id: &str) -> bool {
        self.allowed_repos
            .iter()
            .any(|entry| entry == "*" || entry == repo_id)
    }
}

/// Whether `text` has the form of a repository's id: a lowercase ULID.
fn is_repo_id(text: &str) -> bool {
    text.len() == 26
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b.is_ascii_lowercase() && !b"ilou".contains(&b)))
}

/// Which runner backend executes CI attempts.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CiBackendConfig {
    /// Runner execution is disabled; no external instances are created.
    #[default]
    Disabled,
    /// Namespace ephemeral compute runner backend.
    Namespace(Box<NamespaceBackendConfig>),
}

/// Namespace runner backend configuration (`ci.backend`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NamespaceBackendConfig {
    /// Namespace Compute regional API endpoint (`https://...`).
    pub region_endpoint: String,
    /// Namespace IAM federation endpoint (`https://...`).
    pub iam_endpoint: String,
    /// Namespace tenant identifier.
    pub tenant_id: String,
    /// Outbound egress allowlist applied to ephemeral runner instances.
    pub egress_allowlist: Vec<String>,
    /// How Tartan authenticates to Namespace IAM/Compute.
    pub auth: NamespaceAuthConfig,
    /// Where an attempt runs on its instance (`ci.backend.namespace.runner`).
    #[serde(default)]
    pub runner: RunnerPlacement,
}

/// Where a Namespace attempt runs on its instance (`ci.backend.namespace.runner`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunnerPlacement {
    /// In a container started from `ci.runner_image` (`"container"`, the default).
    #[default]
    Container,
    /// On the VM itself, with no container (`"vm"`): `ci.runner_image` only supplies the
    /// runner's files, which are copied onto the VM.
    Vm,
}

/// Authentication mechanism for the Namespace backend (`ci.backend.auth`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NamespaceAuthConfig {
    /// Workload identity federation via an OIDC JWT exchanged at Namespace IAM.
    Oidc {
        /// Expected `aud` claim (default `"federation.namespaceapis.com"`).
        audience: String,
        /// Pluggable source that mints or reads the workload OIDC JWT.
        provider: OidcTokenProviderConfig,
    },
    /// Development-only static token referenced strictly by environment variable name.
    StaticToken {
        /// Name of the environment variable holding the bearer token (never a literal secret).
        token_env: String,
    },
}

/// HTTP method for [`OidcTokenProviderConfig::Http`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum OidcHttpMethod {
    /// HTTP GET.
    #[default]
    Get,
    /// HTTP POST.
    Post,
}

/// Pluggable workload OIDC token source configuration (`ci.backend.auth.provider`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OidcTokenProviderConfig {
    /// Fly.io Machine local API over a Unix domain socket (default `"/.fly/api"`).
    Fly {
        /// Path to the Fly local API Unix socket.
        socket: String,
    },
    /// Projected token file on disk (e.g. Kubernetes projected service account token).
    File {
        /// Path to the file containing the JWT.
        path: String,
    },
    /// Generic HTTP(S) token/metadata endpoint.
    Http {
        /// Endpoint URL (`https://...`, or loopback `http://` for local testing).
        url: String,
        /// HTTP method (`GET` or `POST`).
        method: OidcHttpMethod,
        /// Optional query parameter name carrying the requested audience.
        audience_param: Option<String>,
        /// Optional JSON request body field name carrying the requested audience (for `POST`).
        audience_field: Option<String>,
        /// Optional JSON response field name holding the JWT string (plain text when omitted).
        response_field: Option<String>,
        /// Optional environment variable name holding an Authorization header/token for the endpoint.
        auth_env: Option<String>,
    },
    /// Self-hosted ES256 OIDC issuer minted directly by Tartan from a private key file.
    SelfIssuer {
        /// OIDC issuer URL (`https://...`, or loopback `http://` for local testing).
        issuer: String,
        /// JWT `sub` claim identifying this Tartan workload.
        subject: String,
        /// Environment variable name holding the path to the ES256 private JWK/JWKS file.
        key_file_env: String,
        /// Token lifetime in seconds (`1..=300`, default `300`).
        ttl_secs: u64,
    },
}

/// Parses and validates the optional `ci` block of `package forge`.
pub(crate) fn parse_ci(value: Value) -> Result<CiDeploymentConfig, DeploymentError> {
    let Value::Object(mut fields) = value else {
        return Err(DeploymentError::Invalid(format!(
            "ci is {value}, not a struct"
        )));
    };
    refuse_secret_fields("ci", &fields)?;

    let max_concurrent = match fields.remove("max_concurrent") {
        None => DEFAULT_CI_MAX_CONCURRENT,
        Some(value) => parse_u32("ci.max_concurrent", value, 1, u32::MAX)?,
    };

    let default_deadline_secs = match fields.remove("default_deadline_secs") {
        None => DEFAULT_CI_DEADLINE_SECS,
        Some(value) => parse_u64(
            "ci.default_deadline_secs",
            value,
            MIN_CI_DEADLINE_SECS,
            MAX_CI_DEADLINE_SECS,
        )?,
    };

    let allowed_repos = match fields.remove("allowed_repos") {
        None => Vec::new(),
        Some(value) => parse_string_list("ci.allowed_repos", value)?,
    };
    if let Some(entry) = allowed_repos
        .iter()
        .find(|entry| *entry != "*" && !is_repo_id(entry))
    {
        return Err(DeploymentError::Invalid(format!(
            "ci.allowed_repos {entry:?} is not a repository's id: an address changes when a \
             repository is renamed or moved, its id never does. The repository's Settings page \
             shows its id; \"*\" allows every repository"
        )));
    }

    let runner_image = match fields.remove("runner_image") {
        None => None,
        Some(value) => {
            let image = parse_non_empty_token("ci.runner_image", value)?;
            if !is_runner_image_ref(&image) {
                return Err(DeploymentError::Invalid(format!(
                    "ci.runner_image {image:?} must name a tag (`:<tag>`) or a digest (`@sha256:<64 lowercase hex chars>`)"
                )));
            }
            Some(image)
        }
    };

    let cuenv_pin = match fields.remove("cuenv_pin") {
        None => None,
        Some(value) => Some(parse_non_empty_token("ci.cuenv_pin", value)?),
    };

    let backend = match fields.remove("backend") {
        None => CiBackendConfig::Disabled,
        Some(value) => parse_backend(value)?,
    };

    if let Some(key) = fields.keys().next() {
        return Err(DeploymentError::Invalid(format!(
            "ci.{key} is not a setting: ci has max_concurrent, default_deadline_secs, \
             allowed_repos, runner_image, cuenv_pin and backend"
        )));
    }

    if !matches!(backend, CiBackendConfig::Disabled) {
        if runner_image.is_none() {
            return Err(DeploymentError::Invalid(
                "ci.runner_image is required when ci.backend is enabled".into(),
            ));
        }
        if cuenv_pin.is_none() {
            return Err(DeploymentError::Invalid(
                "ci.cuenv_pin is required when ci.backend is enabled".into(),
            ));
        }
    }

    Ok(CiDeploymentConfig {
        max_concurrent,
        default_deadline_secs,
        allowed_repos,
        runner_image,
        cuenv_pin,
        backend,
    })
}

fn parse_backend(value: Value) -> Result<CiBackendConfig, DeploymentError> {
    match value {
        Value::String(kind) if kind == "disabled" => Ok(CiBackendConfig::Disabled),
        Value::String(other) => Err(DeploymentError::Invalid(format!(
            "ci.backend is {other:?}: expected \"disabled\" or a namespace backend struct"
        ))),
        Value::Object(mut fields) => {
            refuse_secret_fields("ci.backend", &fields)?;
            if let Some(namespace) = fields.remove("namespace") {
                if let Some(extra) = fields.keys().next() {
                    return Err(DeploymentError::Invalid(format!(
                        "ci.backend.{extra} is not a setting alongside ci.backend.namespace"
                    )));
                }
                let Value::Object(ns_fields) = namespace else {
                    return Err(DeploymentError::Invalid(format!(
                        "ci.backend.namespace is {namespace}, not a struct"
                    )));
                };
                return Ok(CiBackendConfig::Namespace(Box::new(
                    parse_namespace_backend("ci.backend.namespace", ns_fields)?,
                )));
            }
            match fields.remove("kind") {
                Some(Value::String(kind)) if kind == "disabled" => {
                    if let Some(extra) = fields.keys().next() {
                        return Err(DeploymentError::Invalid(format!(
                            "ci.backend.{extra} is not valid when kind is \"disabled\""
                        )));
                    }
                    Ok(CiBackendConfig::Disabled)
                }
                Some(Value::String(kind)) if kind == "namespace" => Ok(CiBackendConfig::Namespace(
                    Box::new(parse_namespace_backend("ci.backend", fields)?),
                )),
                Some(other) => Err(DeploymentError::Invalid(format!(
                    "ci.backend.kind is {other}, expected \"disabled\" or \"namespace\""
                ))),
                None => Err(DeploymentError::Invalid(
                    "ci.backend must be \"disabled\", {kind: \"namespace\", ...}, or {namespace: {...}}"
                        .into(),
                )),
            }
        }
        other => Err(DeploymentError::Invalid(format!(
            "ci.backend is {other}, expected \"disabled\" or a struct"
        ))),
    }
}

fn parse_namespace_backend(
    prefix: &str,
    mut fields: Map<String, Value>,
) -> Result<NamespaceBackendConfig, DeploymentError> {
    refuse_secret_fields(prefix, &fields)?;

    let region_endpoint = parse_https_url(
        &format!("{prefix}.region_endpoint"),
        required_field(&mut fields, prefix, "region_endpoint")?,
        false,
    )?;
    let iam_endpoint = parse_https_url(
        &format!("{prefix}.iam_endpoint"),
        required_field(&mut fields, prefix, "iam_endpoint")?,
        false,
    )?;
    let tenant_id = parse_non_empty_token(
        &format!("{prefix}.tenant_id"),
        required_field(&mut fields, prefix, "tenant_id")?,
    )?;
    let egress_allowlist = match fields.remove("egress_allowlist") {
        None => Vec::new(),
        Some(value) => parse_egress_allowlist(&format!("{prefix}.egress_allowlist"), value)?,
    };
    let auth = parse_namespace_auth(
        &format!("{prefix}.auth"),
        required_field(&mut fields, prefix, "auth")?,
    )?;
    let runner = match fields.remove("runner") {
        None => RunnerPlacement::Container,
        Some(Value::String(placement)) if placement == "container" => RunnerPlacement::Container,
        Some(Value::String(placement)) if placement == "vm" => RunnerPlacement::Vm,
        Some(other) => {
            return Err(DeploymentError::Invalid(format!(
                "{prefix}.runner is {other}, expected \"container\" or \"vm\""
            )));
        }
    };

    if let Some(key) = fields.keys().next() {
        return Err(DeploymentError::Invalid(format!(
            "{prefix}.{key} is not a setting: namespace backend has region_endpoint, \
             iam_endpoint, tenant_id, egress_allowlist, auth and runner"
        )));
    }

    Ok(NamespaceBackendConfig {
        region_endpoint,
        iam_endpoint,
        tenant_id,
        egress_allowlist,
        auth,
        runner,
    })
}

fn parse_namespace_auth(
    prefix: &str,
    value: Value,
) -> Result<NamespaceAuthConfig, DeploymentError> {
    let Value::Object(mut fields) = value else {
        return Err(DeploymentError::Invalid(format!(
            "{prefix} is {value}, not a struct"
        )));
    };
    refuse_secret_fields(prefix, &fields)?;

    let kind = match fields.remove("kind") {
        Some(Value::String(kind)) => kind,
        Some(other) => {
            return Err(DeploymentError::Invalid(format!(
                "{prefix}.kind is {other}, expected \"oidc\" or \"static_token\""
            )));
        }
        None => {
            return Err(DeploymentError::Invalid(format!(
                "{prefix}.kind is required (\"oidc\" or \"static_token\")"
            )));
        }
    };

    match kind.as_str() {
        "oidc" => {
            let audience = match fields.remove("audience") {
                None => DEFAULT_NAMESPACE_OIDC_AUDIENCE.to_owned(),
                Some(value) => parse_non_empty_token(&format!("{prefix}.audience"), value)?,
            };
            let provider = parse_oidc_provider(
                &format!("{prefix}.provider"),
                required_field(&mut fields, prefix, "provider")?,
            )?;
            if let Some(key) = fields.keys().next() {
                return Err(DeploymentError::Invalid(format!(
                    "{prefix}.{key} is not a setting: oidc auth has kind, audience and provider"
                )));
            }
            Ok(NamespaceAuthConfig::Oidc { audience, provider })
        }
        "static_token" => {
            let token_env = parse_env_var_name(
                &format!("{prefix}.token_env"),
                required_field(&mut fields, prefix, "token_env")?,
            )?;
            if let Some(key) = fields.keys().next() {
                return Err(DeploymentError::Invalid(format!(
                    "{prefix}.{key} is not a setting: static_token auth has only kind and token_env \
                     (never put a literal token in CUE)"
                )));
            }
            Ok(NamespaceAuthConfig::StaticToken { token_env })
        }
        other => Err(DeploymentError::Invalid(format!(
            "{prefix}.kind is {other:?}, expected \"oidc\" or \"static_token\""
        ))),
    }
}

pub(crate) fn parse_oidc_provider(
    prefix: &str,
    value: Value,
) -> Result<OidcTokenProviderConfig, DeploymentError> {
    let Value::Object(mut fields) = value else {
        return Err(DeploymentError::Invalid(format!(
            "{prefix} is {value}, not a struct"
        )));
    };
    refuse_secret_fields(prefix, &fields)?;

    let kind = match fields.remove("kind") {
        Some(Value::String(kind)) => kind,
        Some(other) => {
            return Err(DeploymentError::Invalid(format!(
                "{prefix}.kind is {other}, expected \"fly\", \"file\", \"http\" or \"self_issuer\""
            )));
        }
        None => {
            return Err(DeploymentError::Invalid(format!(
                "{prefix}.kind is required (\"fly\", \"file\", \"http\" or \"self_issuer\")"
            )));
        }
    };

    match kind.as_str() {
        "fly" => {
            let socket = match fields.remove("socket") {
                None => DEFAULT_FLY_OIDC_SOCKET.to_owned(),
                Some(value) => parse_path(&format!("{prefix}.socket"), value, true)?,
            };
            if let Some(key) = fields.keys().next() {
                return Err(DeploymentError::Invalid(format!(
                    "{prefix}.{key} is not a setting: fly provider has kind and socket"
                )));
            }
            Ok(OidcTokenProviderConfig::Fly { socket })
        }
        "file" => {
            let path = parse_path(
                &format!("{prefix}.path"),
                required_field(&mut fields, prefix, "path")?,
                false,
            )?;
            if let Some(key) = fields.keys().next() {
                return Err(DeploymentError::Invalid(format!(
                    "{prefix}.{key} is not a setting: file provider has kind and path"
                )));
            }
            Ok(OidcTokenProviderConfig::File { path })
        }
        "http" => {
            let url = parse_https_url(
                &format!("{prefix}.url"),
                required_field(&mut fields, prefix, "url")?,
                true,
            )?;
            let method = match fields.remove("method") {
                None => OidcHttpMethod::Get,
                Some(Value::String(m)) if m == "GET" => OidcHttpMethod::Get,
                Some(Value::String(m)) if m == "POST" => OidcHttpMethod::Post,
                Some(other) => {
                    return Err(DeploymentError::Invalid(format!(
                        "{prefix}.method is {other}, expected \"GET\" or \"POST\""
                    )));
                }
            };
            let audience_param = match fields.remove("audience_param") {
                None => None,
                Some(value) => Some(parse_non_empty_token(
                    &format!("{prefix}.audience_param"),
                    value,
                )?),
            };
            let audience_field = match fields.remove("audience_field") {
                None => None,
                Some(value) => Some(parse_non_empty_token(
                    &format!("{prefix}.audience_field"),
                    value,
                )?),
            };
            if method == OidcHttpMethod::Get && audience_field.is_some() {
                return Err(DeploymentError::Invalid(format!(
                    "{prefix}.audience_field is only valid when method is \"POST\" \
                     (use audience_param for GET requests)"
                )));
            }
            let response_field = match fields.remove("response_field") {
                None => None,
                Some(value) => Some(parse_non_empty_token(
                    &format!("{prefix}.response_field"),
                    value,
                )?),
            };
            let auth_env = match fields.remove("auth_env") {
                None => None,
                Some(value) => Some(parse_env_var_name(&format!("{prefix}.auth_env"), value)?),
            };
            if let Some(key) = fields.keys().next() {
                return Err(DeploymentError::Invalid(format!(
                    "{prefix}.{key} is not a setting: http provider has kind, url, method, \
                     audience_param, audience_field, response_field and auth_env"
                )));
            }
            Ok(OidcTokenProviderConfig::Http {
                url,
                method,
                audience_param,
                audience_field,
                response_field,
                auth_env,
            })
        }
        "self_issuer" => {
            let issuer = parse_https_url(
                &format!("{prefix}.issuer"),
                required_field(&mut fields, prefix, "issuer")?,
                false,
            )?;
            let subject = parse_non_empty_token(
                &format!("{prefix}.subject"),
                required_field(&mut fields, prefix, "subject")?,
            )?;
            let key_file_env = parse_env_var_name(
                &format!("{prefix}.key_file_env"),
                required_field(&mut fields, prefix, "key_file_env")?,
            )?;
            let ttl_secs = match fields.remove("ttl_secs") {
                None => MAX_SELF_ISSUER_TTL_SECS,
                Some(value) => parse_u64(
                    &format!("{prefix}.ttl_secs"),
                    value,
                    1,
                    MAX_SELF_ISSUER_TTL_SECS,
                )?,
            };
            if let Some(key) = fields.keys().next() {
                return Err(DeploymentError::Invalid(format!(
                    "{prefix}.{key} is not a setting: self_issuer provider has kind, issuer, \
                     subject, key_file_env and ttl_secs"
                )));
            }
            Ok(OidcTokenProviderConfig::SelfIssuer {
                issuer,
                subject,
                key_file_env,
                ttl_secs,
            })
        }
        other => Err(DeploymentError::Invalid(format!(
            "{prefix}.kind is {other:?}, expected \"fly\", \"file\", \"http\" or \"self_issuer\""
        ))),
    }
}

pub(crate) fn refuse_secret_fields(
    prefix: &str,
    fields: &Map<String, Value>,
) -> Result<(), DeploymentError> {
    for key in fields.keys() {
        let lower = key.to_ascii_lowercase();
        if FORBIDDEN_SECRET_FIELDS.contains(&lower.as_str()) {
            return Err(DeploymentError::Invalid(format!(
                "{prefix}.{key}: literal secrets are forbidden in CUE configuration; \
                 pass an environment variable name (*_env) or mounted file path instead"
            )));
        }
    }
    Ok(())
}

pub(crate) fn required_field(
    fields: &mut Map<String, Value>,
    prefix: &str,
    name: &str,
) -> Result<Value, DeploymentError> {
    fields
        .remove(name)
        .ok_or_else(|| DeploymentError::Invalid(format!("{prefix}.{name} is required")))
}

fn parse_u32(path: &str, value: Value, min: u32, max: u32) -> Result<u32, DeploymentError> {
    let parsed = parse_u64(path, value, u64::from(min), u64::from(max))?;
    u32::try_from(parsed)
        .map_err(|_| DeploymentError::Invalid(format!("{path} is out of range ({min}..={max})")))
}

fn parse_u64(path: &str, value: Value, min: u64, max: u64) -> Result<u64, DeploymentError> {
    let Some(n) = value.as_u64() else {
        return Err(DeploymentError::Invalid(format!(
            "{path} is {value}, expected an integer in {min}..={max}"
        )));
    };
    if n < min || n > max {
        return Err(DeploymentError::Invalid(format!(
            "{path} is {n}, must be between {min} and {max}"
        )));
    }
    Ok(n)
}

pub(crate) fn parse_non_empty_token(path: &str, value: Value) -> Result<String, DeploymentError> {
    match value {
        Value::String(text)
            if !text.is_empty() && !text.chars().any(|c| c.is_whitespace() || c.is_control()) =>
        {
            Ok(text)
        }
        other => Err(DeploymentError::Invalid(format!(
            "{path} is {other}, expected a non-empty string without spaces or control characters"
        ))),
    }
}

fn parse_env_var_name(path: &str, value: Value) -> Result<String, DeploymentError> {
    match value {
        Value::String(name) if ENV_VAR_NAME.is_match(&name) => Ok(name),
        other => Err(DeploymentError::Invalid(format!(
            "{path} is {other}, expected an environment variable name matching ^[A-Z_][A-Z0-9_]*$ \
             (never put a literal secret in CUE)"
        ))),
    }
}

fn parse_path(path: &str, value: Value, require_absolute: bool) -> Result<String, DeploymentError> {
    let Value::String(text) = value else {
        return Err(DeploymentError::Invalid(format!(
            "{path} is {value}, expected a file path string"
        )));
    };
    if text.trim().is_empty() || text.chars().any(|c| c.is_control()) {
        return Err(DeploymentError::Invalid(format!(
            "{path} is {text:?}, expected a non-empty path without control characters"
        )));
    }
    if require_absolute && !text.starts_with('/') {
        return Err(DeploymentError::Invalid(format!(
            "{path} is {text:?}, expected an absolute path starting with '/'"
        )));
    }
    Ok(text)
}

fn parse_egress_allowlist(path: &str, value: Value) -> Result<Vec<String>, DeploymentError> {
    let entries = parse_string_list(path, value)?;
    for (index, entry) in entries.iter().enumerate() {
        if !valid_egress_target(entry) {
            return Err(DeploymentError::Invalid(format!(
                "{path}[{index}]: {entry:?} is not a valid egress host[:port] \
                 (expected hostname, *.domain, IPv4 or [IPv6] with optional port 1..=65535)"
            )));
        }
    }
    Ok(entries)
}

fn valid_egress_target(entry: &str) -> bool {
    if entry.is_empty()
        || entry.contains("://")
        || entry.contains(['/', '?', '#', '@', '\\'])
        || entry.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return false;
    }
    let (host, port) = if let Some(rest) = entry.strip_prefix('[') {
        let Some((ip, after)) = rest.split_once(']') else {
            return false;
        };
        if ip.parse::<std::net::Ipv6Addr>().is_err() {
            return false;
        }
        let port = match after {
            "" => None,
            p if p.starts_with(':') => Some(&p[1..]),
            _ => return false,
        };
        return port.is_none_or(valid_port_str);
    } else if let Some((host, port)) = entry.rsplit_once(':') {
        // Reject bare unbracketed IPv6 or extra colons.
        if host.contains(':') {
            return false;
        }
        (host, Some(port))
    } else {
        (entry, None)
    };
    if let Some(port) = port
        && !valid_port_str(port)
    {
        return false;
    }
    if host.parse::<std::net::Ipv4Addr>().is_ok() {
        return true;
    }
    let host = host.strip_prefix("*.").unwrap_or(host);
    valid_hostname(host)
}

fn valid_hostname(host: &str) -> bool {
    if host.is_empty() || host.len() > 253 {
        return false;
    }
    host.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && !label.starts_with('-')
            && !label.ends_with('-')
    })
}

pub(crate) fn valid_port_str(port: &str) -> bool {
    !port.is_empty()
        && !port.starts_with('0')
        && port.bytes().all(|b| b.is_ascii_digit())
        && port.parse::<u16>().is_ok_and(|p| p >= 1)
}

fn parse_string_list(path: &str, value: Value) -> Result<Vec<String>, DeploymentError> {
    let Value::Array(items) = value else {
        return Err(DeploymentError::Invalid(format!(
            "{path} is {value}, expected a list of strings"
        )));
    };
    let mut out = Vec::with_capacity(items.len());
    for (index, item) in items.into_iter().enumerate() {
        let entry = parse_non_empty_token(&format!("{path}[{index}]"), item)?;
        if out.contains(&entry) {
            return Err(DeploymentError::Invalid(format!(
                "{path}[{index}]: {entry:?} is listed twice"
            )));
        }
        out.push(entry);
    }
    Ok(out)
}

pub(crate) fn parse_https_url(
    path: &str,
    value: Value,
    allow_query: bool,
) -> Result<String, DeploymentError> {
    let Value::String(url) = value else {
        return Err(DeploymentError::Invalid(format!(
            "{path} is {value}, expected an https URL"
        )));
    };
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(DeploymentError::Invalid(format!(
            "{path} {url:?} contains spaces or control characters"
        )));
    }
    if url.contains('#') || (!allow_query && url.contains('?')) {
        return Err(DeploymentError::Invalid(format!(
            "{path} {url:?} must not contain a query or fragment"
        )));
    }
    let Some((scheme, rest)) = url.split_once("://") else {
        return Err(DeploymentError::Invalid(format!(
            "{path} {url:?} is not an https URL"
        )));
    };
    let authority = rest.split(['/', '?']).next().unwrap_or_default();
    if authority.is_empty() || authority.contains('@') {
        return Err(DeploymentError::Invalid(format!(
            "{path} {url:?} is not a valid https URL"
        )));
    }
    let host = match authority.rsplit_once(':') {
        Some((host, port)) if !host.is_empty() && !authority.ends_with(']') => {
            if !valid_port_str(port) {
                return Err(DeploymentError::Invalid(format!(
                    "{path} {url:?} has an invalid port (must be 1..=65535)"
                )));
            }
            host
        }
        _ => authority,
    };
    let loopback = matches!(host, "127.0.0.1" | "localhost" | "[::1]");
    if scheme != "https" && !(scheme == "http" && loopback) {
        return Err(DeploymentError::Invalid(format!(
            "{path} {url:?} must use https (plain http is accepted only for a loopback host)"
        )));
    }
    Ok(url)
}
