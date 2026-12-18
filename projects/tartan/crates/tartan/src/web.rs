//! The built web interface, when the gateway serves it (`TARTAN_WEB_DIR`): its files, and
//! `index.html` for every page of the app, whose router reads the clean URL
//! (`/acme/api/-/issues`, `/-/design`). The gateway's own paths never get here: the routes
//! above own `/-/api`, `/-/auth`, `/-/hooks`, `/-/health` and `/v2`, and Git smart HTTP is
//! matched first.

use std::path::Path;

use axum::extract::Request;
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use tower_http::services::{ServeDir, ServeFile};

/// Paths the gateway owns, which are never the web's even where no route matched.
const GATEWAY_PREFIXES: [&str; 4] = ["/-/api/", "/-/auth/", "/-/hooks/", "/v2/"];
/// Content-Security-Policy for the web interface: allows the bundled Astro app and same-origin
/// assets/APIs while blocking framing, plugins, and base-URI hijacking.
const WEB_CSP: &str = "default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src 'self' data: https:; font-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'self'; object-src 'none'";

/// Applies baseline browser security headers to every web UI response.
fn apply_web_security_headers(response: &mut Response) {
    let headers = response.headers_mut();
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("strict-origin-when-cross-origin"),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(WEB_CSP),
    );
}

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
        let mut response = (StatusCode::NOT_FOUND, "not found\n").into_response();
        apply_web_security_headers(&mut response);
        return response;
    }
    if !matches!(*request.method(), Method::GET | Method::HEAD) {
        let mut response = StatusCode::METHOD_NOT_ALLOWED.into_response();
        apply_web_security_headers(&mut response);
        return response;
    }
    let index = dir.join("index.html");
    // Only Astro's fingerprinted build outputs are immutable. A new deployment must
    // be able to update the app shell and unversioned files immediately.
    let app = is_app_route(path);
    let asset = path.starts_with("/_astro/");
    let answer = if app {
        ServeFile::new(index).try_call(request).await
    } else if asset {
        ServeDir::new(dir)
            .precompressed_br()
            .precompressed_gzip()
            .try_call(request)
            .await
    } else {
        ServeDir::new(dir).try_call(request).await
    };
    let mut response = match answer {
        Ok(mut response) => {
            if response.status().is_success() || response.status() == StatusCode::NOT_MODIFIED {
                let headers = response.headers_mut();
                if asset {
                    headers.append(header::VARY, HeaderValue::from_static("Accept-Encoding"));
                    headers.insert(
                        header::CACHE_CONTROL,
                        HeaderValue::from_static("public, max-age=31536000, immutable"),
                    );
                } else if app {
                    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
                }
            }
            response.into_response()
        }
        Err(error) => {
            tracing::error!(%error, "serving the web interface");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    };
    apply_web_security_headers(&mut response);
    response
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
    async fn negotiates_static_assets_without_caching_the_shell_or_errors_as_immutable() {
        let dir = tempfile::tempdir().expect("dir");
        let assets = dir.path().join("_astro");
        std::fs::create_dir(&assets).expect("assets");
        std::fs::write(dir.path().join("index.html"), "app").expect("index");
        for suffix in ["", ".br", ".gz"] {
            std::fs::write(assets.join(format!("app.12345678.js{suffix}")), suffix).expect("js");
        }
        let request = |path: &str, encoding: &str| {
            Request::builder()
                .uri(path)
                .header(header::ACCEPT_ENCODING, encoding)
                .body(axum::body::Body::empty())
                .expect("request")
        };
        for (accept, encoding) in [
            ("br", Some("br")),
            ("gzip", Some("gzip")),
            ("identity", None),
        ] {
            let response = serve(dir.path(), request("/_astro/app.12345678.js", accept)).await;
            assert_eq!(response.status(), StatusCode::OK);
            let headers = response.headers();
            assert_eq!(headers[header::VARY], "Accept-Encoding");
            assert_eq!(
                headers[header::CACHE_CONTROL],
                "public, max-age=31536000, immutable"
            );
            assert_eq!(
                headers
                    .get(header::CONTENT_ENCODING)
                    .and_then(|v| v.to_str().ok()),
                encoding
            );
        }
        let shell = serve(dir.path(), request("/acme/api", "br")).await;
        assert_eq!(shell.headers()[header::CACHE_CONTROL], "no-cache");
        assert_eq!(shell.headers()[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        assert_eq!(
            shell.headers()[header::REFERRER_POLICY],
            "strict-origin-when-cross-origin"
        );
        assert_eq!(shell.headers()[header::X_FRAME_OPTIONS], "DENY");
        assert!(
            shell.headers()[header::CONTENT_SECURITY_POLICY]
                .to_str()
                .expect("csp")
                .contains("frame-ancestors 'none'")
        );
        let missing = serve(dir.path(), request("/_astro/missing.js", "br")).await;
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);
        assert!(!missing.headers().contains_key(header::CACHE_CONTROL));
        assert_eq!(missing.headers()[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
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
