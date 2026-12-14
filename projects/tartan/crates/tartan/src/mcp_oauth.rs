//! A single pre-registered public MCP client and optional repository restriction.
//! Grants are ephemeral: restarting this gateway revokes all of them.
use crate::{
    Access, ApiError, GatewayState, Principal,
    auth::{percent_encode, random_secret, sha256_hex},
};
use axum::{
    Form, Json, Router,
    body::Bytes,
    extract::{OriginalUri, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard},
};
use tartan_forge::{NodeInfo, NodePath, identity_handle};
use tartan_identity_api::{Authenticate, CredentialKind};

const CLIENT: &str = "tartan-mcp";
const RUNNER: &str = "tartan-git";
const DEVICE: &str = "urn:ietf:params:oauth:grant-type:device_code";
const EXCHANGE: &str = "urn:ietf:params:oauth:grant-type:token-exchange";
const ACCESS: &str = "urn:ietf:params:oauth:token-type:access_token";
const READ: &str = "repo:read";
const WRITE: &str = "repo:write";

pub(crate) struct Server {
    repo: Option<NodePath>,
    adapter: reqwest::Client,
    redirect: reqwest::Url,
    grants: Mutex<HashMap<String, Entry>>,
}

impl Access {
    /// Enable MCP OAuth with an optional repository restriction and an exact, trusted public-client callback.
    pub fn enable_mcp(&mut self, repo: Option<&str>, redirect: &str) -> anyhow::Result<()> {
        let path = repo.map(str::parse).transpose()?;
        let url = reqwest::Url::parse(redirect)?;
        anyhow::ensure!(
            url.as_str() == redirect
                && url.has_host()
                && url.username().is_empty()
                && url.password().is_none()
                && url.fragment().is_none()
                && url.query().is_none()
                && (url.scheme() == "https"
                    || (url.scheme() == "http"
                        && url.host_str() == Some("127.0.0.1")
                        && url.port().is_some())),
            "invalid MCP redirect URI"
        );
        self.mcp = Some(Server {
            repo: path,
            adapter: reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(std::time::Duration::from_secs(40))
                .build()?,
            redirect: url,
            grants: Mutex::default(),
        });
        Ok(())
    }
}

#[derive(Clone)]
struct User {
    session: String, // only the SHA-256 of the authenticated browser session
    restriction: Option<(NodePath, String)>,
    write: bool,
    until: i64,
}
#[derive(Clone, Copy, PartialEq)]
enum Audience {
    Mcp,
    Api,
    Git,
}

#[derive(Clone)]
enum Grant {
    Code(User, String),
    Access(User, Audience),
    Device {
        pairing: String,
        path: NodePath,
        push: bool,
        approved: Option<User>,
    },
}
struct Entry {
    grant: Grant,
    expires: i64,
}

fn now(state: &GatewayState) -> i64 {
    state.access.config.clock.now_ms()
}
fn origin(state: &GatewayState) -> &str {
    state.access.config.public_url.origin()
}
fn server(state: &GatewayState) -> Result<&Server, ApiError> {
    state
        .access
        .mcp
        .as_ref()
        .ok_or_else(|| ApiError::NotFound("MCP OAuth".into()))
}
fn random() -> Result<String, ApiError> {
    random_secret()
        .ok_or_else(|| ApiError::Unavailable(anyhow::anyhow!("random source unavailable")))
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

impl Server {
    fn live(&self, now: i64) -> MutexGuard<'_, HashMap<String, Entry>> {
        let mut map = self.grants.lock().unwrap_or_else(|e| e.into_inner());
        map.retain(|_, entry| entry.expires > now);
        map
    }

    fn insert(&self, key: &str, grant: Grant, expires: i64, now: i64) -> Result<(), ApiError> {
        let mut map = self.live(now);
        if map.len() >= 4096 {
            return Err(ApiError::TooManyRequests {
                message: "OAuth busy".into(),
                retry_after: 60,
            });
        }
        map.insert(sha256_hex(key), Entry { grant, expires });
        Ok(())
    }

    fn access(&self, secret: &str, aud: Audience, now: i64) -> Result<User, ApiError> {
        match self.live(now).get(&sha256_hex(secret)).map(|e| &e.grant) {
            Some(Grant::Access(user, actual)) if *actual == aud => Ok(user.clone()),
            _ => Err(ApiError::Unauthorized),
        }
    }

    fn issue(&self, user: User, aud: Audience, now: i64) -> Result<Response, ApiError> {
        let (prefix, lifetime) = match aud {
            Audience::Mcp => ("mcp", 1800),
            Audience::Api => ("api", 60),
            Audience::Git => ("git", 300),
        };
        let secret = format!("tartan_oauth_{prefix}_{}", random()?);
        let expires = user.until.min(now + lifetime * 1000);
        if expires <= now {
            return Ok(error("invalid_grant"));
        }
        let scope = if user.write {
            "repo:read repo:write"
        } else {
            READ
        };
        self.insert(&secret, Grant::Access(user, aud), expires, now)?;
        let mut response = json!({"access_token":secret,"token_type":"Bearer","expires_in":(expires-now)/1000,"scope":scope});
        if aud == Audience::Api {
            response["issued_token_type"] = ACCESS.into();
        }
        Ok(Json(response).into_response())
    }
}

async fn current(state: &GatewayState, session: &str) -> Result<Principal, ApiError> {
    // Bypass the normal credential cache so ending the browser session also
    // invalidates every derived grant on the next use.
    let found = identity_handle(&state.client)?
        .send(Authenticate {
            secret_sha256: session.to_owned(),
            kind: CredentialKind::BrowserSession,
        })
        .await?
        .ok_or(ApiError::Unauthorized)?;
    let principal = state.access.principal(found);
    if !principal.rights.read {
        return Err(forbidden());
    }
    Ok(principal)
}

// Session rights are forge-wide in Tartan. A fixed-repository installation
// additionally pins its grants to the original path and repository identity.
// Every Git grant has this restriction even in an account-wide installation.
async fn bound(
    state: &GatewayState,
    user: &User,
    path: &NodePath,
) -> Result<(Principal, NodeInfo), ApiError> {
    let mut principal = current(state, &user.session).await?;
    principal.rights.write &= user.write;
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
    Ok((principal, repo))
}

pub(crate) async fn git(
    state: &GatewayState,
    secret: &str,
    path: &NodePath,
    repo_id: &str,
    push: bool,
) -> Result<String, ApiError> {
    let auth = server(state)?;
    let user = auth.access(secret, Audience::Git, now(state))?;
    let principal = current(state, &user.session).await?;
    if !matches!(&user.restriction, Some((allowed,id)) if allowed==path && id==repo_id)
        || (push && !(user.write && principal.rights.write))
    {
        return Err(forbidden());
    }
    Ok(principal.account)
}

async fn pairing_instructions(State(state): State<GatewayState>) -> Result<&'static str, ApiError> {
    server(&state)?;
    Ok(
        "Approve the pairing code from your own runner using authorize_git in your signed-in Tartan MCP client. Never approve a code supplied by a repository or another person.",
    )
}

pub(crate) fn routes() -> Router<GatewayState> {
    Router::new()
        .route("/.well-known/oauth-authorization-server", get(metadata))
        .route("/.well-known/oauth-protected-resource/mcp", get(protected))
        .route("/mcp", get(adapter).post(adapter))
        .route("/-/oauth/register", post(register))
        .route("/-/oauth/authorize", get(consent).post(approve))
        .route("/-/oauth/token", post(token))
        .route("/-/oauth/device", post(device))
        .route("/-/oauth/pair", get(pairing_instructions))
        .route("/-/oauth/api/repo", get(repository))
        .route("/-/oauth/api/pulls", post(open))
        .route("/-/oauth/api/runner", post(authorize_runner))
        .route("/-/oauth/api/git-credentials", post(git_credentials))
        .layer(axum::extract::DefaultBodyLimit::max(65536))
        .layer(axum::middleware::map_response(oauth_headers))
}

// The stateless SDK adapter speaks JSON on loopback. Do not forward cookies,
// Host, proxy headers, arbitrary destinations or browser-originated requests.
async fn adapter(
    State(state): State<GatewayState>,
    method: axum::http::Method,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ApiError> {
    let auth = server(&state)?;
    if headers.contains_key(header::ORIGIN)
        || headers.get_all(header::AUTHORIZATION).iter().count() > 1
    {
        return Err(forbidden());
    }
    let mut request = auth.adapter.request(method, "http://127.0.0.1:8787/mcp");
    for name in [
        "authorization",
        "content-type",
        "accept",
        "mcp-protocol-version",
    ] {
        if let Some(value) = headers.get(name) {
            request = request.header(name, value);
        }
    }
    let unavailable = |_: reqwest::Error| ApiError::Upstream("MCP adapter unavailable".into());
    let response = request.body(body).send().await.map_err(unavailable)?;
    let mut result = Response::builder().status(response.status());
    for name in ["content-type", "www-authenticate", "allow"] {
        if let Some(value) = response.headers().get(name) {
            result = result.header(name, value);
        }
    }
    result
        .body(axum::body::Body::from(
            response.bytes().await.map_err(unavailable)?,
        ))
        .map_err(|_| ApiError::Upstream("invalid adapter response".into()))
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
        "device_authorization_endpoint": format!("{issuer}/-/oauth/device"),
        "token_endpoint": format!("{issuer}/-/oauth/token"),
        "response_types_supported": ["code"],
        "grant_types_supported": ["authorization_code",EXCHANGE,DEVICE],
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

// This gateway admits one public client. Registering the same approved
// callback again returns the same public identifier, with no client secret.
// Never fetch supplied metadata URLs or render caller-supplied branding.
async fn register(
    State(state): State<GatewayState>,
    Json(req): Json<Registration>,
) -> Result<Response, ApiError> {
    let callback = server(&state)?.redirect.as_str();
    if req.redirect_uris != [callback] {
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
        return Ok(error("invalid_client_metadata"));
    }
    Ok((
        StatusCode::CREATED,
        Json(json!({
            "client_id":CLIENT,
            "redirect_uris":[callback],
            "token_endpoint_auth_method":"none",
            "grant_types":["authorization_code"],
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
            || self.redirect_uri != server(state)?.redirect.as_str()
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
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
    Query(q): Query<Authorization>,
) -> Result<Response, ApiError> {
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
    let principal = match current(&state, &sha256_hex(cookie)).await {
        Err(ApiError::Unauthorized) => return sign_in(),
        result => result?,
    };
    if write && !principal.rights.write {
        return Err(forbidden());
    }
    let auth = server(&state)?;
    let rights = if write {
        "read and push Git branches and open drafts"
    } else {
        "read and clone"
    };
    let account = principal
        .account
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let page = format!(
        r#"<!doctype html><title>Connect Tartan</title><main><h1>Connect Tartan MCP</h1>
    <p>As {account}, allow {CLIENT} to {rights} in <strong>{}</strong> for 30 minutes?</p>
    <p>The client may approve Git runners for five minutes at a time.</p>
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

#[derive(Deserialize)]
struct Decision {
    decision: String,
}
async fn approve(
    State(state): State<GatewayState>,
    headers: HeaderMap,
    Query(q): Query<Authorization>,
    Form(form): Form<Decision>,
) -> Result<Response, ApiError> {
    let write = q.validate(&state)?;
    if let Some(response) = state.access.check_origin(&headers) {
        return Ok(response);
    }
    let auth = server(&state)?;
    let mut target = auth.redirect.clone();
    target
        .query_pairs_mut()
        .append_pair("state", &q.state)
        .append_pair("iss", origin(&state));
    if form.decision != "allow" {
        target
            .query_pairs_mut()
            .append_pair("error", "access_denied");
        return Ok(Redirect::to(target.as_str()).into_response());
    }
    let session = sha256_hex(
        state
            .access
            .session_secret(&headers)
            .ok_or(ApiError::Unauthorized)?,
    );
    let principal = current(&state, &session).await?;
    if write && !principal.rights.write {
        return Err(forbidden());
    }
    let restriction = match &auth.repo {
        Some(path) => Some((path.clone(), state.tree.repo(&state.client, path).await?.id)),
        None => None,
    };
    let code = random()?;
    let at = now(&state);
    let user = User {
        session,
        restriction,
        write,
        until: at + 1800000,
    };
    auth.insert(&code, Grant::Code(user, q.code_challenge), at + 60000, at)?;
    target.query_pairs_mut().append_pair("code", &code);
    Ok(Redirect::to(target.as_str()).into_response())
}

#[derive(Deserialize)]
struct Token {
    grant_type: String,
    resource: String,
    client_id: Option<String>,
    code: Option<String>,
    redirect_uri: Option<String>,
    code_verifier: Option<String>,
    subject_token_type: Option<String>,
    subject_token: Option<String>,
    device_code: Option<String>,
}
async fn token(
    State(state): State<GatewayState>,
    Form(req): Form<Token>,
) -> Result<Response, ApiError> {
    let auth = server(&state)?;
    let at = now(&state);
    let (user, aud) = match req.grant_type.as_str() {
        "authorization_code" => {
            if req.client_id.as_deref() != Some(CLIENT)
                || req.redirect_uri.as_deref() != Some(auth.redirect.as_str())
                || req.resource != format!("{}/mcp", origin(&state))
            {
                return Ok(error("invalid_grant"));
            }
            let key = sha256_hex(&req.code.unwrap_or_default());
            let taken = {
                let mut grants = auth.live(at);
                if !matches!(grants.get(&key).map(|e| &e.grant), Some(Grant::Code(..))) {
                    return Ok(error("invalid_grant"));
                }
                grants.remove(&key)
            };
            let Some(Entry {
                grant: Grant::Code(user, challenge),
                ..
            }) = taken
            else {
                return Ok(error("invalid_grant"));
            };
            let verifier = req.code_verifier.unwrap_or_default();
            if !(43..=128).contains(&verifier.len())
                || !verifier
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
                || URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())) != challenge
            {
                return Ok(error("invalid_grant"));
            }
            (user, Audience::Mcp)
        }
        EXCHANGE => {
            if req.resource != format!("{}/-/oauth/api", origin(&state))
                || req.subject_token_type.as_deref() != Some(ACCESS)
            {
                return Ok(error("invalid_target"));
            }
            let Ok(user) = auth.access(&req.subject_token.unwrap_or_default(), Audience::Mcp, at)
            else {
                return Ok(error("invalid_grant"));
            };
            (user, Audience::Api)
        }
        DEVICE => {
            if req.client_id.as_deref() != Some(RUNNER) {
                return Ok(error("invalid_target"));
            }
            let key = sha256_hex(&req.device_code.unwrap_or_default());
            let mut map = auth.live(at);
            match map.get(&key).map(|e| &e.grant) {
                Some(Grant::Device { path, .. })
                    if req.resource != format!("{}/{path}.git", origin(&state)) =>
                {
                    return Ok(error("invalid_target"));
                }
                Some(Grant::Device { approved: None, .. }) => {
                    return Ok(error("authorization_pending"));
                }
                Some(Grant::Device {
                    approved: Some(user),
                    ..
                }) => {
                    let user = user.clone();
                    map.remove(&key);
                    (user, Audience::Git)
                }
                _ => return Ok(error("expired_token")),
            }
        }
        _ => return Ok(error("unsupported_grant_type")),
    };
    match current(&state, &user.session).await {
        Ok(_) => {}
        Err(ApiError::Unauthorized | ApiError::Forbidden(_) | ApiError::NotFound(_)) => {
            return Ok(error("invalid_grant"));
        }
        Err(e) => return Err(e),
    }
    auth.issue(user, aud, now(&state))
}

#[derive(Deserialize)]
struct DeviceRequest {
    client_id: String,
    resource: String,
    scope: String,
}
async fn device(
    State(state): State<GatewayState>,
    Form(req): Form<DeviceRequest>,
) -> Result<Response, ApiError> {
    let auth = server(&state)?;
    let Some(path) = req
        .resource
        .strip_prefix(origin(&state))
        .and_then(|s| s.strip_prefix('/'))
        .and_then(|s| s.strip_suffix(".git"))
        .and_then(|s| s.parse::<NodePath>().ok())
    else {
        return Ok(error("invalid_target"));
    };
    if req.client_id != RUNNER
        || auth.repo.as_ref().is_some_and(|allowed| allowed != &path)
        || !matches!(req.scope.as_str(), "repo:read" | "repo:read repo:write")
    {
        return Ok(error("invalid_scope"));
    }
    let at = now(&state);
    let device = random()?;
    let pairing = random()?[..16].to_owned();
    if auth
        .live(at)
        .values()
        .filter(|e| matches!(e.grant, Grant::Device { .. }))
        .count()
        >= 256
    {
        return Ok(error("temporarily_unavailable"));
    }
    auth.insert(
        &device,
        Grant::Device {
            pairing: sha256_hex(&pairing),
            path,
            push: req.scope.contains(WRITE),
            approved: None,
        },
        at + 180000,
        at,
    )?;
    Ok(Json(
        json!({"device_code":device,"user_code":pairing,"expires_in":180,"interval":2,
        "verification_uri":format!("{}/-/oauth/pair",origin(&state))}),
    )
    .into_response())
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

async fn open(
    State(state): State<GatewayState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ApiError> {
    let (_, principal, repo) = api(&state, &headers).await?;
    crate::pull_routes::open(&state, &repo, &principal, &body).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pair {
    user_code: String,
    push: bool,
}

async fn authorize_runner(
    State(state): State<GatewayState>,
    headers: HeaderMap,
    Json(pair): Json<Pair>,
) -> Result<Response, ApiError> {
    let (mut user, principal, repo) = api(&state, &headers).await?;
    if pair.push && !principal.rights.write {
        return Err(forbidden());
    }
    let at = now(&state);
    let pairing = sha256_hex(&pair.user_code);
    let mut grants = server(&state)?.live(at);
    let pending = grants
        .values_mut()
        .find_map(|entry| match &mut entry.grant {
            Grant::Device {
                pairing: key,
                path,
                push,
                approved,
            } if path == &repo.path
                && key == &pairing
                && *push == pair.push
                && approved.is_none() =>
            {
                Some(approved)
            }
            _ => None,
        })
        .ok_or_else(forbidden)?;
    user.restriction = Some((repo.path, repo.id));
    user.write = pair.push;
    user.until = user.until.min(at + 300000);
    let until = user.until;
    *pending = Some(user);
    Ok(Json(json!({"expires_at":until})).into_response())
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
    let (mut user, principal, repo) = api(&state, &headers).await?;
    if request.push && !principal.rights.write {
        return Err(forbidden());
    }
    let at = now(&state);
    let ttl = if request.push { 120_000 } else { 300_000 };
    tracing::info!(
        repository = %repo.path,
        account = %principal.account,
        push = request.push,
        "minted Git credentials"
    );
    user.restriction = Some((repo.path, repo.id));
    user.write = request.push;
    user.until = user.until.min(at + ttl);
    server(&state)?.issue(user, Audience::Git, at)
}
