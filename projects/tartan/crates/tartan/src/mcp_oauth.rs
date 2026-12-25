//! A single pre-registered public MCP client and optional repository restriction.
//!
//! Redeeming a consent's code creates an MCP session in the identity actor, whose secret is the
//! client's refresh token: it survives restarts and deploys, slides its expiry on use and ends
//! when its person ends it from their session list. Authorization codes and the access, API and
//! Git tokens are short-lived and in memory: a restart revokes them, and the client refreshes.
use crate::git_sign_in;
use crate::repo_rights::known_repo;
use crate::{
    Access, ApiError, GatewayState, Principal,
    access::PrincipalKind,
    auth::{percent_encode, random_secret, sha256_hex},
    client_ip::{RateLimiter, bucket, client_ip},
};
use axum::{
    Form, Json, Router,
    extract::{ConnectInfo, Extension, OriginalUri, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{Html, IntoResponse, Redirect, Response},
    routing::{any, get, post},
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tartan_forge::{NodeInfo, NodePath, identity_handle};
use tartan_identity_api::{
    Authenticate, Authenticated, CreateMcpSession, Credential, CredentialKind, MCP_SESSION_PREFIX,
};
use tracing::Instrument as _;

const CLIENT: &str = "tartan-mcp";
const EXCHANGE: &str = "urn:ietf:params:oauth:grant-type:token-exchange";
const REFRESH: &str = "refresh_token";
pub(crate) const ACCESS: &str = "urn:ietf:params:oauth:token-type:access_token";
pub(crate) const READ: &str = "repo:read";
pub(crate) const WRITE: &str = "repo:write";
/// The prefix of the short-lived API tokens the MCP OAuth token exchange issues.
pub(crate) const API_PREFIX: &str = "tartan_oauth_api_";
/// The prefix of the MCP access tokens clients present to `/mcp`.
pub(crate) const MCP_PREFIX: &str = "tartan_oauth_mcp_";

/// Maximum concurrent live grants per browser session subject before the subject's oldest
/// grant is evicted, preventing one caller from exhausting the store.
const MAX_GRANTS_PER_SUBJECT: usize = 64;
/// Global ceiling on live grants in memory; oldest entries of the heaviest subject are evicted
/// once reached so memory stays strictly bounded without denying other users.
const MAX_TOTAL_GRANTS: usize = 8_192;

/// Backing store for ephemeral OAuth authorization codes and derived access tokens.
pub(crate) trait OAuthGrantStore: Send + Sync {
    /// Stores `grant` keyed by its SHA-256 hex digest, scoped to `subject` (session hash).
    fn insert(
        &self,
        key_hash: String,
        subject: String,
        grant: Grant,
        expires: i64,
        now: i64,
    ) -> Result<(), ApiError>;

    /// Looks up a live access grant matching `aud`.
    fn get_access(&self, key_hash: &str, aud: Audience, now: i64) -> Option<User>;

    /// Atomically consumes a live authorization code.
    fn take_code(&self, key_hash: &str, now: i64) -> Option<(User, String, String)>;
}

struct GrantTable {
    next_seq: u64,
    entries: HashMap<String, Entry>,
}

/// In-memory grant store with per-subject caps and bounded global eviction.
pub(crate) struct InMemoryGrantStore {
    max_per_subject: usize,
    max_total: usize,
    table: Mutex<GrantTable>,
}

impl InMemoryGrantStore {
    pub(crate) fn new() -> Self {
        Self::with_limits(MAX_GRANTS_PER_SUBJECT, MAX_TOTAL_GRANTS)
    }

    pub(crate) fn with_limits(max_per_subject: usize, max_total: usize) -> Self {
        Self {
            max_per_subject: max_per_subject.max(1),
            max_total: max_total.max(1),
            table: Mutex::new(GrantTable {
                next_seq: 0,
                entries: HashMap::new(),
            }),
        }
    }

    fn evict_oldest_for_subject(entries: &mut HashMap<String, Entry>, subject: &str) -> bool {
        let oldest = entries
            .iter()
            .filter(|(_, entry)| entry.subject == subject)
            .min_by_key(|(_, entry)| entry.seq)
            .map(|(k, _)| k.clone());
        if let Some(key) = oldest {
            entries.remove(&key);
            true
        } else {
            false
        }
    }

    fn evict_global(entries: &mut HashMap<String, Entry>) {
        // Evict the oldest entry of the subject holding the most grants so heavy issuers bear
        // eviction pressure before lighter callers.
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for entry in entries.values() {
            *counts.entry(entry.subject.as_str()).or_insert(0) += 1;
        }
        let heaviest = counts
            .into_iter()
            .max_by_key(|(_, count)| *count)
            .map(|(subject, _)| subject.to_owned());
        if let Some(subject) = heaviest
            && Self::evict_oldest_for_subject(entries, &subject)
        {
            return;
        }
        if let Some(oldest) = entries
            .iter()
            .min_by_key(|(_, entry)| entry.seq)
            .map(|(k, _)| k.clone())
        {
            entries.remove(&oldest);
        }
    }
}

impl OAuthGrantStore for InMemoryGrantStore {
    fn insert(
        &self,
        key_hash: String,
        subject: String,
        grant: Grant,
        expires: i64,
        now: i64,
    ) -> Result<(), ApiError> {
        let mut table = self.table.lock().unwrap_or_else(|e| e.into_inner());
        table.entries.retain(|_, entry| entry.expires > now);

        let mut subject_count = table
            .entries
            .values()
            .filter(|entry| entry.subject == subject)
            .count();
        while subject_count >= self.max_per_subject {
            if !Self::evict_oldest_for_subject(&mut table.entries, &subject) {
                break;
            }
            subject_count -= 1;
        }
        while table.entries.len() >= self.max_total {
            Self::evict_global(&mut table.entries);
        }

        let seq = table.next_seq;
        table.next_seq = table.next_seq.wrapping_add(1);
        table.entries.insert(
            key_hash,
            Entry {
                subject,
                grant,
                expires,
                seq,
            },
        );
        Ok(())
    }

    fn get_access(&self, key_hash: &str, aud: Audience, now: i64) -> Option<User> {
        let mut table = self.table.lock().unwrap_or_else(|e| e.into_inner());
        let expired = table
            .entries
            .get(key_hash)
            .is_some_and(|entry| entry.expires <= now);
        if expired {
            table.entries.remove(key_hash);
            return None;
        }
        match table.entries.get(key_hash).map(|e| &e.grant) {
            Some(Grant::Access(user, actual)) if *actual == aud => Some(user.clone()),
            _ => None,
        }
    }

    fn take_code(&self, key_hash: &str, now: i64) -> Option<(User, String, String)> {
        let mut table = self.table.lock().unwrap_or_else(|e| e.into_inner());
        let valid_code = matches!(
            table.entries.get(key_hash),
            Some(Entry {
                grant: Grant::Code(..),
                expires,
                ..
            }) if *expires > now
        );
        if !valid_code {
            if table
                .entries
                .get(key_hash)
                .is_some_and(|entry| entry.expires <= now)
            {
                table.entries.remove(key_hash);
            }
            return None;
        }
        match table.entries.remove(key_hash) {
            Some(Entry {
                grant: Grant::Code(user, challenge, redirect),
                ..
            }) => Some((user, challenge, redirect)),
            _ => None,
        }
    }
}

pub(crate) struct Server {
    pub(crate) repo: Option<NodePath>,
    pub(crate) webhooks: Option<crate::mcp_server::webhooks::Webhooks>,
    pub(crate) guidance: Option<String>,
    redirects: Vec<Callback>,
    grants: Arc<dyn OAuthGrantStore>,
    register_limit: RateLimiter,
    authorize_limit: RateLimiter,
    token_limit: RateLimiter,
    mcp_limit: RateLimiter,
}

/// Whether `url` leads to the person's own computer: a loopback address, or `localhost`, which
/// Claude Code, Cursor and Gemini CLI listen on although RFC 8252 section 8.3 advises against it.
fn is_local(url: &reqwest::Url) -> bool {
    url.scheme() == "http" && matches!(url.host_str(), Some("127.0.0.1" | "[::1]" | "localhost"))
}

/// An address the deployment lets a sign-in return to.
struct Callback(reqwest::Url);

impl Callback {
    fn parse(address: &str) -> anyhow::Result<Self> {
        let url = reqwest::Url::parse(address)?;
        anyhow::ensure!(
            url.as_str() == address
                && url.has_host()
                && url.username().is_empty()
                && url.password().is_none()
                && url.fragment().is_none()
                && url.query().is_none()
                && url.port() != Some(0)
                && (url.scheme() == "https" || is_local(&url)),
            "invalid MCP redirect URI"
        );
        Ok(Self(url))
    }

    /// Whether `redirect` is this address. A local one without a port admits every port, because
    /// a program on the person's computer listens on whichever is free (RFC 8252 section 7.3);
    /// everything else about the address is still compared exactly.
    fn admits(&self, redirect: &str) -> bool {
        if self.0.as_str() == redirect {
            return true;
        }
        if !is_local(&self.0) || self.0.port().is_some() {
            return false;
        }
        let Ok(mut url) = reqwest::Url::parse(redirect) else {
            return false;
        };
        // Only the spelling a browser keeps: 127.1 or an encoded path is another address here.
        url.as_str() == redirect
            && url.port().is_some_and(|port| port != 0)
            && url.set_port(None).is_ok()
            && url == self.0
    }
}

impl Access {
    /// Enable MCP OAuth with an optional repository restriction and the trusted public-client
    /// callbacks, separated by commas or whitespace. Each is matched exactly, except that a local
    /// one without a port admits any port.
    pub fn enable_mcp(&mut self, repo: Option<&str>, redirects: &str) -> anyhow::Result<()> {
        let path = repo.map(str::parse).transpose()?;
        let urls = redirects
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|r| !r.is_empty())
            .map(Callback::parse)
            .collect::<anyhow::Result<Vec<_>>>()?;
        anyhow::ensure!(
            !urls.is_empty(),
            "at least one MCP redirect URI is required"
        );
        let clock = self.config.clock.clone();
        self.mcp = Some(Server {
            repo: path,
            webhooks: None,
            guidance: None,
            redirects: urls,
            grants: Arc::new(InMemoryGrantStore::new()),
            register_limit: RateLimiter::new(20, 3_000, clock.clone()),
            authorize_limit: RateLimiter::new(30, 2_000, clock.clone()),
            token_limit: RateLimiter::new(60, 1_000, clock.clone()),
            mcp_limit: RateLimiter::new(120, 500, clock),
        });
        Ok(())
    }
}

/// A claim by an MCP implementation. This is never an authorization identity.
/// Only reviewed product names and numeric releases can leave this boundary.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ReportedClient {
    pub name: String,
    pub version: Option<String>,
}

impl ReportedClient {
    pub(crate) fn parse(info: &serde_json::Value) -> Option<Self> {
        let name = info.get("name")?.as_str()?;
        if !tartan_forge::provenance::product(name) {
            return None;
        }
        let version = info
            .get("version")
            .and_then(|v| v.as_str())
            .filter(|v| tartan_forge::provenance::release(v));
        Some(Self {
            name: name.into(),
            version: version.map(str::to_owned),
        })
    }
}

type Clients = Arc<Mutex<std::collections::VecDeque<(String, ReportedClient)>>>;

impl User {
    /// The table belongs to one access grant. A new initialize never relabels
    /// another connection, even when both use the very same bearer.
    pub(crate) fn initialize_client(&self, info: &serde_json::Value) -> Option<String> {
        let client = ReportedClient::parse(info)?;
        let id = random_secret()?;
        let mut clients = self.clients.lock().ok()?;
        if clients.len() >= 16 {
            clients.pop_front();
        }
        clients.push_back((sha256_hex(&id), client));
        Some(id)
    }

    pub(crate) fn select_client(&mut self, id: Option<&str>) {
        self.reported = id.filter(|id| id.len() == 43).and_then(|id| {
            let hash = sha256_hex(id);
            self.clients
                .lock()
                .ok()?
                .iter()
                .find(|(key, _)| key == &hash)
                .map(|(_, v)| v.clone())
        });
    }
}

#[derive(Clone)]
pub(crate) struct User {
    clients: Clients,
    pub(crate) reported: Option<ReportedClient>,
    session: String,            // only the SHA-256 of the credential's secret
    credential: CredentialKind, // a browser session for a code, an MCP session afterwards
    pub(crate) restriction: Option<(NodePath, String)>,
    pub(crate) write: bool,
    until: i64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Audience {
    Mcp,
    Api,
    Git,
}

#[derive(Clone)]
pub(crate) enum Grant {
    Code(User, String, String),
    Access(User, Audience),
}

struct Entry {
    subject: String,
    grant: Grant,
    expires: i64,
    seq: u64,
}

/// Authenticated MCP caller resolved directly in-process from an MCP OAuth bearer token.
#[derive(Clone)]
pub(crate) struct McpSession {
    pub(crate) user: User,
    pub(crate) principal: Principal,
    pub(crate) session_id: String,
}

/// A short-lived Git-only bearer grant minted for `get_git_credentials`.
pub(crate) struct GitCredentialGrant {
    pub(crate) access_token: String,
    pub(crate) expires_in: i64,
    pub(crate) scope: &'static str,
}

fn now(state: &GatewayState) -> i64 {
    state.access.config.clock.now_ms()
}
pub(crate) fn origin(state: &GatewayState) -> &str {
    state.access.config.public_url.origin()
}
pub(crate) fn server(state: &GatewayState) -> Result<&Server, ApiError> {
    state
        .access
        .mcp
        .as_ref()
        .ok_or_else(|| ApiError::NotFound("MCP OAuth".into()))
}
fn random() -> Result<String, ApiError> {
    random_secret().ok_or_else(|| {
        tracing::error!("random source unavailable while minting OAuth secret");
        ApiError::Unavailable(anyhow::anyhow!("random source unavailable"))
    })
}
fn invalid() -> ApiError {
    ApiError::BadRequest("invalid OAuth request".into())
}
fn forbidden() -> ApiError {
    ApiError::Forbidden("insufficient repository rights or scope".into())
}
fn error(code: &str) -> Response {
    (StatusCode::BAD_REQUEST, Json(json!({"error":code}))).into_response()
}

fn client_key(
    state: &GatewayState,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: &HeaderMap,
) -> String {
    let ip = client_ip(
        peer.map(|Extension(ConnectInfo(addr))| addr.ip()),
        headers,
        &state.access.config.trusted_proxies,
    );
    bucket(ip)
}

fn check_limit(
    limiter: &RateLimiter,
    key: &str,
    endpoint: &'static str,
    message: &str,
) -> Result<(), ApiError> {
    limiter.take(key).map_err(|retry_after| {
        tracing::warn!(%key, endpoint, retry_after, "{message}");
        tartan_telemetry::metrics().record_mcp_request(
            endpoint,
            None,
            "rate_limited",
            Duration::ZERO,
        );
        ApiError::TooManyRequests {
            message: message.to_owned(),
            retry_after,
        }
    })
}

pub(crate) fn check_mcp_rate_limit(
    state: &GatewayState,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: &HeaderMap,
) -> Result<(), ApiError> {
    let auth = server(state)?;
    let key = client_key(state, peer, headers);
    check_limit(
        &auth.mcp_limit,
        &key,
        "mcp",
        "too many MCP requests; retry later",
    )
}

/// Validates that `secret` has `prefix` followed by 43 URL-safe base64 characters.
pub(crate) fn is_valid_oauth_token(secret: &str, prefix: &str) -> bool {
    let Some(suffix) = secret.strip_prefix(prefix) else {
        return false;
    };
    suffix.len() == 43
        && suffix
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

impl Server {
    fn allows(&self, redirect: &str) -> bool {
        self.redirects.iter().any(|r| r.admits(redirect))
    }

    fn insert(
        &self,
        key: &str,
        subject: &str,
        grant: Grant,
        expires: i64,
        now: i64,
    ) -> Result<(), ApiError> {
        self.grants
            .insert(sha256_hex(key), subject.to_owned(), grant, expires, now)
    }

    fn access(&self, secret: &str, aud: Audience, now: i64) -> Result<User, ApiError> {
        self.grants
            .get_access(&sha256_hex(secret), aud, now)
            .ok_or(ApiError::Unauthorized)
    }

    fn mint_grant(
        &self,
        user: User,
        aud: Audience,
        now: i64,
    ) -> Result<Option<GitCredentialGrant>, ApiError> {
        let (prefix, lifetime) = match aud {
            Audience::Mcp => ("mcp", 1800),
            Audience::Api => ("api", 60),
            Audience::Git => ("git", 300),
        };
        let secret = format!("tartan_oauth_{prefix}_{}", random()?);
        debug_assert!(aud != Audience::Api || secret.starts_with(API_PREFIX));
        let expires = user.until.min(now + lifetime * 1000);
        if expires <= now {
            return Ok(None);
        }
        let scope = if user.write {
            "repo:read repo:write"
        } else {
            READ
        };
        let subject = user.session.clone();
        self.insert(&secret, &subject, Grant::Access(user, aud), expires, now)?;
        Ok(Some(GitCredentialGrant {
            access_token: secret,
            expires_in: (expires - now) / 1000,
            scope,
        }))
    }

    fn issue(
        &self,
        user: User,
        aud: Audience,
        now: i64,
        refresh: Option<String>,
    ) -> Result<Response, ApiError> {
        let Some(grant) = self.mint_grant(user, aud, now)? else {
            return Ok(error("invalid_grant"));
        };
        let mut response = json!({
            "access_token": grant.access_token,
            "token_type": "Bearer",
            "expires_in": grant.expires_in,
            "scope": grant.scope,
        });
        if let Some(refresh) = refresh {
            response["refresh_token"] = refresh.into();
        }
        if aud == Audience::Api {
            response["issued_token_type"] = ACCESS.into();
        }
        Ok(Json(response).into_response())
    }
}

pub(crate) async fn authenticate(
    state: &GatewayState,
    session: &str,
    kind: CredentialKind,
) -> Result<Authenticated, ApiError> {
    // Bypass the normal credential cache so ending the session also
    // invalidates every derived grant on the next use.
    identity_handle(&state.client)?
        .send(Authenticate {
            secret_sha256: session.to_owned(),
            kind,
        })
        .await?
        .ok_or(ApiError::Unauthorized)
}

async fn current(
    state: &GatewayState,
    session: &str,
    kind: CredentialKind,
) -> Result<Principal, ApiError> {
    let principal = state
        .access
        .principal(authenticate(state, session, kind).await?);
    if !principal.rights.read {
        return Err(forbidden());
    }
    Ok(principal)
}

fn narrow_mcp_principal(mut principal: Principal, user: &User) -> Principal {
    narrow(
        &mut principal,
        user.write,
        user.restriction.as_ref().map(|(path, _)| path),
    );
    principal
}

pub(crate) fn narrow(principal: &mut Principal, write: bool, repo: Option<&NodePath>) {
    principal.reach.change &= write;
    principal.rights.write &= write;
    // Only an owner's agent participates everywhere; anybody else's where `access` says so.
    principal.rights.participate &= principal.rights.write;
    principal.rights.admin = false;
    principal.kind = PrincipalKind::Token {
        id: CLIENT.to_owned(),
        repos: repo.map(|path| vec![path.to_string()]),
        tool_grant: None,
    };
}

/// Resolves an MCP bearer token directly in-process without an intermediate token exchange.
#[tracing::instrument(name = "mcp.oauth.authenticate", skip_all)]
pub(crate) async fn authenticate_mcp(
    state: &GatewayState,
    secret: &str,
) -> Result<McpSession, ApiError> {
    if !is_valid_oauth_token(secret, MCP_PREFIX) {
        return Err(ApiError::Unauthorized);
    }
    let user = server(state)?.access(secret, Audience::Mcp, now(state))?;
    let principal = current(state, &user.session, user.credential).await?;
    let session_id = principal
        .session_id()
        .ok_or(ApiError::Unauthorized)?
        .to_owned();
    let principal = narrow_mcp_principal(principal, &user);
    Ok(McpSession {
        user,
        principal,
        session_id,
    })
}

/// Resolves `path` to a repository node while enforcing any fixed-repository installation
/// restriction pinned on `session` or the server.
pub(crate) async fn resolve_mcp_repo(
    state: &GatewayState,
    session: &McpSession,
    path: &NodePath,
) -> Result<NodeInfo, ApiError> {
    if server(state)?
        .repo
        .as_ref()
        .is_some_and(|allowed| allowed != path)
    {
        return Err(forbidden());
    }
    if session
        .user
        .restriction
        .as_ref()
        .is_some_and(|(allowed, _)| allowed != path)
    {
        return Err(forbidden());
    }
    let repo = state.tree.repo(&state.client, path).await?;
    if session
        .user
        .restriction
        .as_ref()
        .is_some_and(|(_, id)| id != &repo.id)
    {
        return Err(forbidden());
    }
    known_repo(state, &session.principal, &repo).await?;
    Ok(repo)
}

/// Mints a short-lived Git-only bearer token directly in-process for `repo`.
#[tracing::instrument(name = "mcp.oauth.issue_git_credentials", skip_all, fields(repository = %repo.path, push))]
pub(crate) async fn issue_git_credentials(
    state: &GatewayState,
    user: &User,
    principal: &Principal,
    repo: &NodeInfo,
    push: bool,
) -> Result<GitCredentialGrant, ApiError> {
    let here = known_repo(state, principal, repo).await?;
    if push && !here.may(&crate::git_proxy::PUSH) {
        return Err(forbidden());
    }
    let at = now(state);
    let ttl = if push { 120_000 } else { 300_000 };
    tracing::info!(
        repository = %repo.path,
        account = %principal.account,
        push,
        "minted Git credentials"
    );
    let mut git_user = user.clone();
    // Freeze the selected claim at issuance. No connection table on Git grants.
    git_user.clients = Clients::default();
    git_user.restriction = Some((repo.path.clone(), repo.id.clone()));
    git_user.write = push;
    git_user.until = git_user.until.min(at + ttl);
    server(state)?
        .mint_grant(git_user, Audience::Git, at)?
        .ok_or(ApiError::Unauthorized)
}

// A fixed-repository installation pins its grants to the original path and repository identity.
// Every Git grant has this restriction even in an account-wide installation.
async fn bound(
    state: &GatewayState,
    user: &User,
    path: &NodePath,
) -> Result<(Principal, NodeInfo), ApiError> {
    let principal =
        narrow_mcp_principal(current(state, &user.session, user.credential).await?, user);
    if user
        .restriction
        .as_ref()
        .is_some_and(|(allowed, _)| allowed != path)
    {
        return Err(forbidden());
    }
    let repo = state.tree.repo(&state.client, path).await?;
    if user
        .restriction
        .as_ref()
        .is_some_and(|(_, id)| id != &repo.id)
    {
        return Err(forbidden());
    }
    known_repo(state, &principal, &repo).await?;
    Ok((principal, repo))
}

/// Called only after admission of this Git push. Never forward a credential.
pub(crate) fn push_marker(state: &GatewayState, secret: &str) -> Option<String> {
    if !tartan_forge::provenance::enabled() {
        return None;
    }
    let at = now(state);
    let user = server(state).ok()?.access(secret, Audience::Git, at).ok()?;
    let client = user.reported.as_ref();
    Some(format!(
        ";mcp={at},{},{}",
        client.map_or("", |c| c.name.as_str()),
        client.and_then(|c| c.version.as_deref()).unwrap_or("")
    ))
}

/// The principal of an MCP Git token for the repository `repo_id` at `path`, as it is outside
/// one: the caller checks what it may do there.
pub(crate) async fn git(
    state: &GatewayState,
    secret: &str,
    path: &NodePath,
    repo_id: &str,
    push: bool,
) -> Result<Principal, ApiError> {
    let auth = server(state)?;
    let user = auth.access(secret, Audience::Git, now(state))?;
    let principal = current(state, &user.session, user.credential).await?;
    if !matches!(&user.restriction, Some((allowed,id)) if allowed==path && id==repo_id)
        || (push && !user.write)
    {
        return Err(forbidden());
    }
    Ok(narrow_mcp_principal(principal, &user))
}

/// The principal of an MCP API token on the tree API: the signed-in account's current rights,
/// narrowed to the granted scope and never administration. A fixed-repository installation
/// limits it to that repository. The `/-/api` middleware admits it only for repository reads,
/// renders and extension tool calls.
pub(crate) async fn principal(state: &GatewayState, secret: &str) -> Result<Principal, ApiError> {
    let user = server(state)?.access(secret, Audience::Api, now(state))?;
    let principal = current(state, &user.session, user.credential).await?;
    Ok(narrow_mcp_principal(principal, &user))
}

pub(crate) fn routes() -> Router<GatewayState> {
    Router::new()
        .route("/.well-known/oauth-authorization-server", get(metadata))
        .route("/.well-known/oauth-protected-resource/mcp", get(protected))
        .route("/mcp", any(crate::mcp_server::handle))
        .route("/-/oauth/register", post(register))
        .route("/-/oauth/authorize", get(consent).post(approve))
        .route("/-/oauth/token", post(token))
        .route("/-/oauth/api/repo", get(repository))
        .route("/-/oauth/api/git-credentials", post(git_credentials))
        .layer(axum::extract::DefaultBodyLimit::max(65536))
        .layer(axum::middleware::map_response(oauth_headers))
}

async fn oauth_headers(mut response: Response) -> Response {
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        header::HeaderValue::from_static("same-origin"),
    );
    response
}

async fn metadata(State(state): State<GatewayState>) -> Result<Json<serde_json::Value>, ApiError> {
    server(&state)?;
    let issuer = origin(&state);
    Ok(Json(json!({
        "issuer": issuer,
        "registration_endpoint": format!("{issuer}/-/oauth/register"),
        "authorization_endpoint": format!("{issuer}/-/oauth/authorize"),
        "token_endpoint": format!("{issuer}/-/oauth/token"),
        "response_types_supported": ["code"],
        "grant_types_supported": ["authorization_code",REFRESH,EXCHANGE],
        "code_challenge_methods_supported": ["S256"],
        "scopes_supported": [READ,WRITE],
        "token_endpoint_auth_methods_supported": ["none"],
        "authorization_response_iss_parameter_supported": true
    })))
}

async fn protected(State(state): State<GatewayState>) -> Result<Json<serde_json::Value>, ApiError> {
    server(&state)?;
    Ok(Json(json!({
        "resource":format!("{}/mcp",origin(&state)),
        "authorization_servers":[origin(&state)],
        "scopes_supported":[READ,WRITE],
        "bearer_methods_supported":["header"]
    })))
}

#[derive(Deserialize)]
struct Registration {
    redirect_uris: Vec<String>,
    token_endpoint_auth_method: Option<String>,
    response_types: Option<Vec<String>>,
    grant_types: Option<Vec<String>>,
}

// This gateway admits one public client. Registering an approved callback
// again returns the same public identifier, with no client secret, so nothing
// is stored and authorization checks the callback against the same list.
// Never fetch supplied metadata URLs or render caller-supplied branding.
async fn register(
    State(state): State<GatewayState>,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    Json(req): Json<Registration>,
) -> Result<Response, ApiError> {
    let started = Instant::now();
    let span = tracing::info_span!("mcp.oauth.register", outcome = tracing::field::Empty);
    let _entered = span.enter();
    let auth = server(&state)?;
    check_limit(
        &auth.register_limit,
        &client_key(&state, peer, &headers),
        "oauth/register",
        "too many OAuth registration requests; retry later",
    )?;
    // Cursor and VS Code register local and web callbacks together: the answer names those the
    // client may use (RFC 7591 section 3.2.1).
    let redirects: Vec<&String> = req
        .redirect_uris
        .iter()
        .filter(|uri| auth.allows(uri))
        .collect();
    if redirects.is_empty() || req.redirect_uris.len() > 8 {
        span.record("outcome", "invalid_redirect_uri");
        tartan_telemetry::metrics().record_mcp_request(
            "oauth/register",
            None,
            "invalid",
            started.elapsed(),
        );
        return Ok(error("invalid_redirect_uri"));
    }
    if req
        .token_endpoint_auth_method
        .as_deref()
        .is_some_and(|m| m != "none")
        || req.response_types.is_some_and(|types| types != ["code"])
        || req
            .grant_types
            .is_some_and(|types| !types.iter().any(|g| g == "authorization_code"))
    {
        span.record("outcome", "invalid_client_metadata");
        tartan_telemetry::metrics().record_mcp_request(
            "oauth/register",
            None,
            "invalid",
            started.elapsed(),
        );
        return Ok(error("invalid_client_metadata"));
    }
    span.record("outcome", "ok");
    tartan_telemetry::metrics().record_mcp_request("oauth/register", None, "ok", started.elapsed());
    Ok((
        StatusCode::CREATED,
        Json(json!({
            "client_id":CLIENT,
            "redirect_uris":redirects,
            "token_endpoint_auth_method":"none",
            "grant_types":["authorization_code",REFRESH],
            "response_types":["code"],
            "scope":"repo:read repo:write"
        })),
    )
        .into_response())
}

#[derive(Deserialize)]
struct Authorization {
    client_id: String,
    redirect_uri: String,
    resource: String,
    response_type: String,
    code_challenge: String,
    code_challenge_method: String,
    state: String,
    scope: Option<String>,
}
impl Authorization {
    fn validate(&self, state: &GatewayState) -> Result<bool, ApiError> {
        let scope = self.scope.as_deref().unwrap_or(READ);
        if self.client_id != CLIENT
            || !server(state)?.allows(&self.redirect_uri)
            || self.resource != format!("{}/mcp", origin(state))
            || self.response_type != "code"
            || self.code_challenge_method != "S256"
            || self.code_challenge.len() != 43
            || URL_SAFE_NO_PAD.decode(&self.code_challenge).is_err()
            || self.state.is_empty()
            || self.state.len() > 1024
            || !matches!(
                scope,
                "repo:read" | "repo:read repo:write" | "repo:write repo:read"
            )
        {
            return Err(invalid());
        }
        Ok(scope.contains(WRITE))
    }
}

async fn consent(
    State(state): State<GatewayState>,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
    Query(q): Query<Authorization>,
) -> Result<Response, ApiError> {
    let span = tracing::info_span!("mcp.oauth.consent");
    async move {
        let auth = server(&state)?;
        check_limit(
            &auth.authorize_limit,
            &client_key(&state, peer, &headers),
            "oauth/authorize",
            "too many OAuth authorization requests; retry later",
        )?;
        let write = q.validate(&state)?;
        let sign_in = || {
            Ok(Redirect::to(&format!(
                "/-/sign-in?return_to={}",
                percent_encode(&uri.to_string())
            ))
            .into_response())
        };
        let Some(cookie) = state.access.session_secret(&headers) else {
            return sign_in();
        };
        let principal = match current(
            &state,
            &sha256_hex(cookie),
            CredentialKind::BrowserSession,
        )
        .await
        {
            Err(ApiError::Unauthorized) => return sign_in(),
            result => result?,
        };
        let rights = if write {
            "read, call extension tools, push Git branches and open drafts, as far as you may"
        } else {
            "read, clone and call read-only extension tools"
        };
        let account = escape(&principal.account);
        let redirect = reqwest::Url::parse(&q.redirect_uri).map_err(|_| invalid())?;
        let (who, warning) = requester(&redirect);
        let page = format!(
            r#"<!doctype html><title>Connect to Tartan</title><main><h1>{who} wants access to Tartan</h1>
    <p>As {account}, allow it to {rights} in <strong>{}</strong>? It stays connected until you end its session in your settings.</p>
    <p>{warning}</p>
    <form method="post"><button name="decision" value="allow">Allow</button>
    <button name="decision" value="deny">Deny</button></form></main>"#,
            auth.repo.as_ref().map_or_else(
                || "all repositories you can access on this forge".to_owned(),
                ToString::to_string
            )
        );
        Ok((
            [(
                header::CONTENT_SECURITY_POLICY,
                "default-src 'none'; frame-ancestors 'none'; base-uri 'none'",
            )],
            Html(page),
        )
            .into_response())
    }
    .instrument(span)
    .await
}

/// The fixed-repository restriction of this installation, pinned to the repository's identity.
async fn restriction(
    state: &GatewayState,
    auth: &Server,
) -> Result<Option<(NodePath, String)>, ApiError> {
    Ok(match &auth.repo {
        Some(path) => Some((path.clone(), state.tree.repo(&state.client, path).await?.id)),
        None => None,
    })
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Who the consent page says is asking, and what to check before allowing it. Only the callback
/// is known: the name a client registers is its own claim, so the page never shows it.
fn requester(redirect: &reqwest::Url) -> (String, String) {
    let host = escape(redirect.host_str().unwrap_or_default());
    if !is_local(redirect) {
        return (
            host.clone(),
            format!(
                "Access goes to <strong>{host}</strong>. Allow it only if you started this sign-in there."
            ),
        );
    }
    let port = redirect.port_or_known_default().unwrap_or_default();
    (
        "A program on your computer".to_owned(),
        format!(
            "Access goes to <strong>{host}, port {port}</strong>. Tartan can't check which program \
             this is. Allow it only if you started this sign-in just now."
        ),
    )
}

/// How the session list names an MCP session: by where the client's callback leads.
fn device(redirect: &str) -> String {
    let url = reqwest::Url::parse(redirect).ok();
    if url.as_ref().is_some_and(is_local) {
        return "Program on your computer".to_owned();
    }
    let host = url
        .as_ref()
        .and_then(reqwest::Url::host_str)
        .unwrap_or("unknown client");
    format!("MCP connector ({host})")
}

#[derive(Deserialize)]
struct Decision {
    decision: String,
}
async fn approve(
    State(state): State<GatewayState>,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    Query(q): Query<Authorization>,
    Form(form): Form<Decision>,
) -> Result<Response, ApiError> {
    let started = Instant::now();
    let span = tracing::info_span!("mcp.oauth.approve", outcome = tracing::field::Empty);
    let span_inner = span.clone();
    async move {
        let auth = server(&state)?;
        check_limit(
            &auth.authorize_limit,
            &client_key(&state, peer, &headers),
            "oauth/authorize",
            "too many OAuth authorization requests; retry later",
        )?;
        let write = q.validate(&state)?;
        if let Some(response) = state.access.check_origin(&headers) {
            span_inner.record("outcome", "csrf_rejected");
            tartan_telemetry::metrics().record_mcp_request(
                "oauth/authorize",
                None,
                "forbidden",
                started.elapsed(),
            );
            return Ok(response);
        }
        let mut target = reqwest::Url::parse(&q.redirect_uri).map_err(|_| invalid())?;
        target
            .query_pairs_mut()
            .append_pair("state", &q.state)
            .append_pair("iss", origin(&state));
        if form.decision != "allow" {
            target
                .query_pairs_mut()
                .append_pair("error", "access_denied");
            span_inner.record("outcome", "denied");
            tartan_telemetry::metrics().record_mcp_request(
                "oauth/authorize",
                None,
                "denied",
                started.elapsed(),
            );
            return Ok(Redirect::to(target.as_str()).into_response());
        }
        let session = sha256_hex(
            state
                .access
                .session_secret(&headers)
                .ok_or(ApiError::Unauthorized)?,
        );
        current(&state, &session, CredentialKind::BrowserSession).await?;
        let restriction = restriction(&state, auth).await?;
        let code = random()?;
        let at = now(&state);
        let user = User {
            clients: Clients::default(),
            reported: None,
            session: session.clone(),
            credential: CredentialKind::BrowserSession,
            restriction,
            write,
            until: at + 60000,
        };
        auth.insert(
            &code,
            &session,
            Grant::Code(user, q.code_challenge, q.redirect_uri.clone()),
            at + 60000,
            at,
        )?;
        target.query_pairs_mut().append_pair("code", &code);
        span_inner.record("outcome", "ok");
        tartan_telemetry::metrics().record_mcp_request(
            "oauth/authorize",
            None,
            "ok",
            started.elapsed(),
        );
        Ok(Redirect::to(target.as_str()).into_response())
    }
    .instrument(span)
    .await
}

#[derive(Deserialize)]
struct Token {
    grant_type: String,
    resource: Option<String>,
    client_id: Option<String>,
    code: Option<String>,
    redirect_uri: Option<String>,
    code_verifier: Option<String>,
    subject_token_type: Option<String>,
    subject_token: Option<String>,
    refresh_token: Option<String>,
    scope: Option<String>,
}
async fn token(
    State(state): State<GatewayState>,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    Form(req): Form<Token>,
) -> Result<Response, ApiError> {
    // `tt` exchanges its own sign-in for a Git token, on a forge without MCP too.
    if req.grant_type == EXCHANGE
        && let Some(subject) = req.subject_token.as_deref()
        && git_sign_in::is_cli_session(subject)
    {
        if req.subject_token_type.as_deref() != Some(ACCESS) {
            return Ok(error("invalid_request"));
        }
        let asked = git_sign_in::Exchange {
            subject,
            resource: req.resource.as_deref(),
            scope: req.scope.as_deref(),
        };
        return git_sign_in::exchange(&state, &client_key(&state, peer, &headers), asked).await;
    }
    let started = Instant::now();
    let grant_label = match req.grant_type.as_str() {
        "authorization_code" => "authorization_code",
        REFRESH => "refresh_token",
        EXCHANGE => "token_exchange",
        _ => "unsupported",
    };
    let span = tracing::info_span!(
        "mcp.oauth.token",
        grant_type = grant_label,
        outcome = tracing::field::Empty,
    );
    let span_inner = span.clone();
    async move {
        let auth = server(&state)?;
        check_limit(
            &auth.token_limit,
            &client_key(&state, peer, &headers),
            "oauth/token",
            "too many OAuth token requests; retry later",
        )?;
        let at = now(&state);
        let mcp_resource = format!("{}/mcp", origin(&state));
        // `carried` is the code's callback, or the refresh token being redeemed.
        let (user, aud, carried) = match req.grant_type.as_str() {
            "authorization_code" => {
                if req.client_id.as_deref() != Some(CLIENT)
                    || !req.redirect_uri.as_deref().is_some_and(|r| auth.allows(r))
                    || req.resource.as_deref() != Some(mcp_resource.as_str())
                {
                    span_inner.record("outcome", "invalid_grant");
                    tartan_telemetry::metrics().record_mcp_request(
                        "oauth/token",
                        Some(grant_label),
                        "denied",
                        started.elapsed(),
                    );
                    return Ok(error("invalid_grant"));
                }
                let key = sha256_hex(&req.code.unwrap_or_default());
                let Some((user, challenge, redirect)) = auth.grants.take_code(&key, at) else {
                    span_inner.record("outcome", "invalid_grant");
                    tartan_telemetry::metrics().record_mcp_request(
                        "oauth/token",
                        Some(grant_label),
                        "denied",
                        started.elapsed(),
                    );
                    return Ok(error("invalid_grant"));
                };
                let verifier = req.code_verifier.unwrap_or_default();
                if !(43..=128).contains(&verifier.len())
                    || !verifier
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
                    || URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())) != challenge
                    || req.redirect_uri.as_deref() != Some(redirect.as_str())
                {
                    span_inner.record("outcome", "invalid_grant");
                    tartan_telemetry::metrics().record_mcp_request(
                        "oauth/token",
                        Some(grant_label),
                        "denied",
                        started.elapsed(),
                    );
                    return Ok(error("invalid_grant"));
                }
                (user, Audience::Mcp, Some(redirect))
            }
            REFRESH => {
                let secret = req.refresh_token.unwrap_or_default();
                // A refresh may narrow the scope to repo:read, never widen it.
                let read_only = req.scope.as_deref().is_some_and(|scope| !scope.contains(WRITE));
                if req.client_id.as_deref() != Some(CLIENT)
                    || req
                        .resource
                        .as_deref()
                        .is_some_and(|resource| resource != mcp_resource)
                    || !is_valid_oauth_token(&secret, MCP_SESSION_PREFIX)
                {
                    span_inner.record("outcome", "invalid_grant");
                    tartan_telemetry::metrics().record_mcp_request(
                        "oauth/token",
                        Some(grant_label),
                        "denied",
                        started.elapsed(),
                    );
                    return Ok(error("invalid_grant"));
                }
                let session = sha256_hex(&secret);
                let mcp_write =
                    match authenticate(&state, &session, CredentialKind::McpSession).await {
                        Ok(Authenticated {
                            credential: Credential::Session { mcp_write, .. },
                            ..
                        }) => mcp_write,
                        Ok(_) | Err(ApiError::Unauthorized) => {
                            span_inner.record("outcome", "invalid_grant");
                            tartan_telemetry::metrics().record_mcp_request(
                                "oauth/token",
                                Some(grant_label),
                                "denied",
                                started.elapsed(),
                            );
                            return Ok(error("invalid_grant"));
                        }
                        Err(e) => return Err(e),
                    };
                let user = User {
                    clients: Clients::default(),
                    reported: None,
                    session,
                    credential: CredentialKind::McpSession,
                    restriction: restriction(&state, auth).await?,
                    write: mcp_write && !read_only,
                    until: i64::MAX,
                };
                (user, Audience::Mcp, Some(secret))
            }
            EXCHANGE => {
                if req.resource.as_deref()
                    != Some(format!("{}/-/oauth/api", origin(&state)).as_str())
                    || req.subject_token_type.as_deref() != Some(ACCESS)
                {
                    span_inner.record("outcome", "invalid_target");
                    tartan_telemetry::metrics().record_mcp_request(
                        "oauth/token",
                        Some(grant_label),
                        "denied",
                        started.elapsed(),
                    );
                    return Ok(error("invalid_target"));
                }
                let Ok(user) =
                    auth.access(&req.subject_token.unwrap_or_default(), Audience::Mcp, at)
                else {
                    span_inner.record("outcome", "invalid_grant");
                    tartan_telemetry::metrics().record_mcp_request(
                        "oauth/token",
                        Some(grant_label),
                        "denied",
                        started.elapsed(),
                    );
                    return Ok(error("invalid_grant"));
                };
                (user, Audience::Api, None)
            }
            _ => {
                span_inner.record("outcome", "unsupported_grant_type");
                tartan_telemetry::metrics().record_mcp_request(
                    "oauth/token",
                    Some(grant_label),
                    "invalid",
                    started.elapsed(),
                );
                return Ok(error("unsupported_grant_type"));
            }
        };
        let principal = match current(&state, &user.session, user.credential).await {
            Ok(principal) => principal,
            Err(ApiError::Unauthorized | ApiError::Forbidden(_) | ApiError::NotFound(_)) => {
                span_inner.record("outcome", "invalid_grant");
                tartan_telemetry::metrics().record_mcp_request(
                    "oauth/token",
                    Some(grant_label),
                    "denied",
                    started.elapsed(),
                );
                return Ok(error("invalid_grant"));
            }
            Err(e) => {
                tracing::error!(error = %e, "failed to verify browser session during OAuth token issuance");
                span_inner.record("outcome", "error");
                tartan_telemetry::metrics().record_mcp_request(
                    "oauth/token",
                    Some(grant_label),
                    "error",
                    started.elapsed(),
                );
                return Err(e);
            }
        };
        // Redeeming a code turns the consent into an MCP session whose secret is the refresh
        // token. A refresh hands the same refresh token back.
        let (user, refresh) = match (user.credential, carried) {
            (CredentialKind::BrowserSession, Some(redirect)) => {
                let created = identity_handle(&state.client)?
                    .send(CreateMcpSession {
                        account: principal.account.clone(),
                        device: Some(device(&redirect)),
                        write: user.write,
                    })
                    .await?;
                let user = User {
                    clients: Clients::default(),
                    reported: None,
                    session: sha256_hex(&created.secret),
                    credential: CredentialKind::McpSession,
                    restriction: user.restriction,
                    write: user.write,
                    until: i64::MAX,
                };
                (user, Some(created.secret))
            }
            (_, refresh) => (user, refresh),
        };
        let issued = auth.issue(user, aud, now(&state), refresh);
        let outcome = match &issued {
            Ok(resp) if resp.status().is_success() => "ok",
            Ok(_) => "denied",
            Err(_) => "error",
        };
        span_inner.record("outcome", outcome);
        tartan_telemetry::metrics().record_mcp_request(
            "oauth/token",
            Some(grant_label),
            outcome,
            started.elapsed(),
        );
        issued
    }
    .instrument(span)
    .await
}

async fn api(
    state: &GatewayState,
    headers: &HeaderMap,
) -> Result<(User, Principal, NodeInfo), ApiError> {
    let secret = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .ok_or(ApiError::Unauthorized)?;
    let user = server(state)?.access(secret, Audience::Api, now(state))?;
    let path = match headers.get("x-tartan-repository") {
        Some(name) => name
            .to_str()
            .map_err(|_| invalid())?
            .parse::<NodePath>()
            .map_err(|_| invalid())?,
        None => server(state)?.repo.clone().ok_or_else(invalid)?,
    };
    let (principal, repo) = bound(state, &user, &path).await?;
    Ok((user, principal, repo))
}

async fn repository(
    State(state): State<GatewayState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let (_, _, repo) = api(&state, &headers).await?;
    Ok(Json(crate::tree_routes::node_view(&repo)).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Credentials {
    push: bool,
}

/// Mints a Git-only token for one repository, for clients with plain `git` and no runner.
/// The token reaches the caller, so it is short-lived: two minutes to push, five to read.
async fn git_credentials(
    State(state): State<GatewayState>,
    headers: HeaderMap,
    Json(request): Json<Credentials>,
) -> Result<Response, ApiError> {
    let (user, principal, repo) = api(&state, &headers).await?;
    let grant = match issue_git_credentials(&state, &user, &principal, &repo, request.push).await {
        Ok(grant) => grant,
        Err(ApiError::Unauthorized) => return Ok(error("invalid_grant")),
        Err(err) => return Err(err),
    };
    Ok(Json(json!({
        "access_token": grant.access_token,
        "token_type": "Bearer",
        "expires_in": grant.expires_in,
        "scope": grant.scope,
    }))
    .into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_user(session: &str) -> User {
        User {
            clients: Clients::default(),
            reported: None,
            session: session.to_owned(),
            credential: CredentialKind::McpSession,
            restriction: None,
            write: true,
            until: 100_000,
        }
    }

    #[test]
    fn client_claims_need_the_matching_grant_and_connection() {
        let mut user = sample_user("alice");
        let one = user
            .initialize_client(&json!({"name":"codex","version":"1.2.3"}))
            .expect("Codex connection");
        let two = user
            .initialize_client(&json!({"name":"cursor","version":"token:private"}))
            .expect("Cursor connection");
        let mut other = sample_user("alice");
        other.select_client(Some(&one));
        assert!(other.reported.is_none());
        user.select_client(Some(&one));
        let issued = user.clone();
        user.select_client(Some(&two));
        let selected = user.reported.as_ref().expect("selected Cursor connection");
        assert_eq!(selected.name, "cursor");
        assert!(selected.version.is_none());
        assert_eq!(
            issued
                .reported
                .as_ref()
                .expect("frozen Codex claim")
                .version
                .as_deref(),
            Some("1.2.3")
        );
        user.select_client(None);
        assert!(user.reported.is_none());
        assert!(
            user.initialize_client(&json!({"name":"token:tartan-mcp"}))
                .is_none()
        );
    }

    #[test]
    fn grant_store_enforces_per_subject_cap_without_starving_others() {
        let store = InMemoryGrantStore::with_limits(2, 10);
        for i in 0..4 {
            store
                .insert(
                    format!("k-a-{i}"),
                    "subj-a".to_owned(),
                    Grant::Access(sample_user("subj-a"), Audience::Mcp),
                    50_000,
                    1_000,
                )
                .expect("insert for subj-a");
        }
        // Only the newest 2 grants for subj-a survive; oldest 2 were evicted.
        assert!(store.get_access("k-a-0", Audience::Mcp, 1_000).is_none());
        assert!(store.get_access("k-a-1", Audience::Mcp, 1_000).is_none());
        assert!(store.get_access("k-a-2", Audience::Mcp, 1_000).is_some());
        assert!(store.get_access("k-a-3", Audience::Mcp, 1_000).is_some());

        // Another subject is completely unaffected by subj-a's churn.
        store
            .insert(
                "k-b-0".to_owned(),
                "subj-b".to_owned(),
                Grant::Access(sample_user("subj-b"), Audience::Mcp),
                50_000,
                1_000,
            )
            .expect("insert for subj-b");
        assert!(store.get_access("k-b-0", Audience::Mcp, 1_000).is_some());
    }

    #[test]
    fn grant_store_evicts_heaviest_subject_at_global_limit() {
        let store = InMemoryGrantStore::with_limits(3, 4);
        for i in 0..3 {
            store
                .insert(
                    format!("heavy-{i}"),
                    "heavy".to_owned(),
                    Grant::Access(sample_user("heavy"), Audience::Mcp),
                    50_000,
                    1_000,
                )
                .expect("heavy insert");
        }
        store
            .insert(
                "light-0".to_owned(),
                "light".to_owned(),
                Grant::Access(sample_user("light"), Audience::Mcp),
                50_000,
                1_000,
            )
            .expect("light insert");
        // Table is at capacity (4). Adding a new subject evicts heavy's oldest, not light's.
        store
            .insert(
                "new-0".to_owned(),
                "new".to_owned(),
                Grant::Access(sample_user("new"), Audience::Mcp),
                50_000,
                1_000,
            )
            .expect("new insert");
        assert!(store.get_access("heavy-0", Audience::Mcp, 1_000).is_none());
        assert!(store.get_access("light-0", Audience::Mcp, 1_000).is_some());
        assert!(store.get_access("new-0", Audience::Mcp, 1_000).is_some());
    }

    #[test]
    fn grant_store_enforces_expiry_audience_and_one_time_codes() {
        let store = InMemoryGrantStore::new();
        store
            .insert(
                "code-1".to_owned(),
                "s1".to_owned(),
                Grant::Code(sample_user("s1"), "chal".into(), "https://cb".into()),
                2_000,
                1_000,
            )
            .expect("insert code");
        // Code cannot be used as an access token.
        assert!(store.get_access("code-1", Audience::Mcp, 1_500).is_none());
        // Consumed exactly once.
        assert!(store.take_code("code-1", 1_500).is_some());
        assert!(store.take_code("code-1", 1_500).is_none());

        store
            .insert(
                "tok-1".to_owned(),
                "s1".to_owned(),
                Grant::Access(sample_user("s1"), Audience::Mcp),
                2_000,
                1_000,
            )
            .expect("insert token");
        assert!(store.get_access("tok-1", Audience::Api, 1_500).is_none());
        assert!(store.get_access("tok-1", Audience::Mcp, 1_500).is_some());
        assert!(store.get_access("tok-1", Audience::Mcp, 2_000).is_none());
    }

    #[test]
    fn oauth_token_format_validation() {
        let good = format!("{MCP_PREFIX}{}", "a".repeat(43));
        assert!(is_valid_oauth_token(&good, MCP_PREFIX));
        assert!(!is_valid_oauth_token(&good, API_PREFIX));
        assert!(!is_valid_oauth_token("tartan_pat_fixture", MCP_PREFIX));
        assert!(!is_valid_oauth_token(
            &format!("{MCP_PREFIX}{}", "a".repeat(42)),
            MCP_PREFIX
        ));
        assert!(!is_valid_oauth_token(
            &format!("{MCP_PREFIX}{}!", "a".repeat(42)),
            MCP_PREFIX
        ));
    }

    #[test]
    fn a_local_callback_without_a_port_admits_any_port_and_nothing_else() {
        let local = Callback::parse("http://127.0.0.1/callback").expect("local");
        for admitted in [
            "http://127.0.0.1/callback",
            "http://127.0.0.1:1/callback",
            "http://127.0.0.1:40575/callback",
            "http://127.0.0.1:65535/callback",
        ] {
            assert!(local.admits(admitted), "{admitted}");
        }
        for refused in [
            "http://127.0.0.1:0/callback",
            "http://127.0.0.1:40575/",
            "http://127.0.0.1:40575/callback/",
            "http://127.0.0.1:40575/callback/x",
            "http://127.0.0.1:40575/x/../callback",
            "http://127.0.0.1:40575/%63allback",
            "http://127.0.0.1:40575/callback?next=x",
            "http://127.0.0.1:40575/callback#x",
            "http://me@127.0.0.1:40575/callback",
            "http://me:pw@127.0.0.1:40575/callback",
            "https://127.0.0.1:40575/callback",
            "http://127.1:40575/callback",
            "http://2130706433:40575/callback",
            "http://127.0.0.2:40575/callback",
            "http://0.0.0.0:40575/callback",
            "http://localhost:40575/callback",
            "http://[::1]:40575/callback",
            "http://192.168.1.2:40575/callback",
            "http://127.0.0.1.evil.example:40575/callback",
            "http://127.0.0.1@evil.example:40575/callback",
            "http://evil.example/callback",
            "cursor://anysphere.cursor-mcp/oauth/callback",
            " http://127.0.0.1:40575/callback",
            "",
        ] {
            assert!(!local.admits(refused), "{refused}");
        }
        for (listed, admitted, refused) in [
            (
                "http://localhost/oauth/callback",
                "http://localhost:7777/oauth/callback",
                "http://localhost.evil.example:7777/oauth/callback",
            ),
            (
                "http://[::1]/callback",
                "http://[::1]:7777/callback",
                "http://[::2]:7777/callback",
            ),
            (
                "http://127.0.0.1/",
                "http://127.0.0.1:33418/",
                "http://127.0.0.1:33418/callback",
            ),
            // With a port, or on the web, only the address itself.
            (
                "http://127.0.0.1:5555/callback",
                "http://127.0.0.1:5555/callback",
                "http://127.0.0.1:5556/callback",
            ),
            (
                "https://client.example/callback",
                "https://client.example/callback",
                "https://client.example:8443/callback",
            ),
        ] {
            let callback = Callback::parse(listed).expect(listed);
            assert!(callback.admits(admitted), "{admitted}");
            assert!(!callback.admits(refused), "{refused}");
        }
    }

    #[test]
    fn only_web_and_local_callbacks_can_be_listed() {
        for refused in [
            "http://client.example/callback",
            "http://127.0.0.2/callback",
            "http://localhost:0/callback",
            "http://localhost.evil.example/callback",
            "http://127.0.0.1/callback?x=y",
            "http://me@localhost/callback",
            "cursor://anysphere.cursor-mcp/oauth/callback",
            "http://localhost",
        ] {
            assert!(Callback::parse(refused).is_err(), "{refused}");
        }
    }

    #[test]
    fn the_consent_page_says_where_access_goes() {
        let url = |address| reqwest::Url::parse(address).expect("a URL");
        let (who, warning) = requester(&url("https://claude.ai/api/mcp/auth_callback"));
        assert_eq!(who, "claude.ai");
        assert!(warning.contains("claude.ai"), "{warning}");
        let (who, warning) = requester(&url("http://localhost:63801/callback"));
        assert_eq!(who, "A program on your computer");
        assert!(warning.contains("localhost, port 63801"), "{warning}");
        assert_eq!(
            device("http://[::1]:7/callback"),
            "Program on your computer"
        );
        assert_eq!(
            device("https://claude.ai/api/mcp/auth_callback"),
            "MCP connector (claude.ai)"
        );
    }

    #[derive(Debug)]
    struct FixedClock(i64);
    impl tartan_forge::Clock for FixedClock {
        fn now_ms(&self) -> i64 {
            self.0
        }
        fn offset_ms(&self) -> i64 {
            0
        }
    }

    fn test_gateway_state() -> GatewayState {
        use crate::settings::{PublicUrl, PublicUrlRules};
        use rivetkit::client::{Client, ClientConfig};
        use std::sync::Arc;
        use tartan_atproto::{
            Mode,
            fetch::{FetchClient, FetchConfig},
            resolver::{ResolverConfig, VerifyingResolver},
        };
        use tartan_config::deployment::Readers;

        let clock: Arc<dyn tartan_forge::Clock> = Arc::new(FixedClock(1_700_000_000_000));
        let fetch = FetchClient::new(FetchConfig::new(Mode::Production)).expect("fetch");
        let resolver =
            VerifyingResolver::new(fetch, ResolverConfig::production().expect("resolver"));
        let mut access = Access::new(crate::AccessConfig {
            public_url: PublicUrl::parse("https://forge.example", PublicUrlRules::Production)
                .expect("public url"),
            client: None,
            oidc: Arc::new(crate::oidc::OidcProviders::none()),
            resolver,
            owners: vec![],
            readers: Readers::default(),
            participants: Readers::default(),
            trusted_proxies: vec![],
            clock,
        });
        access
            .enable_mcp(Some("acme/api"), "https://client.example/callback")
            .expect("enable mcp");
        let store: Arc<dyn object_store::ObjectStore> =
            Arc::new(object_store::memory::InMemory::new());
        GatewayState {
            client: Client::new(ClientConfig::new("http://127.0.0.1:1")),
            access: Arc::new(access),
            webhook_secret: Arc::from(b"secret".as_slice()),
            files: crate::extension_files::ExtensionFiles::new(store.clone()),
            registry: crate::RegistryStore::new(store),
            tree: Arc::default(),
            web_dir: None,
            imports: Arc::default(),
            ci_self_issuer: None,
            ci_job_signer: None,
            refused_crawlers: std::sync::Arc::default(),
        }
    }

    async fn spawn_mcp_http() -> (String, tokio::task::JoinHandle<()>) {
        let state = test_gateway_state();
        let app = routes().with_state(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        let handle = tokio::spawn(async move {
            let _ = axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await;
        });
        (format!("http://{addr}"), handle)
    }

    #[tokio::test]
    async fn mcp_http_enforces_origin_bearer_www_authenticate_and_rate_limits() {
        let (base, server_handle) = spawn_mcp_http().await;
        let http = reqwest::Client::new();

        // Discovery metadata sets Cache-Control: no-store.
        let meta = http
            .get(format!("{base}/.well-known/oauth-protected-resource/mcp"))
            .send()
            .await
            .expect("protected resource");
        assert_eq!(meta.status(), 200);
        assert_eq!(meta.headers()["cache-control"], "no-store");
        let meta_json: serde_json::Value = meta.json().await.expect("json");
        assert_eq!(meta_json["resource"], "https://forge.example/mcp");

        // Missing or non-MCP bearer returns 401 + WWW-Authenticate pointing at resource metadata.
        for req in [
            http.get(format!("{base}/mcp")),
            http.post(format!("{base}/mcp")),
            http.post(format!("{base}/mcp"))
                .bearer_auth("tartan_pat_fixture"),
        ] {
            let res = req.send().await.expect("mcp unauth");
            assert_eq!(res.status(), 401);
            assert!(
                res.headers()["www-authenticate"]
                    .to_str()
                    .expect("header")
                    .contains("https://forge.example/.well-known/oauth-protected-resource/mcp")
            );
        }

        // Browser Origin header is refused with 403.
        let origin_res = http
            .post(format!("{base}/mcp"))
            .header("Origin", "https://evil.example")
            .bearer_auth(format!("{MCP_PREFIX}{}", "a".repeat(43)))
            .send()
            .await
            .expect("origin check");
        assert_eq!(origin_res.status(), 403);

        // Duplicate Authorization headers are refused with 403.
        let dup_res = http
            .post(format!("{base}/mcp"))
            .header("Authorization", "Bearer one")
            .header("Authorization", "Bearer two")
            .send()
            .await
            .expect("dup auth check");
        assert_eq!(dup_res.status(), 403);

        // Rate limiting triggers 429 + Retry-After on /-/oauth/register after burst (20).
        let mut saw_429 = false;
        for _ in 0..25 {
            let res = http
                .post(format!("{base}/-/oauth/register"))
                .json(&json!({
                    "redirect_uris": ["https://client.example/callback"],
                    "token_endpoint_auth_method": "none"
                }))
                .send()
                .await
                .expect("register");
            if res.status() == 429 {
                assert!(res.headers().contains_key("retry-after"));
                saw_429 = true;
                break;
            }
            assert_eq!(res.status(), 201);
        }
        assert!(saw_429, "expected rate limit 429 on /-/oauth/register");

        // Rate limiting triggers 429 + Retry-After on /-/oauth/token after burst (60).
        let mut token_429 = false;
        for _ in 0..65 {
            let res = http
                .post(format!("{base}/-/oauth/token"))
                .form(&[
                    ("grant_type", "unsupported"),
                    ("resource", "https://forge.example/mcp"),
                ])
                .send()
                .await
                .expect("token");
            if res.status() == 429 {
                assert!(res.headers().contains_key("retry-after"));
                token_429 = true;
                break;
            }
        }
        assert!(token_429, "expected rate limit 429 on /-/oauth/token");

        server_handle.abort();
    }
}
