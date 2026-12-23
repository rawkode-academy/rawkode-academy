//! Turning away the crawlers that ignore `robots.txt` (`refused_crawlers` in the deployment's
//! configuration).
//!
//! `robots.txt` asks crawlers to leave the pages with `/-/` in their path alone: there is one per
//! file and commit, and each takes several actor calls to build. A crawler that asks for them
//! anyway, all day, is most of what the forge does. One the deployment names is answered here,
//! before the request reaches a session, an actor or a guest's turn.

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse as _, Response};

/// Answers a refused crawler with 403 on the pages `robots.txt` disallows, and passes on
/// everything else.
pub(crate) async fn refuse(
    State(refused): State<Arc<[String]>>,
    request: Request,
    next: Next,
) -> Response {
    if !disallowed(request.uri().path())
        || !names_any(crate::http_metrics::user_agent(request.headers()), &refused)
    {
        return next.run(request).await;
    }
    (
        StatusCode::FORBIDDEN,
        // Crawlers and browsers send the same paths, so nothing between may reuse this answer.
        [(header::CACHE_CONTROL, "no-store")],
        "robots.txt disallows this page, and this crawler asked for it regardless.\n",
    )
        .into_response()
}

/// Whether `robots.txt` (`web/public/robots.txt`) disallows `path`: `/-/` and `/*/-/`.
fn disallowed(path: &str) -> bool {
    path.contains("/-/")
}

fn names_any(agent: &str, crawlers: &[String]) -> bool {
    let agent = agent.to_ascii_lowercase();
    crawlers
        .iter()
        .any(|crawler| agent.contains(&crawler.to_ascii_lowercase()))
}

#[cfg(test)]
mod tests {
    use axum::Router;
    use axum::body::Body;
    use tower::ServiceExt as _;

    use super::*;

    const EXA: &str = "Mozilla/5.0 (compatible; ExaSearchBot/1.0; +https://crawler.exa.ai/)";
    const BROWSER: &str = "Mozilla/5.0 (X11; Linux x86_64) Firefox/140.0";

    async fn answer(refused: &[&str], agent: &str, uri: &str) -> StatusCode {
        let refused: Arc<[String]> = refused.iter().map(|name| (*name).to_owned()).collect();
        let app = Router::new()
            .fallback(|| async { "" })
            .layer(axum::middleware::from_fn_with_state(refused, refuse));
        let request = Request::builder()
            .uri(uri)
            .header(header::USER_AGENT, agent)
            .body(Body::empty())
            .expect("request");
        app.oneshot(request).await.expect("response").status()
    }

    #[tokio::test]
    async fn a_named_crawler_is_refused_where_robots_txt_disallows() {
        for uri in [
            "/acme/site/-/blob/0123abc/README.md",
            "/acme/-/tree/main",
            "/-/api/tree/acme/site?view=code",
        ] {
            assert_eq!(
                answer(&["exasearchbot"], EXA, uri).await,
                StatusCode::FORBIDDEN,
                "{uri}"
            );
        }
        for uri in ["/", "/acme/site", "/robots.txt", "/_astro/index.js"] {
            assert_eq!(
                answer(&["ExaSearchBot"], EXA, uri).await,
                StatusCode::OK,
                "{uri}"
            );
        }
    }

    #[tokio::test]
    async fn people_git_registries_and_other_crawlers_pass() {
        let refused = &["ExaSearchBot"];
        for (agent, uri) in [
            (BROWSER, "/acme/site/-/blob/0123abc/README.md"),
            (BROWSER, "/-/api/tree/acme/site"),
            (
                "git/2.52.0",
                "/acme/site.git/info/refs?service=git-upload-pack",
            ),
            ("git/2.52.0", "/acme/site.git/git-receive-pack"),
            ("containerd/2.1", "/v2/acme/site/manifests/latest"),
            ("curl/8.5.0", "/-/health"),
            ("", "/-/hooks/git-host"),
            (
                "Mozilla/5.0 (compatible; Googlebot/2.1; +http://www.google.com/bot.html)",
                "/acme/site/-/issues/1",
            ),
        ] {
            assert_eq!(
                answer(refused, agent, uri).await,
                StatusCode::OK,
                "{agent} {uri}"
            );
        }
        assert_eq!(answer(&[], EXA, "/acme/-/tree/main").await, StatusCode::OK);
    }
}
