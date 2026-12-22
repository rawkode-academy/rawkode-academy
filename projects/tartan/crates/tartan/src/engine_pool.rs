//! The node pool this process serves, on a Rivet engine it does not run itself.
//!
//! rivetkit creates its pool only when the engine is on this machine (a loopback endpoint). A
//! remote engine, such as a cluster in its own Fly app, starts with no pool, so the engine
//! refuses this process's registration (`pool.not_found`) and no actor ever starts. The forge
//! creates the pool itself before it serves, with the same request rivetkit sends locally.

use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use reqwest::{Client, StatusCode, Url};

/// Whether `endpoint` is an engine on this machine, which rivetkit configures itself.
pub fn is_local(endpoint: &str) -> bool {
    let Ok(url) = Url::parse(endpoint) else {
        return false;
    };
    match url.host_str() {
        Some("localhost") => true,
        Some(host) => host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<std::net::IpAddr>()
            .is_ok_and(|address| address.is_loopback()),
        None => false,
    }
}

/// `PUT <endpoint>/pools/<pool>?namespace=<namespace>`.
fn pool_url(endpoint: &str, namespace: &str, pool: &str) -> Result<Url> {
    let mut url =
        Url::parse(endpoint).with_context(|| format!("parse the engine endpoint {endpoint}"))?;
    url.set_path("");
    url.path_segments_mut()
        .map_err(|_| anyhow!("the engine endpoint {endpoint} cannot be a base URL"))?
        .extend(["pools", pool]);
    url.query_pairs_mut()
        .clear()
        .append_pair("namespace", namespace);
    Ok(url)
}

/// Creates (or keeps) the normal node pool `pool` in `namespace` on a remote engine, retrying
/// while the engine is unreachable or still starting, until `deadline` has passed.
pub async fn ensure(
    endpoint: &str,
    token: Option<&str>,
    namespace: &str,
    pool: &str,
    deadline: Duration,
) -> Result<()> {
    if is_local(endpoint) {
        return Ok(());
    }
    put_until(pool_url(endpoint, namespace, pool)?, token, pool, deadline).await
}

/// Puts the pool at `url` until the engine accepts it or `deadline` has passed.
async fn put_until(url: Url, token: Option<&str>, pool: &str, deadline: Duration) -> Result<()> {
    let client = Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .context("build the engine client")?;
    let started = Instant::now();
    let mut delay = Duration::from_millis(250);
    loop {
        let mut request = client
            .put(url.clone())
            .json(&serde_json::json!({ "drain_on_version_upgrade": true }));
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        let failure = match tartan_telemetry::HttpCall::new("rivet-engine", &reqwest::Method::PUT)
            .send(request.send(), |response| response.status().as_u16())
            .await
        {
            Ok(response) if response.status().is_success() => {
                tracing::info!(pool, "the engine's node pool is configured");
                return Ok(());
            }
            Ok(response) => {
                let status = response.status();
                let body = response.text().await.unwrap_or_default();
                let retryable = status == StatusCode::NOT_FOUND
                    || status == StatusCode::TOO_MANY_REQUESTS
                    || status.is_server_error();
                let failure = anyhow!("the engine answered {status}: {body}");
                if !retryable {
                    return Err(failure.context(format!("configure node pool {pool}")));
                }
                failure
            }
            Err(error) => anyhow::Error::new(error),
        };
        if started.elapsed() + delay >= deadline {
            return Err(failure.context(format!("configure node pool {pool}")));
        }
        tracing::warn!(
            error = format!("{failure:#}"),
            ?delay,
            "could not configure the engine's node pool yet; trying again"
        );
        tokio::time::sleep(delay).await;
        delay = (delay * 2).min(Duration::from_secs(10));
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use axum::Router;
    use axum::extract::{Query, State};
    use axum::http::HeaderMap;
    use axum::routing::put;

    use super::*;

    #[test]
    fn loopback_engines_are_local() {
        assert!(is_local("http://127.0.0.1:6420"));
        assert!(is_local("http://localhost:6420/"));
        assert!(is_local("http://[::1]:6420"));
        assert!(!is_local(
            "http://rawkode-academy-tartan-engine.internal:6420/"
        ));
        assert!(!is_local("http://[fdaa::3]:6420"));
    }

    #[test]
    fn the_pool_is_named_in_the_path_and_the_namespace_in_the_query() {
        let url =
            pool_url("http://engine.internal:6420/ignored", "default", "default").expect("url");
        assert_eq!(
            url.as_str(),
            "http://engine.internal:6420/pools/default?namespace=default"
        );
    }

    /// An engine that answers `first` for its first `failures` requests, then accepts a pool
    /// put with the token `secret` in namespace `default`.
    async fn engine(failures: usize, first: StatusCode, calls: Arc<AtomicUsize>) -> String {
        let app = Router::new()
            .route(
                "/pools/{pool}",
                put(
                    move |State(calls): State<Arc<AtomicUsize>>,
                          Query(query): Query<HashMap<String, String>>,
                          headers: HeaderMap| async move {
                        if calls.fetch_add(1, Ordering::SeqCst) < failures {
                            return axum::http::StatusCode::from_u16(first.as_u16())
                                .expect("status");
                        }
                        let authorized = headers
                            .get("authorization")
                            .is_some_and(|value| value == "Bearer secret");
                        if authorized
                            && query.get("namespace").map(String::as_str) == Some("default")
                        {
                            axum::http::StatusCode::OK
                        } else {
                            axum::http::StatusCode::BAD_REQUEST
                        }
                    },
                ),
            )
            .with_state(calls);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let address = listener.local_addr().expect("address");
        tokio::spawn(async move { axum::serve(listener, app).await });
        format!("http://{address}")
    }

    #[tokio::test]
    async fn a_starting_engine_gets_the_pool_after_retries() {
        let calls = Arc::new(AtomicUsize::new(0));
        let endpoint = engine(2, StatusCode::SERVICE_UNAVAILABLE, calls.clone()).await;
        let url = pool_url(&endpoint, "default", "default").expect("url");
        put_until(url, Some("secret"), "default", Duration::from_secs(10))
            .await
            .expect("configured");
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }

    #[tokio::test]
    async fn a_refusal_is_not_retried() {
        let calls = Arc::new(AtomicUsize::new(0));
        let endpoint = engine(0, StatusCode::OK, calls.clone()).await;
        let url = pool_url(&endpoint, "default", "default").expect("url");
        let error = put_until(url, Some("wrong"), "default", Duration::from_secs(10))
            .await
            .expect_err("refused");
        assert!(format!("{error:#}").contains("400"), "{error:#}");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn an_unreachable_engine_fails_after_the_deadline() {
        let url = pool_url("http://127.0.0.1:9", "default", "default").expect("url");
        put_until(url, None, "default", Duration::from_millis(300))
            .await
            .expect_err("unreachable");
    }

    #[tokio::test]
    async fn a_local_engine_is_left_to_rivetkit() {
        ensure(
            "http://127.0.0.1:9",
            None,
            "default",
            "default",
            Duration::from_millis(1),
        )
        .await
        .expect("skipped");
    }
}
