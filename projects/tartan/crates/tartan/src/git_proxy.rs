//! Git smart HTTP at a repository's path (design D3): `<path>.git/info/refs`,
//! `<path>.git/git-upload-pack` and `<path>.git/git-receive-pack` are forwarded to the
//! repository's location on the Git host, so clone URLs follow the tree while the Git host keeps
//! naming repositories by two segments.
//!
//! Only those three endpoints are forwarded, so the Git host's own API (including repository
//! creation) is never reachable through the forge. Bodies stream both ways with no timeout, so
//! a long push is not cut off. Cookies are dropped and credentials are never logged.
//!
//! A client that presents a Tartan access token or CLI session (as the Basic password, the way
//! Git sends credentials, or as a bearer) is a person: the gateway checks their rights on the
//! repository (write to push, read to fetch) and the token's repository limits, then forwards
//! with the forge's own Git host credential and names the account in `X-Walgit-Principal`, so
//! the Git host records who pushed. The Git host must list the forge's credential among its
//! `trusted_forwarders`. The Git host's configured token is forwarded unchanged.

use std::sync::OnceLock;

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderName, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use base64::Engine as _;
use sha2::{Digest, Sha256};
use tartan_forge::{NodeInfo, NodePath, git_host_forwarding_token, git_host_url, identity_handle};
use tartan_identity_api::{
    CLI_SESSION_PREFIX, CheckGitLease, GIT_PREFIX, IssueGitLease, TOKEN_PREFIX,
};

use crate::ApiError;
use crate::access::{Principal, PrincipalKind};
use crate::gateway::GatewayState;
use crate::tree_routes::repos_cover;

/// Request headers forwarded to the Git host.
const REQUEST_HEADERS: [HeaderName; 5] = [
    header::AUTHORIZATION,
    header::CONTENT_TYPE,
    header::CONTENT_ENCODING,
    header::ACCEPT,
    HeaderName::from_static("git-protocol"),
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

/// Splits `/<path>.git/<endpoint>` into the repository's path and the endpoint. Paths under
/// `/-/` and `/v2/` belong to the forge's own routes and are never a repository.
/// Whether `uri_path` is one of Git's smart HTTP endpoints for some repository path.
pub(crate) fn is_git_path(uri_path: &str) -> bool {
    parse(uri_path).is_some()
}

fn parse(uri_path: &str) -> Option<(NodePath, &str)> {
    let rest = uri_path.strip_prefix('/')?;
    if rest.starts_with("-/") || rest.starts_with("v2/") {
        return None;
    }
    let (path, suffix) = rest.split_once(".git/")?;
    endpoint(suffix)?;
    Some((path.parse().ok()?, suffix))
}

fn http() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    // No timeout: a push of a large repository may take as long as it takes.
    CLIENT.get_or_init(reqwest::Client::new)
}

fn not_found() -> Response {
    (StatusCode::NOT_FOUND, "not found\n").into_response()
}

/// The secret a Git client presents: a Basic password, or a bearer.
fn presented_secret(headers: &HeaderMap) -> Option<String> {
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
    suffix == "git-receive-pack"
        || (suffix == "info/refs"
            && query.is_some_and(|q| q.split('&').any(|pair| pair == "service=git-receive-pack")))
}

/// A Git client must be asked for credentials with a Basic challenge.
fn challenge(message: &str) -> Response {
    let mut response = (StatusCode::UNAUTHORIZED, format!("{message}\n")).into_response();
    response.headers_mut().insert(
        header::WWW_AUTHENTICATE,
        header::HeaderValue::from_static("Basic realm=\"Tartan\""),
    );
    response
}

const GRANT_HEADER: &str = "x-tartan-grant";
const RUNNER_PREFIX: &str = "tartan_runner_";

fn hex_key(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}

// The adapter knows only the runner key fingerprint. Bind it to a fresh
// public challenge so earlier approvals cannot be replayed after rotation.
fn runner_verifier(grant: &str, fingerprint: &str) -> [u8; 32] {
    Sha256::digest(format!("tartan-runner-v1:{grant}:{fingerprint}")).into()
}

/// A dedicated PAT can delegate only its own repository and existing Git rights.
pub(crate) async fn issue_lease(
    state: &GatewayState,
    repo: &NodeInfo,
    principal: &Principal,
    body: &[u8],
) -> Result<Response, ApiError> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Request {
        push: bool,
        runner_sha256: Option<String>,
    }
    let request: Request = serde_json::from_slice(body)
        .map_err(|_| ApiError::BadRequest("expected a push flag".into()))?;
    let denied = || {
        ApiError::Forbidden(
            "a live token limited to this repository with the requested rights is required".into(),
        )
    };
    let PrincipalKind::Token {
        id,
        repos: Some(repos),
    } = &principal.kind
    else {
        return Err(denied());
    };
    let path = repo.path.to_string();
    if repos.as_slice() != [path.as_str()]
        || !principal.rights.read
        || (request.push && !principal.rights.write)
    {
        return Err(denied());
    }
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes)
        .map_err(|_| ApiError::Unavailable(anyhow::anyhow!("random source unavailable")))?;
    let (verifier, mut reply) = if let Some(fingerprint) = request.runner_sha256 {
        if !hex_key(&fingerprint) {
            return Err(ApiError::BadRequest("invalid runner fingerprint".into()));
        }
        let grant = hex::encode(bytes);
        (
            runner_verifier(&grant, &fingerprint),
            serde_json::json!({"grant_id":grant}),
        )
    } else {
        let encoded = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes);
        let secret = format!("{GIT_PREFIX}{encoded}");
        (
            Sha256::digest(secret.as_bytes()).into(),
            serde_json::json!({"secret":secret}),
        )
    };
    let expires_at = identity_handle(&state.client)?
        .send(IssueGitLease {
            parent: id.clone(),
            verifier,
            path,
            repo_id: repo.id.clone(),
            push: request.push,
        })
        .await?
        .ok_or_else(denied)?;
    reply["expires_at"] = expires_at.into();
    Ok(([(header::CACHE_CONTROL, "no-store")], axum::Json(reply)).into_response())
}

async fn delegated(
    state: &GatewayState,
    verifier: [u8; 32],
    repo_id: &str,
) -> Result<Option<Principal>, ApiError> {
    let found = identity_handle(&state.client)?
        .send(CheckGitLease {
            digest: hex::encode(verifier),
            repo_id: repo_id.to_owned(),
        })
        .await?;
    Ok(found.map(|auth| state.access.principal(auth)))
}

/// Who a Git request is from, when it is a Tartan person: their account, once their rights on
/// `path` admit the request. `Ok(None)` for any other credential, which is forwarded unchanged.
async fn person(
    state: &GatewayState,
    headers: &HeaderMap,
    path: &NodePath,
    repo_id: &str,
    push: bool,
) -> Result<Option<String>, Box<Response>> {
    let invalid = || Box::new(challenge("invalid runner grant"));
    if headers.get_all(header::AUTHORIZATION).iter().count() > 1 {
        return Err(invalid());
    }
    let Some(secret) = presented_secret(headers) else {
        if headers.contains_key(GRANT_HEADER) {
            return Err(invalid());
        }
        return Ok(None);
    };
    let result = if secret.starts_with(RUNNER_PREFIX) || headers.contains_key(GRANT_HEADER) {
        let grant = headers
            .get(GRANT_HEADER)
            .and_then(|h| h.to_str().ok())
            .filter(|s| hex_key(s))
            .ok_or_else(invalid)?;
        if headers.get_all(GRANT_HEADER).iter().count() != 1
            || !secret.strip_prefix(RUNNER_PREFIX).is_some_and(hex_key)
        {
            return Err(invalid());
        }
        let fingerprint = hex::encode(Sha256::digest(secret.as_bytes()));
        delegated(state, runner_verifier(grant, &fingerprint), repo_id).await
    } else if secret.starts_with(GIT_PREFIX) {
        delegated(state, Sha256::digest(secret.as_bytes()).into(), repo_id).await
    } else if secret.starts_with(TOKEN_PREFIX) || secret.starts_with(CLI_SESSION_PREFIX) {
        state.access.bearer_principal(&state.client, &secret).await
    } else {
        return Ok(None);
    };
    let principal = match result {
        Ok(Some(principal)) => principal,
        Ok(None) => return Err(Box::new(challenge("this Tartan credential is not valid"))),
        Err(error) => return Err(Box::new(error.into_response())),
    };
    if let PrincipalKind::Token {
        repos: Some(repos), ..
    } = &principal.kind
    {
        let segments: Vec<&str> = path.segments().iter().map(|s| s.as_str()).collect();
        if !repos_cover(repos, &segments) {
            let refused = (
                StatusCode::FORBIDDEN,
                "this token is limited to other repositories\n",
            );
            return Err(Box::new(refused.into_response()));
        }
    }
    let allowed = if push {
        principal.rights.write
    } else {
        principal.rights.read
    };
    if !allowed {
        let message = if push {
            "you may not push to this repository\n"
        } else {
            "you may not read this repository\n"
        };
        return Err(Box::new((StatusCode::FORBIDDEN, message).into_response()));
    }
    Ok(Some(principal.account))
}

/// Git smart HTTP for a repository path, else 404.
pub(crate) async fn git_smart_http(
    State(state): State<GatewayState>,
    request: Request,
) -> Response {
    let uri_path = request.uri().path().to_owned();
    let Some((path, suffix)) = parse(&uri_path) else {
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
    let account = match person(&state, request.headers(), &path, &repo.id, push).await {
        Ok(account) => account,
        Err(response) => return *response,
    };
    if account.is_none() {
        match crate::tree_routes::is_private(&state, &repo).await {
            Ok(true) => {
                // The host also accepts anonymous reads. Only pass through its
                // configured credential, never an arbitrary Authorization header.
                let trusted = match (
                    presented_secret(request.headers()),
                    git_host_forwarding_token(),
                ) {
                    (Some(secret), Ok(Some(token))) => {
                        !token.is_empty()
                            && crate::auth::constant_time_eq(secret.as_bytes(), token.as_bytes())
                    }
                    _ => false,
                };
                if !trusted {
                    return challenge("sign in to access this repository");
                }
            }
            Ok(false) => {}
            Err(error) => return error.into_response(),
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

    let (parts, body) = request.into_parts();
    let mut forwarded = reqwest::header::HeaderMap::new();
    for name in REQUEST_HEADERS {
        for value in parts.headers.get_all(&name) {
            forwarded.append(name.clone(), value.clone());
        }
    }
    if let Some(account) = account {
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
        let (Ok(authorization), Ok(principal)) = (
            header::HeaderValue::from_str(&format!("Bearer {token}")),
            header::HeaderValue::from_str(&account),
        ) else {
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        };
        forwarded.insert(header::AUTHORIZATION, authorization);
        forwarded.insert(HeaderName::from_static(PRINCIPAL_HEADER), principal);
    }
    let upstream = http()
        .request(parts.method, &url)
        .headers(forwarded)
        .body(reqwest::Body::wrap_stream(body.into_data_stream()))
        .send()
        .await;
    let upstream = match upstream {
        Ok(response) => response,
        Err(error) => {
            // The error names the URL, never the request's headers.
            tracing::warn!(%path, %suffix, error = %error.without_url(), "the Git host did not answer");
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
    let mut response = Response::new(Body::from_stream(upstream.bytes_stream()));
    *response.status_mut() = status;
    *response.headers_mut() = headers;
    response
}

#[cfg(test)]
mod tests {
    use super::{is_push, parse, presented_secret};
    use axum::http::{HeaderMap, HeaderValue, header};
    use base64::Engine as _;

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
    fn repository_paths_and_endpoints() {
        let (path, suffix) = parse("/acme/platform/api.git/info/refs").expect("matches");
        assert_eq!(path.to_string(), "acme/platform/api");
        assert_eq!(suffix, "info/refs");
        let (path, suffix) = parse("/notes.git/git-receive-pack").expect("matches");
        assert_eq!(path.to_string(), "notes");
        assert_eq!(suffix, "git-receive-pack");
        assert!(parse("/acme/api.git/git-upload-pack").is_some());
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
        ] {
            assert!(parse(refused).is_none(), "{refused}");
        }
    }
}
