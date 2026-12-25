//! Pluggable OIDC workload identity token sources for CI runner backends.
//!
//! All implementations run purely in-process in Rust (never shelling out to `curl` or external
//! helpers). Secrets and minted tokens are redacted from `Debug` output so credentials never
//! appear in logs.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jose_jwk::{EcCurves, Jwk, Key};
use p256::ecdsa::signature::{Signer as _, Verifier as _};
use p256::ecdsa::{Signature, SigningKey};
use serde_json::{Value, json};
use tartan_config::deployment::{
    MAX_SELF_ISSUER_TTL_SECS, NamespaceAuthConfig, OidcHttpMethod, OidcTokenProviderConfig,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;

use crate::JobIdentity;
use crate::clock::Clock;

/// Maximum response body read from a local socket or HTTP token endpoint (64 KiB).
const MAX_TOKEN_RESPONSE_BYTES: usize = 64 * 1024;
/// Default timeout for token endpoint I/O.
const TOKEN_IO_TIMEOUT: Duration = Duration::from_secs(10);

/// A workload identity OIDC token returned by an [`OidcTokenSource`].
///
/// The raw JWT is redacted in [`fmt::Debug`].
#[derive(Clone, PartialEq, Eq)]
pub struct OidcToken {
    /// Compact JWS string (`header.payload.signature`).
    pub token: String,
    /// Expiration timestamp in milliseconds since Unix epoch, parsed from the JWT `exp` claim
    /// when present.
    pub expires_at_ms: Option<i64>,
}

impl fmt::Debug for OidcToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OidcToken")
            .field("token", &"[REDACTED]")
            .field("expires_at_ms", &self.expires_at_ms)
            .finish()
    }
}

/// Pluggable provider of short-lived OIDC workload identity JWTs.
#[async_trait]
pub trait OidcTokenSource: Send + Sync + fmt::Debug {
    /// Short provider kind identifier (`"fly"`, `"file"`, `"http"`, `"self_issuer"`).
    fn kind(&self) -> &'static str;

    /// Fetches or mints an OIDC JWT bound to `audience`.
    async fn fetch_token(&self, audience: &str) -> Result<OidcToken>;
}

/// Resolved workload authentication mechanism for a runner backend.
#[derive(Clone)]
pub enum WorkloadAuth {
    /// OIDC workload identity federation via a pluggable [`OidcTokenSource`].
    Oidc {
        /// Target audience claim (`aud`).
        audience: String,
        /// Pluggable token source.
        source: Arc<dyn OidcTokenSource>,
    },
    /// Development-only static bearer token loaded from an environment variable.
    StaticToken {
        /// Bearer token value (never stored in CUE; redacted in Debug).
        token: String,
    },
}

impl fmt::Debug for WorkloadAuth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Oidc { audience, source } => f
                .debug_struct("WorkloadAuth::Oidc")
                .field("audience", audience)
                .field("source", source)
                .finish(),
            Self::StaticToken { .. } => f
                .debug_struct("WorkloadAuth::StaticToken")
                .field("token", &"[REDACTED]")
                .finish(),
        }
    }
}

impl WorkloadAuth {
    /// Constructs a [`WorkloadAuth`] from deployment configuration, resolving any `*_env`
    /// variables through `env_lookup` (so callers and tests control environment resolution).
    pub fn from_config(
        config: &NamespaceAuthConfig,
        env_lookup: &dyn Fn(&str) -> Option<String>,
        clock: Arc<dyn Clock>,
    ) -> Result<Self> {
        match config {
            NamespaceAuthConfig::StaticToken { token_env } => {
                let token = env_lookup(token_env)
                    .map(|value| value.trim().to_owned())
                    .filter(|value| !value.is_empty())
                    .ok_or_else(|| {
                        anyhow!(
                            "CI static_token auth requires environment variable {token_env} to be set and non-empty"
                        )
                    })?;
                Ok(Self::StaticToken { token })
            }
            NamespaceAuthConfig::Oidc { audience, provider } => {
                let source = token_source_from_config(provider, env_lookup, clock)?;
                Ok(Self::Oidc {
                    audience: audience.clone(),
                    source,
                })
            }
        }
    }
}

/// Builds the workload OIDC token source `provider` configures, resolving any `*_env` variables
/// through `env_lookup`.
pub fn token_source_from_config(
    provider: &OidcTokenProviderConfig,
    env_lookup: &dyn Fn(&str) -> Option<String>,
    clock: Arc<dyn Clock>,
) -> Result<Arc<dyn OidcTokenSource>> {
    let source: Arc<dyn OidcTokenSource> = match provider {
        OidcTokenProviderConfig::Fly { socket } => {
            Arc::new(FlyOidcSource::new(PathBuf::from(socket)))
        }
        OidcTokenProviderConfig::File { path } => {
            Arc::new(FileOidcSource::new(PathBuf::from(path)))
        }
        OidcTokenProviderConfig::Http {
            url,
            method,
            audience_param,
            audience_field,
            response_field,
            auth_env,
        } => {
            let auth_header = match auth_env {
                Some(var) => {
                    let val = env_lookup(var)
                        .map(|v| v.trim().to_owned())
                        .filter(|v| !v.is_empty())
                        .ok_or_else(|| {
                            anyhow!(
                                "HTTP OIDC provider requires environment variable {var} to be set"
                            )
                        })?;
                    Some(val)
                }
                None => None,
            };
            Arc::new(HttpOidcSource::new(HttpOidcConfig {
                url: url.clone(),
                method: *method,
                audience_param: audience_param.clone(),
                audience_field: audience_field.clone(),
                response_field: response_field.clone(),
                auth_header,
            })?)
        }
        OidcTokenProviderConfig::SelfIssuer {
            issuer,
            subject,
            key_file_env,
            ttl_secs,
        } => {
            let key_path = env_lookup(key_file_env)
                    .map(|v| v.trim().to_owned())
                    .filter(|v| !v.is_empty())
                    .ok_or_else(|| {
                        anyhow!(
                            "self_issuer OIDC provider requires environment variable {key_file_env} pointing to an ES256 JWKS file"
                        )
                    })?;
            Arc::new(SelfIssuerOidcSource::from_jwks_file(
                issuer.clone(),
                subject.clone(),
                Path::new(&key_path),
                *ttl_secs,
                clock,
            )?)
        }
    };
    Ok(source)
}

/// Fly.io Machine local API OIDC source over a Unix domain socket (default `/.fly/api`).
///
/// Sends `POST /v1/tokens/oidc` over a [`tokio::net::UnixStream`] using HTTP/1.1.
///
/// [`tokio::net::UnixStream`]: https://docs.rs/tokio/1.54.1/tokio/net/struct.UnixStream.html
#[derive(Clone, Debug)]
pub struct FlyOidcSource {
    socket_path: PathBuf,
}

impl FlyOidcSource {
    /// Creates a Fly OIDC source talking to the Unix domain socket at `socket_path`.
    pub fn new(socket_path: PathBuf) -> Self {
        Self { socket_path }
    }

    /// The configured Unix socket path.
    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }
}

#[async_trait]
impl OidcTokenSource for FlyOidcSource {
    fn kind(&self) -> &'static str {
        "fly"
    }

    async fn fetch_token(&self, audience: &str) -> Result<OidcToken> {
        if audience.trim().is_empty() {
            bail!("OIDC audience must not be empty");
        }
        let body = serde_json::to_vec(&json!({ "aud": audience }))?;
        let request = format!(
            "POST /v1/tokens/oidc HTTP/1.1\r\n\
             Host: localhost\r\n\
             Content-Type: application/json\r\n\
             Accept: text/plain, application/json\r\n\
             Content-Length: {}\r\n\
             Connection: close\r\n\
             \r\n",
            body.len()
        );

        let raw_response = tokio::time::timeout(TOKEN_IO_TIMEOUT, async {
            let mut stream = UnixStream::connect(&self.socket_path)
                .await
                .with_context(|| {
                    format!("connect fly OIDC socket {}", self.socket_path.display())
                })?;
            stream.write_all(request.as_bytes()).await?;
            stream.write_all(&body).await?;
            stream.flush().await?;
            let mut buf = Vec::new();
            let mut limited = stream.take((MAX_TOKEN_RESPONSE_BYTES + 1) as u64);
            limited.read_to_end(&mut buf).await?;
            if buf.len() > MAX_TOKEN_RESPONSE_BYTES {
                bail!("fly OIDC response exceeded {MAX_TOKEN_RESPONSE_BYTES} bytes");
            }
            Ok::<Vec<u8>, anyhow::Error>(buf)
        })
        .await
        .map_err(|_| anyhow!("timed out talking to fly OIDC socket"))??;

        let (status, resp_body) = parse_http1_response(&raw_response)?;
        if !(200..300).contains(&status) {
            let snippet = String::from_utf8_lossy(&resp_body);
            bail!(
                "fly OIDC endpoint returned HTTP {status}: {}",
                snippet.trim()
            );
        }
        let token = extract_token_text(&resp_body, None)?;
        build_oidc_token(token)
    }
}

/// Projected-file OIDC token source (re-reads the file on each fetch to pick up rotations).
#[derive(Clone, Debug)]
pub struct FileOidcSource {
    path: PathBuf,
}

impl FileOidcSource {
    /// Creates a file-backed OIDC source reading `path` on each fetch.
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    /// The configured token file path.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

#[async_trait]
impl OidcTokenSource for FileOidcSource {
    fn kind(&self) -> &'static str {
        "file"
    }

    async fn fetch_token(&self, _audience: &str) -> Result<OidcToken> {
        let file = tokio::fs::File::open(&self.path)
            .await
            .with_context(|| format!("open OIDC token file {}", self.path.display()))?;
        let mut raw = Vec::new();
        let mut limited = file.take((MAX_TOKEN_RESPONSE_BYTES + 1) as u64);
        limited
            .read_to_end(&mut raw)
            .await
            .with_context(|| format!("read OIDC token file {}", self.path.display()))?;
        if raw.len() > MAX_TOKEN_RESPONSE_BYTES {
            bail!(
                "OIDC token file {} exceeded {MAX_TOKEN_RESPONSE_BYTES} bytes",
                self.path.display()
            );
        }
        let token = extract_token_text(&raw, None)?;
        build_oidc_token(token)
    }
}

/// Parameters for constructing an [`HttpOidcSource`].
#[derive(Clone)]
pub struct HttpOidcConfig {
    /// Token endpoint URL.
    pub url: String,
    /// HTTP method (`GET` or `POST`).
    pub method: OidcHttpMethod,
    /// Optional query parameter carrying the audience.
    pub audience_param: Option<String>,
    /// Optional JSON body field carrying the audience (for `POST`).
    pub audience_field: Option<String>,
    /// Optional JSON response field holding the token string (supports dot-separated paths).
    pub response_field: Option<String>,
    /// Optional Authorization value loaded from an env var (redacted in `Debug`).
    pub auth_header: Option<String>,
}

impl fmt::Debug for HttpOidcConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpOidcConfig")
            .field("url", &self.url)
            .field("method", &self.method)
            .field("audience_param", &self.audience_param)
            .field("audience_field", &self.audience_field)
            .field("response_field", &self.response_field)
            .field(
                "auth_header",
                &self.auth_header.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

/// Generic HTTP(S) workload OIDC token source.
#[derive(Clone)]
pub struct HttpOidcSource {
    client: reqwest::Client,
    config: HttpOidcConfig,
}

impl fmt::Debug for HttpOidcSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpOidcSource")
            .field("config", &self.config)
            .finish()
    }
}

impl HttpOidcSource {
    /// Creates an HTTP OIDC source with bounded timeouts and no redirect following.
    pub fn new(config: HttpOidcConfig) -> Result<Self> {
        let client = reqwest::Client::builder()
            .connect_timeout(TOKEN_IO_TIMEOUT)
            .timeout(TOKEN_IO_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .context("build HTTP OIDC client")?;
        Ok(Self { client, config })
    }
}

#[async_trait]
impl OidcTokenSource for HttpOidcSource {
    fn kind(&self) -> &'static str {
        "http"
    }

    async fn fetch_token(&self, audience: &str) -> Result<OidcToken> {
        if audience.trim().is_empty() {
            bail!("OIDC audience must not be empty");
        }
        let mut url = reqwest::Url::parse(&self.config.url)
            .with_context(|| format!("invalid HTTP OIDC url {:?}", self.config.url))?;
        if let Some(param) = &self.config.audience_param {
            url.query_pairs_mut().append_pair(param, audience);
        }

        let mut req = match self.config.method {
            OidcHttpMethod::Get => self.client.get(url),
            OidcHttpMethod::Post => {
                let mut builder = self.client.post(url);
                if let Some(field) = &self.config.audience_field {
                    let mut map = serde_json::Map::new();
                    map.insert(field.clone(), Value::String(audience.to_owned()));
                    builder = builder.json(&Value::Object(map));
                }
                builder
            }
        };

        if let Some(auth) = &self.config.auth_header {
            let header_val = if auth.contains(' ') {
                auth.clone()
            } else {
                format!("Bearer {auth}")
            };
            req = req.header(reqwest::header::AUTHORIZATION, header_val);
        }

        let method = match self.config.method {
            OidcHttpMethod::Get => reqwest::Method::GET,
            OidcHttpMethod::Post => reqwest::Method::POST,
        };
        let mut response = tartan_telemetry::HttpCall::new("workload-identity", &method)
            .send(req.send(), |response| response.status().as_u16())
            .await
            .context("send HTTP OIDC token request")?;
        let status = response.status();
        if let Some(len) = response.content_length()
            && len > MAX_TOKEN_RESPONSE_BYTES as u64
        {
            bail!("HTTP OIDC response exceeded {MAX_TOKEN_RESPONSE_BYTES} bytes");
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .context("read HTTP OIDC token response")?
        {
            if bytes.len().saturating_add(chunk.len()) > MAX_TOKEN_RESPONSE_BYTES {
                bail!("HTTP OIDC response exceeded {MAX_TOKEN_RESPONSE_BYTES} bytes");
            }
            bytes.extend_from_slice(&chunk);
        }
        if !status.is_success() {
            bail!(
                "HTTP OIDC endpoint returned HTTP {}: {}",
                status.as_u16(),
                String::from_utf8_lossy(&bytes).trim()
            );
        }

        let token = extract_token_text(&bytes, self.config.response_field.as_deref())?;
        build_oidc_token(token)
    }
}

/// How long a CI job's identity token lasts: enough to sign in with once.
pub const JOB_TOKEN_TTL_SECS: u64 = 300;

/// Self-issued ES256 OIDC workload identity token source, plus JWKS / OIDC discovery helpers.
pub struct SelfIssuerOidcSource {
    issuer: String,
    subject: String,
    ttl_secs: u64,
    kid: String,
    signing_key: SigningKey,
    public_jwk: Value,
    clock: Arc<dyn Clock>,
}

impl fmt::Debug for SelfIssuerOidcSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SelfIssuerOidcSource")
            .field("issuer", &self.issuer)
            .field("subject", &self.subject)
            .field("ttl_secs", &self.ttl_secs)
            .field("kid", &self.kid)
            .field("signing_key", &"[REDACTED]")
            .finish()
    }
}

impl SelfIssuerOidcSource {
    /// Loads the first ES256 P-256 private key from a JWKS (or single JWK) file on disk.
    ///
    /// On Unix systems, refuses files readable by group or others (`mode & 0o077 != 0`).
    pub fn from_jwks_file(
        issuer: String,
        subject: String,
        path: &Path,
        ttl_secs: u64,
        clock: Arc<dyn Clock>,
    ) -> Result<Self> {
        // Open the file once and check permissions on the opened descriptor to eliminate TOCTOU.
        let file = std::fs::File::open(path)
            .with_context(|| format!("open self_issuer key file {}", path.display()))?;
        let metadata = file
            .metadata()
            .with_context(|| format!("stat self_issuer key file {}", path.display()))?;
        if !metadata.is_file() {
            bail!(
                "self_issuer key path {} is not a regular file",
                path.display()
            );
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = metadata.permissions().mode() & 0o777;
            if mode & 0o077 != 0 {
                bail!(
                    "self_issuer key file {} is readable by group or others (mode {mode:o}); \
                     run chmod 600 on it",
                    path.display()
                );
            }
        }
        let mut raw = Vec::new();
        use std::io::Read as _;
        file.take((MAX_TOKEN_RESPONSE_BYTES + 1) as u64)
            .read_to_end(&mut raw)
            .with_context(|| format!("read self_issuer key file {}", path.display()))?;
        if raw.len() > MAX_TOKEN_RESPONSE_BYTES {
            bail!(
                "self_issuer key file {} exceeded {MAX_TOKEN_RESPONSE_BYTES} bytes",
                path.display()
            );
        }
        let text = String::from_utf8(raw)
            .with_context(|| format!("self_issuer key file {} is not UTF-8", path.display()))?;
        Self::from_jwks_str(issuer, subject, &text, ttl_secs, clock)
    }

    /// Parses an ES256 P-256 private JWK or JWKS (`{"keys": [...]}`) from JSON text.
    pub fn from_jwks_str(
        issuer: String,
        subject: String,
        jwks_json: &str,
        ttl_secs: u64,
        clock: Arc<dyn Clock>,
    ) -> Result<Self> {
        if ttl_secs == 0 || ttl_secs > MAX_SELF_ISSUER_TTL_SECS {
            bail!("self_issuer ttl_secs ({ttl_secs}) must be in 1..={MAX_SELF_ISSUER_TTL_SECS}");
        }
        if issuer.trim().is_empty() || subject.trim().is_empty() {
            bail!("self_issuer issuer and subject must be non-empty");
        }

        let parsed: Value = serde_json::from_str(jwks_json).context("parse self_issuer JWKS")?;
        let key_val = if let Some(keys) = parsed.get("keys").and_then(Value::as_array) {
            keys.first()
                .cloned()
                .ok_or_else(|| anyhow!("self_issuer JWKS holds no keys"))?
        } else {
            parsed
        };
        let jwk: Jwk = serde_json::from_value(key_val).context("parse ES256 JWK")?;
        let kid = jwk
            .prm
            .kid
            .clone()
            .filter(|k| !k.is_empty())
            .ok_or_else(|| anyhow!("self_issuer ES256 JWK must have a non-empty kid"))?;
        let Key::Ec(ec) = &jwk.key else {
            bail!("self_issuer key {kid:?} is not an EC key (ES256 requires P-256)");
        };
        if ec.crv != EcCurves::P256 {
            bail!("self_issuer key {kid:?} is not on curve P-256");
        }
        let Some(d) = &ec.d else {
            bail!("self_issuer key {kid:?} has no private key component (d)");
        };
        let secret = p256::SecretKey::from_slice(d.as_ref())
            .map_err(|_| anyhow!("self_issuer key {kid:?} has an invalid P-256 private key"))?;
        let point = p256::EncodedPoint::from(secret.public_key());
        let (x_bytes, y_bytes) = (
            point
                .x()
                .ok_or_else(|| anyhow!("missing P-256 x coordinate"))?,
            point
                .y()
                .ok_or_else(|| anyhow!("missing P-256 y coordinate"))?,
        );
        let (jx, jy): (&[u8], &[u8]) = (ec.x.as_ref(), ec.y.as_ref());
        if x_bytes.as_slice() != jx || y_bytes.as_slice() != jy {
            bail!("self_issuer key {kid:?} public coordinates (x, y) do not match private key");
        }

        let signing_key = SigningKey::from(&secret);
        let public_jwk = json!({
            "kty": "EC",
            "crv": "P-256",
            "alg": "ES256",
            "use": "sig",
            "kid": kid,
            "x": URL_SAFE_NO_PAD.encode(x_bytes),
            "y": URL_SAFE_NO_PAD.encode(y_bytes),
        });

        Ok(Self {
            issuer: issuer.trim_end_matches('/').to_owned(),
            subject,
            ttl_secs,
            kid,
            signing_key,
            public_jwk,
            clock,
        })
    }

    /// Public JWKS document (`{"keys": [...]}`) suitable for serving at `/.well-known/jwks.json`.
    /// Never includes the private key component `d`.
    pub fn public_jwks(&self) -> Value {
        json!({ "keys": [self.public_jwk] })
    }

    /// OpenID Connect discovery metadata document (`/.well-known/openid-configuration`).
    pub fn openid_configuration(&self, jwks_path: &str) -> Value {
        let jwks_path = jwks_path.trim_start_matches('/');
        json!({
            "issuer": self.issuer,
            "jwks_uri": format!("{}/{jwks_path}", self.issuer),
            "response_types_supported": ["id_token"],
            "subject_types_supported": ["public"],
            "id_token_signing_alg_values_supported": ["ES256"],
        })
    }

    /// Signs a token for a CI job. Its subject starts with `repo:`, so it is never the subject the
    /// forge signs in with itself. The ref comes before the names a branch may choose, and a ref
    /// holds no `:`, so those names can't pass for another ref.
    pub fn job_token(&self, job: &JobIdentity, audience: &str) -> Result<OidcToken> {
        let subject = format!(
            "repo:{}:ref:{}:project:{}:pipeline:{}",
            job.repository, job.ref_name, job.project, job.pipeline
        );
        self.sign(
            &subject,
            audience,
            JOB_TOKEN_TTL_SECS,
            serde_json::to_value(job)?,
        )
    }

    /// The job that `token` names, when [`Self::job_token`] made it for `audience` and it hasn't
    /// expired.
    pub fn job_of(&self, token: &str, audience: &str) -> Option<JobIdentity> {
        let (signed, signature) = token.rsplit_once('.')?;
        let (_, claims) = signed.split_once('.')?;
        let signature = URL_SAFE_NO_PAD.decode(signature).ok()?;
        self.signing_key
            .verifying_key()
            .verify(signed.as_bytes(), &Signature::from_slice(&signature).ok()?)
            .ok()?;
        let claims: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(claims).ok()?).ok()?;
        let meant = claims["iss"] == self.issuer.as_str()
            && claims["aud"] == audience
            && claims["exp"].as_i64()? > self.clock.now_ms() / 1000;
        // The tokens the forge signs in with itself name no job.
        meant.then(|| serde_json::from_value(claims).ok()).flatten()
    }

    /// Signs a token for `subject` with `claims` beside the registered ones, which win.
    fn sign(
        &self,
        subject: &str,
        audience: &str,
        ttl_secs: u64,
        mut claims: Value,
    ) -> Result<OidcToken> {
        if audience.trim().is_empty() {
            bail!("OIDC audience must not be empty");
        }
        let iat = self.clock.now_ms() / 1000;
        let exp = iat + i64::try_from(ttl_secs)?;
        for (name, value) in [
            ("iss", json!(self.issuer)),
            ("sub", json!(subject)),
            ("aud", json!(audience)),
            ("iat", json!(iat)),
            ("nbf", json!(iat)),
            ("exp", json!(exp)),
            ("jti", json!(ulid::Ulid::new().to_string().to_lowercase())),
        ] {
            claims[name] = value;
        }
        let header = json!({
            "alg": "ES256",
            "typ": "JWT",
            "kid": self.kid,
        });

        let header_b64 = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&header)?);
        let claims_b64 = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims)?);
        let signing_input = format!("{header_b64}.{claims_b64}");
        let signature: Signature = self.signing_key.sign(signing_input.as_bytes());
        let sig_b64 = URL_SAFE_NO_PAD.encode(signature.to_bytes());

        Ok(OidcToken {
            token: format!("{signing_input}.{sig_b64}"),
            expires_at_ms: Some(exp.saturating_mul(1000)),
        })
    }
}

#[async_trait]
impl OidcTokenSource for SelfIssuerOidcSource {
    fn kind(&self) -> &'static str {
        "self_issuer"
    }

    async fn fetch_token(&self, audience: &str) -> Result<OidcToken> {
        self.sign(&self.subject, audience, self.ttl_secs, json!({}))
    }
}

/// Parses an HTTP/1.1 response from a Unix socket, supporting both `Content-Length`,
/// `Transfer-Encoding: chunked`, and connection-close framing.
fn parse_http1_response(raw: &[u8]) -> Result<(u16, Vec<u8>)> {
    let header_end = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| anyhow!("malformed HTTP/1.1 response: missing header terminator"))?;
    let header_text =
        std::str::from_utf8(&raw[..header_end]).context("non-UTF-8 HTTP/1.1 response headers")?;
    let mut lines = header_text.split("\r\n");
    let status_line = lines
        .next()
        .ok_or_else(|| anyhow!("malformed HTTP/1.1 response: empty status line"))?;
    let status_code: u16 = status_line
        .split_whitespace()
        .nth(1)
        .ok_or_else(|| anyhow!("malformed HTTP/1.1 status line: {status_line:?}"))?
        .parse()
        .context("parse HTTP status code")?;

    let mut is_chunked = false;
    let mut content_length: Option<usize> = None;
    for line in lines {
        if let Some((name, val)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("transfer-encoding")
                && val.to_ascii_lowercase().contains("chunked")
            {
                is_chunked = true;
            } else if name.eq_ignore_ascii_case("content-length") {
                content_length = Some(val.trim().parse().context("parse Content-Length")?);
            }
        }
    }

    let body_raw = &raw[header_end + 4..];
    let body = if is_chunked {
        decode_chunked_body(body_raw)?
    } else if let Some(len) = content_length {
        if body_raw.len() < len {
            bail!(
                "truncated HTTP/1.1 body: expected {len} bytes, got {}",
                body_raw.len()
            );
        }
        body_raw[..len].to_vec()
    } else {
        body_raw.to_vec()
    };

    Ok((status_code, body))
}

fn decode_chunked_body(mut data: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let crlf = data
            .windows(2)
            .position(|w| w == b"\r\n")
            .ok_or_else(|| anyhow!("malformed chunked response: missing chunk size CRLF"))?;
        let size_line = std::str::from_utf8(&data[..crlf])
            .context("invalid UTF-8 in chunk size")?
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        let size = usize::from_str_radix(size_line, 16)
            .with_context(|| format!("invalid hex chunk size {size_line:?}"))?;
        data = &data[crlf + 2..];
        if size == 0 {
            break;
        }
        let needed = size
            .checked_add(2)
            .ok_or_else(|| anyhow!("chunked response chunk size overflow"))?;
        if data.len() < needed {
            bail!("truncated chunked response body");
        }
        if out
            .len()
            .checked_add(size)
            .is_none_or(|total| total > MAX_TOKEN_RESPONSE_BYTES)
        {
            bail!("chunked response exceeded {MAX_TOKEN_RESPONSE_BYTES} bytes");
        }
        out.extend_from_slice(&data[..size]);
        if &data[size..needed] != b"\r\n" {
            bail!("malformed chunked response: missing chunk data CRLF");
        }
        data = &data[needed..];
    }
    Ok(out)
}

fn extract_token_text(body: &[u8], response_field: Option<&str>) -> Result<String> {
    let text = std::str::from_utf8(body)
        .context("OIDC token response is not valid UTF-8")?
        .trim();
    if text.is_empty() {
        bail!("OIDC token response was empty");
    }
    if let Some(field_path) = response_field {
        let json: Value = serde_json::from_str(text)
            .context("parse JSON OIDC token response for response_field")?;
        let mut cursor = &json;
        for segment in field_path.split('.') {
            cursor = cursor
                .get(segment)
                .ok_or_else(|| anyhow!("OIDC token JSON response missing field {field_path:?}"))?;
        }
        let token = cursor
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                anyhow!("OIDC token JSON field {field_path:?} is not a non-empty string")
            })?;
        return Ok(token.to_owned());
    }

    // If no response_field was specified, accept raw JWT text or JSON string / {"token"|"jwt": ...}.
    if (text.starts_with('{') || text.starts_with('"'))
        && let Ok(val) = serde_json::from_str::<Value>(text)
    {
        if let Some(s) = val.as_str() {
            let s = s.trim();
            if !s.is_empty() {
                return Ok(s.to_owned());
            }
        } else if let Some(obj) = val.as_object() {
            for key in ["token", "jwt", "id_token", "access_token"] {
                if let Some(s) = obj.get(key).and_then(Value::as_str).map(str::trim)
                    && !s.is_empty()
                {
                    return Ok(s.to_owned());
                }
            }
        }
    }

    Ok(text.to_owned())
}

fn build_oidc_token(token: String) -> Result<OidcToken> {
    let trimmed = token.trim().to_owned();
    if trimmed.is_empty() {
        bail!("OIDC token is empty");
    }
    let expires_at_ms = parse_jwt_exp_ms(&trimmed);
    Ok(OidcToken {
        token: trimmed,
        expires_at_ms,
    })
}

/// Best-effort extraction of `exp` (seconds -> milliseconds) from a JWT payload.
fn parse_jwt_exp_ms(token: &str) -> Option<i64> {
    let mut parts = token.split('.');
    let _header = parts.next()?;
    let payload_b64 = parts.next()?;
    let _sig = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    let payload_bytes = URL_SAFE_NO_PAD.decode(payload_b64).ok()?;
    let payload: Value = serde_json::from_slice(&payload_bytes).ok()?;
    payload
        .get("exp")
        .and_then(Value::as_i64)
        .map(|secs| secs.saturating_mul(1000))
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::VerifyingKey;
    use tokio::net::{TcpListener, UnixListener};

    #[derive(Debug)]
    struct FixedClock(i64);

    impl Clock for FixedClock {
        fn now_ms(&self) -> i64 {
            self.0
        }
    }

    fn make_jwt_with_exp(exp_secs: i64) -> String {
        let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"ES256","typ":"JWT"}"#);
        let payload = URL_SAFE_NO_PAD.encode(format!(
            r#"{{"iss":"https://test","sub":"s","exp":{exp_secs}}}"#
        ));
        format!("{header}.{payload}.sig")
    }

    fn generate_test_jwks(kid: &str) -> (String, SigningKey) {
        let mut raw = [0_u8; 32];
        // Deterministic valid non-zero P-256 scalar for reproducible tests.
        raw[31] = 7;
        raw[0] = 1;
        let secret = p256::SecretKey::from_slice(&raw).expect("valid P-256 scalar");
        let point = p256::EncodedPoint::from(secret.public_key());
        let x = URL_SAFE_NO_PAD.encode(point.x().expect("x"));
        let y = URL_SAFE_NO_PAD.encode(point.y().expect("y"));
        let d = URL_SAFE_NO_PAD.encode(secret.to_bytes());
        let jwks = json!({
            "keys": [{
                "kty": "EC",
                "crv": "P-256",
                "alg": "ES256",
                "kid": kid,
                "x": x,
                "y": y,
                "d": d,
            }]
        })
        .to_string();
        (jwks, SigningKey::from(&secret))
    }

    #[tokio::test]
    async fn fly_oidc_source_posts_over_unix_socket() {
        let dir = tempfile::tempdir().expect("tempdir");
        let sock_path = dir.path().join("fly-api.sock");
        let listener = UnixListener::bind(&sock_path).expect("bind uds");
        let expected_jwt = make_jwt_with_exp(1_900_000_000);
        let jwt_clone = expected_jwt.clone();

        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.expect("accept");
            let mut req_buf = vec![0_u8; 4096];
            let n = stream.read(&mut req_buf).await.expect("read");
            let req_text = String::from_utf8_lossy(&req_buf[..n]).to_string();
            assert!(req_text.starts_with("POST /v1/tokens/oidc HTTP/1.1\r\n"));
            assert!(req_text.contains(r#"{"aud":"federation.namespaceapis.com"}"#));

            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                jwt_clone.len(),
                jwt_clone
            );
            stream.write_all(response.as_bytes()).await.expect("write");
        });

        let source = FlyOidcSource::new(sock_path);
        assert_eq!(source.kind(), "fly");
        let tok = source
            .fetch_token("federation.namespaceapis.com")
            .await
            .expect("fetch fly token");
        assert_eq!(tok.token, expected_jwt);
        assert_eq!(tok.expires_at_ms, Some(1_900_000_000_000));
        assert!(!format!("{tok:?}").contains(&expected_jwt));
        server.await.expect("server done");
    }

    #[tokio::test]
    async fn file_oidc_source_reads_and_picks_up_rotations() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("token");
        let first = make_jwt_with_exp(1_800_000_100);
        let second = make_jwt_with_exp(1_800_000_500);

        std::fs::write(&path, format!("{first}\n")).expect("write first");
        let source = FileOidcSource::new(path.clone());
        assert_eq!(source.kind(), "file");
        let tok1 = source.fetch_token("any").await.expect("first fetch");
        assert_eq!(tok1.token, first);
        assert_eq!(tok1.expires_at_ms, Some(1_800_000_100_000));

        // Rotate token on disk.
        std::fs::write(&path, format!("{second}\n")).expect("write second");
        let tok2 = source.fetch_token("any").await.expect("second fetch");
        assert_eq!(tok2.token, second);
        assert_eq!(tok2.expires_at_ms, Some(1_800_000_500_000));
    }

    #[tokio::test]
    async fn http_oidc_source_supports_post_auth_and_response_field() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let expected_jwt = make_jwt_with_exp(1_950_000_000);
        let body_json = json!({ "data": { "jwt": expected_jwt } }).to_string();

        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let mut buf = vec![0_u8; 4096];
            let n = socket.read(&mut buf).await.expect("read");
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            assert!(req.starts_with("POST /token?aud=federation.namespaceapis.com HTTP/1.1"));
            assert!(
                req.to_ascii_lowercase()
                    .contains("authorization: bearer meta-secret-123"),
                "missing auth header: {req}"
            );
            assert!(req.contains(r#"{"audience":"federation.namespaceapis.com"}"#));

            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body_json.len(),
                body_json
            );
            socket.write_all(resp.as_bytes()).await.expect("write");
        });

        let source = HttpOidcSource::new(HttpOidcConfig {
            url: format!("http://{addr}/token"),
            method: OidcHttpMethod::Post,
            audience_param: Some("aud".into()),
            audience_field: Some("audience".into()),
            response_field: Some("data.jwt".into()),
            auth_header: Some("meta-secret-123".into()),
        })
        .expect("build http source");
        assert_eq!(source.kind(), "http");
        assert!(!format!("{source:?}").contains("meta-secret-123"));

        let tok = source
            .fetch_token("federation.namespaceapis.com")
            .await
            .expect("fetch http token");
        assert_eq!(tok.token, expected_jwt);
        assert_eq!(tok.expires_at_ms, Some(1_950_000_000_000));
        server.await.expect("server done");
    }

    #[tokio::test]
    async fn self_issuer_mints_verifiable_es256_jwt_and_public_jwks() {
        let (jwks_str, signing_key) = generate_test_jwks("ci-key-1");
        let clock = Arc::new(FixedClock(1_700_000_000_000));
        let source = SelfIssuerOidcSource::from_jwks_str(
            "https://code.rawkode.academy/".into(),
            "tartan:ci:prod".into(),
            &jwks_str,
            240,
            clock,
        )
        .expect("build self issuer");
        assert_eq!(source.kind(), "self_issuer");

        let token = source
            .fetch_token("federation.namespaceapis.com")
            .await
            .expect("mint jwt");
        assert_eq!(token.expires_at_ms, Some(1_700_000_240_000));

        // Verify JWT structure, claims, and ES256 signature.
        let parts: Vec<&str> = token.token.split('.').collect();
        assert_eq!(parts.len(), 3);
        let header: Value =
            serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[0]).expect("b64")).expect("json");
        let claims: Value =
            serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[1]).expect("b64")).expect("json");
        assert_eq!(header["alg"], "ES256");
        assert_eq!(header["kid"], "ci-key-1");
        assert_eq!(claims["iss"], "https://code.rawkode.academy");
        assert_eq!(claims["sub"], "tartan:ci:prod");
        assert_eq!(claims["aud"], "federation.namespaceapis.com");
        assert_eq!(claims["iat"], 1_700_000_000);
        assert_eq!(claims["exp"], 1_700_000_240);

        let sig_bytes = URL_SAFE_NO_PAD.decode(parts[2]).expect("sig b64");
        let sig = Signature::from_slice(&sig_bytes).expect("64-byte P1363 signature");
        let verifying_key = VerifyingKey::from(&signing_key);
        verifying_key
            .verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &sig)
            .expect("ES256 signature verifies");

        // Verify public JWKS omits private key material `d`.
        let pub_jwks = source.public_jwks();
        assert_eq!(pub_jwks["keys"][0]["kid"], "ci-key-1");
        assert!(pub_jwks["keys"][0].get("d").is_none());

        let discovery = source.openid_configuration("/-/ci/.well-known/jwks.json");
        assert_eq!(discovery["issuer"], "https://code.rawkode.academy");
        assert_eq!(
            discovery["jwks_uri"],
            "https://code.rawkode.academy/-/ci/.well-known/jwks.json"
        );
    }

    #[test]
    fn job_tokens_name_the_job_and_never_the_forge() {
        let (jwks, _) = generate_test_jwks("ci-key-1");
        let source = SelfIssuerOidcSource::from_jwks_str(
            "https://code.rawkode.academy".into(),
            "tartan-ci".into(),
            &jwks,
            240,
            Arc::new(FixedClock(1_700_000_000_000)),
        )
        .expect("build self issuer");
        let job = JobIdentity {
            repository: "acme/api".into(),
            repository_id: "repo_1".into(),
            project: "web".into(),
            project_root: "projects/web".into(),
            pipeline: "x:ref:refs/heads/main".into(),
            ref_name: "refs/heads/topic".into(),
            sha: "a".repeat(40),
            environment: Some("production".into()),
            event: "push".into(),
            run_id: "run_1".into(),
            attempt_id: "att_1".into(),
        };
        let token = source
            .job_token(&job, "https://infisical.example")
            .expect("sign");
        assert_eq!(token.expires_at_ms, Some(1_700_000_300_000));
        let claims: Value = serde_json::from_slice(
            &URL_SAFE_NO_PAD
                .decode(token.token.split('.').nth(1).expect("claims"))
                .expect("b64"),
        )
        .expect("json");
        assert!(
            claims["sub"]
                .as_str()
                .expect("sub")
                .starts_with("repo:acme/api:ref:refs/heads/topic:project:web:")
        );
        assert_eq!(claims["aud"], "https://infisical.example");
        assert_eq!(claims["exp"], 1_700_000_300);
        assert_eq!(claims["ref"], "refs/heads/topic");
        assert_eq!(claims["repository_id"], "repo_1");
        assert_eq!(claims["project_root"], "projects/web");
        assert_eq!(claims["environment"], "production");
        assert_eq!(claims["event"], "push");
        assert!(source.job_token(&job, " ").is_err());

        // The forge knows its own tokens again: for that audience, unchanged and in time.
        let read =
            |by: &SelfIssuerOidcSource, token: &str| by.job_of(token, "https://infisical.example");
        assert_eq!(read(&source, &token.token), Some(job.clone()));
        assert_eq!(source.job_of(&token.token, "https://other.example"), None);
        let own = source
            .sign("tartan-ci", "https://infisical.example", 240, json!({}))
            .expect("sign");
        assert_eq!(read(&source, &own.token), None);
        let another = source
            .job_token(
                &JobIdentity {
                    ref_name: "refs/heads/main".into(),
                    ..job
                },
                "https://infisical.example",
            )
            .expect("sign");
        let (signed, _) = another.token.rsplit_once('.').expect("a token");
        let (_, signature) = token.token.rsplit_once('.').expect("a token");
        assert_eq!(read(&source, &format!("{signed}.{signature}")), None);
        let at = |issuer: &str, jwks: &str, now_ms: i64| {
            let clock = Arc::new(FixedClock(now_ms));
            SelfIssuerOidcSource::from_jwks_str(issuer.into(), "tartan-ci".into(), jwks, 240, clock)
                .expect("build self issuer")
        };
        let issuer = "https://code.rawkode.academy";
        let in_time = at(issuer, &jwks, 1_700_000_299_000);
        assert!(read(&in_time, &token.token).is_some());
        let late = at(issuer, &jwks, 1_700_000_300_000);
        assert_eq!(read(&late, &token.token), None);
        let other_forge = at("https://other.example", &jwks, 1_700_000_000_000);
        assert_eq!(read(&other_forge, &token.token), None);
    }

    #[test]
    fn workload_auth_from_config_resolves_static_token_from_env() {
        let clock = Arc::new(FixedClock(1_700_000_000_000));
        let cfg = NamespaceAuthConfig::StaticToken {
            token_env: "DEV_TOKEN".into(),
        };
        let err = WorkloadAuth::from_config(&cfg, &|_| None, clock.clone())
            .expect_err("missing env must fail");
        assert!(err.to_string().contains("DEV_TOKEN"));

        let auth = WorkloadAuth::from_config(
            &cfg,
            &|k| (k == "DEV_TOKEN").then(|| "super-secret-dev-token".to_owned()),
            clock,
        )
        .expect("resolved");
        assert!(!format!("{auth:?}").contains("super-secret-dev-token"));
    }

    #[test]
    fn decode_chunked_body_rejects_size_overflow() {
        let payload = format!("{:x}\r\nabcd\r\n0\r\n\r\n", usize::MAX);
        let err = decode_chunked_body(payload.as_bytes()).expect_err("must reject overflow");
        assert!(err.to_string().contains("overflow"), "{err}");
    }

    #[tokio::test]
    async fn file_and_http_oidc_sources_cap_oversized_responses() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("big-token");
        std::fs::write(&path, vec![b'a'; MAX_TOKEN_RESPONSE_BYTES + 128]).expect("write");
        let file_src = FileOidcSource::new(path);
        let err = file_src
            .fetch_token("aud")
            .await
            .expect_err("must reject oversized file");
        assert!(err.to_string().contains("exceeded"), "{err}");

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let mut req = [0_u8; 512];
            let _ = socket.read(&mut req).await;
            let body = "x".repeat(MAX_TOKEN_RESPONSE_BYTES + 128);
            let resp = format!("HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{body}");
            let _ = socket.write_all(resp.as_bytes()).await;
        });
        let http_src = HttpOidcSource::new(HttpOidcConfig {
            url: format!("http://{addr}/token"),
            method: OidcHttpMethod::Get,
            audience_param: None,
            audience_field: None,
            response_field: None,
            auth_header: None,
        })
        .expect("build");
        let err = http_src
            .fetch_token("aud")
            .await
            .expect_err("must reject oversized http response");
        assert!(err.to_string().contains("exceeded"), "{err}");
        server.await.expect("server");
    }
}
