//! Git smart HTTP at a repository's path (design D3): `<path>.git/info/refs`,
//! `<path>.git/git-upload-pack` and `<path>.git/git-receive-pack` are forwarded to the
//! repository's location on the Git host, so clone URLs follow the tree while the Git host keeps
//! naming repositories by two segments.
//!
//! Only those three endpoints are forwarded, so the Git host's own API (including repository
//! creation) is never reachable through the forge. Bodies stream both ways with no timeout, so
//! a long push is not cut off. The client's `Authorization` is forwarded unchanged (pushes use
//! the Git host token) and never logged; cookies are dropped.

use std::sync::OnceLock;

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderName, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use tartan_forge::{NodePath, git_host_url};

use crate::gateway::GatewayState;

/// Request headers forwarded to the Git host.
const REQUEST_HEADERS: [HeaderName; 5] = [
    header::AUTHORIZATION,
    header::CONTENT_TYPE,
    header::CONTENT_ENCODING,
    header::ACCEPT,
    HeaderName::from_static("git-protocol"),
];

/// Response headers forwarded back to the client.
const RESPONSE_HEADERS: [HeaderName; 5] = [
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

/// The gateway's fallback: Git smart HTTP for a repository path, else 404.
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
    use super::parse;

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
