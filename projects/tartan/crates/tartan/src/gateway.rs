use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, Request, Response, StatusCode};
use axum::middleware;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use futures_util::StreamExt;
use rivetkit::client::Client;
use serde::Deserialize;
use tartan_forge::{
    CreateChild, CreateChildReply, EventPattern, MigrationPending, NodeInfo, NodeKind, Placement,
    Received, ReceivedEvent, RecordRefEvents, RefEvent, RegisterSubscriber, ResolveLocation,
    RootGroup, SetPlacement, Slug, SubscriberSpec, forge_handle, group_handle, repo_handle,
    subscriber_handle, valid_placement_target, verify_signature,
};

use crate::access::{Access, authenticate, security_headers};
use crate::{ApiError, RegistryStore};

/// The header carrying the Git host's webhook signature.
const SIGNATURE_HEADER: &str = "x-walgit-signature";
/// Maximum number of subscriber events returned in a single page.
const MAX_SUBSCRIBER_LIMIT: u32 = 1_000;
/// Maximum time `/-/health` and `/readyz` wait for the Rivet actor engine to answer.
const READY_TIMEOUT: Duration = Duration::from_secs(3);

/// Centralized outbound HTTP client builder with consistent timeouts, redirect suppression, and
/// bounded body reading across gateway modules.
pub(crate) struct HttpClientFactory;

impl HttpClientFactory {
    /// Streaming reverse-proxy client (e.g. Git smart HTTP): connect timeout and no redirects,
    /// without an overall request timeout so large pushes can complete.
    pub(crate) fn proxy() -> reqwest::Client {
        reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .tcp_keepalive(Duration::from_secs(60))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_else(|_| reqwest::Client::new())
    }

    /// Client for OpenID Connect discovery and token exchanges: short connect and request
    /// timeouts, and no redirects so authorization codes and client secrets never leave the
    /// configured origin.
    pub(crate) fn oidc(no_proxy: bool) -> Result<reqwest::Client, reqwest::Error> {
        let mut builder = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none());
        if no_proxy {
            builder = builder.no_proxy();
        }
        builder.build()
    }

    /// Client for external JSON APIs (e.g. GitHub imports): connect and request timeouts, custom
    /// User-Agent, and no redirects so bearer tokens never leak cross-origin.
    pub(crate) fn api(
        user_agent: &str,
        timeout: Duration,
    ) -> Result<reqwest::Client, reqwest::Error> {
        reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(timeout)
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(user_agent)
            .build()
    }

    /// Reads at most `max_bytes` from `response`, failing if the stream exceeds the cap.
    pub(crate) async fn read_capped_bytes(
        response: reqwest::Response,
        max_bytes: usize,
    ) -> Result<Vec<u8>, String> {
        if response
            .content_length()
            .is_some_and(|len| len > max_bytes as u64)
        {
            return Err(format!("response exceeded {max_bytes} bytes"));
        }
        let mut stream = response.bytes_stream();
        let mut out = Vec::new();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|error| error.without_url().to_string())?;
            if out.len().saturating_add(chunk.len()) > max_bytes {
                return Err(format!("response exceeded {max_bytes} bytes"));
            }
            out.extend_from_slice(&chunk);
        }
        Ok(out)
    }
}

/// What the gateway's handlers share.
#[derive(Clone)]
pub struct GatewayState {
    /// The actor client.
    pub client: Client,
    /// Sign-in and access: who is calling and what they may do.
    pub access: Arc<Access>,
    /// The key the Git host signs webhook bodies with.
    pub webhook_secret: Arc<[u8]>,
    /// The forge's OCI registry at `/v2/`: CUE modules and repositories' images.
    pub registry: RegistryStore,
    /// The tree's nodes found so far.
    pub tree: Arc<crate::tree::Tree>,
    /// The built web interface to serve (`TARTAN_WEB_DIR`), if this gateway serves it.
    pub web_dir: Option<Arc<std::path::Path>>,
    /// Imports from other forges, as they run.
    pub imports: Arc<crate::import::Imports>,
    /// Optional public-only OIDC discovery and JWKS metadata for CI `self_issuer`.
    pub ci_self_issuer: Option<Arc<crate::ci_oidc::CiSelfIssuerPublic>>,
    /// Signs the identity tokens CI jobs ask for. `None` when the forge issues none.
    pub ci_job_signer: Option<Arc<crate::ci_oidc::JobSigner>>,
    /// Crawlers that ignore `robots.txt`, by a part of their user agent.
    pub refused_crawlers: Arc<[String]>,
    /// The files extensions keep in the bucket.
    pub files: crate::extension_files::ExtensionFiles,
}

/// The gateway's routes.
pub fn router(state: GatewayState) -> Router {
    let api = Router::new()
        .route("/inventory", get(inventory))
        .route("/inventory/preview", post(preview_inventory))
        .route("/placements", put(set_placement))
        .route("/placements/{*target}", get(placement))
        .route("/subscribers/{name}", put(register_subscriber))
        .route("/subscribers/{name}/events", get(received))
        .merge(crate::extension_routes::routes())
        .merge(crate::account_routes::routes())
        .merge(crate::people_routes::routes())
        .merge(crate::notification_routes::routes())
        .merge(crate::tree_routes::routes())
        .merge(crate::node_moves::routes())
        .merge(crate::ci_routes::global_routes())
        .merge(crate::import::routes())
        .route_layer(middleware::from_fn_with_state(state.clone(), authenticate))
        .layer(middleware::from_fn(security_headers));
    let registry = crate::registry::routes().layer(middleware::from_fn(security_headers));
    let auth = Router::new()
        .merge(crate::auth::routes(state.clone()))
        .merge(crate::oidc::routes(state.clone()))
        .merge(crate::ci_oidc::routes())
        .merge(crate::cli_auth::routes(state.clone()))
        .merge(crate::git_sign_in::routes(state.clone()))
        .merge(crate::mcp_oauth::routes())
        .layer(middleware::from_fn(security_headers));
    // Webhooks and the OCI registry stay outside `authenticate`: walgit signs its webhooks, and
    // the registry checks each resource itself, so `CUE_REGISTRY` evaluation and pulls of public
    // images need no credential while pushes take a Tartan token (`crate::registry_images`).
    Router::new()
        .nest("/-/api", api)
        .merge(auth)
        .route("/-/hooks/git-host", post(git_host_events))
        // A CI runner pushes its result with a per-attempt secret, not a Tartan credential.
        .route(
            "/-/ci/attempts/{attempt_id}/result",
            post(crate::ci_routes::runner_result).layer(axum::extract::DefaultBodyLimit::max(
                crate::ci_routes::MAX_RUNNER_RESULT_BYTES + 1,
            )),
        )
        .route(
            "/-/ci/attempts/{attempt_id}/events",
            post(crate::ci_routes::runner_events).layer(axum::extract::DefaultBodyLimit::max(
                crate::ci_routes::MAX_RUNNER_EVENTS_BODY_BYTES + 1,
            )),
        )
        .route(
            "/-/ci/attempts/{attempt_id}/identity",
            post(crate::ci_routes::job_identity).layer(axum::extract::DefaultBodyLimit::max(
                crate::ci_routes::MAX_IDENTITY_BODY_BYTES,
            )),
        )
        .route("/healthz", get(|| async { "ok" }))
        .route("/readyz", get(ready))
        .route("/-/health", get(ready))
        .merge(registry)
        // Files extensions keep, at `/-/<prefix>/<repository>/…`. It checks each request itself:
        // clients such as Nix read public ones without a credential.
        .route(
            "/-/{prefix}/{*rest}",
            axum::routing::any(crate::extension_files::serve),
        )
        // `<path>.git/…`, and Git's requests at `<path>/…`: Git smart HTTP for the repository at
        // `<path>` (design D3). axum cannot match a wildcard before a suffix, so the fallback
        // matches, then serves the web interface when this gateway has one.
        .fallback(fallback)
        .layer(
            tower_http::trace::TraceLayer::new_for_http()
                .make_span_with(|request: &Request<_>| {
                    // A page loads dozens of these files; `http.server.request.duration` has them.
                    if request.uri().path().starts_with("/_astro/") {
                        return tracing::Span::none();
                    }
                    let route = crate::http_metrics::route(request);
                    let span = tracing::info_span!(
                        "http.request",
                        otel.name = %format_args!("{} {route}", request.method()),
                        otel.kind = "server",
                        otel.status_code = tracing::field::Empty,
                        http.request.method = %request.method(),
                        http.route = route,
                        url.path = %request.uri().path(),
                        user_agent.original = crate::http_metrics::user_agent(request.headers()),
                        http.response.status_code = tracing::field::Empty,
                    );
                    tartan_telemetry::set_parent_from_http_headers(&span, request.headers());
                    span
                })
                .on_response(
                    |response: &Response<_>, latency: Duration, span: &tracing::Span| {
                        span.record("http.response.status_code", response.status().as_u16());
                        if response.status().is_server_error() {
                            span.record("otel.status_code", "ERROR");
                        }
                        tracing::debug!(
                            status = response.status().as_u16(),
                            latency_ms = latency.as_millis() as u64,
                            "http response"
                        );
                    },
                ),
        )
        .layer(tower_http::catch_panic::CatchPanicLayer::new())
        // Outside the trace layer, so that a refused crawler costs no span, only its metrics.
        .layer(middleware::from_fn_with_state(
            state.refused_crawlers.clone(),
            crate::crawlers::refuse,
        ))
        .layer(middleware::from_fn(crate::http_metrics::record))
        .with_state(state)
}

/// Deep readiness check for `/-/health` and `/readyz`: verifies that the Rivet actor
/// engine responds within [`READY_TIMEOUT`].
async fn ready(State(state): State<GatewayState>) -> (StatusCode, &'static str) {
    let handle = match forge_handle(&state.client) {
        Ok(handle) => handle,
        Err(error) => {
            tracing::warn!(%error, "readiness check failed: forge actor client unavailable");
            return (StatusCode::SERVICE_UNAVAILABLE, "actor client unavailable");
        }
    };
    match tokio::time::timeout(READY_TIMEOUT, handle.send(RootGroup {})).await {
        Ok(Ok(_)) => (StatusCode::OK, "ok"),
        Ok(Err(error)) => {
            tracing::warn!(%error, "readiness check failed: Rivet actor engine error");
            (StatusCode::SERVICE_UNAVAILABLE, "actor engine unavailable")
        }
        Err(_) => {
            tracing::warn!("readiness check failed: Rivet actor engine timed out");
            (StatusCode::SERVICE_UNAVAILABLE, "actor engine timed out")
        }
    }
}

/// Git smart HTTP for a repository path; else the web interface, when served here; else 404.
pub(crate) async fn fallback(
    State(state): State<GatewayState>,
    request: axum::extract::Request,
) -> axum::response::Response {
    match &state.web_dir {
        Some(dir) if !crate::git_proxy::is_git_request(request.method(), request.uri()) => {
            crate::web::serve(dir, request).await
        }
        _ => crate::git_proxy::git_smart_http(State(state), request).await,
    }
}

/// Creates a child of the group `parent` (the root when `None`), mapping a taken slug to 409.
pub(crate) async fn create_child(
    state: &GatewayState,
    parent: Option<&NodeInfo>,
    kind: NodeKind,
    slug: Slug,
) -> Result<NodeInfo, ApiError> {
    let (group_id, pool) = match parent {
        Some(node) => (node.id.clone(), node.pool.clone()),
        None => (state.tree.root_id(&state.client).await?, None),
    };
    let reply = group_handle(&state.client, &group_id, pool)?
        .send(CreateChild {
            kind,
            slug: slug.clone(),
            for_move: None,
        })
        .await?;
    match reply {
        CreateChildReply::Created(node) => Ok(node),
        CreateChildReply::Taken(other) => Err(ApiError::Conflict(format!(
            "{slug} is already a {other} here"
        ))),
        CreateChildReply::PathTooLong => Err(ApiError::BadRequest(
            "the path would be longer than 1024 bytes".to_owned(),
        )),
        CreateChildReply::Reserved => Err(ApiError::Conflict(format!(
            "something else is moving to {slug} here"
        ))),
        CreateChildReply::Closed => {
            Err(ApiError::Conflict("the group is being deleted".to_owned()))
        }
    }
}

#[derive(Debug, Deserialize)]
struct PlacementBody {
    target: String,
    pool: Option<String>,
}

/// Owner-only snapshot including private nodes and deployment IDs.
async fn inventory(
    State(state): State<GatewayState>,
) -> Result<Json<tartan_forge::inventory::Snapshot>, ApiError> {
    Ok(Json(
        tartan_forge::inventory::snapshot(&state.client).await?,
    ))
}

/// The same pure diff used on main. No mutation endpoint for a proposed inventory.
async fn preview_inventory(
    State(state): State<GatewayState>,
    Json(wanted): Json<tartan_config::Inventory>,
) -> Result<Json<tartan_forge::inventory::Plan>, ApiError> {
    let snapshot = tartan_forge::inventory::snapshot(&state.client).await?;
    snapshot
        .plan(&wanted)
        .map(Json)
        .map_err(|error| ApiError::BadRequest(error.to_string()))
}

async fn set_placement(
    State(state): State<GatewayState>,
    Json(body): Json<PlacementBody>,
) -> Result<StatusCode, ApiError> {
    check_target(&body.target)?;
    forge_handle(&state.client)?
        .send(SetPlacement {
            target: body.target,
            pool: body.pool,
        })
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn placement(
    State(state): State<GatewayState>,
    Path(target): Path<String>,
) -> Result<Json<Option<String>>, ApiError> {
    check_target(&target)?;
    let pool = forge_handle(&state.client)?
        .send(Placement { target })
        .await?;
    Ok(Json(pool))
}

#[derive(Debug, Deserialize)]
struct SubscriberBody {
    pattern: String,
}

async fn register_subscriber(
    State(state): State<GatewayState>,
    Path(name): Path<String>,
    Json(body): Json<SubscriberBody>,
) -> Result<StatusCode, ApiError> {
    let name = parse_slug(&name)?;
    let pattern: EventPattern = body
        .pattern
        .parse()
        .map_err(|error| ApiError::BadRequest(format!("{error}")))?;
    forge_handle(&state.client)?
        .send(RegisterSubscriber {
            subscriber: SubscriberSpec { name, pattern },
        })
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize)]
struct Page {
    #[serde(default)]
    after: u64,
    #[serde(default = "default_limit")]
    limit: u32,
}

fn default_limit() -> u32 {
    100
}

async fn received(
    State(state): State<GatewayState>,
    Path(name): Path<String>,
    Query(page): Query<Page>,
) -> Result<Json<Vec<ReceivedEvent>>, ApiError> {
    let name = parse_slug(&name)?;
    let limit = page.limit.clamp(1, MAX_SUBSCRIBER_LIMIT);
    let events = subscriber_handle(&state.client, name.as_str())?
        .send(Received {
            after: page.after,
            limit,
        })
        .await?;
    Ok(Json(events))
}

/// Ref events from the Git host. A 2xx tells the host to advance its cursor, so failures to
/// record answer 503 and the host retries. Events name the host's `owner/name`, which the root
/// group maps to a repository; events for locations this forge does not know are skipped, except
/// while an org-based forge is still being migrated, when they answer 503 so none is lost.
#[tracing::instrument(skip(state, headers, body), fields(body_bytes = body.len()))]
async fn git_host_events(
    State(state): State<GatewayState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode, ApiError> {
    let signature = headers
        .get(SIGNATURE_HEADER)
        .and_then(|value| value.to_str().ok())
        .ok_or(ApiError::Unauthorized)?;
    if !verify_signature(&state.webhook_secret, &body, signature) {
        return Err(ApiError::Unauthorized);
    }
    let events: Vec<RefEvent> = serde_json::from_slice(&body)
        .map_err(|error| ApiError::BadRequest(format!("ref events: {error}")))?;

    let mut by_repo: BTreeMap<String, Vec<RefEvent>> = BTreeMap::new();
    for event in events {
        by_repo.entry(event.repo.clone()).or_default().push(event);
    }
    let root = state.tree.root_id(&state.client).await?;
    for (location, events) in by_repo {
        let found = group_handle(&state.client, &root, None)?
            .send(ResolveLocation {
                location: location.clone(),
            })
            .await?;
        let Some(found) = found else {
            let pending = forge_handle(&state.client)?
                .send(MigrationPending {})
                .await?;
            if pending {
                return Err(ApiError::Unavailable(anyhow::anyhow!(
                    "ref events for {location} arrived before the forge's migration finished"
                )));
            }
            tracing::warn!(%location, "ref events for a repository the forge does not know; skipped");
            continue;
        };
        repo_handle(&state.client, &found.repo_id, found.pool.clone())?
            .send(RecordRefEvents { events })
            .await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

fn check_target(target: &str) -> Result<(), ApiError> {
    if valid_placement_target(target) {
        Ok(())
    } else {
        Err(ApiError::BadRequest(format!(
            "placement target {target:?} is not group/<path> or repo/<path>"
        )))
    }
}

fn parse_slug(text: &str) -> Result<Slug, ApiError> {
    text.parse()
        .map_err(|error| ApiError::BadRequest(format!("{error}")))
}
