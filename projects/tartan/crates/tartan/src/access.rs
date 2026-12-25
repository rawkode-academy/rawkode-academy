//! Who is calling and what they may do (design D4, spec forge-access).
//!
//! [`authenticate`] runs on every `/-/api` route. It resolves the request to a principal: a
//! bearer `tartan_pat_` access token (an agent acting for an account) or `tartan_cli_` CLI
//! session, else the session cookie, else anonymous. It then checks the route's class against
//! the principal's rights, which are computed per request by matching the account's identity
//! references against the deployment configuration's `owners` and `readers`, and, for
//! cookie-authenticated writes, the `Origin` header.

use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::{Arc, Mutex};

use axum::extract::{FromRequestParts, MatchedPath, OriginalUri, RawPathParams, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use ipnet::IpNet;
use rivetkit::client::Client;
use sha2::{Digest, Sha256};
use tartan_atproto::resolver::VerifyingResolver;
use tartan_config::access::{BUILDS_READ, BUILDS_RUN, Permissions};
use tartan_config::deployment::{IdentityRef, Readers, matches_any};
use tartan_forge::{Caller, Clock, NodeKind, SignedIn, identity_handle};
use tartan_identity_api::{
    Authenticate, Authenticated, CLI_SESSION_PREFIX, Credential, CredentialKind, SessionKind,
    TOKEN_PREFIX, TokenScope, ToolGrant,
};

use crate::ApiError;
use crate::client_ip::{RateLimiter, client_address};
use crate::gateway::GatewayState;
use crate::oidc::OidcProviders;
use crate::repo_rights::{self, Reach};
use crate::settings::{PublicUrl, WebClient};
use crate::tree_routes::{self, ParsedTreeTarget, Resource, TreeTarget};

/// How long an answer about a credential is reused within one gateway process.
const CACHE_MS: i64 = 30_000;
/// Hard cap on positive credential cache entries per gateway process.
const CACHE_MAX_ENTRIES: usize = 10_000;

/// Cached positive credential entry with TTL and LRU sequence.
struct CachedAuth {
    authenticated: Authenticated,
    inserted_at: i64,
    last_used: u64,
}

#[derive(Default)]
struct CredentialCache {
    entries: HashMap<String, CachedAuth>,
    seq: u64,
}

impl CredentialCache {
    fn get(&mut self, key: &str, now: i64) -> Option<Authenticated> {
        let expired = self
            .entries
            .get(key)
            .is_some_and(|entry| now - entry.inserted_at >= CACHE_MS);
        if expired {
            self.entries.remove(key);
            return None;
        }
        self.seq = self.seq.wrapping_add(1);
        let seq = self.seq;
        let entry = self.entries.get_mut(key)?;
        entry.last_used = seq;
        Some(entry.authenticated.clone())
    }

    fn insert(&mut self, key: String, authenticated: Authenticated, now: i64, max_entries: usize) {
        self.seq = self.seq.wrapping_add(1);
        let seq = self.seq;
        let max_entries = max_entries.max(1);
        if !self.entries.contains_key(&key) && self.entries.len() >= max_entries {
            self.entries
                .retain(|_, entry| now - entry.inserted_at < CACHE_MS);
            if self.entries.len() >= max_entries {
                let target_len = max_entries - (max_entries / 10).max(1);
                let to_evict = self.entries.len().saturating_sub(target_len);
                let mut order: Vec<(u64, String)> = self
                    .entries
                    .iter()
                    .map(|(k, entry)| (entry.last_used, k.clone()))
                    .collect();
                if to_evict < order.len() {
                    order.select_nth_unstable_by_key(to_evict, |(used, _)| *used);
                }
                for (_, victim) in order.into_iter().take(to_evict) {
                    self.entries.remove(&victim);
                }
            }
        }
        self.entries.insert(
            key,
            CachedAuth {
                authenticated,
                inserted_at: now,
                last_used: seq,
            },
        );
    }

    fn retain(&mut self, mut predicate: impl FnMut(&Authenticated) -> bool) {
        self.entries
            .retain(|_, entry| predicate(&entry.authenticated));
    }

    fn remove(&mut self, key: &str) {
        self.entries.remove(key);
    }
}

/// What the gateway needs to sign people in and to authorize requests.
#[derive(Clone)]
pub struct AccessConfig {
    /// The browser-facing origin (`TARTAN_PUBLIC_URL`).
    pub public_url: PublicUrl,
    /// The ATProto link's OAuth client; `None` when the forge has no client keys.
    pub client: Option<WebClient>,
    /// The OpenID Connect providers people sign in with.
    pub oidc: Arc<OidcProviders>,
    /// The identity resolver, over the fetch-safe client.
    pub resolver: VerifyingResolver,
    /// The deployment configuration's owners.
    pub owners: Vec<IdentityRef>,
    /// The deployment configuration's readers.
    pub readers: Readers,
    /// The deployment configuration's participants, who also read.
    pub participants: Readers,
    /// Reverse proxies whose `X-Forwarded-For` gives the client address.
    pub trusted_proxies: Vec<IpNet>,
    /// The forge's clock.
    pub clock: Arc<dyn Clock>,
}

pub(crate) type ManifestKey = (String, String, String);

/// The gateway's sign-in and access state.
pub struct Access {
    pub(crate) mcp: Option<crate::mcp_oauth::Server>,
    /// The Git tokens of people signed in with `tt login`.
    pub(crate) git_sign_in: crate::git_sign_in::GitSignIn,
    pub(crate) config: AccessConfig,
    cache: Mutex<CredentialCache>,
    cache_max_entries: usize,
    /// Starting sign-ins, per client address.
    pub(crate) sign_ins: RateLimiter,
    /// `GET /-/api/people` lookups of DIDs not cached yet, per client address.
    pub(crate) people_lookups: RateLimiter,
    /// `POST /-/api/people/resolve`, per client address.
    pub(crate) resolves: RateLimiter,
    /// `POST /-/auth/cli/token`, per client address.
    pub(crate) cli_tokens: RateLimiter,
    /// `self` calls that insert a row or make the forge fetch, per principal account (design
    /// D4, *Route classes*): 600 an hour, bursts of 100.
    pub(crate) self_calls: RateLimiter,
    /// A participant's calls of `participate` tools and actions, per account: 120 an hour,
    /// bursts of 10 (spec forge-access, *Participation is rate-limited*).
    pub(crate) participation: RateLimiter,
    /// Every participant's `participate` calls together, forge-wide: 3,600 an hour, bursts of
    /// 200, so many accounts cannot flood the forge either.
    pub(crate) participation_total: RateLimiter,
    /// Unauthenticated guest calls to WASM extension `render`/`tools`, per client address:
    /// 60 a minute, bursts of 30.
    pub(crate) guest_extensions: RateLimiter,
    /// Unauthenticated guest calls to WASM extension `render`/`tools`, forge-wide:
    /// 300 a minute, bursts of 120.
    pub(crate) guest_extensions_total: RateLimiter,
    /// Registered manifests by (id, version, digest). Installations and caller rights are
    /// still looked up per request.
    pub(crate) manifests: Mutex<HashMap<ManifestKey, Arc<serde_json::Value>>>,
    /// DIDs whose background lookup is running, so each has at most one in flight.
    pub(crate) lookups: Mutex<std::collections::HashSet<String>>,
}

impl Access {
    /// Builds the access state from `config`.
    pub fn new(config: AccessConfig) -> Self {
        let clock = config.clock.clone();
        Self {
            config,
            mcp: None,
            git_sign_in: crate::git_sign_in::GitSignIn::new(clock.clone()),
            cache: Mutex::new(CredentialCache::default()),
            cache_max_entries: CACHE_MAX_ENTRIES,
            sign_ins: RateLimiter::new(30, 6_000, clock.clone()),
            people_lookups: RateLimiter::new(200, 500, clock.clone()),
            resolves: RateLimiter::new(30, 2_000, clock.clone()),
            cli_tokens: RateLimiter::new(10, 6_000, clock.clone()),
            self_calls: RateLimiter::new(100, 6_000, clock.clone()),
            participation: RateLimiter::new(10, 30_000, clock.clone()),
            participation_total: RateLimiter::new(200, 1_000, clock.clone()),
            guest_extensions: RateLimiter::new(30, 1_000, clock.clone()),
            guest_extensions_total: RateLimiter::new(120, 200, clock),
            manifests: Mutex::new(HashMap::new()),
            lookups: Mutex::new(std::collections::HashSet::new()),
        }
    }

    /// The session cookie's name: `__Host-` prefixed except over plain HTTP in development.
    pub(crate) fn session_cookie(&self) -> &'static str {
        if self.config.public_url.is_http() {
            "tartan_session"
        } else {
            "__Host-tartan_session"
        }
    }

    /// The pre-auth cookie's name (design D1, *Browser binding*).
    pub(crate) fn oauth_cookie(&self) -> &'static str {
        if self.config.public_url.is_http() {
            "tartan_oauth"
        } else {
            "__Host-tartan_oauth"
        }
    }

    /// The outcome cookie's name (design D1, *Outcome details*).
    pub(crate) fn outcome_cookie(&self) -> &'static str {
        if self.config.public_url.is_http() {
            "tartan_outcome"
        } else {
            "__Host-tartan_outcome"
        }
    }

    /// A `Set-Cookie` value for `name`, HttpOnly, SameSite=Lax, Path=/, Secure over HTTPS.
    pub(crate) fn cookie(&self, name: &str, value: &str, max_age: Option<u64>) -> HeaderValue {
        let mut cookie = format!("{name}={value}; HttpOnly; SameSite=Lax; Path=/");
        if !self.config.public_url.is_http() {
            cookie.push_str("; Secure");
        }
        if let Some(age) = max_age {
            cookie.push_str(&format!("; Max-Age={age}"));
        }
        HeaderValue::from_str(&cookie).unwrap_or_else(|_| HeaderValue::from_static(""))
    }

    /// A `Set-Cookie` value that clears `name`.
    pub(crate) fn clear_cookie(&self, name: &str) -> HeaderValue {
        self.cookie(name, "", Some(0))
    }

    /// The rights an account with these canonical identity references has now (design D4,
    /// *Rights*).
    pub fn rights_of<S: AsRef<str>>(&self, references: &[S]) -> Rights {
        if self.is_owner(references) {
            Rights::ALL
        } else if self.config.participants.admits(references) {
            Rights {
                read: true,
                participate: true,
                ..Rights::NONE
            }
        } else if self.config.readers.admits(references) {
            Rights {
                read: true,
                ..Rights::NONE
            }
        } else {
            Rights::NONE
        }
    }

    /// Whether an account with these canonical identity references is one of the owners.
    pub fn is_owner<S: AsRef<str>>(&self, references: &[S]) -> bool {
        matches_any(&self.config.owners, references)
    }

    /// The principal an authenticated credential gives: the account's rights, narrowed to a
    /// token's scopes.
    pub(crate) fn principal(&self, authenticated: Authenticated) -> Principal {
        let account_rights = self.rights_of(&authenticated.references);
        let owner = self.is_owner(&authenticated.references);
        let (kind, rights, reach) = match authenticated.credential {
            Credential::Session { id, kind, .. } => (
                PrincipalKind::Session { id, kind },
                account_rights,
                Reach::FULL,
            ),
            Credential::Token {
                id,
                scopes,
                repos,
                tool_grant,
            } => {
                // A grant never raises the credential's general access level. Verify
                // current account rights again even for tokens minted by an owner.
                let tool_grant =
                    tool_grant.filter(|_| account_rights.write && scopes == [TokenScope::Read]);
                (
                    PrincipalKind::Token {
                        id,
                        repos,
                        tool_grant,
                    },
                    account_rights.within(&scopes),
                    Reach {
                        read: scopes.contains(&TokenScope::Read),
                        change: scopes.contains(&TokenScope::Write),
                    },
                )
            }
        };
        Principal {
            account: authenticated.account,
            name: authenticated.name,
            did: authenticated.did,
            references: authenticated.references,
            kind,
            rights,
            owner,
            reach,
            permissions: Permissions::default(),
        }
    }

    /// The principal of a bearer secret: an access token or a CLI session. `Ok(None)` when it
    /// is neither, or names no live credential.
    pub(crate) async fn bearer_principal(
        &self,
        client: &Client,
        secret: &str,
    ) -> Result<Option<Principal>, ApiError> {
        let kind = if secret.starts_with(TOKEN_PREFIX) {
            CredentialKind::Token
        } else if secret.starts_with(CLI_SESSION_PREFIX) {
            CredentialKind::CliSession
        } else {
            return Ok(None);
        };
        Ok(self
            .lookup(client, secret, kind)
            .await?
            .map(|authenticated| self.principal(authenticated)))
    }

    /// Looks up a presented secret, through the per-process positive cache.
    /// Invalid credentials (`None`) are never cached, preventing memory exhaustion from
    /// forged/random bearer tokens.
    pub(crate) async fn lookup(
        &self,
        client: &Client,
        secret: &str,
        kind: CredentialKind,
    ) -> Result<Option<Authenticated>, ApiError> {
        let digest = hex::encode(Sha256::digest(secret.as_bytes()));
        let key = format!("{kind:?}:{digest}");
        let now = self.config.clock.now_ms();
        if let Some(answer) = self.lock_cache().get(&key, now) {
            return Ok(Some(answer));
        }
        let answer = identity_handle(client)?
            .send(Authenticate {
                secret_sha256: digest,
                kind,
            })
            .await?;
        if let Some(authenticated) = &answer {
            self.lock_cache()
                .insert(key, authenticated.clone(), now, self.cache_max_entries);
        }
        Ok(answer)
    }

    /// Forgets cached answers for the session or token `id`, after it ended or was revoked.
    pub(crate) fn forget(&self, id: &str) {
        self.lock_cache().retain(|answer| {
            !matches!(
                &answer.credential,
                Credential::Session { id: cached, .. } | Credential::Token { id: cached, .. }
                if cached == id
            )
        });
    }

    /// Forgets every cached answer for `account`'s credentials, after its identities changed.
    pub(crate) fn forget_account(&self, account: &str) {
        self.lock_cache().retain(|answer| answer.account != account);
    }

    /// Forgets a cached answer for a presented secret.
    pub(crate) fn forget_secret(&self, secret: &str, kind: CredentialKind) {
        let digest = hex::encode(Sha256::digest(secret.as_bytes()));
        self.lock_cache().remove(&format!("{kind:?}:{digest}"));
    }

    fn lock_cache(&self) -> std::sync::MutexGuard<'_, CredentialCache> {
        self.cache.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Checks a browser request's `Origin` against `TARTAN_PUBLIC_URL` (design D4, *CSRF*).
    pub(crate) fn check_origin(&self, headers: &HeaderMap) -> Option<Response> {
        let expected = self.config.public_url.origin();
        let received = headers
            .get(header::ORIGIN)
            .and_then(|value| value.to_str().ok());
        if received == Some(expected) {
            return None;
        }
        tracing::warn!(
            expected,
            received = received.unwrap_or("(none)"),
            "refused a browser write whose Origin is not TARTAN_PUBLIC_URL"
        );
        Some(
            (
                StatusCode::FORBIDDEN,
                [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
                format!(
                    "Origin must be {expected} (TARTAN_PUBLIC_URL); got {}\n",
                    received.unwrap_or("none")
                ),
            )
                .into_response(),
        )
    }

    /// The session cookie's value, if the request carries one.
    pub(crate) fn session_secret<'h>(&self, headers: &'h HeaderMap) -> Option<&'h str> {
        cookie_value(headers, self.session_cookie())
    }
}

/// The value of cookie `name` in the request's `Cookie` headers.
pub(crate) fn cookie_value<'h>(headers: &'h HeaderMap, name: &str) -> Option<&'h str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(key, _)| *key == name)
        .map(|(_, value)| value)
        .filter(|value| !value.is_empty())
}

/// What a principal may do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rights {
    /// `GET` routes and extension `render` calls.
    pub read: bool,
    /// Calls of the tools and actions extensions declare `participate`.
    pub participate: bool,
    /// Extension `tool` and `act` calls.
    pub write: bool,
    /// Creating groups and repositories, placements and subscribers.
    pub admin: bool,
}

impl Rights {
    /// Every right: an owner.
    pub const ALL: Rights = Rights {
        read: true,
        participate: true,
        write: true,
        admin: true,
    };
    /// No right: a signed-in person the forge does not let read.
    pub const NONE: Rights = Rights {
        read: false,
        participate: false,
        write: false,
        admin: false,
    };

    /// The rights as names, for `GET /-/api/me`.
    pub fn names(self) -> Vec<&'static str> {
        [
            (self.read, "read"),
            (self.participate, "participate"),
            (self.write, "write"),
            (self.admin, "admin"),
        ]
        .into_iter()
        .filter_map(|(has, name)| has.then_some(name))
        .collect()
    }

    /// The rights of a token with `scopes` acting for an account with these rights. Only an
    /// owner's token with `write` participates: a participant's token is a reader's, so
    /// participation stays with the person's own sessions (spec forge-access).
    fn within(self, scopes: &[TokenScope]) -> Rights {
        Rights {
            read: self.read && scopes.contains(&TokenScope::Read),
            participate: self.write && self.participate && scopes.contains(&TokenScope::Write),
            write: self.write && scopes.contains(&TokenScope::Write),
            admin: self.admin && scopes.contains(&TokenScope::Admin),
        }
    }
}

/// How a principal authenticated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PrincipalKind {
    /// Read-only access to the public tree, without account privileges.
    Guest,
    /// A browser or CLI session: the person.
    Session {
        /// The session's id.
        id: String,
        /// Browser (cookie) or CLI (`tartan_cli_` bearer).
        kind: SessionKind,
    },
    /// An access token: an agent acting for the person.
    Token {
        /// The token's id.
        id: String,
        /// The repositories it is limited to, if any.
        repos: Option<Vec<String>>,
        /// An additional pinned tool. Only extension tool dispatch can use it.
        tool_grant: Option<ToolGrant>,
    },
}

/// The caller of a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Principal {
    /// The account, or the account a token acts for.
    pub account: String,
    /// The account's display name, if known.
    pub name: Option<String>,
    /// The ATProto DID linked to the account, if any.
    pub did: Option<String>,
    /// The account's identity references, canonical.
    pub references: Vec<String>,
    /// How the principal authenticated.
    pub kind: PrincipalKind,
    /// What it may do now.
    pub rights: Rights,
    /// Whether the account is an owner.
    pub owner: bool,
    /// What the credential may be used for.
    pub reach: Reach,
    /// What it may do in the repository of the request; none outside one.
    pub permissions: Permissions,
}

impl Principal {
    /// The caller extensions see.
    pub fn caller(&self) -> Caller {
        match &self.kind {
            PrincipalKind::Guest => Caller::user("anonymous"),
            PrincipalKind::Session { kind, .. } => {
                Caller::user(&self.account).signed_in(match kind {
                    SessionKind::Browser => SignedIn::Browser,
                    SessionKind::Cli => SignedIn::Cli,
                    SessionKind::Mcp => SignedIn::Token,
                })
            }
            PrincipalKind::Token { id, .. } => Caller::agent(id, &self.account),
        }
    }

    /// The session id, for a session principal.
    pub fn session_id(&self) -> Option<&str> {
        match &self.kind {
            PrincipalKind::Session { id, .. } => Some(id),
            PrincipalKind::Guest | PrincipalKind::Token { .. } => None,
        }
    }

    /// `browser`, `cli` or `token`.
    pub fn kind_name(&self) -> &'static str {
        match &self.kind {
            PrincipalKind::Guest => "guest",
            PrincipalKind::Session { kind, .. } => kind.as_str(),
            PrincipalKind::Token { .. } => "token",
        }
    }
}

/// The request's principal, or anonymous; put into every `/-/api` request's extensions.
#[derive(Clone, Debug)]
pub struct RequestPrincipal(pub Option<Principal>);

/// Axum extractor that requires an authenticated [`Principal`] placed in request extensions by
/// [`authenticate`], answering 401 when absent.
#[derive(Clone, Debug)]
pub struct AuthenticatedPrincipal(pub Principal);

impl<S: Send + Sync> FromRequestParts<S> for AuthenticatedPrincipal {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        parts
            .extensions
            .get::<RequestPrincipal>()
            .and_then(|p| p.0.clone())
            .map(Self)
            .ok_or(ApiError::Unauthorized)
    }
}

/// Axum extractor for an optional [`Principal`] on routes that also serve anonymous callers.
#[derive(Clone, Debug)]
pub struct OptionalPrincipal(pub Option<Principal>);

impl<S: Send + Sync> FromRequestParts<S> for OptionalPrincipal {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Ok(Self(
            parts
                .extensions
                .get::<RequestPrincipal>()
                .and_then(|p| p.0.clone()),
        ))
    }
}

/// Middleware that enforces the browser `Origin` CSRF check on non-safe methods against
/// `TARTAN_PUBLIC_URL`.
pub(crate) async fn csrf_origin_middleware(
    State(state): State<GatewayState>,
    request: Request,
    next: Next,
) -> Response {
    let is_safe = matches!(
        *request.method(),
        Method::GET | Method::HEAD | Method::OPTIONS
    );
    if !is_safe && let Some(refused) = state.access.check_origin(request.headers()) {
        return refused;
    }
    next.run(request).await
}

/// Applies the CSRF `Origin` enforcement layer to a router of browser mutation endpoints.
pub(crate) struct CsrfOriginLayer;

impl CsrfOriginLayer {
    /// Wraps `router` with [`csrf_origin_middleware`].
    pub(crate) fn apply(
        router: axum::Router<GatewayState>,
        state: GatewayState,
    ) -> axum::Router<GatewayState> {
        router.route_layer(axum::middleware::from_fn_with_state(
            state,
            csrf_origin_middleware,
        ))
    }
}

/// The class of a route (design D4, *Route classes*).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RouteClass {
    /// `GET /-/api/me`: anyone, anonymous included.
    Me,
    /// The caller's own sessions: any signed-in session principal, whatever its rights.
    Sessions,
    /// Access tokens: a session principal with some right.
    Tokens,
    /// A signer's own signature records: the principal whose DID is the route's `{did}`,
    /// whatever its rights, or an owner.
    OwnDid,
    /// Re-checking an `unverifiable` result: an owner, or the principal whose DID is stored on
    /// the result, whatever its rights; the handler decides which, since only the repository
    /// knows the stored DID.
    Recheck,
    /// Reading.
    Read,
    /// Extension `tool` and `act` calls.
    Write,
    /// What takes this permission of [`tartan_config::access`] in the repository.
    Permission(&'static str),
    /// Forge administration.
    Admin,
    /// Forge administration that only a person who is signed in to the web may do.
    AdminSession,
}

/// The class of `method` on `path` (relative to `/-/api`, as the router matched it), for routes
/// outside the tree; tree requests are classed by [`tree_class`].
pub fn classify(method: &Method, path: &str) -> RouteClass {
    let is_get = method == Method::GET || method == Method::HEAD;
    match path {
        "/me" => RouteClass::Me,
        "/sessions" | "/sessions/current" | "/sessions/{id}" | "/me/identities/atproto" => {
            RouteClass::Sessions
        }
        "/tokens" | "/tokens/{id}" => RouteClass::Tokens,
        // Addresses change for everybody, so an agent can't do it.
        "/moves" | "/moves/preview" | "/moves/active" | "/moves/{id}" => RouteClass::AdminSession,
        "/people/{did}/signatures/{rkey}/refresh" => RouteClass::OwnDid,
        "/people" | "/people/resolve" => RouteClass::Read,
        // Only the caller's own notifications; marking them read changes nothing else.
        "/notifications" | "/notifications/read" => RouteClass::Read,
        "/inventory"
        | "/inventory/preview"
        | "/placements"
        | "/placements/{*target}"
        | "/subscribers/{name}"
        | "/subscribers/{name}/events"
        | "/ci/admissions" => RouteClass::Admin,
        _ if is_get => RouteClass::Read,
        // A new non-GET route is forge administration until it is classified.
        _ => RouteClass::Admin,
    }
}

/// The class of a tree request (design D2): from the method and the parsed resource, never
/// from a route template. `GET` reads; creating a child is administration; an extension call is
/// a write, except `render`; a tool call by someone who may read but not write, and an action
/// by a participant, are admitted as reads, because the extension actor checks the tool's
/// declared access and the action's right against the caller's rights; a signature re-check is
/// its own class.
pub fn tree_class(method: &Method, target: Option<&TreeTarget>, rights: Rights) -> RouteClass {
    let is_get = method == Method::GET || method == Method::HEAD;
    let limited = rights.read && !rights.write;
    match target.map(|target| &target.resource) {
        Some(Resource::Recheck(_)) => RouteClass::Recheck,
        // Issues' own tools check who may move an issue.
        Some(Resource::MoveIssue(_)) if !is_get && limited => RouteClass::Read,
        Some(Resource::MoveIssue(_)) if !is_get => RouteClass::Write,
        Some(Resource::CiDispatch | Resource::CiRerun(_) | Resource::CiCancel(_)) if !is_get => {
            RouteClass::Permission(BUILDS_RUN)
        }
        // Advisory checks stay readable to whoever reads the repository.
        Some(Resource::CiRuns | Resource::CiRun(_)) if is_get => {
            RouteClass::Permission(BUILDS_READ)
        }
        Some(Resource::ExtensionCall { call, .. }) if !is_get => {
            let admitted = call == "render"
                || (call == "tools" && limited)
                || (call == "actions" && limited && rights.participate);
            if admitted {
                RouteClass::Read
            } else {
                RouteClass::Write
            }
        }
        _ if is_get => RouteClass::Read,
        _ => RouteClass::Admin,
    }
}

fn forbidden(message: &str) -> Response {
    ApiError::Forbidden(message.to_owned()).into_response()
}

/// The `authenticate` middleware of the `/-/api` router.
pub async fn authenticate(
    State(state): State<GatewayState>,
    params: Result<RawPathParams, axum::extract::rejection::RawPathParamsRejection>,
    mut request: Request,
    next: Next,
) -> Response {
    let auth_started = std::time::Instant::now();
    let params = params.ok();
    let access = state.access.clone();
    let headers = request.headers().clone();
    let bearer = headers
        .get(header::AUTHORIZATION)
        .map(|value| value.to_str().ok().and_then(|v| v.strip_prefix("Bearer ")));
    let mut oauth = false;
    let (found, by_cookie) = match bearer {
        Some(Some(secret)) if secret.starts_with(crate::mcp_oauth::API_PREFIX) => {
            match crate::mcp_oauth::principal(&state, secret).await {
                Ok(principal) => {
                    oauth = true;
                    (Some(principal), false)
                }
                Err(error) => return error.into_response(),
            }
        }
        Some(Some(secret)) => {
            let kind = if secret.starts_with(TOKEN_PREFIX) {
                CredentialKind::Token
            } else if secret.starts_with(CLI_SESSION_PREFIX) {
                CredentialKind::CliSession
            } else {
                return ApiError::Unauthorized.into_response();
            };
            match access.lookup(&state.client, secret, kind).await {
                // A bad bearer credential is refused even when a good cookie comes with it.
                Ok(None) => return ApiError::Unauthorized.into_response(),
                Ok(found) => (found.map(|a| access.principal(a)), false),
                Err(error) => return error.into_response(),
            }
        }
        Some(None) => return ApiError::Unauthorized.into_response(),
        None => match access.session_secret(&headers) {
            Some(secret) => match access
                .lookup(&state.client, secret, CredentialKind::BrowserSession)
                .await
            {
                Ok(found) => (found.map(|a| access.principal(a)), true),
                Err(error) => return error.into_response(),
            },
            None => (None, false),
        },
    };
    let path = request
        .extensions()
        .get::<MatchedPath>()
        .map(|matched| matched.as_str().to_owned())
        .unwrap_or_default();
    let path = path.strip_prefix("/-/api").unwrap_or(&path).to_owned();
    let method = request.method().clone();
    let tree = path == "/tree" || path.starts_with("/tree/");
    let target = if tree {
        let uri = request
            .extensions()
            .get::<OriginalUri>()
            .map_or_else(|| request.uri().clone(), |original| original.0.clone());
        tree_routes::parse(uri.path(), uri.query())
    } else {
        None
    };
    // From here on the principal is what it is in the repository the request names. One that may
    // not know of the repository is answered as for a path that names nothing.
    let mut hidden = false;
    let mut principal = found;
    if let Some(caller) = &principal
        && let Some(target) = &target
        && !matches!(target.resource, Resource::Recheck(_))
        && let Some(path) = &target.path
    {
        let here = if caller.owner {
            Some(caller.as_owner())
        } else {
            match state.tree.resolve(&state.client, path).await {
                Ok(Some(node)) if node.kind == NodeKind::Repo => {
                    match repo_rights::in_repo(&state, caller, &node).await {
                        Ok(here) => {
                            hidden = here.is_none();
                            here
                        }
                        Err(error) => return error.into_response(),
                    }
                }
                Ok(_) => None,
                Err(error) => return error.into_response(),
            }
        };
        principal = here.or(principal);
    }
    // A reader's or participant's tool call is admitted here; the extension actor runs it only
    // when the manifest declares the tool's access within the caller's rights.
    // A session without forge read access can still browse the public tree.
    // Never widen a token's scopes or fall back from a rejected bearer.
    let guest = tree
        && principal
            .as_ref()
            .is_none_or(|p| matches!(p.kind, PrincipalKind::Session { .. }) && !p.rights.read);
    let rights = if guest {
        Rights {
            read: true,
            ..Rights::NONE
        }
    } else {
        principal.as_ref().map_or(Rights::NONE, |p| p.rights)
    };
    let class = if tree {
        tree_class(&method, target.as_ref(), rights)
    } else {
        classify(&method, &path)
    };
    // MCP grants reach repository reads, renders and extension tools; nothing else, whatever
    // the account may do in the browser.
    if oauth {
        let call = match target.as_ref().map(|target| &target.resource) {
            Some(Resource::ExtensionCall { call, .. }) => Some(call.as_str()),
            _ => None,
        };
        let is_get = method == Method::GET || method == Method::HEAD;
        let admitted =
            tree && matches!(
                class,
                RouteClass::Read | RouteClass::Write | RouteClass::Permission(_)
            ) && (if is_get {
                call.is_none()
            } else {
                matches!(call, Some("tools" | "render"))
            });
        if !admitted {
            return forbidden("MCP access reaches only repository reads and extension tools");
        }
    }
    let param = |name: &str| {
        params.as_ref().and_then(|params| {
            params
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_owned())
        })
    };

    let client_ip_bucket = client_address(&request, &access.config.trusted_proxies);
    let principal = if guest && class == RouteClass::Read {
        Some(Principal {
            account: "anonymous".into(),
            name: None,
            did: None,
            references: Vec::new(),
            kind: PrincipalKind::Guest,
            rights,
            owner: false,
            reach: Reach::READING,
            permissions: Permissions::default(),
        })
    } else {
        principal
    };
    let Some(principal) = principal else {
        if class == RouteClass::Me {
            request.extensions_mut().insert(RequestPrincipal(None));
            return next.run(request).await;
        }
        return ApiError::Unauthorized.into_response();
    };

    let is_get = method == Method::GET || method == Method::HEAD;
    if by_cookie
        && !is_get
        && let Some(response) = access.check_origin(&headers)
    {
        return response;
    }

    if let PrincipalKind::Token {
        repos: Some(repos), ..
    } = &principal.kind
    {
        let exempt = class == RouteClass::Me || (path == "/people" && is_get);
        let allowed = target
            .as_ref()
            .is_some_and(|target| tree_routes::repos_allow(repos, target, is_get));
        if !exempt && !allowed {
            return forbidden("this token is limited to other repositories");
        }
    }

    let rights = principal.rights;
    let decoded_did_param = param("did").and_then(|raw| tree_routes::percent_decode(&raw));
    let allowed = match class {
        RouteClass::Me => true,
        RouteClass::Sessions => principal.session_id().is_some(),
        RouteClass::Tokens => {
            principal.session_id().is_some() && (rights.read || rights.write || rights.admin)
        }
        RouteClass::OwnDid => {
            (principal.did.is_some() && decoded_did_param == principal.did) || principal.owner
        }
        RouteClass::Recheck => true,
        RouteClass::Read => rights.read,
        RouteClass::Write => rights.write,
        RouteClass::Permission(permission) => principal.permissions.allow(permission),
        RouteClass::Admin => rights.admin,
        RouteClass::AdminSession => rights.admin && principal.kind_name() == "browser",
    };
    if !allowed {
        let message = match class {
            RouteClass::AdminSession if principal.kind_name() != "browser" => {
                "only somebody signed in to the web may do this, not an access token or tt"
            }
            RouteClass::Sessions | RouteClass::Tokens if principal.session_id().is_none() => {
                "only a browser or CLI session may do this, not an access token"
            }
            RouteClass::Permission(permission) if rights.read => {
                return forbidden(&format!("this needs the {permission} permission"));
            }
            RouteClass::Write if rights.participate => {
                "you may open issues and comment here; other changes need a permission that the \
                 repository's access gives"
            }
            RouteClass::Write if rights.read => {
                "read-only: changes need a permission that the repository's access gives"
            }
            RouteClass::Admin | RouteClass::AdminSession if rights.read => {
                "only forge owners can do this"
            }
            _ => "this forge is private; ask an owner for access",
        };
        return forbidden(message);
    }
    // Rate-limit unauthenticated guest calls to WASM extension render/tools before reading bodies
    // or invoking any extension actor.
    if matches!(principal.kind, PrincipalKind::Guest)
        && matches!(
            target.as_ref().map(|target| &target.resource),
            Some(Resource::ExtensionCall { .. })
        )
    {
        if let Err(retry_after) = access.guest_extensions.take(&client_ip_bucket) {
            return ApiError::TooManyRequests {
                message: "too many extension calls; try again shortly".to_owned(),
                retry_after,
            }
            .into_response();
        }
        if let Err(retry_after) = access.guest_extensions_total.take("all") {
            return ApiError::TooManyRequests {
                message: "too many extension calls; try again shortly".to_owned(),
                retry_after,
            }
            .into_response();
        }
    }
    if tree {
        request
            .extensions_mut()
            .insert(ParsedTreeTarget { target, hidden });
    }
    request
        .extensions_mut()
        .insert(RequestPrincipal(Some(principal)));
    let auth_elapsed = auth_started.elapsed();
    let mut response = next.run(request).await;
    if tree && response.headers().contains_key("server-timing") {
        tree_routes::append_server_timing(&mut response, [("auth", auth_elapsed)]);
    }
    response
}

/// Adds defensive browser headers (`X-Content-Type-Options: nosniff`, `X-Frame-Options: DENY`,
/// and, unless the handler already set them, `Referrer-Policy: no-referrer` and a sandboxing
/// `Content-Security-Policy`) to a response (design D4, *Registry responses on the forge origin*).
pub async fn security_headers(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    apply_security_headers(response.headers_mut());
    response
}

/// The headers [`security_headers`] adds. A page that posts a form back to the forge, such as the
/// MCP OAuth consent page, sets its own `Referrer-Policy`: under `no-referrer` a browser sends
/// `Origin: null` with a form submission, which [`Access::check_origin`] refuses.
fn apply_security_headers(headers: &mut HeaderMap) {
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers
        .entry(header::REFERRER_POLICY)
        .or_insert_with(|| HeaderValue::from_static("no-referrer"));
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers
        .entry(header::CONTENT_SECURITY_POLICY)
        .or_insert_with(|| {
            HeaderValue::from_static("sandbox; default-src 'none'; frame-ancestors 'none'")
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn security_headers_keep_a_handlers_referrer_policy() {
        let mut defaults = HeaderMap::new();
        apply_security_headers(&mut defaults);
        assert_eq!(defaults[header::REFERRER_POLICY], "no-referrer");

        // The MCP OAuth consent form posts back to the forge; `no-referrer` would make the
        // browser send `Origin: null` and the CSRF check would refuse the sign-in.
        let mut consent = HeaderMap::new();
        consent.insert(
            header::REFERRER_POLICY,
            HeaderValue::from_static("same-origin"),
        );
        apply_security_headers(&mut consent);
        assert_eq!(consent[header::REFERRER_POLICY], "same-origin");
        assert_eq!(consent[header::X_FRAME_OPTIONS], "DENY");
    }

    #[test]
    fn route_classes() {
        let get = Method::GET;
        let post = Method::POST;
        assert_eq!(classify(&get, "/me"), RouteClass::Me);
        assert_eq!(classify(&get, "/inventory"), RouteClass::Admin);
        assert_eq!(classify(&post, "/inventory/preview"), RouteClass::Admin);
        assert_eq!(classify(&Method::PUT, "/placements"), RouteClass::Admin);
        assert_eq!(classify(&get, "/placements/{*target}"), RouteClass::Admin);
        assert_eq!(
            classify(&get, "/subscribers/{name}/events"),
            RouteClass::Admin
        );
        assert_eq!(classify(&post, "/people/resolve"), RouteClass::Read);
        assert_eq!(
            classify(&post, "/people/{did}/signatures/{rkey}/refresh"),
            RouteClass::OwnDid
        );
        assert_eq!(
            classify(&Method::DELETE, "/sessions/current"),
            RouteClass::Sessions
        );
        assert_eq!(classify(&post, "/tokens"), RouteClass::Tokens);
        assert_eq!(classify(&post, "/moves"), RouteClass::AdminSession);
        assert_eq!(classify(&get, "/moves/{id}"), RouteClass::AdminSession);
        assert_eq!(classify(&post, "/notifications/read"), RouteClass::Read);
        assert_eq!(classify(&Method::PUT, "/ci/admissions"), RouteClass::Admin);
        assert_eq!(classify(&get, "/ci/admissions"), RouteClass::Admin);
        assert_eq!(classify(&post, "/something/new"), RouteClass::Admin);
    }

    #[test]
    fn tree_classes() {
        let get = Method::GET;
        let post = Method::POST;
        let at = |text: &str| tree_routes::parse(text, None);
        let owner = Rights::ALL;
        let reader = Rights {
            read: true,
            ..Rights::NONE
        };
        let participant = Rights {
            participate: true,
            ..reader
        };
        let class = |method: &Method, text: &str| tree_class(method, at(text).as_ref(), owner);
        assert_eq!(class(&get, "/-/api/tree"), RouteClass::Read);
        assert_eq!(class(&post, "/-/api/tree"), RouteClass::Admin);
        assert_eq!(class(&post, "/-/api/tree/acme/platform"), RouteClass::Admin);
        assert_eq!(
            class(&get, "/-/api/tree/acme/api/-/extensions"),
            RouteClass::Read
        );
        let tool = "/-/api/tree/acme/platform/api/-/extensions/issues/tools/create";
        assert_eq!(class(&post, tool), RouteClass::Write);
        assert_eq!(
            tree_class(&post, at(tool).as_ref(), reader),
            RouteClass::Read,
            "a reader's tool call, which the extension runs read only"
        );
        let act = "/-/api/tree/a/-/extensions/issues/actions/create";
        assert_eq!(
            tree_class(&post, at(act).as_ref(), reader),
            RouteClass::Write
        );
        assert_eq!(
            tree_class(&post, at(act).as_ref(), participant),
            RouteClass::Read,
            "a participant's action, which the extension checks against its declared right"
        );
        assert_eq!(
            class(&post, "/-/api/tree/a/-/extensions/issues/render/board"),
            RouteClass::Read
        );
        assert_eq!(
            class(&post, "/-/api/tree/a/-/extensions/issues/actions/move"),
            RouteClass::Write
        );
        assert_eq!(
            class(&post, "/-/api/tree/a/b/-/commits/abc/signature/recheck"),
            RouteClass::Recheck
        );
        assert_eq!(
            class(&post, "/-/api/tree/BAD/-/commits/abc/signature/recheck"),
            RouteClass::Recheck,
            "a malformed path still reaches the uniform 404"
        );
        // An encoded separator is part of a segment, never a resource: this is a create in a
        // node whose path is malformed.
        assert_eq!(
            class(
                &post,
                "/-/api/tree/acme%2F-%2Fextensions%2Fissues%2Frender%2Fx"
            ),
            RouteClass::Admin
        );
        assert_eq!(class(&post, "/-/api/tree/a/-/unknown"), RouteClass::Admin);
        assert_eq!(class(&get, "/-/api/tree/a/-/unknown"), RouteClass::Read);
        assert_eq!(
            class(&post, "/-/api/tree/acme/app/-/ci/dispatch"),
            RouteClass::Permission(BUILDS_RUN)
        );
        assert_eq!(
            class(&post, "/-/api/tree/acme/app/-/ci/runs/run_1/rerun"),
            RouteClass::Permission(BUILDS_RUN)
        );
        assert_eq!(
            class(&post, "/-/api/tree/acme/app/-/ci/runs/run_1/cancel"),
            RouteClass::Permission(BUILDS_RUN)
        );
        assert_eq!(
            class(&get, "/-/api/tree/acme/app/-/ci/runs"),
            RouteClass::Permission(BUILDS_READ)
        );
        assert_eq!(
            class(&get, "/-/api/tree/acme/app/-/ci/runs/run_1"),
            RouteClass::Permission(BUILDS_READ)
        );
        assert_eq!(
            class(&get, "/-/api/tree/acme/app/-/ci/checks"),
            RouteClass::Read
        );
    }

    #[test]
    fn credential_cache_evicts_and_expires() {
        let mut cache = CredentialCache::default();
        let make = |id: &str| Authenticated {
            account: format!("acct_{id}"),
            name: None,
            did: None,
            references: vec![],
            credential: Credential::Token {
                id: format!("tok_{id}"),
                scopes: vec![TokenScope::Read],
                repos: None,
                tool_grant: None,
            },
        };
        for i in 0..50 {
            cache.insert(format!("k{i}"), make(&i.to_string()), 1_000, 10);
            assert!(cache.entries.len() <= 10);
        }
        assert!(cache.get("k49", 1_000).is_some());
        assert!(cache.get("k49", 1_000 + CACHE_MS).is_none());
    }

    #[test]
    fn own_did_percent_decoding_matches_canonical_did() {
        assert_eq!(
            tree_routes::percent_decode("did%3Aplc%3Aabcdefghijklmnopqrstuvwx").as_deref(),
            Some("did:plc:abcdefghijklmnopqrstuvwx")
        );
        assert_eq!(
            tree_routes::percent_decode("did%3Aweb%3Alocalhost%253A8080").as_deref(),
            Some("did:web:localhost%3A8080")
        );
    }

    #[test]
    fn token_rights_are_scopes_within_the_did_rights() {
        let reader = Rights {
            read: true,
            ..Rights::NONE
        };
        assert_eq!(
            reader.within(&[TokenScope::Read, TokenScope::Write, TokenScope::Admin]),
            reader
        );
        let participant = Rights {
            participate: true,
            ..reader
        };
        assert_eq!(
            participant.within(&[TokenScope::Read, TokenScope::Write]),
            reader,
            "a participant's token only reads"
        );
        assert_eq!(
            Rights::ALL
                .within(&[TokenScope::Read, TokenScope::Write])
                .names(),
            vec!["read", "participate", "write"]
        );
        assert_eq!(
            Rights::ALL.within(&[TokenScope::Write]).names(),
            vec!["participate", "write"]
        );
    }

    #[test]
    fn cookies() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            HeaderValue::from_static("a=1; tartan_session=abc; b=2"),
        );
        assert_eq!(cookie_value(&headers, "tartan_session"), Some("abc"));
        assert_eq!(cookie_value(&headers, "c"), None);
    }
}
