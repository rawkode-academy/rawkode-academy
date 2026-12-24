//! Plain `git` with the sign-in of `tt login`: `tt`, as Git's credential helper, exchanges its CLI
//! session for a Git token that lasts five minutes and works for one repository (OAuth 2.0 token
//! exchange, RFC 8693, at `/-/oauth/token`).
//!
//! Such a token never administers the forge, because Git cannot tell a person from an agent on
//! their machine. An owner who has to push to a protected `main` asks with `tt allow-main` and
//! allows it in their browser, for one repository and ten minutes.
//!
//! Tokens and allowances are kept in memory: a restart ends them, and `tt` asks again. Every use
//! looks the CLI session up afresh, so ending the session ends them too.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use tartan_config::access::ACCESS_CHANGE;
use tartan_forge::{NodeInfo, NodePath};
use tartan_identity_api::{CLI_SESSION_PREFIX, CredentialKind};

use crate::ApiError;
use crate::access::{CsrfOriginLayer, Principal};
use crate::auth::{random_secret, sha256_hex};
use crate::client_ip::{ClientIp, RateLimiter};
use crate::gateway::GatewayState;
use crate::mcp_oauth::{ACCESS, READ, WRITE, authenticate, is_valid_oauth_token};
use crate::repo_rights::known_repo;

/// The prefix of the Git tokens `tt` gets for its sign-in.
pub(crate) const GIT_PREFIX: &str = "tartan_git_";
/// How long a Git token lasts. Git presents it at the start of each request, so a transfer that
/// is under way outlives it.
const TOKEN_MS: i64 = 5 * 60_000;
/// How long pushes to a protected `main` stay allowed.
const ALLOWED_MS: i64 = 10 * 60_000;
/// How long a request waits for its person's answer.
const REQUEST_MS: i64 = 10 * 60_000;
/// The most entries of each kind kept at once, for one session and for all of them.
const MAX_PER_SESSION: usize = 256;
const MAX_TOTAL: usize = 8_192;

/// A Git token's grant.
#[derive(Clone)]
struct Grant {
    /// The SHA-256 of the CLI session's secret.
    session: String,
    path: NodePath,
    repo: String,
    write: bool,
}

/// Where a request to push to a protected `main` stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answer {
    Pending,
    Allowed,
    Denied,
}

impl Answer {
    fn name(self) -> &'static str {
        match self {
            Answer::Pending => "pending",
            Answer::Allowed => "allowed",
            Answer::Denied => "denied",
        }
    }
}

/// A request of `tt allow-main`.
#[derive(Clone)]
struct Asked {
    session: String,
    account: String,
    path: NodePath,
    repo: String,
    device: String,
    answer: Answer,
}

struct Entry<T> {
    value: T,
    session: String,
    expires: i64,
    seq: u64,
}

/// Entries that expire, with a cap for each session and for all of them: the oldest go first.
struct Expiring<T> {
    entries: HashMap<String, Entry<T>>,
    seq: u64,
}

impl<T> Default for Expiring<T> {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
            seq: 0,
        }
    }
}

impl<T> Expiring<T> {
    fn insert(&mut self, key: String, session: &str, value: T, expires: i64, now: i64) {
        self.entries.retain(|_, entry| entry.expires > now);
        let held = self.entries.values().filter(|e| e.session == session);
        if held.count() >= MAX_PER_SESSION {
            self.drop_oldest(|entry| entry.session == session);
        } else if self.entries.len() >= MAX_TOTAL {
            self.drop_oldest(|_| true);
        }
        self.seq += 1;
        self.entries.insert(
            key,
            Entry {
                value,
                session: session.to_owned(),
                expires,
                seq: self.seq,
            },
        );
    }

    fn drop_oldest(&mut self, among: impl Fn(&Entry<T>) -> bool) {
        let oldest = self
            .entries
            .iter()
            .filter(|(_, entry)| among(entry))
            .min_by_key(|(_, entry)| entry.seq)
            .map(|(key, _)| key.clone());
        if let Some(key) = oldest {
            self.entries.remove(&key);
        }
    }

    fn get(&self, key: &str, now: i64) -> Option<&T> {
        self.entries
            .get(key)
            .filter(|entry| entry.expires > now)
            .map(|entry| &entry.value)
    }

    fn get_mut(&mut self, key: &str, now: i64) -> Option<&mut T> {
        self.entries
            .get_mut(key)
            .filter(|entry| entry.expires > now)
            .map(|entry| &mut entry.value)
    }
}

#[derive(Default)]
struct Tables {
    grants: Expiring<Grant>,
    asked: Expiring<Asked>,
    allowed: Expiring<()>,
}

/// The Git tokens, and who may push to a protected `main` for now.
pub(crate) struct GitSignIn {
    tables: Mutex<Tables>,
    limit: RateLimiter,
}

impl GitSignIn {
    pub(crate) fn new(clock: std::sync::Arc<dyn tartan_forge::Clock>) -> Self {
        Self {
            tables: Mutex::default(),
            limit: RateLimiter::new(120, 500, clock),
        }
    }

    fn tables(&self) -> MutexGuard<'_, Tables> {
        self.tables.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn take(&self, client: &str) -> Result<(), ApiError> {
        self.limit
            .take(client)
            .map_err(|retry_after| ApiError::TooManyRequests {
                message: "too many Git sign-ins; try again shortly".to_owned(),
                retry_after,
            })
    }
}

fn allowance(session: &str, repo: &str) -> String {
    format!("{session} {repo}")
}

fn now(state: &GatewayState) -> i64 {
    state.access.config.clock.now_ms()
}

fn random() -> Result<String, ApiError> {
    random_secret()
        .ok_or_else(|| ApiError::Unavailable(anyhow::anyhow!("random source unavailable")))
}

fn oauth_error(code: &str, description: &str) -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({ "error": code, "error_description": description })),
    )
        .into_response()
}

/// Whoever holds the CLI session with this digest, looked up past the credential cache.
async fn holder(state: &GatewayState, session: &str) -> Result<Principal, ApiError> {
    let found = authenticate(state, session, CredentialKind::CliSession).await?;
    Ok(state.access.principal(found))
}

/// A token exchange (RFC 8693) for a CLI session.
pub(crate) struct Exchange<'a> {
    /// The CLI session's secret.
    pub(crate) subject: &'a str,
    /// The repository's clone URL, with or without `.git`.
    pub(crate) resource: Option<&'a str>,
    /// `repo:read`, or with `repo:write`.
    pub(crate) scope: Option<&'a str>,
}

/// Whether a token exchange is `tt`'s, for its CLI session.
pub(crate) fn is_cli_session(subject: &str) -> bool {
    subject.starts_with(CLI_SESSION_PREFIX)
}

/// Answers a Git token for one repository. Somebody who may only read the repository gets a
/// token that only reads, whatever they asked for; the answer's `scope` says so.
pub(crate) async fn exchange(
    state: &GatewayState,
    client: &str,
    asked: Exchange<'_>,
) -> Result<Response, ApiError> {
    let sign_in = &state.access.git_sign_in;
    sign_in.take(client)?;
    let origin = state.access.config.public_url.origin();
    let path = asked
        .resource
        .and_then(|url| url.strip_prefix(origin))
        .and_then(|rest| rest.strip_prefix('/'))
        .map(|rest| rest.strip_suffix(".git").unwrap_or(rest))
        .and_then(|path| path.parse::<NodePath>().ok());
    let Some(path) = path else {
        return Ok(oauth_error(
            "invalid_target",
            &format!("resource is a clone URL of {origin}"),
        ));
    };
    let scopes: Vec<&str> = asked.scope.unwrap_or(READ).split(' ').collect();
    if scopes.iter().any(|scope| ![READ, WRITE].contains(scope)) {
        return Ok(oauth_error("invalid_scope", "scopes: repo:read repo:write"));
    }
    let session = sha256_hex(asked.subject);
    let person = match holder(state, &session).await {
        Ok(person) => person,
        Err(ApiError::Unauthorized) => {
            return Ok(oauth_error("invalid_grant", "the sign-in has ended"));
        }
        Err(error) => return Err(error),
    };
    let repo = match state.tree.resolve(&state.client, &path).await? {
        Some(node) if node.kind == tartan_forge::NodeKind::Repo => node,
        _ => return Ok(oauth_error("invalid_target", "no such repository")),
    };
    let here = match known_repo(state, &person, &repo).await {
        Ok(here) => here,
        Err(ApiError::NotFound(_)) => {
            return Ok(oauth_error("invalid_target", "no such repository"));
        }
        Err(error) => return Err(error),
    };
    let write = scopes.contains(&WRITE) && here.may(&crate::git_proxy::PUSH);
    let secret = format!("{GIT_PREFIX}{}", random()?);
    let at = now(state);
    tracing::info!(repository = %repo.path, account = %person.account, write, "issued a Git token");
    sign_in.tables().grants.insert(
        sha256_hex(&secret),
        &session,
        Grant {
            session: session.clone(),
            path: repo.path.clone(),
            repo: repo.id.clone(),
            write,
        },
        at + TOKEN_MS,
        at,
    );
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({
            "access_token": secret,
            "issued_token_type": ACCESS,
            "token_type": "Bearer",
            "expires_in": TOKEN_MS / 1000,
            "scope": if write { "repo:read repo:write" } else { READ },
        })),
    )
        .into_response())
}

/// The person a Git token of `tt` acts for in `repo`, without administration unless they allowed
/// pushes to its `main`. [`ApiError::Unauthorized`] when the token or its sign-in has ended.
pub(crate) async fn person(
    state: &GatewayState,
    secret: &str,
    repo: &NodeInfo,
) -> Result<Principal, ApiError> {
    if !is_valid_oauth_token(secret, GIT_PREFIX) {
        return Err(ApiError::Unauthorized);
    }
    let at = now(state);
    let (grant, allowed) = {
        let tables = state.access.git_sign_in.tables();
        let grant = tables.grants.get(&sha256_hex(secret), at).cloned();
        let grant = grant.ok_or(ApiError::Unauthorized)?;
        let key = allowance(&grant.session, &grant.repo);
        let allowed = tables.allowed.get(&key, at).is_some();
        (grant, allowed)
    };
    if grant.repo != repo.id || grant.path != repo.path {
        return Err(ApiError::Forbidden(
            "this Git token is for another repository".to_owned(),
        ));
    }
    let mut person = holder(state, &grant.session).await?;
    person.rights.admin &= allowed;
    Ok(if grant.write {
        person
    } else {
        person.only_reading()
    })
}

impl Principal {
    /// Whether this is an owner whose Git token may not push to a protected `main` for now, but
    /// could once they allow it (`tt allow-main`).
    pub(crate) fn may_allow_main(&self) -> bool {
        self.owner && self.rights.write && !self.rights.admin && self.session_id().is_some()
    }

    /// The same owner, once they have allowed it.
    pub(crate) fn with_main_allowed(&self) -> Principal {
        let mut allowed = self.clone();
        allowed.rights.admin = true;
        allowed.as_owner()
    }

    /// An owner's permissions without the one that an unattended push must not carry.
    pub(crate) fn without_access_change(mut self) -> Principal {
        self.permissions = self.permissions.without(ACCESS_CHANGE);
        self
    }
}

/// The routes, at the root.
pub(crate) fn routes(state: GatewayState) -> Router<GatewayState> {
    let answer_route = CsrfOriginLayer::apply(
        Router::new().route("/-/auth/allow-main/answer", post(answer)),
        state,
    );
    Router::new()
        .route("/-/auth/allow-main", post(ask).get(status))
        .route("/-/auth/allow-main/request", get(request))
        .merge(answer_route)
}

/// The CLI session a request presents as a bearer: its digest, and who holds it.
async fn cli(state: &GatewayState, headers: &HeaderMap) -> Result<(String, Principal), ApiError> {
    let secret = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .filter(|secret| secret.starts_with(CLI_SESSION_PREFIX))
        .ok_or(ApiError::Unauthorized)?;
    let session = sha256_hex(secret);
    let person = holder(state, &session).await?;
    Ok((session, person))
}

/// The person signed in to the web, from their session cookie alone.
async fn browser(state: &GatewayState, headers: &HeaderMap) -> Result<Principal, ApiError> {
    let secret = state
        .access
        .session_secret(headers)
        .ok_or(ApiError::Unauthorized)?;
    let found = authenticate(state, &sha256_hex(secret), CredentialKind::BrowserSession).await?;
    Ok(state.access.principal(found))
}

const OWNERS_ONLY: &str = "only the forge's owners push to a protected main";

fn no_request() -> ApiError {
    ApiError::NotFound("that request".to_owned())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AskBody {
    repo: String,
    device: String,
}

/// `POST /-/auth/allow-main {repo, device}` from `tt allow-main`: opens a request that the same
/// person answers in their browser.
async fn ask(
    State(state): State<GatewayState>,
    ClientIp(client): ClientIp,
    headers: HeaderMap,
    Json(body): Json<AskBody>,
) -> Result<Response, ApiError> {
    state.access.git_sign_in.take(&client)?;
    let (session, person) = cli(&state, &headers).await?;
    if !person.owner {
        return Err(ApiError::Forbidden(OWNERS_ONLY.to_owned()));
    }
    let path: NodePath = body
        .repo
        .parse()
        .map_err(|_| ApiError::BadRequest("repo is a repository's path".to_owned()))?;
    let repo = state.tree.repo(&state.client, &path).await?;
    let id = random()?;
    let at = now(&state);
    let device = body.device.chars().filter(|c| !c.is_control());
    let asked = Asked {
        session: session.clone(),
        account: person.account,
        path: repo.path,
        repo: repo.id,
        device: device.take(tartan_identity_api::MAX_DEVICE_CHARS).collect(),
        answer: Answer::Pending,
    };
    state.access.git_sign_in.tables().asked.insert(
        id.clone(),
        &session,
        asked,
        at + REQUEST_MS,
        at,
    );
    let url = state
        .access
        .config
        .public_url
        .join(&format!("/-/allow-main?request={id}"));
    Ok(answered(json!({ "request": id, "url": url })))
}

fn answered(body: Value) -> Response {
    ([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

#[derive(Deserialize)]
struct RequestId {
    request: String,
}

/// `GET /-/auth/allow-main?request=` from `tt allow-main`: how its request was answered.
async fn status(
    State(state): State<GatewayState>,
    headers: HeaderMap,
    Query(query): Query<RequestId>,
) -> Result<Response, ApiError> {
    let (session, _) = cli(&state, &headers).await?;
    let tables = state.access.git_sign_in.tables();
    let asked = tables
        .asked
        .get(&query.request, now(&state))
        .filter(|asked| asked.session == session)
        .ok_or_else(no_request)?;
    Ok(answered(json!({ "state": asked.answer.name() })))
}

/// The open request `id` of the person signed in to the web.
fn own_request(state: &GatewayState, person: &Principal, id: &str) -> Result<Asked, ApiError> {
    let tables = state.access.git_sign_in.tables();
    let asked = tables.asked.get(id, now(state));
    asked
        .filter(|asked| asked.account == person.account && asked.answer == Answer::Pending)
        .cloned()
        .ok_or_else(no_request)
}

/// `GET /-/auth/allow-main/request?request=` from the page that asks: what is asked.
async fn request(
    State(state): State<GatewayState>,
    headers: HeaderMap,
    Query(query): Query<RequestId>,
) -> Result<Response, ApiError> {
    let person = browser(&state, &headers).await?;
    let asked = own_request(&state, &person, &query.request)?;
    Ok(answered(json!({
        "repo": asked.path.to_string(),
        "device": asked.device,
        "minutes": ALLOWED_MS / 60_000,
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AnswerBody {
    request: String,
    allow: bool,
}

/// `POST /-/auth/allow-main/answer {request, allow}` from that page: cookie-authenticated and
/// Origin-checked, so no token and no CLI session can answer.
async fn answer(
    State(state): State<GatewayState>,
    headers: HeaderMap,
    Json(body): Json<AnswerBody>,
) -> Result<Response, ApiError> {
    let person = browser(&state, &headers).await?;
    let asked = own_request(&state, &person, &body.request)?;
    if !person.owner {
        return Err(ApiError::Forbidden(OWNERS_ONLY.to_owned()));
    }
    let at = now(&state);
    let mut tables = state.access.git_sign_in.tables();
    let Some(open) = tables.asked.get_mut(&body.request, at) else {
        return Err(no_request());
    };
    open.answer = if body.allow {
        Answer::Allowed
    } else {
        Answer::Denied
    };
    if body.allow {
        tables.allowed.insert(
            allowance(&asked.session, &asked.repo),
            &asked.session,
            (),
            at + ALLOWED_MS,
            at,
        );
    }
    drop(tables);
    tracing::info!(
        repository = %asked.path,
        account = %person.account,
        allowed = body.allow,
        "answered a request to push to a protected main"
    );
    Ok(StatusCode::NO_CONTENT.into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_expire_and_the_oldest_of_a_session_go_first() {
        let mut table = Expiring::default();
        for n in 0..=MAX_PER_SESSION {
            table.insert(format!("a{n}"), "a", n, 100, 0);
        }
        table.insert("b".to_owned(), "b", 7, 50, 0);
        assert_eq!(table.get("a0", 1), None);
        assert_eq!(table.get("a1", 1), Some(&1));
        assert_eq!(table.get("b", 49), Some(&7));
        assert_eq!(table.get("b", 50), None);
        table.insert("c".to_owned(), "c", 9, 200, 100);
        assert_eq!(table.entries.len(), 1);
    }

    #[test]
    fn an_allowance_is_for_one_session_and_repository() {
        assert_ne!(allowance("s", "r1"), allowance("s", "r2"));
        assert_ne!(allowance("s1", "r"), allowance("s2", "r"));
    }
}
