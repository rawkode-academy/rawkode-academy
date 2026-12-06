use std::collections::BTreeMap;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use rivetkit::client::Client;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tartan_forge::{
    CreateChild, CreateChildReply, EventPattern, GroupStatusQuery, ListChildren, MigrationPending,
    NodeInfo, NodeKind, NodePath, Placement, Received, ReceivedEvent, RecordRefEvents, RefEvent,
    RegisterSubscriber, RepoStatusQuery, ResolveLocation, SetPlacement, Slug, SubscriberSpec,
    forge_handle, group_handle, repo_handle, subscriber_handle, valid_placement_target,
    verify_signature,
};

use crate::access::{Access, authenticate, security_headers};
use crate::{ApiError, RegistryStore};

/// The header carrying the Git host's webhook signature.
const SIGNATURE_HEADER: &str = "x-walgit-signature";

/// What the gateway's handlers share.
#[derive(Clone)]
pub struct GatewayState {
    /// The actor client.
    pub client: Client,
    /// Sign-in and access: who is calling and what they may do.
    pub access: Arc<Access>,
    /// The key the Git host signs webhook bodies with.
    pub webhook_secret: Arc<[u8]>,
    /// The forge's CUE registry, served read only at `/v2/`.
    pub registry: RegistryStore,
    /// The tree's nodes found so far.
    pub tree: Arc<crate::tree::Tree>,
}

/// The gateway's routes.
pub fn router(state: GatewayState) -> Router {
    let api = Router::new()
        .route("/orgs", post(create_org).get(list_orgs))
        .route("/orgs/{org}", get(org_status))
        .route("/orgs/{org}/repos", post(create_repo).get(list_repos))
        .route("/orgs/{org}/repos/{repo}", get(repo_status))
        .route("/placements", put(set_placement))
        .route("/placements/{*target}", get(placement))
        .route("/subscribers/{name}", put(register_subscriber))
        .route("/subscribers/{name}/events", get(received))
        .merge(crate::extension_routes::routes())
        .merge(crate::account_routes::routes())
        .merge(crate::people_routes::routes())
        .merge(crate::signature_routes::routes())
        .route_layer(middleware::from_fn_with_state(state.clone(), authenticate))
        .layer(middleware::from_fn(security_headers));
    let registry = crate::registry::routes().layer(middleware::from_fn(security_headers));
    // Webhooks and the CUE registry stay outside `authenticate`: walgit signs its webhooks, and
    // the registry is public and read only, so `CUE_REGISTRY` evaluation needs no credential.
    Router::new()
        .nest("/-/api", api)
        .merge(crate::auth::routes())
        .merge(crate::oidc::routes())
        .merge(crate::cli_auth::routes())
        .route("/-/hooks/git-host", post(git_host_events))
        .route("/-/health", get(|| async { "ok" }))
        .merge(registry)
        // `<path>.git/…`: Git smart HTTP for the repository at `<path>` (design D3). axum cannot
        // match a wildcard before a suffix, so the fallback matches; it never sees `/-/` or
        // `/v2/`, which the routes above own.
        .fallback(crate::git_proxy::git_smart_http)
        .layer(tower_http::catch_panic::CatchPanicLayer::new())
        .with_state(state)
}

// The org routes stay until the tree API replaces them: an org is a top-level group, and its
// repositories are that group's repositories.

#[derive(Debug, Deserialize)]
struct SlugBody {
    slug: String,
}

/// A top-level group as the org routes show it.
#[derive(Debug, Serialize)]
struct OrgView {
    id: String,
    slug: Slug,
    pool: Option<String>,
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
    }
}

async fn create_org(
    State(state): State<GatewayState>,
    Json(body): Json<SlugBody>,
) -> Result<(StatusCode, Json<OrgView>), ApiError> {
    let slug = parse_slug(&body.slug)?;
    let node = create_child(&state, None, NodeKind::Group, slug.clone()).await?;
    Ok((
        StatusCode::CREATED,
        Json(OrgView {
            id: node.id,
            slug,
            pool: node.pool,
        }),
    ))
}

/// An org in the forge's listing.
#[derive(Debug, Serialize)]
struct OrgSummary {
    slug: Slug,
}

async fn list_orgs(State(state): State<GatewayState>) -> Result<Json<Vec<OrgSummary>>, ApiError> {
    let root = state.tree.root_id(&state.client).await?;
    let children = group_handle(&state.client, &root, None)?
        .send(ListChildren {})
        .await?;
    Ok(Json(
        children
            .into_iter()
            .filter(|node| node.kind == NodeKind::Group)
            .map(|node| OrgSummary {
                slug: node.slug().clone(),
            })
            .collect(),
    ))
}

/// A repository in its org's listing.
#[derive(Debug, Serialize)]
struct RepoSummary {
    slug: Slug,
    /// The repository's path.
    path: String,
    clone_url: Option<String>,
}

async fn list_repos(
    State(state): State<GatewayState>,
    Path(org): Path<String>,
) -> Result<Json<Vec<RepoSummary>>, ApiError> {
    let org = resolve_org(&state, &org).await?;
    let children = group_handle(&state.client, &org.id, org.pool)?
        .send(ListChildren {})
        .await?;
    Ok(Json(
        children
            .into_iter()
            .filter(|node| node.kind == NodeKind::Repo)
            .map(|node| RepoSummary {
                slug: node.slug().clone(),
                path: node.path.to_string(),
                clone_url: node.clone_url,
            })
            .collect(),
    ))
}

async fn org_status(
    State(state): State<GatewayState>,
    Path(org): Path<String>,
) -> Result<Json<OrgView>, ApiError> {
    let info = resolve_org(&state, &org).await?;
    let status = group_handle(&state.client, &info.id, info.pool.clone())?
        .send(GroupStatusQuery {})
        .await?;
    Ok(Json(OrgView {
        id: status.id,
        slug: info.slug().clone(),
        pool: status.pool,
    }))
}

/// A repository as the org routes show it: its node, and the `org_id` and `org_slug` of its
/// top-level group, which the web UI reads.
fn repo_view(node: &NodeInfo) -> Value {
    let org_slug = node.path.segments().first().map(Slug::as_str);
    json!({
        "id": node.id,
        "org_id": node.parent_id,
        "org_slug": org_slug,
        "slug": node.slug(),
        "path": node.path,
        "parent_id": node.parent_id,
        "pool": node.pool,
        "clone_url": node.clone_url,
        "git_location": node.git_location,
    })
}

async fn create_repo(
    State(state): State<GatewayState>,
    Path(org): Path<String>,
    Json(body): Json<SlugBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let slug = parse_slug(&body.slug)?;
    let org = resolve_org(&state, &org).await?;
    let node = create_child(&state, Some(&org), NodeKind::Repo, slug).await?;
    Ok((StatusCode::CREATED, Json(repo_view(&node))))
}

async fn repo_status(
    State(state): State<GatewayState>,
    Path((org, repo)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let info = resolve_repo(&state, &org, &repo).await?;
    let status = repo_handle(&state.client, &info.id, info.pool.clone())?
        .send(RepoStatusQuery {})
        .await?;
    let mut view = repo_view(&info);
    view["hosted_in"] = json!(status.pool);
    Ok(Json(view))
}

#[derive(Debug, Deserialize)]
struct PlacementBody {
    target: String,
    pool: Option<String>,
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
    let events = subscriber_handle(&state.client, name.as_str())?
        .send(Received {
            after: page.after,
            limit: page.limit,
        })
        .await?;
    Ok(Json(events))
}

/// Ref events from the Git host. A 2xx tells the host to advance its cursor, so failures to
/// record answer 503 and the host retries. Events name the host's `owner/name`, which the root
/// group maps to a repository; events for locations this forge does not know are skipped, except
/// while an org-based forge is still being migrated, when they answer 503 so none is lost.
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
        repo_handle(&state.client, &found.repo_id, found.pool)?
            .send(RecordRefEvents { events })
            .await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// The top-level group `org`, or 404.
pub(crate) async fn resolve_org(state: &GatewayState, org: &str) -> Result<NodeInfo, ApiError> {
    let path = NodePath::root()
        .child(&parse_slug(org)?)
        .map_err(bad_path)?;
    state.tree.group(&state.client, &path).await
}

/// The repository `repo` of the top-level group `org`, or 404.
pub(crate) async fn resolve_repo(
    state: &GatewayState,
    org: &str,
    repo: &str,
) -> Result<NodeInfo, ApiError> {
    let (org, repo) = (parse_slug(org)?, parse_slug(repo)?);
    let path = NodePath::root()
        .child(&org)
        .and_then(|path| path.child(&repo))
        .map_err(bad_path)?;
    state.tree.repo(&state.client, &path).await
}

fn bad_path(error: tartan_forge::NodePathError) -> ApiError {
    ApiError::BadRequest(format!("{error}"))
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
