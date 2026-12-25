//! Git smart HTTP at a repository's path (design D3): `<path>.git/info/refs`,
//! `<path>.git/git-upload-pack` and `<path>.git/git-receive-pack` are forwarded to the
//! repository's location on the Git host, so clone URLs follow the tree while the Git host keeps
//! naming repositories by two segments. The same works without `.git`, where the address is also
//! that of a page: `<path>/info/refs` is Git's only with the `service` Git always names, and the
//! other two only as a POST, which no page takes.
//!
//! Only those three endpoints are forwarded, so the Git host's own API (including repository
//! creation) is never reachable through the forge. Bodies stream both ways with no timeout, so
//! a long push is not cut off. Cookies are dropped and credentials are never logged.
//!
//! A client that presents a Tartan access token, or the short-lived Git token that `tt` gets for its
//! sign-in ([`crate::git_sign_in`]), as the Basic password, the way Git sends credentials, or as a
//! bearer, is a person: the gateway checks what they may do in the
//! repository (push branches or tags, or read it) and the token's repository limits, then forwards
//! with the forge's own Git host credential and names the account in `X-Walgit-Principal`, so
//! the Git host records who pushed. The Git host must list the forge's credential among its
//! `trusted_forwarders`. A person's push is put to the forge's rules, and to the extensions that
//! gate ref updates, before any of it is forwarded (see [`crate::push_gate`]). The name says when
//! CI must not trust what they push. The Git host's configured token is forwarded unchanged.

use std::sync::OnceLock;
use std::time::Instant;

use anyhow::Context as _;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderName, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use base64::Engine as _;
use tartan_config::access::{BRANCHES_PUSH, BUILDS_TRUSTED, TAGS_PUSH};
use tartan_forge::{NodeInfo, NodePath, forwarded_pusher, git_host_forwarding_token, git_host_url};
use tartan_identity_api::{CLI_SESSION_PREFIX, TOKEN_PREFIX};

use crate::ApiError;
use crate::access::{Principal, PrincipalKind};
use crate::gateway::{GatewayState, HttpClientFactory};
use crate::git_sign_in::GIT_PREFIX;
use crate::push_gate;
use crate::tree_routes::repos_cover;

/// Request headers forwarded to the Git host.
const REQUEST_HEADERS: [HeaderName; 7] = [
    header::AUTHORIZATION,
    header::CONTENT_TYPE,
    header::CONTENT_ENCODING,
    header::ACCEPT,
    HeaderName::from_static("git-protocol"),
    HeaderName::from_static("traceparent"),
    HeaderName::from_static("tracestate"),
];

/// The header that names the person a forwarded push is for.
const PRINCIPAL_HEADER: &str = "x-walgit-principal";

/// Response headers forwarded back to the client.
const RESPONSE_HEADERS: [HeaderName; 6] = [
    header::WWW_AUTHENTICATE,
    header::CONTENT_TYPE,
    header::CONTENT_ENCODING,
    header::CACHE_CONTROL,
    header::EXPIRES,
    header::PRAGMA,
];

/// The Git endpoint a request names, and the method it takes.
fn endpoint(suffix: &str) -> Option<Method> {
    match suffix {
        "info/refs" => Some(Method::GET),
        "git-upload-pack" | "git-receive-pack" => Some(Method::POST),
        _ => None,
    }
}

/// Whether a request is for one of Git's smart HTTP endpoints of some repository path.
pub(crate) fn is_git_request(method: &Method, uri: &Uri) -> bool {
    parse(method, uri).is_some()
}

/// Splits `/<path>.git/<endpoint>` or `/<path>/<endpoint>` into the repository's path and the
/// endpoint. Paths under `/-/` and `/v2/` belong to the forge's own routes and are never a
/// repository.
fn parse<'a>(method: &Method, uri: &'a Uri) -> Option<(NodePath, &'a str)> {
    let rest = uri.path().strip_prefix('/')?;
    if rest.starts_with("-/") || rest.starts_with("v2/") {
        return None;
    }
    if let Some((path, suffix)) = rest.split_once(".git/") {
        endpoint(suffix)?;
        return Some((path.parse().ok()?, suffix));
    }
    // A group or repository can be named like an endpoint, so the last one in the path counts, and
    // only a request that cannot be for a page.
    let (path, suffix) = ["info/refs", "git-upload-pack", "git-receive-pack"]
        .into_iter()
        .find_map(|suffix| Some((rest.strip_suffix(suffix)?.strip_suffix('/')?, suffix)))?;
    if endpoint(suffix).as_ref() != Some(method)
        || (suffix == "info/refs" && !names_service(uri.query(), &["upload", "receive"]))
    {
        return None;
    }
    Some((path.parse().ok()?, suffix))
}

/// Whether a query names one of `services` (`service=git-<service>-pack`).
fn names_service(query: Option<&str>, services: &[&str]) -> bool {
    query.unwrap_or_default().split('&').any(|pair| {
        pair.strip_prefix("service=git-")
            .and_then(|service| service.strip_suffix("-pack"))
            .is_some_and(|service| services.contains(&service))
    })
}

fn http() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    // Connect timeout and redirect suppression; no overall timeout so large pushes finish.
    CLIENT.get_or_init(HttpClientFactory::proxy)
}

fn not_found() -> Response {
    (StatusCode::NOT_FOUND, "not found\n").into_response()
}

/// The secret a Git client presents: a Basic password, or a bearer.
pub(crate) fn presented_secret(headers: &HeaderMap) -> Option<String> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    if let Some(bearer) = value.strip_prefix("Bearer ") {
        return Some(bearer.trim().to_owned());
    }
    let encoded = value.strip_prefix("Basic ")?;
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(encoded.trim())
        .ok()?;
    let decoded = String::from_utf8(decoded).ok()?;
    let (_, password) = decoded.split_once(':')?;
    Some(password.to_owned())
}

/// Whether a request pushes: the receive-pack endpoint, or its advertisement.
fn is_push(suffix: &str, query: Option<&str>) -> bool {
    suffix == "git-receive-pack" || (suffix == "info/refs" && names_service(query, &["receive"]))
}

/// A Git client must be asked for credentials with a Basic challenge. The second, Bearer challenge
/// names the scope a credential helper should ask for (RFC 6750); Git passes both to helpers.
fn challenge(message: &str, push: bool) -> Response {
    let mut response = (StatusCode::UNAUTHORIZED, format!("{message}\n")).into_response();
    response.headers_mut().insert(
        header::WWW_AUTHENTICATE,
        header::HeaderValue::from_static("Basic realm=\"Tartan\""),
    );
    response.headers_mut().append(
        header::WWW_AUTHENTICATE,
        header::HeaderValue::from_static(if push {
            "Bearer realm=\"Tartan\", scope=\"repo:read repo:write\""
        } else {
            "Bearer realm=\"Tartan\", scope=\"repo:read\""
        }),
    );
    response
}

/// Why a request's Tartan credential was not accepted.
pub(crate) enum Refusal {
    /// No usable credential: the client should be asked for one.
    Challenge(&'static str),
    /// A valid credential without the rights the request needs.
    Forbidden(&'static str),
    /// A valid credential of somebody who may not know that the repository exists.
    Unknown,
    /// The check itself failed.
    Failed(Box<Response>),
}

impl From<ApiError> for Refusal {
    fn from(error: ApiError) -> Self {
        match error {
            ApiError::Unauthorized => {
                Refusal::Challenge("this Git token has expired, or its sign-in has ended")
            }
            error => Refusal::Failed(Box::new(error.into_response())),
        }
    }
}

/// What pushing to a repository's Git takes, any of them; [`push_gate`] then looks at each ref.
pub(crate) const PUSH: [&str; 2] = [BRANCHES_PUSH, TAGS_PUSH];

/// Who a request for `repo` is from, when it presents a Tartan credential (an access token, a
/// CLI session or an MCP Git token): the principal as it is there, once it may read, or change
/// things with any of the permissions `write` names. `Ok(None)` when it presents no Tartan
/// credential.
pub(crate) async fn tartan_person(
    state: &GatewayState,
    headers: &HeaderMap,
    repo: &NodeInfo,
    write: Option<&[&str]>,
) -> Result<Option<Principal>, Refusal> {
    if headers.get_all(header::AUTHORIZATION).iter().count() > 1 {
        return Err(Refusal::Challenge("ambiguous credentials"));
    }
    let Some(secret) = presented_secret(headers) else {
        return Ok(None);
    };
    if secret.starts_with("tartan_oauth_") {
        let principal =
            crate::mcp_oauth::git(state, &secret, &repo.path, &repo.id, write.is_some())
                .await
                .map_err(Refusal::from)?;
        return admitted(state, &principal, repo, write).await.map(Some);
    }
    if !secret.starts_with(TOKEN_PREFIX) && !secret.starts_with(CLI_SESSION_PREFIX) {
        return Ok(None);
    }
    let principal = match state.access.bearer_principal(&state.client, &secret).await {
        Ok(Some(principal)) => principal,
        Ok(None) => return Err(Refusal::Challenge("this Tartan credential is not valid")),
        Err(error) => return Err(Refusal::Failed(Box::new(error.into_response()))),
    };
    if let PrincipalKind::Token {
        repos: Some(repos), ..
    } = &principal.kind
    {
        let segments: Vec<&str> = repo.path.segments().iter().map(|s| s.as_str()).collect();
        if !repos_cover(repos, &segments) {
            return Err(Refusal::Forbidden(
                "this token is limited to other repositories",
            ));
        }
    }
    admitted(state, &principal, repo, write).await.map(Some)
}

/// `principal` as it is in `repo`, once it may do what [`tartan_person`] was asked for.
async fn admitted(
    state: &GatewayState,
    principal: &Principal,
    repo: &NodeInfo,
    write: Option<&[&str]>,
) -> Result<Principal, Refusal> {
    let here = match crate::repo_rights::in_repo(state, principal, repo).await {
        Ok(Some(here)) => here,
        Ok(None) => return Err(Refusal::Unknown),
        Err(error) => return Err(Refusal::Failed(Box::new(error.into_response()))),
    };
    match write {
        Some(permissions) if !here.may(permissions) => {
            Err(Refusal::Forbidden("you may not push to this repository"))
        }
        None if !here.rights.read => Err(Refusal::Forbidden("you may not read this repository")),
        _ => Ok(here),
    }
}

/// [`tartan_person`] for Git itself and for the files of extensions, which also take the Git tokens
/// of `tt` and not the CLI session behind them: that one lasts for weeks and administers the forge.
pub(crate) async fn git_person(
    state: &GatewayState,
    headers: &HeaderMap,
    repo: &NodeInfo,
    write: Option<&[&str]>,
) -> Result<Option<Principal>, Refusal> {
    let secret = presented_secret(headers).unwrap_or_default();
    if secret.starts_with(CLI_SESSION_PREFIX) {
        return Err(Refusal::Challenge(
            "a tt session is no password; run `tt login` with a current tt, which sets Git up",
        ));
    }
    if !secret.starts_with(GIT_PREFIX) || headers.get_all(header::AUTHORIZATION).iter().count() > 1
    {
        return tartan_person(state, headers, repo, write).await;
    }
    let person = crate::git_sign_in::person(state, &secret, repo).await?;
    let here = admitted(state, &person, repo, write).await?;
    Ok(Some(if here.rights.admin {
        here
    } else {
        here.without_access_change()
    }))
}

/// Who a Git request is from, when it is a Tartan person, once their rights on
/// `repo` admit the request. `Ok(None)` for any other credential, which is forwarded unchanged.
async fn person(
    state: &GatewayState,
    headers: &HeaderMap,
    repo: &NodeInfo,
    push: bool,
) -> Result<Option<Principal>, Box<Response>> {
    git_person(state, headers, repo, push.then_some(&PUSH))
        .await
        .map_err(|refusal| {
            Box::new(match refusal {
                Refusal::Challenge(message) => challenge(message, push),
                Refusal::Forbidden(message) => {
                    (StatusCode::FORBIDDEN, format!("{message}\n")).into_response()
                }
                Refusal::Unknown => not_found(),
                Refusal::Failed(response) => *response,
            })
        })
}

/// The gateway's own pushes to one repository, in the name of a person whose push it checks.
pub(crate) struct ReceivePack {
    url: String,
    headers: reqwest::header::HeaderMap,
}

impl ReceivePack {
    pub(crate) fn new(repo: &NodeInfo, pusher: &Principal) -> anyhow::Result<Self> {
        let (owner, name) = repo
            .git_location
            .as_deref()
            .and_then(|location| location.split_once('/'))
            .context("the repository has no Git host location")?;
        let token = git_host_forwarding_token()?.context("the Git host has no credential")?;
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert(
            header::AUTHORIZATION,
            header::HeaderValue::from_str(&format!("Bearer {token}"))?,
        );
        headers.insert(
            HeaderName::from_static(PRINCIPAL_HEADER),
            header::HeaderValue::from_str(&forwarded_pusher(&pusher.account, false))?,
        );
        headers.insert(
            header::CONTENT_TYPE,
            header::HeaderValue::from_static("application/x-git-receive-pack-request"),
        );
        Ok(Self {
            url: format!("{}/git-receive-pack", git_host_url(owner, name)?),
            headers,
        })
    }

    /// Sends a push and returns the Git host's report.
    pub(crate) async fn send(&self, body: reqwest::Body) -> anyhow::Result<String> {
        let response = http()
            .post(&self.url)
            .headers(self.headers.clone())
            .body(body)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(reqwest::Error::without_url)?;
        let report = response
            .bytes()
            .await
            .map_err(reqwest::Error::without_url)?;
        Ok(String::from_utf8_lossy(&report).into_owned())
    }
}

/// Git smart HTTP for a repository path, else 404.
pub(crate) async fn git_smart_http(
    State(state): State<GatewayState>,
    request: Request,
) -> Response {
    let uri = request.uri().clone();
    let Some((path, suffix)) = parse(request.method(), &uri) else {
        return not_found();
    };
    if Some(request.method()) != endpoint(suffix).as_ref() {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    let repo = match state.tree.resolve(&state.client, &path).await {
        Ok(Some(node)) if node.kind == tartan_forge::NodeKind::Repo => node,
        Ok(_) => return not_found(),
        Err(error) => return error.into_response(),
    };
    let push = is_push(suffix, request.uri().query());
    let pusher = match person(&state, request.headers(), &repo, push).await {
        Ok(person) => person,
        Err(response) => return *response,
    };
    let mut trusted_forwarder = false;
    if pusher.is_none() {
        // Only the configured Git host forwarding token may pass through without a Tartan
        // principal; never forward arbitrary client `Authorization` headers to walgit.
        trusted_forwarder = match (
            presented_secret(request.headers()),
            git_host_forwarding_token(),
        ) {
            (Some(secret), Ok(Some(token))) => {
                !token.is_empty()
                    && crate::auth::constant_time_eq(secret.as_bytes(), token.as_bytes())
            }
            _ => false,
        };
        if push {
            if !trusted_forwarder {
                return challenge("sign in to push to this repository", push);
            }
        } else {
            match crate::tree_routes::is_private(&state, &repo).await {
                Ok(true) if !trusted_forwarder => {
                    return challenge("sign in to access this repository", push);
                }
                Ok(_) => {}
                Err(error) => return error.into_response(),
            }
        }
    }
    let Some((owner, name)) = repo.git_location.as_deref().and_then(|l| l.split_once('/')) else {
        tracing::error!(repo = %repo.id, "repository has no Git host location");
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let base = match git_host_url(owner, name) {
        Ok(base) => base,
        Err(error) => return crate::ApiError::Unavailable(error).into_response(),
    };
    let mut url = format!("{base}/{suffix}");
    if let Some(query) = request.uri().query() {
        url.push('?');
        url.push_str(query);
    }

    let (parts, mut body) = request.into_parts();
    let mut stored = None;
    if suffix == "git-receive-pack"
        && let Some(pusher) = &pusher
    {
        body = match push_gate::ask(&state, &repo, pusher, &parts.headers, body).await {
            Ok(cleared) => {
                stored = cleared.stored;
                cleared.body
            }
            Err(response) => return *response,
        };
    }
    let mut forwarded = reqwest::header::HeaderMap::new();
    for name in REQUEST_HEADERS {
        if name == header::AUTHORIZATION && !trusted_forwarder {
            continue;
        }
        for value in parts.headers.get_all(&name) {
            forwarded.append(name.clone(), value.clone());
        }
    }
    // Inject the active span's W3C trace context (overwriting any incoming header with this hop's
    // child span ID, while preserving an incoming header if no OTel subscriber is active).
    tartan_telemetry::inject_http_context(&mut forwarded);
    if let Some(pusher) = pusher {
        // The person's credential stays here; the Git host sees the forge's, and who it is for.
        let token = match git_host_forwarding_token() {
            Ok(Some(token)) => token,
            Ok(None) => {
                tracing::error!(
                    "the Git host has no credential to forward a person's request with"
                );
                return StatusCode::SERVICE_UNAVAILABLE.into_response();
            }
            Err(error) => return crate::ApiError::Unavailable(error).into_response(),
        };
        let trusted = !push || pusher.permissions.allow(BUILDS_TRUSTED);
        let mut forwarded_account = forwarded_pusher(&pusher.account, trusted);
        if suffix == "git-receive-pack"
            && let Some(secret) = presented_secret(&parts.headers)
            && secret.starts_with("tartan_oauth_")
            && let Some(marker) = crate::mcp_oauth::push_marker(&state, &secret)
        {
            forwarded_account.push_str(&marker);
        }
        let (Ok(authorization), Ok(principal)) = (
            header::HeaderValue::from_str(&format!("Bearer {token}")),
            header::HeaderValue::from_str(&forwarded_account),
        ) else {
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        };
        forwarded.insert(header::AUTHORIZATION, authorization);
        forwarded.insert(HeaderName::from_static(PRINCIPAL_HEADER), principal);
    }
    let method = parts.method;
    let started = Instant::now();
    let upstream = tracing::Instrument::instrument(
        http()
            .request(method.clone(), &url)
            .headers(forwarded)
            .body(reqwest::Body::wrap_stream(body.into_data_stream()))
            .send(),
        tracing::info_span!(
            "git_proxy.forward",
            repo = %path,
            suffix,
            push,
            http.request.method = %method
        ),
    )
    .await;
    let upstream = match upstream {
        Ok(response) => {
            tartan_telemetry::metrics().record_http_client(
                "walgit-git",
                method.as_str(),
                Some(response.status().as_u16()),
                started.elapsed(),
            );
            response
        }
        Err(error) => {
            tartan_telemetry::metrics().record_http_client(
                "walgit-git",
                method.as_str(),
                None,
                started.elapsed(),
            );
            // The error names the URL, never the request's headers.
            tracing::warn!(%path, %suffix, error = %error.without_url(), "the Git host did not answer");
            if let Some(stored) = stored {
                stored.forget().await;
            }
            return (StatusCode::BAD_GATEWAY, "the Git host did not answer\n").into_response();
        }
    };
    let mut headers = HeaderMap::new();
    for name in RESPONSE_HEADERS {
        for value in upstream.headers().get_all(&name) {
            headers.append(name.clone(), value.clone());
        }
    }
    let status = upstream.status();
    let answer = match stored {
        // The push has moved its refs once the whole answer is here.
        Some(stored) => {
            let answer = upstream.bytes().await;
            stored.forget().await;
            match answer {
                Ok(answer) => Body::from(answer),
                Err(_) => {
                    return (StatusCode::BAD_GATEWAY, "the Git host did not answer\n")
                        .into_response();
                }
            }
        }
        None => Body::from_stream(upstream.bytes_stream()),
    };
    let mut response = Response::new(answer);
    *response.status_mut() = status;
    *response.headers_mut() = headers;
    response
}

#[cfg(test)]
mod tests {
    use super::{is_push, parse, presented_secret};
    use axum::http::{HeaderMap, HeaderValue, Method, Uri, header};
    use base64::Engine as _;

    /// The repository path and endpoint that a request is for, if it is Git's.
    fn parsed(method: Method, uri: &str) -> Option<(String, String)> {
        let uri: Uri = uri.parse().expect("uri");
        parse(&method, &uri).map(|(path, suffix)| (path.to_string(), suffix.to_owned()))
    }

    #[test]
    fn git_credentials_are_read_from_basic_or_bearer() {
        let with = |value: &str| {
            let mut headers = HeaderMap::new();
            headers.insert(
                header::AUTHORIZATION,
                HeaderValue::from_str(value).expect("header"),
            );
            presented_secret(&headers)
        };
        // Encoded here rather than written out, so no literal Basic header is committed.
        let basic =
            base64::engine::general_purpose::STANDARD.encode("x-access-token:tartan_pat_abc");
        assert_eq!(
            with(&format!("Basic {basic}")).as_deref(),
            Some("tartan_pat_abc")
        );
        assert_eq!(
            with("Bearer tartan_pat_abc").as_deref(),
            Some("tartan_pat_abc")
        );
        assert_eq!(with("Basic !!!"), None);
        assert_eq!(presented_secret(&HeaderMap::new()), None);
    }

    #[test]
    fn pushes_are_receive_pack_and_its_advertisement() {
        assert!(is_push("git-receive-pack", None));
        assert!(is_push("info/refs", Some("service=git-receive-pack")));
        assert!(!is_push("info/refs", Some("service=git-upload-pack")));
        assert!(!is_push("git-upload-pack", None));
        assert!(!is_push("info/refs", None));
    }

    #[test]
    fn repository_paths_and_endpoints_with_and_without_git() {
        for path in [
            "notes",
            "acme/platform/api",
            // Names that look like an endpoint.
            "acme/info/refs",
            "info/refs",
            "acme/git-upload-pack",
            "git-receive-pack",
        ] {
            for form in [format!("/{path}"), format!("/{path}.git")] {
                for (method, request, suffix) in [
                    (
                        Method::GET,
                        "info/refs?service=git-upload-pack",
                        "info/refs",
                    ),
                    (
                        Method::GET,
                        "info/refs?service=git-receive-pack",
                        "info/refs",
                    ),
                    (Method::POST, "git-upload-pack", "git-upload-pack"),
                    (Method::POST, "git-receive-pack", "git-receive-pack"),
                ] {
                    let uri = format!("{form}/{request}");
                    assert_eq!(
                        parsed(method, &uri),
                        Some((path.to_owned(), suffix.to_owned())),
                        "{uri}"
                    );
                }
            }
        }
        // Only the web shares an address without `.git`, so with it the method is checked later.
        assert!(parsed(Method::GET, "/acme/api.git/info/refs").is_some());
        assert!(parsed(Method::GET, "/acme/api.git/git-upload-pack").is_some());
    }

    #[test]
    fn pages_named_like_an_endpoint_stay_pages() {
        for page in [
            "/acme/info/refs",
            "/acme/info/refs?view=code",
            "/acme/info/refs?service=git-upload-archive",
            "/acme/git-upload-pack",
            "/acme/git-receive-pack?service=git-receive-pack",
            "/info/refs?service=git-upload-pack",
            "/acme/api/-/blob/main/info/refs?service=git-upload-pack",
        ] {
            assert_eq!(parsed(Method::GET, page), None, "{page}");
        }
        for refused in ["/git-upload-pack", "/acme/info/refs", "/acme/api"] {
            assert_eq!(parsed(Method::POST, refused), None, "{refused}");
        }
        let head = parsed(Method::HEAD, "/acme/api/info/refs?service=git-upload-pack");
        assert_eq!(head, None);
    }

    #[test]
    fn only_the_three_endpoints_are_forwarded() {
        for refused in [
            "/acme/api.git/api",
            "/acme/api.git/HEAD",
            "/acme/api.git/objects/info/packs",
            "/acme/api/api/tree/main",
            "/acme/api.git",
            "/-/api/x.git/info/refs",
            "/v2/x.git/info/refs",
            "/Acme/api.git/info/refs",
            "/acme%2Fapi.git/info/refs",
            "/acme/-/api.git/info/refs",
            "/-/api/x/info/refs?service=git-upload-pack",
            "/v2/x/info/refs?service=git-upload-pack",
            "/Acme/api/info/refs?service=git-upload-pack",
            "/acme%2Fapi/info/refs?service=git-upload-pack",
            "/acme/-/api/info/refs?service=git-upload-pack",
            "/acme//info/refs?service=git-upload-pack",
        ] {
            assert_eq!(parsed(Method::GET, refused), None, "{refused}");
        }
    }

    #[test]
    fn forwarded_request_headers_include_w3c_trace_context() {
        assert!(
            super::REQUEST_HEADERS
                .iter()
                .any(|h| h.as_str() == tartan_telemetry::TRACEPARENT_HEADER)
        );
        assert!(
            super::REQUEST_HEADERS
                .iter()
                .any(|h| h.as_str() == tartan_telemetry::TRACESTATE_HEADER)
        );
    }
}
