//! Pluggable OIDC -> Namespace tenant token exchange with single-flight in-memory caching,
//! proactive expiry refresh, 401 invalidation, and redacted `Debug` output.

use std::fmt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::DateTime;
use serde_json::{Value, json};
use tartan_forge::Clock;
use tartan_forge::ci::BackendError;
use tartan_forge::oidc_source::WorkloadAuth;
use tokio::sync::Mutex;

/// Connect/JSON RPC path for Namespace IAM OIDC tenant token exchange.
pub const ISSUE_TENANT_TOKEN_PATH: &str =
    "/namespace.cloud.iam.v1beta.TokenService/IssueTenantTokenWithOIDC";

/// Maximum response body size accepted from Namespace IAM (64 KiB).
const MAX_IAM_RESPONSE_BYTES: usize = 64 * 1024;
/// Default fallback TTL (5 minutes) if IAM returns neither `expires_at` nor a JWT with `exp`.
const DEFAULT_TENANT_TOKEN_TTL_MS: i64 = 300_000;
/// Proactive refresh skew before expiry (60 seconds).
const REFRESH_SKEW_MS: i64 = 60_000;
/// Default HTTP timeout for IAM token exchange.
const IAM_TIMEOUT: Duration = Duration::from_secs(15);
/// TCP connect timeout for Namespace HTTP clients.
pub(crate) const HTTP_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// HTTP/2 keepalive interval for long-lived Namespace RPC connections.
pub(crate) const HTTP2_KEEPALIVE_INTERVAL: Duration = Duration::from_secs(30);
/// HTTP/2 keepalive timeout.
pub(crate) const HTTP2_KEEPALIVE_TIMEOUT: Duration = Duration::from_secs(15);

/// Validates that `endpoint` uses `https://` (or `http://` strictly for loopback hosts in local
/// dev/tests). Returns `true` when `https_only(true)` should be enforced on the HTTP client.
pub(crate) fn validate_endpoint_https(endpoint: &str, label: &str) -> Result<bool, BackendError> {
    let trimmed = endpoint.trim();
    let Some((scheme, rest)) = trimmed.split_once("://") else {
        return Err(BackendError::Permanent(format!(
            "{label} endpoint {trimmed:?} must include an https:// scheme"
        )));
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() || authority.contains('@') {
        return Err(BackendError::Permanent(format!(
            "{label} endpoint {trimmed:?} has an invalid authority"
        )));
    }
    let host = if let Some(inner) = authority.strip_prefix('[') {
        inner.split_once(']').map(|(h, _)| h).ok_or_else(|| {
            BackendError::Permanent(format!(
                "{label} endpoint {trimmed:?} has invalid IPv6 host"
            ))
        })?
    } else {
        authority.rsplit_once(':').map_or(authority, |(h, _)| h)
    };
    if host.is_empty() {
        return Err(BackendError::Permanent(format!(
            "{label} endpoint {trimmed:?} has an empty host"
        )));
    }
    match scheme {
        "https" => Ok(true),
        "http" => {
            let is_loopback = host.eq_ignore_ascii_case("localhost")
                || host == "::1"
                || host
                    .parse::<std::net::IpAddr>()
                    .is_ok_and(|ip| ip.is_loopback());
            if is_loopback {
                Ok(false)
            } else {
                Err(BackendError::Permanent(format!(
                    "{label} endpoint {trimmed:?} must use https:// (plain http:// is only allowed for loopback)"
                )))
            }
        }
        other => Err(BackendError::Permanent(format!(
            "{label} endpoint scheme {other:?} is not supported; use https://"
        ))),
    }
}

/// Streams a `reqwest::Response` body in chunks while enforcing a hard `max_bytes` limit BEFORE
/// buffering the response in RAM.
pub(crate) async fn read_response_bounded(
    mut response: reqwest::Response,
    max_bytes: usize,
    label: &str,
) -> Result<Vec<u8>, BackendError> {
    if let Some(len) = response.content_length()
        && len > u64::try_from(max_bytes).unwrap_or(u64::MAX)
    {
        return Err(BackendError::Permanent(format!(
            "{label} response exceeded {max_bytes} bytes"
        )));
    }
    let initial_cap = response
        .content_length()
        .and_then(|n| usize::try_from(n).ok())
        .map_or(0, |n| n.min(max_bytes));
    let mut buf = Vec::with_capacity(initial_cap);
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|err| BackendError::Transient(format!("{label} body read error: {err}")))?
    {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err(BackendError::Permanent(format!(
                "{label} response exceeded {max_bytes} bytes"
            )));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

#[derive(Clone)]
struct CachedTenantToken {
    token: String,
    expires_at_ms: i64,
    refresh_after_ms: i64,
}

impl fmt::Debug for CachedTenantToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CachedTenantToken")
            .field("token", &"[REDACTED]")
            .field("expires_at_ms", &self.expires_at_ms)
            .field("refresh_after_ms", &self.refresh_after_ms)
            .finish()
    }
}

/// Manages Namespace IAM authentication for [`crate::NamespaceRunnerBackend`].
///
/// Tokens are cached strictly in memory behind a single-flight [`Mutex`], never written to disk,
/// SQLite, logs, or VM container environments.
///
/// [`Mutex`]: https://docs.rs/tokio/1.54.1/tokio/sync/struct.Mutex.html
pub struct NamespaceAuth {
    iam_endpoint: String,
    tenant_id: String,
    workload_auth: WorkloadAuth,
    client: reqwest::Client,
    clock: Arc<dyn Clock>,
    cached: Mutex<Option<CachedTenantToken>>,
}

impl fmt::Debug for NamespaceAuth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NamespaceAuth")
            .field("iam_endpoint", &self.iam_endpoint)
            .field("tenant_id", &self.tenant_id)
            .field("workload_auth", &self.workload_auth)
            .field("cached", &"[REDACTED]")
            .finish()
    }
}

impl NamespaceAuth {
    /// Creates a new [`NamespaceAuth`] with a hardened default `reqwest::Client`.
    pub fn new(
        iam_endpoint: impl Into<String>,
        tenant_id: impl Into<String>,
        workload_auth: WorkloadAuth,
        clock: Arc<dyn Clock>,
    ) -> Result<Self, BackendError> {
        let iam_endpoint = iam_endpoint.into();
        let https_only = validate_endpoint_https(&iam_endpoint, "Namespace IAM")?;
        let client = reqwest::Client::builder()
            .connect_timeout(HTTP_CONNECT_TIMEOUT)
            .timeout(IAM_TIMEOUT)
            .http2_keep_alive_interval(Some(HTTP2_KEEPALIVE_INTERVAL))
            .http2_keep_alive_timeout(HTTP2_KEEPALIVE_TIMEOUT)
            .http2_keep_alive_while_idle(true)
            .tcp_keepalive(Some(HTTP2_KEEPALIVE_INTERVAL))
            .https_only(https_only)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|err| BackendError::Permanent(format!("build IAM HTTP client: {err}")))?;
        Ok(Self::with_client(
            iam_endpoint,
            tenant_id,
            workload_auth,
            client,
            clock,
        ))
    }

    /// Creates a new [`NamespaceAuth`] using a caller-supplied `reqwest::Client`.
    pub fn with_client(
        iam_endpoint: impl Into<String>,
        tenant_id: impl Into<String>,
        workload_auth: WorkloadAuth,
        client: reqwest::Client,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            iam_endpoint: iam_endpoint.into().trim_end_matches('/').to_owned(),
            tenant_id: tenant_id.into(),
            workload_auth,
            client,
            clock,
            cached: Mutex::new(None),
        }
    }

    /// Returns whether this authenticator uses dynamic OIDC token exchange (and can retry on 401).
    pub fn supports_refresh(&self) -> bool {
        matches!(self.workload_auth, WorkloadAuth::Oidc { .. })
    }

    /// Returns a valid Namespace tenant Bearer token, exchanging and caching via OIDC when needed.
    pub async fn bearer_token(&self) -> Result<String, BackendError> {
        match &self.workload_auth {
            WorkloadAuth::StaticToken { token } => Ok(token.clone()),
            WorkloadAuth::Oidc { audience, source } => {
                let mut guard = self.cached.lock().await;
                let now_ms = self.clock.now_ms();
                if let Some(entry) = guard.as_ref()
                    && now_ms < entry.refresh_after_ms
                    && now_ms < entry.expires_at_ms
                {
                    return Ok(entry.token.clone());
                }

                let oidc = source.fetch_token(audience).await.map_err(|err| {
                    BackendError::Transient(format!(
                        "fetch workload OIDC token from {}: {err:#}",
                        source.kind()
                    ))
                })?;

                let exchanged = self.exchange_oidc_token(&oidc.token).await?;
                let token = exchanged.token.clone();
                *guard = Some(exchanged);
                Ok(token)
            }
        }
    }

    /// Invalidates the cached tenant token if it still matches `failed_token` (used on HTTP 401).
    pub async fn invalidate_if_matches(&self, failed_token: &str) {
        let mut guard = self.cached.lock().await;
        if let Some(entry) = guard.as_ref()
            && entry.token == failed_token
        {
            *guard = None;
        }
    }

    #[tracing::instrument(skip(self, oidc_jwt), fields(tenant_id = %self.tenant_id))]
    async fn exchange_oidc_token(&self, oidc_jwt: &str) -> Result<CachedTenantToken, BackendError> {
        let url = format!("{}{}", self.iam_endpoint, ISSUE_TENANT_TOKEN_PATH);
        let payload = json!({
            "oidc_token": oidc_jwt,
            "tenant_id": self.tenant_id,
        });

        let mut trace_headers = reqwest::header::HeaderMap::new();
        tartan_telemetry::inject_http_context(&mut trace_headers);
        let started = Instant::now();
        let response = self
            .client
            .post(&url)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .header(reqwest::header::ACCEPT, "application/json")
            .headers(trace_headers)
            .json(&payload)
            .send()
            .await
            .map_err(|err| {
                tartan_telemetry::metrics().record_http_client(
                    "namespace-iam",
                    "POST",
                    None,
                    started.elapsed(),
                );
                BackendError::Transient(format!("Namespace IAM request failed: {err}"))
            })?;

        let status = response.status();
        tartan_telemetry::metrics().record_http_client(
            "namespace-iam",
            "POST",
            Some(status.as_u16()),
            started.elapsed(),
        );
        let bytes =
            read_response_bounded(response, MAX_IAM_RESPONSE_BYTES, "Namespace IAM").await?;

        if !status.is_success() {
            let detail = summarize_iam_error(&bytes);
            return Err(classify_iam_http_error(status.as_u16(), detail));
        }

        let body: Value = serde_json::from_slice(&bytes)
            .map_err(|err| BackendError::Permanent(format!("decode Namespace IAM JSON: {err}")))?;

        let token = extract_tenant_token(&body).ok_or_else(|| {
            BackendError::Permanent("Namespace IAM response missing tenant token field".to_owned())
        })?;

        let now_ms = self.clock.now_ms();
        let expires_at_ms = extract_expires_at_ms(&body)
            .or_else(|| parse_jwt_exp_ms(&token))
            .unwrap_or_else(|| now_ms.saturating_add(DEFAULT_TENANT_TOKEN_TTL_MS));

        let ttl_ms = expires_at_ms.saturating_sub(now_ms).max(0);
        let eighty_pct = now_ms.saturating_add(ttl_ms.saturating_mul(80) / 100);
        let refresh_after_ms = if ttl_ms > REFRESH_SKEW_MS {
            eighty_pct.min(expires_at_ms.saturating_sub(REFRESH_SKEW_MS))
        } else {
            eighty_pct
        };

        Ok(CachedTenantToken {
            token,
            expires_at_ms,
            refresh_after_ms,
        })
    }
}

fn extract_tenant_token(body: &Value) -> Option<String> {
    let obj = body.as_object()?;
    for key in [
        "tenant_token",
        "tenantToken",
        "bearer_token",
        "bearerToken",
        "access_token",
        "accessToken",
        "token",
    ] {
        if let Some(val) = obj.get(key).and_then(Value::as_str).map(str::trim)
            && !val.is_empty()
        {
            return Some(val.to_owned());
        }
    }
    None
}

fn extract_expires_at_ms(body: &Value) -> Option<i64> {
    let obj = body.as_object()?;
    for key in ["expires_at", "expiresAt"] {
        if let Some(val) = obj.get(key) {
            if let Some(s) = val.as_str()
                && let Ok(dt) = DateTime::parse_from_rfc3339(s.trim())
            {
                return Some(dt.timestamp_millis());
            }
            if let Some(n) = val.as_i64() {
                // Distinguish epoch seconds vs milliseconds cleanly.
                return Some(if n > 10_000_000_000 {
                    n
                } else {
                    n.saturating_mul(1000)
                });
            }
        }
    }
    None
}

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

fn summarize_iam_error(bytes: &[u8]) -> String {
    if let Ok(val) = serde_json::from_slice::<Value>(bytes) {
        let code = val.get("code").and_then(Value::as_str);
        let msg = val.get("message").and_then(Value::as_str);
        match (code, msg) {
            (Some(c), Some(m)) => return format!("{c}: {m}"),
            (Some(c), None) => return c.to_owned(),
            (None, Some(m)) => return m.to_owned(),
            (None, None) => {}
        }
    }
    let text = String::from_utf8_lossy(bytes);
    let trimmed = text.trim();
    if trimmed.len() > 256 {
        let end = trimmed.floor_char_boundary(256);
        format!("{}...", &trimmed[..end])
    } else {
        trimmed.to_owned()
    }
}

fn classify_iam_http_error(status: u16, detail: String) -> BackendError {
    let message = format!("Namespace IAM token exchange returned HTTP {status}: {detail}");
    match status {
        429 => BackendError::QuotaExceeded(message),
        408 | 500..=599 => BackendError::Transient(message),
        _ => BackendError::Permanent(message),
    }
}
