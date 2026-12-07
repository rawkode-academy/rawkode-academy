//! The built web interface, when the gateway serves it (`TARTAN_WEB_DIR`): its files, and
//! `index.html` for every page of the app, whose router reads the clean URL
//! (`/acme/api/-/issues`, `/-/design`). The gateway's own paths never get here: the routes
//! above own `/-/api`, `/-/auth`, `/-/hooks`, `/-/health` and `/v2`, and Git smart HTTP is
//! matched first.

use std::path::Path;

use axum::extract::Request;
use axum::http::{Method, StatusCode};
use axum::response::{IntoResponse, Response};
use tower_http::services::{ServeDir, ServeFile};

/// Paths the gateway owns, which are never the web's even where no route matched.
const GATEWAY_PREFIXES: [&str; 4] = ["/-/api/", "/-/auth/", "/-/hooks/", "/v2/"];

/// Whether `path` is a page of the app rather than a file. Slugs have no dots, so a dot before
/// any `/-/` names a file (`/favicon.svg`, `/_astro/index.js`); after it, a dot is part of a page
/// (`/acme/api/-/blob/main/README.md`).
pub(crate) fn is_app_route(path: &str) -> bool {
    let node = path.split("/-/").next().unwrap_or_default();
    path.starts_with('/') && !path.starts_with("/_astro/") && !node.contains('.')
}

/// Answers `request` from the built web in `dir`.
pub(crate) async fn serve(dir: &Path, request: Request) -> Response {
    let path = request.uri().path();
    if GATEWAY_PREFIXES
        .iter()
        .any(|prefix| path.starts_with(prefix))
        || path == "/v2"
    {
        return (StatusCode::NOT_FOUND, "not found\n").into_response();
    }
    if !matches!(*request.method(), Method::GET | Method::HEAD) {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    let index = dir.join("index.html");
    let answer = if is_app_route(path) {
        ServeFile::new(index).try_call(request).await
    } else {
        ServeDir::new(dir).try_call(request).await
    };
    match answer {
        Ok(response) => response.into_response(),
        Err(error) => {
            tracing::error!(%error, "serving the web interface");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_routes() {
        for page in [
            "/",
            "/acme",
            "/acme/platform/api",
            "/acme/api/-/issues",
            "/acme/api/-/blob/main/README.md",
            "/-/design",
            "/-/sign-in",
        ] {
            assert!(is_app_route(page), "{page}");
        }
        for file in ["/favicon.svg", "/_astro/index.js", "/robots.txt"] {
            assert!(!is_app_route(file), "{file}");
        }
    }

    async fn get(dir: &Path, method: Method, path: &str) -> (StatusCode, String) {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .body(axum::body::Body::empty())
            .expect("request");
        let response = serve(dir, request).await;
        let status = response.status();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        (status, String::from_utf8_lossy(&body).into_owned())
    }

    #[tokio::test]
    async fn serves_the_app_for_its_routes_and_files_as_they_are() {
        let dir = tempfile::tempdir().expect("dir");
        std::fs::write(dir.path().join("index.html"), "<title>Tartan</title>").expect("index");
        std::fs::write(dir.path().join("favicon.svg"), "<svg/>").expect("favicon");
        let dir = dir.path();
        for page in ["/", "/acme/api", "/acme/api/-/issues?x=1", "/-/design"] {
            assert_eq!(
                get(dir, Method::GET, page).await,
                (StatusCode::OK, "<title>Tartan</title>".to_owned()),
                "{page}"
            );
        }
        assert_eq!(
            get(dir, Method::GET, "/favicon.svg").await,
            (StatusCode::OK, "<svg/>".to_owned())
        );
        assert_eq!(
            get(dir, Method::GET, "/missing.js").await.0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            get(dir, Method::GET, "/-/api/nope").await.0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(get(dir, Method::GET, "/v2").await.0, StatusCode::NOT_FOUND);
        assert_eq!(
            get(dir, Method::POST, "/acme/api").await.0,
            StatusCode::METHOD_NOT_ALLOWED
        );
    }
}
