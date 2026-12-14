//! Authenticated loopback HTTP/1.1 companion bridge for Flutter Web.
//!
//! # Security model
//!
//! * **Loopback only:** Binding fails closed unless `bind_addr` is a loopback
//!   address (`127.0.0.1` or `::1`), and HTTP `Host` headers are restricted to
//!   loopback hostnames (`localhost`, `127.0.0.1`, `[::1]`) to prevent DNS
//!   rebinding.
//! * **Constant-time bearer authentication:** Every [`CompanionBridgeServer`]
//!   generates a fresh ephemeral 256-bit base64url bearer token (`OsRng`) on
//!   bind and verifies `Authorization: Bearer <token>` on every `POST /v1/rpc`
//!   request in constant time via `HMAC-SHA256` (`hmac::Mac::verify_slice`)
//!   keyed by an ephemeral per-server 256-bit key.
//! * **Server proof before secrets:** `GET /v1/health?nonce=<base64url>`
//!   answers with `proof = HMAC-SHA256(token, context || listener || "\n" || nonce)`
//!   ([`companion_server_proof`]), where `listener` is the socket address the
//!   server actually bound (`127.0.0.1:<port>` or `[::1]:<port>`). The web
//!   client sends a fresh nonce and checks the proof against the exact IP
//!   address and port it targets before it sends the bearer token, so neither
//!   a process that took the port first nor one relaying from the other
//!   loopback family (`[::1]:<port>` to `127.0.0.1:<port>`) can collect it.
//! * **Sealed RPC bodies:** every `POST /v1/rpc` body is
//!   `{"sealed": base64url(nonce || XChaCha20-Poly1305(...))}` under a key
//!   derived from the bearer token ([`companion_seal_key`]), bound to the
//!   listener address, and the reply is sealed the same way and bound to the
//!   request nonce. If the agent exits and another process takes the port
//!   between requests, it receives only ciphertext under a dead token and
//!   cannot forge a reply, so the client needs no extra round trip per call.
//! * **Strict CORS allowlist:** Wildcard `*`, `"null"`, and non-allowlisted
//!   origins are rejected with `403 Forbidden` (without emitting
//!   `Access-Control-Allow-Origin`). When `allowed_origins` is empty, only
//!   exact `http://localhost:<port>`, `http://127.0.0.1:<port>`, and
//!   `http://[::1]:<port>` origins are allowed; when configured, only exact
//!   matches from `allowed_origins` are accepted.
//! * **Bounded connections:** At most [`MAX_COMPANION_CONNECTIONS`] connections
//!   are served at once (extra ones are closed on accept), and the whole
//!   request head must arrive within one 10 s deadline, so an unauthenticated
//!   local caller cannot hold sockets open by trickling header bytes.
//! * **Bounded & zeroized I/O:** Headers are capped at 16 KiB, request bodies
//!   are bounded to `<= 1 MiB` ([`MAX_COMPANION_BODY_BYTES`]), `Transfer-Encoding`
//!   and duplicate `Content-Length`/`Authorization`/`Origin` headers are
//!   rejected, responses include `Cache-Control: no-store` and
//!   `X-Content-Type-Options: nosniff`, and request/response payloads and the
//!   ephemeral bearer token are wrapped in [`Zeroizing`] / zeroized on drop.

use std::fmt;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as BASE64_URL;
use dern_core::crypto::{SymmetricKey, random};
use hkdf::Hkdf;
use hmac::{Hmac, Mac as _};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex, Semaphore, watch};
use url::Url;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::client::AgentClient;
use crate::error::{AgentError, Result};
use crate::protocol::{AgentRequest, AgentResponse};
use crate::server::AgentServer;

/// Companion bridge protocol identifier reported by `GET /v1/health`.
pub const COMPANION_PROTOCOL_VERSION: &str = "dern-companion-v1";

/// Domain-separation context for [`companion_server_proof`].
pub const COMPANION_PROOF_CONTEXT: &[u8] = b"dern-companion-proof-v2";

/// HKDF-SHA256 `info` for the key that seals `POST /v1/rpc` bodies
/// ([`companion_seal_key`]).
pub const COMPANION_SEAL_KEY_INFO: &[u8] = b"dern-companion-seal-v1";

/// Associated-data context of a sealed `POST /v1/rpc` request body.
const COMPANION_REQUEST_AAD_CONTEXT: &[u8] = b"dern-companion-request-v1";

/// Associated-data context of a sealed `POST /v1/rpc` response body.
const COMPANION_RESPONSE_AAD_CONTEXT: &[u8] = b"dern-companion-response-v1";

/// XChaCha20-Poly1305 nonce length of a sealed body.
pub const COMPANION_SEAL_NONCE_BYTES: usize = 24;

/// Smallest client nonce accepted on `GET /v1/health?nonce=` (16 bytes).
const MIN_COMPANION_NONCE_BYTES: usize = 16;

/// Largest client nonce accepted on `GET /v1/health?nonce=` (64 bytes).
const MAX_COMPANION_NONCE_BYTES: usize = 64;

/// Maximum request body size accepted by `POST /v1/rpc` (1 MiB).
pub const MAX_COMPANION_BODY_BYTES: usize = 1024 * 1024;

/// Maximum HTTP request header block size (16 KiB).
const MAX_COMPANION_HEADER_BYTES: usize = 16 * 1024;

/// Maximum number of HTTP headers accepted in a single request.
const MAX_COMPANION_HEADERS: usize = 64;

/// Per-connection I/O timeout for local HTTP requests. It bounds the whole
/// request head, and separately the whole request body.
const COMPANION_IO_TIMEOUT: Duration = Duration::from_secs(10);

/// Maximum number of companion connections served at the same time.
pub const MAX_COMPANION_CONNECTIONS: usize = 64;

/// Resource limits applied by [`CompanionBridgeServer::serve`].
#[derive(Debug, Clone, Copy)]
struct CompanionLimits {
    max_connections: usize,
    head_timeout: Duration,
}

impl Default for CompanionLimits {
    fn default() -> Self {
        Self {
            max_connections: MAX_COMPANION_CONNECTIONS,
            head_timeout: COMPANION_IO_TIMEOUT,
        }
    }
}

/// Configuration for [`CompanionBridgeServer`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompanionBridgeConfig {
    /// Loopback socket address to bind (defaults to `127.0.0.1:0`).
    pub bind_addr: SocketAddr,
    /// Optional explicit CORS origin allowlist.
    ///
    /// When empty (default), only exact `http://localhost:<port>`,
    /// `http://127.0.0.1:<port>`, and `http://[::1]:<port>` origins are
    /// accepted. When non-empty, only exact matches against these validated
    /// origins are accepted. Wildcards (`*`) are always rejected.
    pub allowed_origins: Vec<String>,
}

impl Default for CompanionBridgeConfig {
    fn default() -> Self {
        Self::new()
    }
}

impl CompanionBridgeConfig {
    /// Creates a default configuration binding `127.0.0.1:0` with strict
    /// loopback origin matching.
    #[must_use]
    pub fn new() -> Self {
        Self {
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            allowed_origins: Vec::new(),
        }
    }

    /// Sets the loopback socket address to bind.
    #[must_use]
    pub fn with_bind_addr(mut self, bind_addr: SocketAddr) -> Self {
        self.bind_addr = bind_addr;
        self
    }

    /// Sets an explicit CORS origin allowlist.
    #[must_use]
    pub fn with_allowed_origins(
        mut self,
        origins: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        self.allowed_origins = origins.into_iter().map(Into::into).collect();
        self
    }

    /// Validates this configuration and returns the normalized origin policy.
    pub fn validate(&self) -> Result<CompanionCorsPolicy> {
        if !self.bind_addr.ip().is_loopback() {
            return Err(AgentError::InvalidRequest(format!(
                "companion bridge must bind to a loopback address (127.0.0.1 or ::1), got {}",
                self.bind_addr.ip()
            )));
        }
        CompanionCorsPolicy::from_allowed_origins(&self.allowed_origins)
    }
}

/// Validated strict CORS origin allowlist for [`CompanionBridgeServer`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompanionCorsPolicy {
    explicit_origins: Vec<String>,
}

impl CompanionCorsPolicy {
    /// Builds a CORS policy from an optional list of configured origins,
    /// rejecting wildcards (`*`), `"null"`, control characters, userinfo, paths,
    /// queries, and fragments.
    pub fn from_allowed_origins(origins: &[String]) -> Result<Self> {
        let mut explicit_origins = Vec::with_capacity(origins.len());
        for raw in origins {
            let norm = validate_configured_origin(raw)?;
            if !explicit_origins.contains(&norm) {
                explicit_origins.push(norm);
            }
        }
        Ok(Self { explicit_origins })
    }

    /// Validates an incoming HTTP `Origin` header against this policy, returning
    /// the exact canonical origin string to echo in `Access-Control-Allow-Origin`.
    pub fn validate_origin(&self, origin: &str) -> Result<String> {
        let trimmed = origin.trim();
        if self.explicit_origins.is_empty() {
            validate_loopback_origin(trimmed)
        } else {
            let norm = validate_configured_origin(trimmed)?;
            if self.explicit_origins.iter().any(|allowed| allowed == &norm) {
                Ok(norm)
            } else {
                Err(AgentError::Unauthorized(format!(
                    "origin {norm:?} is not in companion allowlist"
                )))
            }
        }
    }
}

/// Non-secret health payload returned by `GET /v1/health`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompanionHealth {
    /// Whether the companion bridge and agent backend are healthy.
    pub ok: bool,
    /// Protocol identifier (`"dern-companion-v1"`).
    pub protocol: String,
    /// Non-secret agent state (`"locked"`, `"unlocked"`, or `"unavailable"`).
    pub state: String,
    /// Proof that the server holds the bearer token, present when the
    /// request carried a nonce: [`companion_server_proof`] over that nonce.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proof: Option<String>,
}

/// Computes the companion's proof that it holds `bearer_token` and listens on
/// `listener`: base64url (no padding) of
/// `HMAC-SHA256(key = bearer_token, COMPANION_PROOF_CONTEXT || listener || "\n" || nonce)`,
/// with `listener` written as `127.0.0.1:<port>` or `[::1]:<port>`.
///
/// The web client sends a fresh random nonce and checks this in constant time
/// against the IP address and port it targets before it sends the token. A
/// process on the other loopback family that relays the request to the real
/// server gets back a proof for the real listener, which the client refuses.
///
/// # Panics
///
/// Never: HMAC accepts keys of any length.
#[must_use]
pub fn companion_server_proof(bearer_token: &str, listener: SocketAddr, nonce: &[u8]) -> String {
    let mut mac = <Hmac<Sha256>>::new_from_slice(bearer_token.as_bytes())
        .expect("HMAC accepts keys of any length");
    mac.update(COMPANION_PROOF_CONTEXT);
    mac.update(listener.to_string().as_bytes());
    mac.update(b"\n");
    mac.update(nonce);
    BASE64_URL.encode(mac.finalize().into_bytes())
}

/// A sealed `POST /v1/rpc` request or response body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompanionSealedBody {
    /// Unpadded base64url of `nonce (24 bytes) || ciphertext || tag (16 bytes)`
    /// from XChaCha20-Poly1305 under [`companion_seal_key`].
    pub sealed: String,
}

/// Derives the key that seals `POST /v1/rpc` bodies from `bearer_token`:
/// `HKDF-SHA256(salt = none, ikm = bearer_token, info = COMPANION_SEAL_KEY_INFO)`.
///
/// # Panics
///
/// Never: 32 bytes is a valid HKDF-SHA256 output length.
#[must_use]
pub fn companion_seal_key(bearer_token: &str) -> SymmetricKey {
    let hkdf = Hkdf::<Sha256>::new(None, bearer_token.as_bytes());
    let mut key = Zeroizing::new([0u8; 32]);
    hkdf.expand(COMPANION_SEAL_KEY_INFO, key.as_mut())
        .expect("32 bytes is a valid HKDF-SHA256 length");
    SymmetricKey::from_bytes(*key)
}

fn companion_request_aad(listener: SocketAddr) -> Vec<u8> {
    let mut aad = COMPANION_REQUEST_AAD_CONTEXT.to_vec();
    aad.push(b'\n');
    aad.extend_from_slice(listener.to_string().as_bytes());
    aad
}

fn companion_response_aad(listener: SocketAddr, request_nonce: &[u8]) -> Vec<u8> {
    let mut aad = COMPANION_RESPONSE_AAD_CONTEXT.to_vec();
    aad.push(b'\n');
    aad.extend_from_slice(listener.to_string().as_bytes());
    aad.push(b'\n');
    aad.extend_from_slice(request_nonce);
    aad
}

fn seal_companion_body(
    key: &SymmetricKey,
    aad: &[u8],
    plaintext: &[u8],
) -> ([u8; COMPANION_SEAL_NONCE_BYTES], String) {
    let (nonce, ciphertext) = key.seal(aad, plaintext);
    let mut nonce_bytes = [0u8; COMPANION_SEAL_NONCE_BYTES];
    nonce_bytes.copy_from_slice(nonce.as_slice());
    let mut framed = nonce.0;
    framed.extend_from_slice(ciphertext.as_slice());
    (nonce_bytes, BASE64_URL.encode(framed))
}

fn open_companion_body(
    key: &SymmetricKey,
    body: &[u8],
    aad: &[u8],
) -> Option<([u8; COMPANION_SEAL_NONCE_BYTES], Zeroizing<Vec<u8>>)> {
    let envelope: CompanionSealedBody = serde_json::from_slice(body).ok()?;
    let framed = BASE64_URL.decode(envelope.sealed).ok()?;
    if framed.len() < COMPANION_SEAL_NONCE_BYTES {
        return None;
    }
    let (nonce, ciphertext) = framed.split_at(COMPANION_SEAL_NONCE_BYTES);
    let mut nonce_bytes = [0u8; COMPANION_SEAL_NONCE_BYTES];
    nonce_bytes.copy_from_slice(nonce);
    let plaintext = key
        .open(
            "companion body",
            &dern_core::encoding::Bytes::from(nonce),
            aad,
            ciphertext,
        )
        .ok()?;
    Some((nonce_bytes, plaintext))
}

/// Seals `request_json` as a `POST /v1/rpc` body for the companion holding
/// `bearer_token` on `listener`. Returns the request nonce, which the reply
/// is bound to, and the JSON body to send.
///
/// # Panics
///
/// Never: serializing a one-field struct of a string cannot fail.
#[must_use]
pub fn companion_seal_request(
    bearer_token: &str,
    listener: SocketAddr,
    request_json: &[u8],
) -> ([u8; COMPANION_SEAL_NONCE_BYTES], String) {
    let (nonce, sealed) = seal_companion_body(
        &companion_seal_key(bearer_token),
        &companion_request_aad(listener),
        request_json,
    );
    let body = serde_json::to_string(&CompanionSealedBody { sealed })
        .expect("a sealed body always serializes");
    (nonce, body)
}

/// Opens a sealed `POST /v1/rpc` reply from the companion holding
/// `bearer_token` on `listener` to the request sent with `request_nonce`.
///
/// # Errors
///
/// Returns [`AgentError::Unauthorized`] when the body is not a reply sealed
/// by that companion to that request.
pub fn companion_open_response(
    bearer_token: &str,
    listener: SocketAddr,
    request_nonce: &[u8; COMPANION_SEAL_NONCE_BYTES],
    body: &[u8],
) -> Result<Zeroizing<Vec<u8>>> {
    open_companion_body(
        &companion_seal_key(bearer_token),
        body,
        &companion_response_aad(listener, request_nonce),
    )
    .map(|(_, plaintext)| plaintext)
    .ok_or_else(|| AgentError::Unauthorized("companion reply did not authenticate".into()))
}

/// Reads the client nonce from the `GET /v1/health` query. No query means no
/// proof was asked for; anything but a single well-formed `nonce` is refused.
fn parse_proof_nonce(query: Option<&str>) -> std::result::Result<Option<Vec<u8>>, ()> {
    let Some(query) = query else {
        return Ok(None);
    };
    let encoded = query.strip_prefix("nonce=").ok_or(())?;
    let nonce = BASE64_URL.decode(encoded).map_err(|_| ())?;
    if (MIN_COMPANION_NONCE_BYTES..=MAX_COMPANION_NONCE_BYTES).contains(&nonce.len()) {
        Ok(Some(nonce))
    } else {
        Err(())
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct HttpErrorBody<'a> {
    error: &'a str,
    message: &'a str,
}

enum CompanionBackend {
    Direct(Arc<AgentServer>),
    Ipc {
        ipc_path: PathBuf,
        client: Mutex<Option<AgentClient>>,
    },
}

impl CompanionBackend {
    async fn dispatch(&self, req: AgentRequest) -> Result<AgentResponse> {
        match self {
            Self::Direct(server) => Ok(server.handle_request(req, None).await),
            Self::Ipc { ipc_path, client } => {
                let mut guard = client.lock().await;
                if guard.is_none() {
                    *guard = Some(AgentClient::connect(ipc_path).await?);
                }
                match guard
                    .as_mut()
                    .expect("client initialized")
                    .request(req.clone())
                    .await
                {
                    Ok(resp) => Ok(resp),
                    Err(AgentError::Ipc(_)) => {
                        *guard = None;
                        let mut reconnected = AgentClient::connect(ipc_path).await?;
                        let resp = reconnected.request(req).await;
                        *guard = Some(reconnected);
                        resp
                    }
                    Err(err) => Err(err),
                }
            }
        }
    }
}

/// Pure-Tokio authenticated loopback HTTP/1.1 companion bridge for Flutter Web.
pub struct CompanionBridgeServer {
    listener: TcpListener,
    addr: SocketAddr,
    bearer_token: Zeroizing<String>,
    cors: CompanionCorsPolicy,
    backend: Arc<CompanionBackend>,
}

impl fmt::Debug for CompanionBridgeServer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CompanionBridgeServer")
            .field("addr", &self.addr)
            .field("bearer_token", &"[REDACTED]")
            .field("cors", &self.cors)
            .finish_non_exhaustive()
    }
}

impl CompanionBridgeServer {
    /// Binds a loopback HTTP/1.1 companion server directly backed by an in-process
    /// [`AgentServer`] handle.
    pub async fn bind(config: CompanionBridgeConfig, server: Arc<AgentServer>) -> Result<Self> {
        Self::bind_backend(config, Arc::new(CompanionBackend::Direct(server))).await
    }

    /// Binds a loopback HTTP/1.1 companion server that forwards requests over
    /// OS-authenticated local IPC to the running `dern-agent` at `agent_ipc_path`.
    pub async fn connect_to_agent(
        config: CompanionBridgeConfig,
        agent_ipc_path: impl AsRef<Path>,
    ) -> Result<Self> {
        let ipc_path = agent_ipc_path.as_ref().to_path_buf();
        if ipc_path.as_os_str().is_empty() {
            return Err(AgentError::InvalidRequest(
                "agent IPC path must not be empty".into(),
            ));
        }
        Self::bind_backend(
            config,
            Arc::new(CompanionBackend::Ipc {
                ipc_path,
                client: Mutex::new(None),
            }),
        )
        .await
    }

    async fn bind_backend(
        config: CompanionBridgeConfig,
        backend: Arc<CompanionBackend>,
    ) -> Result<Self> {
        let cors = config.validate()?;
        let listener = TcpListener::bind(config.bind_addr).await.map_err(|e| {
            AgentError::Ipc(format!(
                "binding companion loopback listener on {}: {e}",
                config.bind_addr
            ))
        })?;
        let addr = listener.local_addr().map_err(|e| {
            AgentError::Ipc(format!("reading companion listener local address: {e}"))
        })?;
        if !addr.ip().is_loopback() {
            return Err(AgentError::InvalidRequest(
                "companion bridge bound address is not loopback".into(),
            ));
        }
        let token_bytes = Zeroizing::new(random::<32>());
        let bearer_token = Zeroizing::new(BASE64_URL.encode(*token_bytes));
        Ok(Self {
            listener,
            addr,
            bearer_token,
            cors,
            backend,
        })
    }

    /// Returns the bound loopback socket address (`127.0.0.1:<port>` or `[::1]:<port>`).
    #[must_use]
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Returns the HTTP base URL for this companion listener.
    #[must_use]
    pub fn base_url(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// Returns the ephemeral 256-bit base64url bearer token required on `POST /v1/rpc`.
    #[must_use]
    pub fn bearer_token(&self) -> &str {
        &self.bearer_token
    }

    /// Runs the HTTP/1.1 accept loop until `shutdown` becomes `true`.
    pub async fn serve(self, shutdown: watch::Receiver<bool>) -> Result<()> {
        self.serve_with_limits(shutdown, CompanionLimits::default())
            .await
    }

    async fn serve_with_limits(
        self,
        mut shutdown: watch::Receiver<bool>,
        limits: CompanionLimits,
    ) -> Result<()> {
        let state = Arc::new(CompanionSharedState {
            listener: self.addr,
            seal_key: companion_seal_key(&self.bearer_token),
            bearer_token: self.bearer_token,
            auth_hmac_key: Zeroizing::new(random::<32>()),
            cors: self.cors,
            backend: self.backend,
            head_timeout: limits.head_timeout,
        });
        let connections = Arc::new(Semaphore::new(limits.max_connections));
        loop {
            tokio::select! {
                accept_res = self.listener.accept() => {
                    // Over the cap, the new socket is dropped (closed) at once
                    // instead of being queued, since no token is checked yet.
                    if let Ok((stream, peer_addr)) = accept_res
                        && peer_addr.ip().is_loopback()
                        && let Ok(permit) = Arc::clone(&connections).try_acquire_owned()
                    {
                        let shared = Arc::clone(&state);
                        tokio::spawn(async move {
                            let _ = handle_connection(stream, &shared).await;
                            drop(permit);
                        });
                    }
                }
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        break;
                    }
                }
            }
        }
        Ok(())
    }

    /// Spawns the companion HTTP/1.1 server on a Tokio background task and returns
    /// a [`CompanionBridgeHandle`].
    #[must_use]
    pub fn spawn(self) -> CompanionBridgeHandle {
        let addr = self.addr;
        let bearer_token = self.bearer_token.clone();
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let task = tokio::spawn(async move { self.serve(shutdown_rx).await });
        CompanionBridgeHandle {
            addr,
            bearer_token,
            shutdown_tx,
            task: Some(task),
        }
    }
}

/// Handle to a background [`CompanionBridgeServer`] task.
pub struct CompanionBridgeHandle {
    addr: SocketAddr,
    bearer_token: Zeroizing<String>,
    shutdown_tx: watch::Sender<bool>,
    task: Option<tokio::task::JoinHandle<Result<()>>>,
}

impl fmt::Debug for CompanionBridgeHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CompanionBridgeHandle")
            .field("addr", &self.addr)
            .field("bearer_token", &"[REDACTED]")
            .finish_non_exhaustive()
    }
}

impl CompanionBridgeHandle {
    /// Returns the bound loopback socket address.
    #[must_use]
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Returns the HTTP base URL for this companion listener.
    #[must_use]
    pub fn base_url(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// Returns the ephemeral 256-bit base64url bearer token required on `POST /v1/rpc`.
    #[must_use]
    pub fn bearer_token(&self) -> &str {
        &self.bearer_token
    }

    /// Signals the companion HTTP/1.1 server to shut down gracefully.
    pub fn shutdown(&self) {
        let _ = self.shutdown_tx.send(true);
    }

    /// Signals shutdown and awaits background task completion.
    pub async fn wait(mut self) -> Result<()> {
        self.shutdown();
        if let Some(task) = self.task.take() {
            task.await
                .map_err(|e| AgentError::Ipc(format!("companion bridge task panicked: {e}")))??;
        }
        Ok(())
    }
}

impl Drop for CompanionBridgeHandle {
    fn drop(&mut self) {
        let _ = self.shutdown_tx.send(true);
        self.bearer_token.zeroize();
    }
}

impl ZeroizeOnDrop for CompanionBridgeHandle {}

struct CompanionSharedState {
    /// The socket address actually bound, which the server proof commits to.
    listener: SocketAddr,
    /// Seals `POST /v1/rpc` bodies ([`companion_seal_key`] of the token).
    seal_key: SymmetricKey,
    bearer_token: Zeroizing<String>,
    auth_hmac_key: Zeroizing<[u8; 32]>,
    cors: CompanionCorsPolicy,
    backend: Arc<CompanionBackend>,
    /// Deadline for the whole request head, counted from accept.
    head_timeout: Duration,
}

fn validate_loopback_origin(raw: &str) -> Result<String> {
    if raw.is_empty()
        || raw == "*"
        || raw.contains('*')
        || raw.eq_ignore_ascii_case("null")
        || raw.chars().any(|c| c.is_control() || c.is_whitespace())
        || raw.contains('?')
        || raw.contains('#')
        || raw.contains('@')
        || raw.ends_with('/')
    {
        return Err(AgentError::Unauthorized(
            "malformed or wildcard companion origin".into(),
        ));
    }

    let rest = raw
        .strip_prefix("http://")
        .ok_or_else(|| AgentError::Unauthorized("companion origin must use http://".into()))?;
    let (host, port_str) = if let Some(after_v6) = rest.strip_prefix("[::1]:") {
        ("[::1]", after_v6)
    } else if let Some((h, p)) = rest.split_once(':') {
        (h, p)
    } else {
        return Err(AgentError::Unauthorized(
            "companion origin must include an explicit loopback port".into(),
        ));
    };

    if !matches!(host, "localhost" | "127.0.0.1" | "[::1]") {
        return Err(AgentError::Unauthorized(format!(
            "companion origin host {host:?} is not loopback"
        )));
    }
    if port_str.is_empty()
        || port_str.starts_with('0')
        || !port_str.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(AgentError::Unauthorized(
            "companion origin port must be a canonical integer 1..=65535".into(),
        ));
    }
    let port: u16 = port_str
        .parse()
        .map_err(|_| AgentError::Unauthorized("companion origin port out of range".into()))?;
    if port == 0 {
        return Err(AgentError::Unauthorized(
            "companion origin port must be non-zero".into(),
        ));
    }
    Ok(format!("http://{host}:{port}"))
}

fn validate_configured_origin(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed == "*"
        || trimmed.contains('*')
        || trimmed.eq_ignore_ascii_case("null")
        || trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
        || trimmed.contains('?')
        || trimmed.contains('#')
        || trimmed.contains('@')
        || trimmed.ends_with('/')
    {
        return Err(AgentError::Unauthorized(
            "malformed or wildcard configured companion origin".into(),
        ));
    }
    let parsed = Url::parse(trimmed).map_err(|e| {
        AgentError::Unauthorized(format!("invalid companion origin {trimmed:?}: {e}"))
    })?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(AgentError::Unauthorized(
            "companion origin scheme must be http or https".into(),
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(AgentError::Unauthorized(
            "companion origin must not contain credentials".into(),
        ));
    }
    if parsed.path() != "/" || parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(AgentError::Unauthorized(
            "companion origin must not contain a path, query, or fragment".into(),
        ));
    }
    let host = parsed
        .host_str()
        .filter(|h| !h.is_empty())
        .ok_or_else(|| AgentError::Unauthorized("companion origin missing host".into()))?;
    if let Some(port) = parsed.port() {
        Ok(format!("{}://{host}:{port}", parsed.scheme()))
    } else {
        Ok(format!("{}://{host}", parsed.scheme()))
    }
}

fn is_loopback_host_header(raw_host: &str) -> bool {
    let trimmed = raw_host.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }
    if trimmed.eq_ignore_ascii_case("localhost") || trimmed == "127.0.0.1" || trimmed == "[::1]" {
        return true;
    }
    if let Some(port_str) = trimmed.strip_prefix("[::1]:") {
        return !port_str.is_empty() && port_str.parse::<u16>().is_ok_and(|p| p > 0);
    }
    if let Some((host, port_str)) = trimmed.split_once(':') {
        let valid_host = host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1";
        return valid_host && !port_str.is_empty() && port_str.parse::<u16>().is_ok_and(|p| p > 0);
    }
    false
}

struct ParsedHttpHead {
    method: String,
    path: String,
    query: Option<String>,
    host: Option<String>,
    origin: Option<String>,
    authorization: Option<String>,
    content_type: Option<String>,
    content_length: Option<usize>,
    has_transfer_encoding: bool,
    duplicate_critical_header: bool,
    oversized_content_length: bool,
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn parse_request_line(request_line: &str) -> Result<(String, String, Option<String>)> {
    let mut parts = request_line.split(' ');
    let method = parts
        .next()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AgentError::Protocol("missing HTTP method".into()))?;
    let target = parts
        .next()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AgentError::Protocol("missing HTTP request target".into()))?;
    let version = parts
        .next()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AgentError::Protocol("missing HTTP version".into()))?;
    if parts.next().is_some() || !matches!(version, "HTTP/1.1" | "HTTP/1.0") {
        return Err(AgentError::Protocol(
            "malformed HTTP request line or unsupported HTTP version".into(),
        ));
    }
    if target.chars().any(char::is_control)
        || !target.starts_with('/')
        || target.contains("..")
        || target.contains('\\')
    {
        return Err(AgentError::Protocol("malformed HTTP request path".into()));
    }
    let (path, query) = match target.split_once('?') {
        Some((path, query)) => (path, Some(query.to_owned())),
        None => (target, None),
    };
    Ok((method.to_owned(), path.to_owned(), query))
}

fn parse_http_head(header_bytes: &[u8]) -> Result<ParsedHttpHead> {
    let text = std::str::from_utf8(header_bytes)
        .map_err(|_| AgentError::Protocol("HTTP headers must be valid UTF-8".into()))?;
    let mut lines = text.split("\r\n");
    let request_line = lines
        .next()
        .ok_or_else(|| AgentError::Protocol("missing HTTP request line".into()))?;
    let (method, path, query) = parse_request_line(request_line)?;

    let mut host = None;
    let mut origin = None;
    let mut authorization = None;
    let mut content_type = None;
    let mut content_length = None;
    let mut has_transfer_encoding = false;
    let mut duplicate_critical_header = false;
    let mut oversized_content_length = false;

    for (idx, line) in lines.enumerate() {
        if idx >= MAX_COMPANION_HEADERS {
            return Err(AgentError::Protocol("too many HTTP headers".into()));
        }
        let Some((name, value)) = line.split_once(':') else {
            return Err(AgentError::Protocol("malformed HTTP header line".into()));
        };
        let name = name.trim();
        let value = value.trim();
        if name.is_empty()
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            || value.chars().any(char::is_control)
        {
            return Err(AgentError::Protocol(
                "invalid HTTP header characters".into(),
            ));
        }
        if name.eq_ignore_ascii_case("host") {
            if host.is_some() {
                duplicate_critical_header = true;
            }
            host = Some(value.to_owned());
        } else if name.eq_ignore_ascii_case("origin") {
            if origin.is_some() {
                duplicate_critical_header = true;
            }
            origin = Some(value.to_owned());
        } else if name.eq_ignore_ascii_case("authorization") {
            if authorization.is_some() {
                duplicate_critical_header = true;
            }
            authorization = Some(value.to_owned());
        } else if name.eq_ignore_ascii_case("content-type") {
            if content_type.is_some() {
                duplicate_critical_header = true;
            }
            content_type = Some(value.to_owned());
        } else if name.eq_ignore_ascii_case("content-length") {
            if content_length.is_some() {
                duplicate_critical_header = true;
            }
            if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
                return Err(AgentError::Protocol("invalid Content-Length header".into()));
            }
            match value.parse::<usize>() {
                Ok(n) if n <= MAX_COMPANION_BODY_BYTES => {
                    content_length = Some(n);
                }
                Ok(_) | Err(_) => {
                    oversized_content_length = true;
                }
            }
        } else if name.eq_ignore_ascii_case("transfer-encoding") {
            has_transfer_encoding = true;
        }
    }

    Ok(ParsedHttpHead {
        method,
        path,
        query,
        host,
        origin,
        authorization,
        content_type,
        content_length,
        has_transfer_encoding,
        duplicate_critical_header,
        oversized_content_length,
    })
}

#[allow(clippy::too_many_lines)]
async fn handle_connection(mut stream: TcpStream, state: &CompanionSharedState) -> Result<()> {
    let mut raw = Zeroizing::new(Vec::with_capacity(2048));
    let mut chunk = Zeroizing::new([0u8; 2048]);
    // One deadline for the whole head: a timeout on each read would let a
    // caller keep the connection open by sending a byte every few seconds.
    let head_deadline = tokio::time::Instant::now() + state.head_timeout;
    let header_end = loop {
        let read_res = tokio::time::timeout_at(head_deadline, stream.read(&mut *chunk)).await;
        let n = match read_res {
            Ok(Ok(n)) => n,
            Ok(Err(e)) => return Err(e.into()),
            Err(_) => {
                send_error_response(
                    &mut stream,
                    408,
                    "Request Timeout",
                    None,
                    "timeout",
                    "request timed out",
                    &[],
                )
                .await?;
                return Ok(());
            }
        };
        if n == 0 {
            if raw.is_empty() {
                return Ok(());
            }
            send_error_response(
                &mut stream,
                400,
                "Bad Request",
                None,
                "bad_request",
                "unexpected EOF in HTTP headers",
                &[],
            )
            .await?;
            return Ok(());
        }
        raw.extend_from_slice(&chunk[..n]);
        if let Some(pos) = find_header_end(&raw) {
            break pos;
        }
        if raw.len() > MAX_COMPANION_HEADER_BYTES {
            send_error_response(
                &mut stream,
                431,
                "Request Header Fields Too Large",
                None,
                "headers_too_large",
                "HTTP headers exceed 16 KiB limit",
                &[],
            )
            .await?;
            return Ok(());
        }
    };

    let head = match parse_http_head(&raw[..header_end]) {
        Ok(h) => h,
        Err(e) => {
            send_error_response(
                &mut stream,
                400,
                "Bad Request",
                None,
                "bad_request",
                &e.to_string(),
                &[],
            )
            .await?;
            return Ok(());
        }
    };

    if head.duplicate_critical_header || head.has_transfer_encoding {
        send_error_response(
            &mut stream,
            400,
            "Bad Request",
            None,
            "bad_request",
            "Transfer-Encoding and duplicate critical headers are not permitted",
            &[],
        )
        .await?;
        return Ok(());
    }

    if !head.host.as_deref().is_some_and(is_loopback_host_header) {
        send_error_response(
            &mut stream,
            403,
            "Forbidden",
            None,
            "forbidden",
            "Host header must target a loopback interface",
            &[],
        )
        .await?;
        return Ok(());
    }

    let cors_origin = if let Some(raw_origin) = head.origin.as_deref() {
        if let Ok(canonical) = state.cors.validate_origin(raw_origin) {
            Some(canonical)
        } else {
            send_error_response(
                &mut stream,
                403,
                "Forbidden",
                None,
                "forbidden",
                "CORS origin not allowed",
                &[],
            )
            .await?;
            return Ok(());
        }
    } else {
        None
    };

    if head.oversized_content_length {
        send_error_response(
            &mut stream,
            413,
            "Payload Too Large",
            cors_origin.as_deref(),
            "payload_too_large",
            "request body exceeds 1 MiB limit",
            &[],
        )
        .await?;
        return Ok(());
    }

    if head.method == "OPTIONS" {
        if !matches!(head.path.as_str(), "/v1/health" | "/v1/rpc") {
            send_error_response(
                &mut stream,
                404,
                "Not Found",
                cors_origin.as_deref(),
                "not_found",
                "unknown companion route",
                &[],
            )
            .await?;
            return Ok(());
        }
        let Some(allowed_origin) = cors_origin.as_deref() else {
            send_error_response(
                &mut stream,
                403,
                "Forbidden",
                None,
                "forbidden",
                "CORS preflight requires an allowed Origin header",
                &[],
            )
            .await?;
            return Ok(());
        };
        if head.content_length.unwrap_or(0) > 0 {
            send_error_response(
                &mut stream,
                400,
                "Bad Request",
                Some(allowed_origin),
                "bad_request",
                "OPTIONS preflight must not have a body",
                &[],
            )
            .await?;
            return Ok(());
        }
        send_http_response(
            &mut stream,
            204,
            "No Content",
            Some(allowed_origin),
            &[
                ("Access-Control-Allow-Methods", "GET, POST, OPTIONS"),
                (
                    "Access-Control-Allow-Headers",
                    "Authorization, Content-Type",
                ),
                ("Access-Control-Max-Age", "600"),
            ],
            None,
        )
        .await?;
        return Ok(());
    }

    match (head.method.as_str(), head.path.as_str()) {
        ("GET", "/v1/health") => {
            if head.content_length.unwrap_or(0) > 0 {
                send_error_response(
                    &mut stream,
                    400,
                    "Bad Request",
                    cors_origin.as_deref(),
                    "bad_request",
                    "GET /v1/health must not carry a request body",
                    &[],
                )
                .await?;
                return Ok(());
            }
            let Ok(nonce) = parse_proof_nonce(head.query.as_deref()) else {
                send_error_response(
                    &mut stream,
                    400,
                    "Bad Request",
                    cors_origin.as_deref(),
                    "bad_request",
                    "nonce must be 16 to 64 bytes of unpadded base64url",
                    &[],
                )
                .await?;
                return Ok(());
            };
            let proof = nonce
                .as_deref()
                .map(|nonce| companion_server_proof(&state.bearer_token, state.listener, nonce));
            let (status_code, status_text, health) =
                match state.backend.dispatch(AgentRequest::Status).await {
                    Ok(AgentResponse::Status(st)) => (
                        200,
                        "OK",
                        CompanionHealth {
                            ok: true,
                            protocol: COMPANION_PROTOCOL_VERSION.to_owned(),
                            state: if st.unlocked {
                                "unlocked".to_owned()
                            } else {
                                "locked".to_owned()
                            },
                            proof,
                        },
                    ),
                    _ => (
                        503,
                        "Service Unavailable",
                        CompanionHealth {
                            ok: false,
                            protocol: COMPANION_PROTOCOL_VERSION.to_owned(),
                            state: "unavailable".to_owned(),
                            proof,
                        },
                    ),
                };
            let body = serde_json::to_vec(&health)?;
            send_http_response(
                &mut stream,
                status_code,
                status_text,
                cors_origin.as_deref(),
                &[],
                Some(&body),
            )
            .await?;
        }
        ("POST", "/v1/rpc") => {
            if !verify_bearer_auth(
                head.authorization.as_deref(),
                &state.bearer_token,
                &state.auth_hmac_key,
            ) {
                send_error_response(
                    &mut stream,
                    401,
                    "Unauthorized",
                    cors_origin.as_deref(),
                    "unauthorized",
                    "missing or invalid bearer token",
                    &[("WWW-Authenticate", "Bearer")],
                )
                .await?;
                return Ok(());
            }
            if !is_json_content_type(head.content_type.as_deref()) {
                send_error_response(
                    &mut stream,
                    415,
                    "Unsupported Media Type",
                    cors_origin.as_deref(),
                    "unsupported_media_type",
                    "Content-Type must be application/json",
                    &[],
                )
                .await?;
                return Ok(());
            }
            let Some(content_len) = head.content_length else {
                send_error_response(
                    &mut stream,
                    411,
                    "Length Required",
                    cors_origin.as_deref(),
                    "length_required",
                    "Content-Length header is required",
                    &[],
                )
                .await?;
                return Ok(());
            };
            if content_len == 0 {
                send_error_response(
                    &mut stream,
                    400,
                    "Bad Request",
                    cors_origin.as_deref(),
                    "bad_request",
                    "RPC request body must not be empty",
                    &[],
                )
                .await?;
                return Ok(());
            }

            let body_start = header_end + 4;
            let already_read = raw.len().saturating_sub(body_start);
            if already_read > content_len {
                send_error_response(
                    &mut stream,
                    400,
                    "Bad Request",
                    cors_origin.as_deref(),
                    "bad_request",
                    "request body exceeded declared Content-Length",
                    &[],
                )
                .await?;
                return Ok(());
            }

            let mut body_buf = Zeroizing::new(vec![0u8; content_len]);
            body_buf[..already_read].copy_from_slice(&raw[body_start..]);
            raw.zeroize();
            if already_read < content_len {
                let read_rest = tokio::time::timeout(
                    COMPANION_IO_TIMEOUT,
                    stream.read_exact(&mut body_buf[already_read..]),
                )
                .await;
                if !matches!(read_rest, Ok(Ok(_))) {
                    send_error_response(
                        &mut stream,
                        400,
                        "Bad Request",
                        cors_origin.as_deref(),
                        "bad_request",
                        "incomplete or timed out request body",
                        &[],
                    )
                    .await?;
                    return Ok(());
                }
            }

            let opened = open_companion_body(
                &state.seal_key,
                &body_buf,
                &companion_request_aad(state.listener),
            );
            body_buf.zeroize();
            let Some((request_nonce, plaintext)) = opened else {
                send_error_response(
                    &mut stream,
                    400,
                    "Bad Request",
                    cors_origin.as_deref(),
                    "bad_request",
                    "RPC body must be sealed to this companion's bearer token",
                    &[],
                )
                .await?;
                return Ok(());
            };
            let mut req: AgentRequest = match serde_json::from_slice(&plaintext) {
                Ok(req) => req,
                Err(err) => {
                    drop(plaintext);
                    send_error_response(
                        &mut stream,
                        400,
                        "Bad Request",
                        cors_origin.as_deref(),
                        "bad_request",
                        &format!("invalid AgentRequest JSON: {err}"),
                        &[],
                    )
                    .await?;
                    return Ok(());
                }
            };
            drop(plaintext);

            let mut resp = match state.backend.dispatch(req.clone()).await {
                Ok(resp) => resp,
                Err(err) => AgentResponse::Error {
                    code: err.code(),
                    message: err.to_string(),
                },
            };
            req.zeroize();

            let resp_bytes = Zeroizing::new(serde_json::to_vec(&resp)?);
            resp.zeroize();
            let (_, sealed) = seal_companion_body(
                &state.seal_key,
                &companion_response_aad(state.listener, &request_nonce),
                &resp_bytes,
            );
            let sealed_body = serde_json::to_vec(&CompanionSealedBody { sealed })?;
            send_http_response(
                &mut stream,
                200,
                "OK",
                cors_origin.as_deref(),
                &[],
                Some(&sealed_body),
            )
            .await?;
        }
        (_, "/v1/health") => {
            send_error_response(
                &mut stream,
                405,
                "Method Not Allowed",
                cors_origin.as_deref(),
                "method_not_allowed",
                "only GET or OPTIONS is allowed on /v1/health",
                &[("Allow", "GET, OPTIONS")],
            )
            .await?;
        }
        (_, "/v1/rpc") => {
            send_error_response(
                &mut stream,
                405,
                "Method Not Allowed",
                cors_origin.as_deref(),
                "method_not_allowed",
                "only POST or OPTIONS is allowed on /v1/rpc",
                &[("Allow", "POST, OPTIONS")],
            )
            .await?;
        }
        _ => {
            send_error_response(
                &mut stream,
                404,
                "Not Found",
                cors_origin.as_deref(),
                "not_found",
                "unknown companion route",
                &[],
            )
            .await?;
        }
    }

    Ok(())
}

fn verify_bearer_auth(
    auth_header: Option<&str>,
    expected_token: &str,
    hmac_key: &[u8; 32],
) -> bool {
    let Some(header) = auth_header else {
        return false;
    };
    let Some(provided) = header.strip_prefix("Bearer ") else {
        return false;
    };
    let Ok(mut expected_mac) = <Hmac<Sha256>>::new_from_slice(hmac_key) else {
        return false;
    };
    expected_mac.update(expected_token.as_bytes());
    let expected_tag: Zeroizing<[u8; 32]> =
        Zeroizing::new(expected_mac.finalize().into_bytes().into());

    let Ok(mut provided_mac) = <Hmac<Sha256>>::new_from_slice(hmac_key) else {
        return false;
    };
    provided_mac.update(provided.as_bytes());
    provided_mac.verify_slice(expected_tag.as_slice()).is_ok()
}

fn is_json_content_type(ct: Option<&str>) -> bool {
    let Some(raw) = ct else {
        return false;
    };
    let media_type = raw.split(';').next().map_or_default(str::trim);
    media_type.eq_ignore_ascii_case("application/json")
}

async fn send_error_response(
    stream: &mut TcpStream,
    status_code: u16,
    status_text: &str,
    cors_origin: Option<&str>,
    error: &str,
    message: &str,
    extra_headers: &[(&str, &str)],
) -> Result<()> {
    let body = serde_json::to_vec(&HttpErrorBody { error, message })?;
    send_http_response(
        stream,
        status_code,
        status_text,
        cors_origin,
        extra_headers,
        Some(&body),
    )
    .await
}

async fn send_http_response(
    stream: &mut TcpStream,
    status_code: u16,
    status_text: &str,
    cors_origin: Option<&str>,
    extra_headers: &[(&str, &str)],
    body: Option<&[u8]>,
) -> Result<()> {
    use std::fmt::Write as _;

    let body_len = body.map_or(0, <[u8]>::len);
    let mut head = String::with_capacity(256);
    let _ = write!(head, "HTTP/1.1 {status_code} {status_text}\r\n");
    head.push_str("Cache-Control: no-store\r\n");
    head.push_str("X-Content-Type-Options: nosniff\r\n");
    head.push_str("Connection: close\r\n");
    if let Some(origin) = cors_origin {
        let _ = write!(head, "Access-Control-Allow-Origin: {origin}\r\n");
        head.push_str("Vary: Origin\r\n");
    }
    for (k, v) in extra_headers {
        let _ = write!(head, "{k}: {v}\r\n");
    }
    if body.is_some() {
        head.push_str("Content-Type: application/json; charset=utf-8\r\n");
    }
    let _ = write!(head, "Content-Length: {body_len}\r\n\r\n");

    let mut payload = Zeroizing::new(Vec::with_capacity(head.len() + body_len));
    payload.extend_from_slice(head.as_bytes());
    if let Some(bytes) = body {
        payload.extend_from_slice(bytes);
    }
    stream.write_all(&payload).await?;
    stream.flush().await?;
    let _ = stream.shutdown().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn spawn_limited_bridge(limits: CompanionLimits) -> (SocketAddr, watch::Sender<bool>) {
        let server = CompanionBridgeServer::connect_to_agent(
            CompanionBridgeConfig::new(),
            "/nonexistent/dern-agent.sock",
        )
        .await
        .unwrap();
        let addr = server.addr();
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        tokio::spawn(server.serve_with_limits(shutdown_rx, limits));
        (addr, shutdown_tx)
    }

    #[tokio::test]
    async fn trickled_request_head_is_cut_off_at_one_deadline() {
        let head_timeout = Duration::from_millis(300);
        let (addr, _shutdown) = spawn_limited_bridge(CompanionLimits {
            max_connections: 4,
            head_timeout,
        })
        .await;
        let stream = TcpStream::connect(addr).await.unwrap();
        let (mut reader, mut writer) = stream.into_split();
        let started = tokio::time::Instant::now();
        // Each byte arrives well inside the old per-read timeout.
        let trickle = tokio::spawn(async move {
            for byte in b"GET /v1/health HTTP/1.1\r\nHost: localhost\r\n" {
                if writer.write_all(&[*byte]).await.is_err() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        });
        let mut response = [0u8; 64];
        let read = tokio::time::timeout(Duration::from_secs(5), reader.read(&mut response))
            .await
            .expect("server closes a trickled head at its deadline")
            .unwrap();
        assert!(response[..read].starts_with(b"HTTP/1.1 408"));
        assert!(started.elapsed() < Duration::from_secs(2));
        trickle.abort();
    }

    #[tokio::test]
    async fn connections_over_the_cap_are_closed_until_a_slot_frees() {
        let (addr, _shutdown) = spawn_limited_bridge(CompanionLimits {
            max_connections: 2,
            head_timeout: Duration::from_secs(30),
        })
        .await;
        let first = TcpStream::connect(addr).await.unwrap();
        let _second = TcpStream::connect(addr).await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;

        let mut third = TcpStream::connect(addr).await.unwrap();
        let mut buffer = [0u8; 16];
        let closed = tokio::time::timeout(Duration::from_secs(2), third.read(&mut buffer))
            .await
            .expect("an over-cap connection is closed at once");
        assert!(matches!(closed, Ok(0) | Err(_)));

        drop(first);
        tokio::time::sleep(Duration::from_millis(100)).await;
        let mut fourth = TcpStream::connect(addr).await.unwrap();
        fourth
            .write_all(b"GET /v1/health HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .await
            .unwrap();
        let mut response = Vec::new();
        tokio::time::timeout(Duration::from_secs(5), fourth.read_to_end(&mut response))
            .await
            .unwrap()
            .unwrap();
        assert!(response.starts_with(b"HTTP/1.1 503"));
    }

    #[test]
    fn cors_policy_rejects_wildcards_null_and_spoofed_loopback_hosts() {
        assert!(
            CompanionBridgeConfig::new()
                .with_allowed_origins(["*"])
                .validate()
                .is_err()
        );
        assert!(
            CompanionBridgeConfig::new()
                .with_allowed_origins(["http://localhost:*"])
                .validate()
                .is_err()
        );
        assert!(
            CompanionBridgeConfig::new()
                .with_allowed_origins(["http://localhost:8080/path"])
                .validate()
                .is_err()
        );
        assert!(
            CompanionBridgeConfig::new()
                .with_bind_addr(SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0))
                .validate()
                .is_err()
        );

        let default_policy = CompanionBridgeConfig::new().validate().unwrap();
        assert_eq!(
            default_policy
                .validate_origin("http://localhost:8080")
                .unwrap(),
            "http://localhost:8080"
        );
        assert_eq!(
            default_policy
                .validate_origin("http://127.0.0.1:3000")
                .unwrap(),
            "http://127.0.0.1:3000"
        );
        assert_eq!(
            default_policy.validate_origin("http://[::1]:5173").unwrap(),
            "http://[::1]:5173"
        );

        for bad in [
            "*",
            "null",
            "http://localhost",
            "http://localhost:0",
            "http://localhost:8080/",
            "http://localhost.evil.com:8080",
            "http://127.0.0.1.nip.io:8080",
            "https://evil.example",
            "http://user@localhost:8080",
            "http://localhost:8080?x=1",
        ] {
            assert!(
                default_policy.validate_origin(bad).is_err(),
                "expected origin {bad:?} to be rejected"
            );
        }

        let explicit = CompanionBridgeConfig::new()
            .with_allowed_origins(["http://localhost:4200"])
            .validate()
            .unwrap();
        assert_eq!(
            explicit.validate_origin("http://localhost:4200").unwrap(),
            "http://localhost:4200"
        );
        assert!(explicit.validate_origin("http://localhost:8080").is_err());
    }

    #[test]
    fn loopback_host_header_validation_blocks_dns_rebinding() {
        assert!(is_loopback_host_header("localhost"));
        assert!(is_loopback_host_header("localhost:8080"));
        assert!(is_loopback_host_header("127.0.0.1:4200"));
        assert!(is_loopback_host_header("[::1]:5173"));
        assert!(!is_loopback_host_header("evil.example:8080"));
        assert!(!is_loopback_host_header("localhost.evil.example:8080"));
        assert!(!is_loopback_host_header("127.0.0.1:0"));
        assert!(!is_loopback_host_header(""));
    }

    #[test]
    fn server_proof_binds_token_listener_and_nonce() {
        let nonce = [7u8; 32];
        let v4: SocketAddr = "127.0.0.1:4100".parse().unwrap();
        let v6: SocketAddr = "[::1]:4100".parse().unwrap();
        let proof = companion_server_proof("token-a", v4, &nonce);
        assert_eq!(proof, companion_server_proof("token-a", v4, &nonce));
        assert_ne!(proof, companion_server_proof("token-b", v4, &nonce));
        assert_ne!(proof, companion_server_proof("token-a", v4, &[8u8; 32]));
        // A relay on the other loopback family or port cannot reuse it.
        assert_ne!(proof, companion_server_proof("token-a", v6, &nonce));
        assert_ne!(
            proof,
            companion_server_proof("token-a", "127.0.0.1:4101".parse().unwrap(), &nonce)
        );
        assert_eq!(BASE64_URL.decode(&proof).unwrap().len(), 32);
        // Shared with the Flutter web client's test, so both sides agree.
        assert_eq!(proof, "Ny8YY7lqdCPSEZeJ4uttZx7yPb8JpKKBrmNgMYq4Bvk");
        assert_eq!(
            companion_server_proof("token-a", v6, &nonce),
            "wa6FSON81rbtPgVaYgeULi88EgtNjJxyg9E8H3IVqrg"
        );
    }

    #[test]
    fn sealed_bodies_bind_token_listener_and_request() {
        let listener: SocketAddr = "127.0.0.1:4100".parse().unwrap();
        let request = br#"{"op":"unlock","method":{"passphrase":"keyring-passphrase"}}"#;
        let (request_nonce, body) = companion_seal_request("token-a", listener, request);
        assert!(!body.contains("keyring-passphrase"));

        // Only the companion holding the token on that listener opens it.
        let key = companion_seal_key("token-a");
        let (opened_nonce, opened) =
            open_companion_body(&key, body.as_bytes(), &companion_request_aad(listener)).unwrap();
        assert_eq!(opened_nonce, request_nonce);
        assert_eq!(opened.as_slice(), request);
        assert!(
            open_companion_body(
                &companion_seal_key("token-b"),
                body.as_bytes(),
                &companion_request_aad(listener)
            )
            .is_none()
        );
        assert!(
            open_companion_body(
                &key,
                body.as_bytes(),
                &companion_request_aad("[::1]:4100".parse().unwrap())
            )
            .is_none()
        );
        assert!(open_companion_body(&key, br#"{"op":"status"}"#, &[]).is_none());

        // The reply is bound to the request it answers.
        let (_, sealed) = seal_companion_body(
            &key,
            &companion_response_aad(listener, &request_nonce),
            br#"{"status":"ok"}"#,
        );
        let reply = serde_json::to_vec(&CompanionSealedBody { sealed }).unwrap();
        assert_eq!(
            companion_open_response("token-a", listener, &request_nonce, &reply)
                .unwrap()
                .as_slice(),
            br#"{"status":"ok"}"#
        );
        assert!(companion_open_response("token-a", listener, &[0u8; 24], &reply).is_err());
        assert!(companion_open_response("token-b", listener, &request_nonce, &reply).is_err());
    }

    #[test]
    fn sealed_body_format_matches_the_flutter_client() {
        // Shared with the Flutter web client's test, so both sides agree.
        assert_eq!(
            dern_core::encoding::hex(companion_seal_key("token-a").expose()),
            "72b932a1ef08e56263fc8facc2a1f7453b74abfa308b459db9630bfd9724380e"
        );
        let listener: SocketAddr = "127.0.0.1:4100".parse().unwrap();
        let sealed_by_client = br#"{"sealed":"CQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJwuIaojXm2B_mKahYmfhpXJEgvLs2qzQQpECSw5qKJQ"}"#;
        let (nonce, plaintext) = open_companion_body(
            &companion_seal_key("token-a"),
            sealed_by_client,
            &companion_request_aad(listener),
        )
        .unwrap();
        assert_eq!(nonce, [9u8; COMPANION_SEAL_NONCE_BYTES]);
        assert_eq!(plaintext.as_slice(), br#"{"op":"status"}"#);
    }

    #[test]
    fn proof_nonce_parsing_is_strict() {
        let nonce = [1u8; 32];
        let encoded = BASE64_URL.encode(nonce);
        assert_eq!(parse_proof_nonce(None), Ok(None));
        assert_eq!(
            parse_proof_nonce(Some(&format!("nonce={encoded}"))),
            Ok(Some(nonce.to_vec()))
        );
        assert!(parse_proof_nonce(Some("")).is_err());
        assert!(parse_proof_nonce(Some("other=abc")).is_err());
        assert!(parse_proof_nonce(Some(&format!("nonce={encoded}&x=1"))).is_err());
        assert!(
            parse_proof_nonce(Some(&format!("nonce={}", BASE64_URL.encode([1u8; 8])))).is_err()
        );
        assert!(
            parse_proof_nonce(Some(&format!("nonce={}", BASE64_URL.encode([1u8; 65])))).is_err()
        );
    }

    #[test]
    fn bearer_auth_checks_exact_token_only() {
        let token = "abcDEF0123456789_-";
        let key = [0x42u8; 32];
        assert!(verify_bearer_auth(
            Some("Bearer abcDEF0123456789_-"),
            token,
            &key
        ));
        assert!(!verify_bearer_auth(None, token, &key));
        assert!(!verify_bearer_auth(
            Some("bearer abcDEF0123456789_-"),
            token,
            &key
        ));
        assert!(!verify_bearer_auth(
            Some("Bearer abcDEF0123456789_- "),
            token,
            &key
        ));
        assert!(!verify_bearer_auth(Some("Bearer wrong"), token, &key));
    }
}
