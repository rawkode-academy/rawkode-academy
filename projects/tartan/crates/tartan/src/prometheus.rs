//! Metrics the forge's parts keep in Prometheus registries of their own rather than in
//! OpenTelemetry, for a collector to scrape: the actor runtime's (SQLite commits, actor starts,
//! queue depths) and the Git host's (lock waits, storage, event lag), which listens only to the
//! forge. They are served on their own address (`TARTAN_METRICS_LISTEN`), so they never appear
//! on the public one.

use std::net::SocketAddr;
use std::time::Duration;

use anyhow::{Context, Result};
use axum::Router;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use tokio_util::sync::CancellationToken;

/// The media type of Prometheus's text format.
const PROMETHEUS_TEXT: &str = "text/plain; version=0.0.4";
/// How long the Git host may take to answer a scrape.
const GIT_HOST_TIMEOUT: Duration = Duration::from_secs(5);

/// Serves the actor runtime's metrics at `/metrics` and those of the Git host at `git_host` at
/// `/git-host/metrics`, on `listen` until `shutdown`.
pub async fn serve(
    listen: SocketAddr,
    git_host: &str,
    shutdown: CancellationToken,
) -> Result<tokio::task::JoinHandle<()>> {
    let router = router(git_host)?;
    let listener = tokio::net::TcpListener::bind(listen)
        .await
        .with_context(|| format!("bind TARTAN_METRICS_LISTEN {listen}"))?;
    tracing::info!(%listen, "serving the forge's Prometheus metrics");
    Ok(tokio::spawn(async move {
        let served = axum::serve(listener, router)
            .with_graceful_shutdown(shutdown.cancelled_owned())
            .await;
        if let Err(error) = served {
            tracing::error!(%error, "the metrics listener stopped");
        }
    }))
}

fn router(git_host: &str) -> Result<Router> {
    let url = format!("{}/metrics", git_host.trim_end_matches('/'));
    let client = reqwest::Client::builder()
        .timeout(GIT_HOST_TIMEOUT)
        .build()
        .context("build the Git host metrics client")?;
    let git_host = move || git_host_metrics(client.clone(), url.clone());
    Ok(Router::new()
        .route("/metrics", get(actor_metrics))
        .route("/git-host/metrics", get(git_host)))
}

async fn git_host_metrics(client: reqwest::Client, url: String) -> Response {
    let answered = async {
        let response = client.get(url).send().await?.error_for_status()?;
        response.bytes().await
    };
    match answered.await {
        Ok(body) => ([(header::CONTENT_TYPE, PROMETHEUS_TEXT)], body).into_response(),
        Err(error) => {
            tracing::warn!(error = %error.without_url(), "could not read the Git host's metrics");
            StatusCode::BAD_GATEWAY.into_response()
        }
    }
}

async fn actor_metrics() -> Response {
    match rivetkit::Registry::new().prometheus_metrics() {
        Ok(metrics) => {
            ([(header::CONTENT_TYPE, metrics.content_type)], metrics.body).into_response()
        }
        Err(error) => {
            tracing::warn!(%error, "could not render the actor runtime's metrics");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt as _;

    use super::*;

    async fn scrape(git_host: &str, path: &str) -> (StatusCode, String) {
        let request = Request::builder()
            .uri(path)
            .body(Body::empty())
            .expect("request");
        let router = router(git_host).expect("router");
        let response = router.oneshot(request).await.expect("response");
        let status = response.status();
        let body = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .expect("body");
        (status, String::from_utf8(body.to_vec()).expect("text"))
    }

    #[tokio::test]
    async fn the_runtime_metrics_are_prometheus_text() {
        let (status, text) = scrape("http://127.0.0.1:1", "/metrics").await;
        assert_eq!(status, StatusCode::OK);
        assert!(text.contains("rivetkit_info"), "{text}");
    }

    #[tokio::test]
    async fn the_git_hosts_metrics_are_relayed() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let host = format!("http://{}/", listener.local_addr().expect("address"));
        let app = Router::new().route("/metrics", get(|| async { "walgit_up 1\n" }));
        let server = tokio::spawn(async move { axum::serve(listener, app).await });
        assert_eq!(
            scrape(&host, "/git-host/metrics").await,
            (StatusCode::OK, "walgit_up 1\n".to_owned())
        );
        server.abort();
        let (status, _) = scrape("http://127.0.0.1:1", "/git-host/metrics").await;
        assert_eq!(status, StatusCode::BAD_GATEWAY);
    }
}
