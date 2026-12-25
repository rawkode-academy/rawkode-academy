//! The tree API (design D2, spec forge-tree): `/-/api/tree` and `/-/api/tree/<path>` read and
//! create groups and repositories, and `/-/api/tree/<repo path>/-/<resource>` reaches a
//! repository's resources.
//!
//! axum cannot match a wildcard before a static suffix, so one catch-all route takes every tree
//! request and [`parse`] splits it. The same parse runs in `authenticate`, which derives the
//! access class from the method and the parsed resource, never from a route template.

use std::future::Future;
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::{OriginalUri, Query, Request, State};
use axum::http::{HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use axum::{Json, Router};
use futures_util::{StreamExt, TryStreamExt, stream};
use serde::Deserialize;
use serde_json::{Value, json};
use tartan_forge::{
    DeleteChild, DeleteChildReply, GroupStatusQuery, ListChildren, NodeInfo, NodeKind, NodePath,
    RepoImageQuery, RepoStatusQuery, Slug, group_handle, repo_handle,
};

use crate::ApiError;
use crate::access::{AuthenticatedPrincipal, Principal, PrincipalKind};
use crate::gateway::{GatewayState, create_child};
use crate::tree::{Child, Guard};

/// The prefix every tree request starts with.
const PREFIX: &str = "/-/api/tree";
/// Maximum request body for small JSON control mutations (creating nodes, moving issues, CI ops).
const JSON_MUTATION_BODY_MAX: usize = 64 * 1024;
/// Maximum request body for WASM extension calls (`render`, `tools`, `actions`).
const EXTENSION_CALL_BODY_MAX: usize = 1024 * 1024;

/// Cached result of [`parse`] stored in request extensions by `access::authenticate` so
/// [`dispatch`] does not parse the URI a second time.
#[derive(Clone, Debug)]
pub(crate) struct ParsedTreeTarget {
    pub(crate) target: Option<TreeTarget>,
    /// Whether it names a repository that the caller may not know of.
    pub(crate) hidden: bool,
}

/// The routes, relative to `/-/api`.
pub(crate) fn routes() -> Router<GatewayState> {
    Router::new()
        .route("/tree", any(dispatch))
        .route("/tree/{*rest}", any(dispatch))
}

/// What a tree request addresses below its node path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resource {
    /// The node itself: read it, or create a child in it.
    Node,
    /// `-/extensions`: a repository's installations.
    Extensions,
    /// `-/tools`: the installed tools this caller may use.
    Tools,
    /// `-/events`: the repository log, or `-/extensions/<extension>/events` for one installation.
    Events(Option<String>),
    /// `-/contributions`: the UI its installations contribute.
    Contributions,
    /// `-/extensions/<extension>/<call>/<name>`: a tool, render or action call.
    ExtensionCall {
        /// The installation's extension id.
        extension: String,
        /// `tools`, `render` or `actions`.
        call: String,
        /// The tool, slot or action.
        name: String,
    },
    /// `-/commits/<sha>/impact`: direct cuenv project ownership of changed paths.
    Impact(String),
    /// `-/access/changes?from=<sha>&to=<sha>`: who gets or loses which permission.
    AccessChanges,
    /// `-/commits/<sha>/signature`.
    Signature(String),
    /// `-/commits/<sha>/signature/recheck`.
    Recheck(String),
    /// `-/proofs/<sha256>`.
    Proof(String),
    /// `-/signatures`.
    Signatures,
    /// `-/config/status`.
    ConfigStatus,
    /// `-/activity`: the repository's event log, newest first.
    Activity,
    /// `-/code/<rest>`: Git browsing, read only.
    Code(String),
    /// `-/projects`: the repository's cuenv projects.
    Projects,
    /// `-/projects/<name>`: one project.
    Project(String),
    /// `-/issues/<number>/move`: moves an issue to another Issues installation.
    MoveIssue(u32),
    /// Read-only issue links in this repository, checked for the viewer.
    IssueReferences,
    /// `-/ci/dispatch`: manually dispatches a CI run.
    CiDispatch,
    /// `-/ci/runs`: lists CI runs for the repository.
    CiRuns,
    /// `-/ci/runs/<run_id>`: reads a CI run and its attempts.
    CiRun(String),
    /// `-/ci/runs/<run_id>/rerun`: creates a new attempt on a CI run.
    CiRerun(String),
    /// `-/ci/runs/<run_id>/cancel`: cancels an active CI run.
    CiCancel(String),
    /// `-/ci/checks`: lists advisory CI checks for the repository.
    CiChecks,
}

impl Resource {
    /// Whether this resource belongs to a repository (it follows a `/-/`).
    pub fn of_repository(&self) -> bool {
        !matches!(self, Self::Node)
    }
}

/// A parsed tree request: the node path, `None` when it is malformed, and the resource.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeTarget {
    /// The node's path; `None` when a segment is not a slug or the path is too long.
    pub path: Option<NodePath>,
    /// What the request addresses.
    pub resource: Resource,
    /// The project an installation resource is scoped to (`-/projects/<name>/extensions/…`);
    /// `None` for the repository's own installations.
    pub project: Option<String>,
    /// `?flat=1` on the top level.
    pub flat: bool,
}

/// Parses the request target `uri_path` (with its query `query`), which starts with
/// `/-/api/tree`. Answers `None` when it is not a tree request or its resource is not in the
/// grammar.
///
/// The path is split on the raw `/` before any segment is percent-decoded, so an encoded
/// `%2F-%2F` is never a separator: it decodes into a segment that is not a slug.
pub fn parse(uri_path: &str, query: Option<&str>) -> Option<TreeTarget> {
    let rest = uri_path.strip_prefix(PREFIX)?;
    let rest = match rest {
        "" => "",
        _ => rest.strip_prefix('/')?,
    };
    let flat = query.is_some_and(|query| query.split('&').any(|pair| pair == "flat=1"));
    let raw: Vec<&str> = if rest.is_empty() {
        Vec::new()
    } else {
        rest.split('/').collect()
    };
    let (node, project, resource) = match raw.iter().position(|segment| *segment == "-") {
        Some(at) => {
            let (project, resource) = parse_scoped(&raw[at + 1..])?;
            (&raw[..at], project, resource)
        }
        None => (&raw[..], None, Resource::Node),
    };
    if resource.of_repository() && node.is_empty() {
        return None;
    }
    let path = node_path(node);
    Some(TreeTarget {
        path,
        resource,
        project,
        flat,
    })
}

/// A project scopes installations, tools, their events, and direct path ownership.
fn parse_scoped(raw: &[&str]) -> Option<(Option<String>, Resource)> {
    match raw {
        ["projects"] => Some((None, Resource::Projects)),
        ["projects", name] => Some((None, Resource::Project(project_name(name)?))),
        ["projects", name, rest @ ..] => {
            let name = project_name(name)?;
            match parse_resource(rest)? {
                resource @ (Resource::Extensions
                | Resource::Impact(_)
                | Resource::Tools
                | Resource::Events(Some(_))
                | Resource::Contributions
                | Resource::ExtensionCall { .. }
                | Resource::MoveIssue(_)) => Some((Some(name), resource)),
                _ => None,
            }
        }
        _ => Some((None, parse_resource(raw)?)),
    }
}

fn project_name(raw: &str) -> Option<String> {
    decode(raw).filter(|name| tartan_config::valid_project_name(name))
}

fn node_path(raw: &[&str]) -> Option<NodePath> {
    let mut path = NodePath::root();
    for segment in raw {
        let slug: Slug = decode(segment)?.parse().ok()?;
        path = path.child(&slug).ok()?;
    }
    Some(path)
}

/// The resource grammar, matched segment by segment.
fn parse_resource(raw: &[&str]) -> Option<Resource> {
    let decoded: Vec<String> = raw
        .iter()
        .map(|segment| decode(segment))
        .collect::<Option<_>>()?;
    if decoded.iter().any(String::is_empty) && decoded.first().map(String::as_str) != Some("code") {
        return None;
    }
    let parts: Vec<&str> = decoded.iter().map(String::as_str).collect();
    Some(match parts.as_slice() {
        ["issue-references"] => Resource::IssueReferences,
        ["extensions"] => Resource::Extensions,
        ["tools"] => Resource::Tools,
        ["events"] => Resource::Events(None),
        ["extensions", id, "events"] => Resource::Events(Some((*id).to_owned())),
        ["contributions"] => Resource::Contributions,
        [
            "extensions",
            extension,
            call @ ("tools" | "render" | "actions"),
            name,
        ] => Resource::ExtensionCall {
            extension: (*extension).to_owned(),
            call: (*call).to_owned(),
            name: (*name).to_owned(),
        },
        ["commits", sha, "impact"] => Resource::Impact((*sha).to_owned()),
        ["access", "changes"] => Resource::AccessChanges,
        ["commits", sha, "signature"] => Resource::Signature((*sha).to_owned()),
        ["commits", sha, "signature", "recheck"] => Resource::Recheck((*sha).to_owned()),
        ["proofs", sha256] => Resource::Proof((*sha256).to_owned()),
        ["signatures"] => Resource::Signatures,
        ["config", "status"] => Resource::ConfigStatus,
        ["activity"] => Resource::Activity,
        ["issues", number, "move"] => Resource::MoveIssue(number.parse().ok().filter(|n| *n > 0)?),
        ["ci", "dispatch"] => Resource::CiDispatch,
        ["ci", "runs"] => Resource::CiRuns,
        ["ci", "runs", run_id] => Resource::CiRun((*run_id).to_owned()),
        ["ci", "runs", run_id, "rerun"] => Resource::CiRerun((*run_id).to_owned()),
        ["ci", "runs", run_id, "cancel"] => Resource::CiCancel((*run_id).to_owned()),
        ["ci", "checks"] => Resource::CiChecks,
        // Code browsing keeps its own path (refs and file paths have their own grammar).
        ["code", rest @ ..] => Resource::Code(rest.join("/")),
        _ => return None,
    })
}

/// Percent-decodes one path segment; `None` when it is not valid UTF-8 or a `%` is malformed.
pub(crate) fn percent_decode(segment: &str) -> Option<String> {
    decode(segment)
}

/// Percent-decodes one path segment; `None` when it is not valid UTF-8 or a `%` is malformed.
fn decode(segment: &str) -> Option<String> {
    let bytes = segment.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = segment.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Whether a token limited to `repos` may make this request (spec access-tokens): a listed
/// repository's node and resources, any node below a `<group>/*` entry, and, for reading, a
/// group above a listed entry. The top level, `?flat=1` and creates are refused.
pub fn repos_allow(repos: &[String], target: &TreeTarget, reading: bool) -> bool {
    let Some(path) = &target.path else {
        return false;
    };
    let segments: Vec<&str> = path.segments().iter().map(Slug::as_str).collect();
    let creating = target.resource == Resource::Node && !reading;
    if segments.is_empty() || target.flat || creating {
        return false;
    }
    let node_read = target.resource == Resource::Node && reading;
    repos.iter().any(|entry| {
        let listed = entry.strip_suffix("/*").unwrap_or(entry);
        let listed: Vec<&str> = listed.split('/').collect();
        entry_covers(entry, &segments) || (node_read && listed.starts_with(&segments))
    })
}

/// Whether a token limited to `repos` may reach the repository at `segments`: a listed path,
/// or one below a listed `<group>/*`.
pub fn repos_cover(repos: &[String], segments: &[&str]) -> bool {
    !segments.is_empty() && repos.iter().any(|entry| entry_covers(entry, segments))
}

fn entry_covers(entry: &str, segments: &[&str]) -> bool {
    let (prefix, wildcard) = match entry.strip_suffix("/*") {
        Some(prefix) => (prefix, true),
        None => (entry, false),
    };
    let listed: Vec<&str> = prefix.split('/').collect();
    if wildcard {
        segments.len() > listed.len() && segments.starts_with(&listed)
    } else {
        segments == listed
    }
}

#[derive(Debug, Deserialize)]
struct CreateBody {
    kind: NodeKind,
    slug: String,
}

#[derive(Debug, Default, Deserialize)]
struct TreeQuery {
    keys: Option<String>,
    #[serde(rename = "ref")]
    ref_name: Option<String>,
    /// The activity page's cursor: events before this sequence number.
    before: Option<u64>,
    /// An agent can bind a call to a specific installation and package and reduce its rights.
    tool_pin: Option<String>,
    read_only: Option<bool>,
    /// The event page's size.
    n: Option<u32>,
    /// The two commits whose `access` is compared.
    from: Option<String>,
    to: Option<String>,
}

/// Browser-readable server durations for the operations on the overview and Issues critical
/// paths. Only fixed stage names and elapsed time are recorded, never paths or callers.
struct TreeTiming {
    enabled: bool,
    entries: Vec<(&'static str, Duration)>,
}

impl TreeTiming {
    async fn stage<T>(&mut self, name: &'static str, operation: impl Future<Output = T>) -> T {
        if !self.enabled {
            return operation.await;
        }
        let start = Instant::now();
        let result = operation.await;
        self.entries.push((name, start.elapsed()));
        result
    }

    fn finish(mut self, response: &mut Response, start: Instant) {
        if self.enabled {
            self.entries.push(("tree", start.elapsed()));
            append_server_timing(response, self.entries);
        }
    }
}

pub(crate) fn append_server_timing(
    response: &mut Response,
    entries: impl IntoIterator<Item = (&'static str, Duration)>,
) {
    let fields = entries
        .into_iter()
        .map(|(stage, elapsed)| format!("{stage};dur={:.2}", elapsed.as_secs_f64() * 1000.0))
        .collect::<Vec<_>>()
        .join(", ");
    if let Ok(value) = HeaderValue::from_str(&fields) {
        response.headers_mut().append("server-timing", value);
    }
}

/// Maximum body bytes allowed for `method` on `resource`, or `None` when the method is not
/// allowed for that resource. Enforced *before* reading the request body so unauthenticated or
/// read-only requests cannot buffer large payloads in RAM.
fn body_limit(method: &Method, resource: &Resource) -> Option<usize> {
    let reading = *method == Method::GET || *method == Method::HEAD;
    match resource {
        Resource::Node => match *method {
            Method::GET | Method::HEAD | Method::DELETE => Some(0),
            Method::POST => Some(JSON_MUTATION_BODY_MAX),
            _ => None,
        },
        Resource::Recheck(_)
        | Resource::CiRerun(_)
        | Resource::MoveIssue(_)
        | Resource::CiDispatch
        | Resource::CiCancel(_) => (*method == Method::POST).then_some(JSON_MUTATION_BODY_MAX),
        Resource::ExtensionCall { .. } => {
            (*method == Method::POST).then_some(EXTENSION_CALL_BODY_MAX)
        }
        Resource::Extensions
        | Resource::Tools
        | Resource::Events(_)
        | Resource::Contributions
        | Resource::Impact(_)
        | Resource::AccessChanges
        | Resource::Signature(_)
        | Resource::Proof(_)
        | Resource::Signatures
        | Resource::ConfigStatus
        | Resource::Activity
        | Resource::IssueReferences
        | Resource::Code(_)
        | Resource::Projects
        | Resource::Project(_)
        | Resource::CiRuns
        | Resource::CiRun(_)
        | Resource::CiChecks => reading.then_some(0),
    }
}

/// Every tree request.
async fn dispatch(
    State(state): State<GatewayState>,
    AuthenticatedPrincipal(principal): AuthenticatedPrincipal,
    OriginalUri(uri): OriginalUri,
    Query(query): Query<TreeQuery>,
    mut request: Request,
) -> Response {
    let method = request.method().clone();
    let headers = request.headers().clone();
    let parsed = request.extensions_mut().remove::<ParsedTreeTarget>();
    let hidden = parsed.as_ref().is_some_and(|parsed| parsed.hidden);
    let parsed = match parsed {
        Some(parsed) => parsed.target,
        None => parse(uri.path(), uri.query()),
    };
    let Some(target) = parsed else {
        return ApiError::NotFound(uri.path().to_owned()).into_response();
    };
    let Some(max_bytes) = body_limit(&method, &target.resource) else {
        return ApiError::MethodNotAllowed.into_response();
    };
    let body = if max_bytes == 0 {
        // Still reject a non-empty payload on GET/HEAD/DELETE without buffering more than 0 bytes.
        match axum::body::to_bytes(request.into_body(), 0).await {
            Ok(body) => body,
            Err(_) => {
                return ApiError::PayloadTooLarge("this route does not accept a body".to_owned())
                    .into_response();
            }
        }
    } else {
        match axum::body::to_bytes(request.into_body(), max_bytes).await {
            Ok(body) => body,
            Err(_) => {
                return ApiError::PayloadTooLarge(format!(
                    "the body exceeds the {max_bytes}-byte limit"
                ))
                .into_response();
            }
        }
    };
    let reading = method == Method::GET || method == Method::HEAD;
    let measured = match &target.resource {
        Resource::Node | Resource::Contributions => reading,
        Resource::ExtensionCall { call, .. } => method == Method::POST && call == "render",
        _ => false,
    };
    let mut timing = TreeTiming {
        enabled: measured,
        entries: Vec::new(),
    };
    let started = Instant::now();
    let _turn = if matches!(principal.kind, PrincipalKind::Guest) {
        match state.tree.guest_turn().await {
            Ok(turn) => Some(turn),
            Err(error) => return error.into_response(),
        }
    } else {
        None
    };
    let result = handle(
        &state,
        &principal,
        &method,
        &headers,
        uri.query(),
        target,
        hidden,
        query,
        body,
        &mut timing,
    )
    .await;
    let mut response = result.unwrap_or_else(|error| error.into_response());
    // A private node must look like an unknown path, including timing headers.
    if response.status() != StatusCode::NOT_FOUND || !matches!(principal.kind, PrincipalKind::Guest)
    {
        timing.finish(&mut response, started);
    }
    response
}

#[allow(clippy::too_many_arguments)]
async fn handle(
    state: &GatewayState,
    principal: &Principal,
    method: &Method,
    headers: &axum::http::HeaderMap,
    raw_query: Option<&str>,
    target: TreeTarget,
    hidden: bool,
    query: TreeQuery,
    body: Bytes,
    timing: &mut TreeTiming,
) -> Result<Response, ApiError> {
    let guest = matches!(principal.kind, PrincipalKind::Guest);
    let reading = method == Method::GET || method == Method::HEAD;
    let not_found = || ApiError::NotFound("no such group or repository".to_owned());

    // A signature re-check answers one uniform 404 however it fails to find a result, so it
    // reveals nothing about which groups and repositories exist (spec commit-signatures).
    if let Resource::Recheck(sha) = &target.resource {
        if *method != Method::POST {
            return Err(method_not_allowed());
        }
        let repo = match &target.path {
            Some(path) => state.tree.repo(&state.client, path).await,
            None => Err(not_found()),
        };
        return crate::signature_routes::recheck(state, principal, repo, sha)
            .await
            .map(IntoResponse::into_response);
    }

    let path = target.path.clone().ok_or_else(not_found)?;
    if target.resource == Resource::Node {
        return match *method {
            Method::GET | Method::HEAD if path.segments().is_empty() => {
                timing
                    .stage("top_level", list_top_level(state, target.flat, principal))
                    .await
            }
            Method::GET | Method::HEAD if hidden => Err(ApiError::NotFound(format!("{path}"))),
            Method::GET | Method::HEAD => read_node(state, &path, principal, timing).await,
            Method::POST => create(state, &path, &body).await,
            Method::DELETE => delete(state, &path).await,
            _ => Err(method_not_allowed()),
        };
    }

    let repo = timing
        .stage("path", state.tree.repo(&state.client, &path))
        .await?;
    if hidden || (guest && is_private(state, &repo).await?) {
        return Err(ApiError::NotFound(format!("repository {path}")));
    }
    // A project's installation resources answer 404 when the repository has no such project,
    // as a repository's do when it does not exist.
    let project = match &target.project {
        Some(name) => Some(
            timing
                .stage(
                    "project",
                    crate::project_routes::project(state, &repo, name),
                )
                .await?,
        ),
        None => None,
    };
    let scope = target.project.as_deref().unwrap_or_default();
    match (&target.resource, reading) {
        (Resource::IssueReferences, true) => {
            let links =
                crate::issue_references::resolve(state, principal, &repo, query.keys.as_deref())
                    .await?;
            Ok((
                [(axum::http::header::CACHE_CONTROL, "private, no-store")],
                Json(links),
            )
                .into_response())
        }
        (Resource::Projects, true) => crate::project_routes::list(state, &repo)
            .await
            .map(IntoResponse::into_response),
        (Resource::Project(name), true) => crate::project_routes::get(state, &repo, name)
            .await
            .map(IntoResponse::into_response),
        (Resource::Extensions, true) => {
            crate::extension_routes::list_on_repo(state, &repo, project)
                .await
                .map(IntoResponse::into_response)
        }
        (Resource::Tools, true) => crate::extension_routes::tools(state, principal, &repo, project)
            .await
            .map(IntoResponse::into_response),
        (Resource::Events(extension), true) => {
            crate::activity_routes::events(state, &repo, scope, extension.as_deref(), raw_query)
                .await
                .map(IntoResponse::into_response)
        }
        (Resource::Contributions, true) => timing
            .stage(
                "contributions",
                crate::extension_routes::contributions_on_repo(state, principal, &repo, project),
            )
            .await
            .map(IntoResponse::into_response),
        (Resource::ExtensionCall { .. } | Resource::MoveIssue(_), true) => {
            Err(method_not_allowed())
        }
        (Resource::MoveIssue(number), false) => {
            if *method != Method::POST {
                return Err(method_not_allowed());
            }
            let input: Value = serde_json::from_slice(&body)
                .map_err(|error| ApiError::BadRequest(format!("body: {error}")))?;
            crate::move_routes::move_issue(state, principal, &repo, scope, *number, input)
                .await
                .map(IntoResponse::into_response)
        }
        (
            Resource::ExtensionCall {
                extension,
                call,
                name,
            },
            false,
        ) => {
            if *method != Method::POST {
                return Err(method_not_allowed());
            }
            let input: Value = if body.is_empty() {
                Value::Null
            } else {
                serde_json::from_slice(&body)
                    .map_err(|error| ApiError::BadRequest(format!("body: {error}")))?
            };
            let mut caller = principal.clone();
            if query.read_only == Some(true) {
                if call != "tools" || !caller.rights.read {
                    return Err(ApiError::Forbidden(
                        "read-only tool access required".to_owned(),
                    ));
                }
                caller = caller.only_reading();
            }
            timing
                .stage(
                    "extension_render",
                    crate::extension_routes::call_extension(
                        state,
                        &repo,
                        scope,
                        extension,
                        crate::extension_routes::Operation {
                            kind: call,
                            name: name.clone(),
                            pin: query.tool_pin,
                            allow_grant: query.read_only != Some(true),
                            opening: None,
                        },
                        input,
                        &caller,
                    ),
                )
                .await
                .map(IntoResponse::into_response)
        }
        (Resource::Impact(sha), true) => {
            crate::project_routes::impact(state, &repo, sha, target.project.as_deref())
                .await
                .map(IntoResponse::into_response)
        }
        // It evaluates two configurations, so not for just anybody.
        (Resource::AccessChanges, true) if guest => Err(ApiError::Unauthorized),
        (Resource::AccessChanges, true) => {
            crate::repo_rights::access_changes(state, &repo, query.from, query.to)
                .await
                .map(IntoResponse::into_response)
        }
        (Resource::Signature(sha), true) => crate::signature_routes::signature(state, &repo, sha)
            .await
            .map(IntoResponse::into_response),
        (Resource::Proof(sha256), true) => {
            crate::signature_routes::proof(state, &repo, sha256).await
        }
        (Resource::Signatures, true) => {
            crate::signature_routes::ref_signatures(state, &repo, query.ref_name)
                .await
                .map(IntoResponse::into_response)
        }
        (Resource::ConfigStatus, true) => crate::signature_routes::config_status(state, &repo)
            .await
            .map(IntoResponse::into_response),
        (Resource::Activity, true) => {
            crate::activity_routes::activity(state, &repo, query.before, query.n)
                .await
                .map(IntoResponse::into_response)
        }
        (Resource::Code(rest), true) => {
            let rest = match rest.trim_matches('/') {
                "" => "refs",
                rest => rest,
            };
            if !crate::code_routes::allowed(rest) {
                return Err(ApiError::NotFound(format!("code/{rest}")));
            }
            crate::code_routes::browse_node(state, &repo, rest, raw_query, headers).await
        }
        (Resource::CiDispatch, false) => {
            if *method != Method::POST {
                return Err(method_not_allowed());
            }
            crate::ci_routes::dispatch(state, principal, &repo, &body).await
        }
        (Resource::CiRerun(run_id), false) => {
            if *method != Method::POST {
                return Err(method_not_allowed());
            }
            crate::ci_routes::rerun(state, principal, &repo, run_id)
                .await
                .map(IntoResponse::into_response)
        }
        (Resource::CiCancel(run_id), false) => {
            if *method != Method::POST {
                return Err(method_not_allowed());
            }
            crate::ci_routes::cancel(state, principal, &repo, run_id, &body)
                .await
                .map(IntoResponse::into_response)
        }
        (Resource::CiRuns, true) => crate::ci_routes::list_runs(state, &repo, raw_query)
            .await
            .map(IntoResponse::into_response),
        (Resource::CiRun(run_id), true) => crate::ci_routes::get_run(state, &repo, run_id)
            .await
            .map(IntoResponse::into_response),
        (Resource::CiChecks, true) => crate::ci_routes::list_checks(state, &repo, raw_query)
            .await
            .map(IntoResponse::into_response),
        _ => Err(method_not_allowed()),
    }
}

fn method_not_allowed() -> ApiError {
    ApiError::MethodNotAllowed
}

/// A node as the tree API shows it to authenticated readers.
pub(crate) fn node_view(node: &NodeInfo) -> Value {
    let mut view = json!({
        "kind": node.kind,
        "id": node.id,
        "slug": node.slug(),
        "path": node.path,
        "parent_id": node.parent_id,
        "pool": node.pool,
    });
    if node.kind == NodeKind::Repo {
        view["clone_url"] = json!(node.clone_url);
        view["git_location"] = json!(node.git_location);
    }
    view
}

/// A node as shown to an unauthenticated guest: strips internal actor ids, parent ids, pools,
/// hosting placement, and internal Git locations.
fn node_view_for(node: &NodeInfo, guest: bool) -> Value {
    if !guest {
        return node_view(node);
    }
    let mut view = json!({
        "kind": node.kind,
        "slug": node.slug(),
        "path": node.path,
    });
    if node.kind == NodeKind::Repo {
        view["clone_url"] = json!(node.clone_url);
    }
    view
}

fn child_view(node: &NodeInfo, image: Option<&str>, rollup: bool) -> Value {
    let mut view = json!({
        "kind": node.kind,
        "slug": node.slug(),
        "path": node.path,
    });
    if let Some(image) = image {
        view["image"] = json!(image);
    }
    if rollup || node.kind == NodeKind::Repo {
        view["open_issues"] = json!(node.open_issues);
    }
    if node.kind == NodeKind::Repo {
        view["clone_url"] = json!(node.clone_url);
    }
    view
}

/// Read the applied policy from the repository actor, never the path cache.
pub(crate) async fn is_private(state: &GatewayState, repo: &NodeInfo) -> Result<bool, ApiError> {
    Ok(repo_handle(&state.client, &repo.id, repo.pool.clone())?
        .send(RepoStatusQuery {})
        .await?
        .private)
}

/// Who may know of `repo`.
async fn guard(state: &GatewayState, repo: &NodeInfo) -> Result<Guard, ApiError> {
    let status = repo_handle(&state.client, &repo.id, repo.pool.clone())?
        .send(RepoStatusQuery {})
        .await?;
    Ok(Guard {
        private: status.private,
        access: status.access,
    })
}

/// The guards of every repository below a group.
async fn guards_below(
    state: &GatewayState,
    group_id: &str,
    pool: Option<String>,
) -> Result<Vec<Guard>, ApiError> {
    let mut pending = vec![(group_id.to_owned(), pool)];
    let mut guards = Vec::new();
    while let Some((id, pool)) = pending.pop() {
        let listed = group_handle(&state.client, &id, pool)?
            .send(ListChildren {})
            .await?;
        let mut repos = Vec::new();
        for child in listed {
            state.tree.remember(&child);
            match child.kind {
                NodeKind::Repo => repos.push(child),
                NodeKind::Group => pending.push((child.id, child.pool)),
            }
        }
        let found: Vec<Guard> = stream::iter(repos)
            .map(|repo| async move { guard(state, &repo).await })
            .buffered(8)
            .try_collect()
            .await?;
        guards.extend(found);
    }
    Ok(guards)
}

async fn guarded_children(
    state: &GatewayState,
    group_id: &str,
    pool: Option<String>,
) -> Result<Vec<Child>, ApiError> {
    let nodes = group_handle(&state.client, group_id, pool)?
        .send(ListChildren {})
        .await?;
    for node in &nodes {
        state.tree.remember(node);
    }
    stream::iter(nodes)
        .map(|node| async move {
            let guards = match node.kind {
                NodeKind::Repo => vec![guard(state, &node).await?],
                NodeKind::Group => guards_below(state, &node.id, node.pool.clone()).await?,
            };
            Ok(Child { node, guards })
        })
        .buffered(8)
        .try_collect()
        .await
}

/// Whether `principal`, not an owner, may know of the repository behind `guard`.
fn knows_of(principal: &Principal, guard: &Guard) -> bool {
    principal.within(guard.private, &guard.access).is_some()
}

/// Whether `principal`, not an owner, may see `child`. A group shows with a repository in it
/// that they may know of, and to people who are signed in also with none in it at all.
fn shows(principal: &Principal, child: &Child) -> bool {
    let guest = matches!(principal.kind, PrincipalKind::Guest);
    (child.guards.is_empty() && !guest)
        || child.guards.iter().any(|guard| knows_of(principal, guard))
}

/// The children of a group that somebody sees.
struct Seen {
    nodes: Vec<NodeInfo>,
    /// Whether they may know of everything below the group, and so of what counts it all.
    whole: bool,
}

/// The children of a group that the caller may see. Except for owners it can be as old as the
/// tree's cache; each repository still decides for itself who may read it.
async fn children(
    state: &GatewayState,
    group_id: &str,
    pool: Option<String>,
    principal: &Principal,
) -> Result<Seen, ApiError> {
    if principal.owner {
        let nodes = group_handle(&state.client, group_id, pool)?
            .send(ListChildren {})
            .await?;
        for node in &nodes {
            state.tree.remember(node);
        }
        return Ok(Seen { nodes, whole: true });
    }
    let all = state
        .tree
        .children
        .get(
            group_id,
            state.tree.ttl(),
            guarded_children(state, group_id, pool),
        )
        .await?;
    let whole = !matches!(principal.kind, PrincipalKind::Guest)
        && all
            .iter()
            .flat_map(|child| &child.guards)
            .all(|guard| knows_of(principal, guard));
    let nodes = all
        .into_iter()
        .filter(|child| shows(principal, child))
        .map(|child| child.node)
        .collect();
    Ok(Seen { nodes, whole })
}

/// Each of `children`'s image URL: a repository's from its applied `tartan.cue`; groups have
/// none. A repository that cannot answer is listed without one rather than failing the listing.
async fn images(state: &GatewayState, children: &[NodeInfo]) -> Vec<Option<String>> {
    // Owned, so the stream's futures borrow nothing but `state`.
    let nodes: Vec<(NodeKind, String, String, Option<String>)> = children
        .iter()
        .map(|child| {
            (
                child.kind,
                child.path.to_string(),
                child.id.clone(),
                child.pool.clone(),
            )
        })
        .collect();
    stream::iter(nodes)
        .map(|(kind, path, id, pool)| async move {
            match kind {
                NodeKind::Group => None,
                NodeKind::Repo => {
                    let image = match repo_handle(&state.client, &id, pool) {
                        Ok(repo) => repo.send(RepoImageQuery {}).await,
                        Err(error) => Err(error),
                    };
                    image
                        .unwrap_or_else(|error| {
                            tracing::warn!(%path, %error, "a repository's image is unavailable");
                            None
                        })
                        .map(|image| crate::code_routes::image_url(&path, &image))
                }
            }
        })
        .buffered(8)
        .collect()
        .await
}

/// The views of `seen`, the children of `group_id`, with their images.
async fn child_views(
    state: &GatewayState,
    group_id: &str,
    seen: &Seen,
    principal: &Principal,
) -> Result<Vec<Value>, ApiError> {
    if !matches!(principal.kind, PrincipalKind::Guest) {
        return list_child_views(state, seen).await;
    }
    state
        .tree
        .guest_views
        .get(group_id, state.tree.ttl(), list_child_views(state, seen))
        .await
}

async fn list_child_views(state: &GatewayState, seen: &Seen) -> Result<Vec<Value>, ApiError> {
    let images = images(state, &seen.nodes).await;
    Ok(seen
        .nodes
        .iter()
        .zip(&images)
        .map(|(node, image)| child_view(node, image.as_deref(), seen.whole))
        .collect())
}

/// `GET /-/api/tree`: the top level; with `?flat=1`, every node's path and kind.
async fn list_top_level(
    state: &GatewayState,
    flat: bool,
    principal: &Principal,
) -> Result<Response, ApiError> {
    let root = state.tree.root_id(&state.client).await?;
    let top = children(state, &root, None, principal).await?;
    if !flat {
        let listed = child_views(state, &root, &top, principal).await?;
        let mut view = json!({ "children": listed });
        if top.whole {
            let status = group_handle(&state.client, &root, None)?
                .send(GroupStatusQuery {})
                .await?;
            view["open_issues"] = json!(status.open_issues);
        }
        return Ok(Json(view).into_response());
    }
    let mut all = Vec::new();
    let mut pending = top.nodes;
    while let Some(node) = pending.pop() {
        if node.kind == NodeKind::Group {
            let below = children(state, &node.id, node.pool.clone(), principal).await?;
            pending.extend(below.nodes);
        }
        all.push(json!({ "kind": node.kind, "path": node.path }));
    }
    all.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
    Ok(Json(json!({ "nodes": all })).into_response())
}

/// `GET /-/api/tree/<path>`: a group with its children, or a repository.
async fn read_node(
    state: &GatewayState,
    path: &NodePath,
    principal: &Principal,
    timing: &mut TreeTiming,
) -> Result<Response, ApiError> {
    let guest = matches!(principal.kind, PrincipalKind::Guest);
    let node = timing
        .stage("path", state.tree.resolve(&state.client, path))
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("{path}")))?;
    let mut view = node_view_for(&node, guest);
    match node.kind {
        NodeKind::Group => {
            let seen = timing
                .stage(
                    "children",
                    children(state, &node.id, node.pool.clone(), principal),
                )
                .await?;
            if seen.nodes.is_empty() && (guest || !seen.whole) {
                return Err(ApiError::NotFound(format!("{path}")));
            }
            if !guest {
                let group = group_handle(&state.client, &node.id, node.pool.clone())?;
                let status = timing
                    .stage("group_status", group.send(GroupStatusQuery {}))
                    .await?;
                view["hosted_in"] = json!(status.pool);
                if seen.whole {
                    view["open_issues"] = json!(status.open_issues);
                }
            }
            view["children"] = Value::Array(
                timing
                    .stage("images", child_views(state, &node.id, &seen, principal))
                    .await?,
            );
        }
        NodeKind::Repo => {
            let repository = repo_handle(&state.client, &node.id, node.pool.clone())?;
            let status = timing
                .stage("repo_status", repository.send(RepoStatusQuery {}))
                .await?;
            if guest && status.private {
                return Err(ApiError::NotFound(format!("{path}")));
            }
            if !guest {
                view["hosted_in"] = json!(status.pool);
            }
            view["open_issues"] = json!(status.open_issues);
            if let Some(image) = &status.image {
                view["image"] = json!(crate::code_routes::image_url(&path.to_string(), image));
            }
        }
    }
    Ok(Json(view).into_response())
}

/// `POST /-/api/tree[/<group path>]`: creates a group or repository there.
async fn create(state: &GatewayState, path: &NodePath, body: &Bytes) -> Result<Response, ApiError> {
    let body: CreateBody = serde_json::from_slice(body)
        .map_err(|error| ApiError::BadRequest(format!("body: {error}")))?;
    let slug: Slug = body
        .slug
        .parse()
        .map_err(|error| ApiError::BadRequest(format!("{error}")))?;
    let parent = if path.segments().is_empty() {
        None
    } else {
        let node = state
            .tree
            .resolve(&state.client, path)
            .await?
            .ok_or_else(|| ApiError::NotFound(format!("{path}")))?;
        if node.kind == NodeKind::Repo {
            return Err(ApiError::BadRequest(format!(
                "{path} is a repository, and a repository holds nothing"
            )));
        }
        Some(node)
    };
    let node = create_child(state, parent.as_ref(), body.kind, slug).await?;
    state.tree.remember(&node);
    state.tree.changed().await;
    Ok((StatusCode::CREATED, Json(node_view(&node))).into_response())
}

/// `DELETE /-/api/tree/<path>` (spec forge-tree, *Deleting*): deletes a repository, with its
/// installations' data and its Git history, or an empty group. Answers 204; 409 for a group
/// that still has children.
async fn delete(state: &GatewayState, path: &NodePath) -> Result<Response, ApiError> {
    let (Some(parent_path), Some(slug)) = (path.parent(), path.slug().cloned()) else {
        return Err(ApiError::BadRequest(
            "the top level cannot be deleted".to_owned(),
        ));
    };
    crate::node_moves::check_not_moving(&state.client, path).await?;
    let (group_id, pool) = if parent_path.is_root() {
        (state.tree.root_id(&state.client).await?, None)
    } else {
        let parent = state
            .tree
            .resolve(&state.client, &parent_path)
            .await?
            .filter(|node| node.kind == NodeKind::Group)
            .ok_or_else(|| ApiError::NotFound(format!("{path}")))?;
        (parent.id, parent.pool)
    };
    let reply = group_handle(&state.client, &group_id, pool)?
        .send(DeleteChild { slug })
        .await?;
    match reply {
        DeleteChildReply::Deleted(_) => {
            state.tree.forget(path);
            state.tree.changed().await;
            Ok(StatusCode::NO_CONTENT.into_response())
        }
        DeleteChildReply::NotFound => Err(ApiError::NotFound(format!("{path}"))),
        DeleteChildReply::NotEmpty => Err(ApiError::Conflict(format!(
            "{path} still holds groups or repositories; delete them first"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timing_headers_format_milliseconds_and_preserve_previous_stages() {
        let mut response = ().into_response();
        append_server_timing(
            &mut response,
            [
                ("path", Duration::from_micros(1_250)),
                ("repo_status", Duration::from_millis(12)),
            ],
        );
        append_server_timing(&mut response, [("auth", Duration::from_micros(20))]);
        let fields: Vec<_> = response.headers().get_all("server-timing").iter().collect();
        assert_eq!(
            fields,
            ["path;dur=1.25, repo_status;dur=12.00", "auth;dur=0.02"]
        );
    }

    fn path(text: &str) -> Option<NodePath> {
        Some(text.parse().expect("parses"))
    }

    #[test]
    fn nodes() {
        let top = parse("/-/api/tree", None).expect("parses");
        assert_eq!(top.path, Some(NodePath::root()));
        assert_eq!(top.resource, Resource::Node);
        assert!(!top.flat);
        assert!(parse("/-/api/tree", Some("flat=1")).expect("parses").flat);
        let group = parse("/-/api/tree/acme/platform", None).expect("parses");
        assert_eq!(group.path, path("acme/platform"));
        assert_eq!(group.resource, Resource::Node);
        assert_eq!(
            parse("/-/api/tree/Not%20Valid", None).expect("parses").path,
            None
        );
        assert_eq!(
            parse("/-/api/tree/acme//api", None).expect("parses").path,
            None
        );
        assert_eq!(parse("/-/api/treehouse", None), None);
    }

    #[test]
    fn resources() {
        let reference = parse(
            "/-/api/tree/org/team/repo/-/issue-references",
            Some("keys=WEB-1"),
        )
        .expect("reference");
        assert_eq!(reference.resource, Resource::IssueReferences);
        assert_eq!(body_limit(&Method::GET, &reference.resource), Some(0));
        assert_eq!(body_limit(&Method::POST, &reference.resource), None);
        assert!(
            parse(
                "/-/api/tree/org/team/repo/-/projects/api/issue-references",
                None
            )
            .is_none()
        );
        let call = parse(
            "/-/api/tree/acme/platform/api/-/extensions/issues/tools/list",
            None,
        )
        .expect("parses");
        assert_eq!(call.path, path("acme/platform/api"));
        assert_eq!(
            call.resource,
            Resource::ExtensionCall {
                extension: "issues".to_owned(),
                call: "tools".to_owned(),
                name: "list".to_owned(),
            }
        );
        let recheck =
            parse("/-/api/tree/notes/-/commits/abc/signature/recheck", None).expect("parses");
        assert_eq!(recheck.resource, Resource::Recheck("abc".to_owned()));
        assert_eq!(
            parse("/-/api/tree/a/b/-/contributions", None)
                .expect("parses")
                .resource,
            Resource::Contributions
        );
        assert_eq!(
            parse("/-/api/tree/a/-/config/status", None)
                .expect("parses")
                .resource,
            Resource::ConfigStatus
        );
        assert_eq!(
            parse("/-/api/tree/a/b/-/activity", None)
                .expect("parses")
                .resource,
            Resource::Activity
        );
        assert_eq!(
            parse("/-/api/tree/a/-/code/tree/main/src/lib.rs", None)
                .expect("parses")
                .resource,
            Resource::Code("tree/main/src/lib.rs".to_owned())
        );
        assert_eq!(
            parse("/-/api/tree/a/-/code/blob/main/a%20b.md", None)
                .expect("parses")
                .resource,
            Resource::Code("blob/main/a b.md".to_owned()),
            "decoded, as the browsing reader encodes each segment again"
        );
        assert_eq!(
            parse("/-/api/tree/a/-/code", None)
                .expect("parses")
                .resource,
            Resource::Code(String::new())
        );
        assert_eq!(parse("/-/api/tree/a/-/extensions/x/delete/y", None), None);
        assert_eq!(parse("/-/api/tree/a/-/signatures/more", None), None);
        assert_eq!(parse("/-/api/tree/-/signatures", None), None, "no node");
    }

    #[test]
    fn projects() {
        let at = |text: &str| parse(text, None);
        let list = at("/-/api/tree/acme/mono/-/projects").expect("parses");
        assert_eq!(list.resource, Resource::Projects);
        assert_eq!(list.project, None);
        let one = at("/-/api/tree/acme/mono/-/projects/rawkode-chat").expect("parses");
        assert_eq!(one.resource, Resource::Project("rawkode-chat".to_owned()));
        assert_eq!(one.project, None);
        let call = at("/-/api/tree/acme/mono/-/projects/web/extensions/issues/tools/list")
            .expect("parses");
        assert_eq!(call.path, path("acme/mono"));
        assert_eq!(call.project.as_deref(), Some("web"));
        assert_eq!(
            call.resource,
            Resource::ExtensionCall {
                extension: "issues".to_owned(),
                call: "tools".to_owned(),
                name: "list".to_owned(),
            }
        );
        let scoped = |text: &str| at(text).map(|t| (t.project, t.resource));
        assert_eq!(
            scoped("/-/api/tree/a/-/projects/web/tools"),
            Some((Some("web".into()), Resource::Tools))
        );
        assert_eq!(
            scoped("/-/api/tree/a/-/events"),
            Some((None, Resource::Events(None)))
        );
        assert_eq!(
            scoped("/-/api/tree/a/-/projects/web/extensions/issues/events"),
            Some((Some("web".into()), Resource::Events(Some("issues".into()))))
        );
        assert_eq!(scoped("/-/api/tree/a/-/projects/web/events"), None);
        assert_eq!(
            scoped("/-/api/tree/a/-/projects/web/commits/abc/impact"),
            Some((Some("web".into()), Resource::Impact("abc".into())))
        );
        assert_eq!(
            scoped("/-/api/tree/a/-/projects/web/extensions"),
            Some((Some("web".to_owned()), Resource::Extensions))
        );
        assert_eq!(
            scoped("/-/api/tree/a/-/projects/web/contributions"),
            Some((Some("web".to_owned()), Resource::Contributions))
        );
        assert_eq!(
            at("/-/api/tree/a/-/projects/web/activity"),
            None,
            "only installation resources have a project scope"
        );
        assert_eq!(
            at("/-/api/tree/a/-/projects/Web"),
            None,
            "not a project name"
        );
        assert_eq!(at("/-/api/tree/a/-/projects/web/projects/x"), None);
        assert_eq!(
            at("/-/api/tree/a/-/extensions").expect("parses").project,
            None
        );
        assert_eq!(
            scoped("/-/api/tree/a/-/projects/web/issues/12/move"),
            Some((Some("web".to_owned()), Resource::MoveIssue(12)))
        );
        assert_eq!(
            scoped("/-/api/tree/a/-/issues/12/move"),
            Some((None, Resource::MoveIssue(12)))
        );
        assert_eq!(at("/-/api/tree/a/-/issues/0/move"), None);
        assert_eq!(at("/-/api/tree/a/-/issues/x/move"), None);
    }

    #[test]
    fn an_encoded_separator_is_not_a_separator() {
        let target = parse("/-/api/tree/acme%2F-%2Fapi/-/signatures", None).expect("parses");
        assert_eq!(target.path, None, "acme/-/api is not a slug");
        let target = parse("/-/api/tree/acme/api%2F-%2Fsignatures", None).expect("parses");
        assert_eq!(target.resource, Resource::Node);
        assert_eq!(target.path, None);
        // A malformed path still parses its resource, so a re-check answers its uniform 404.
        let target =
            parse("/-/api/tree/BAD/-/commits/abc/signature/recheck", None).expect("parses");
        assert_eq!(target.path, None);
        assert_eq!(target.resource, Resource::Recheck("abc".to_owned()));
    }

    #[test]
    fn repository_limits() {
        let repos = vec!["acme/api".to_owned(), "acme/platform/*".to_owned()];
        let at = |text: &str| parse(text, None).expect("parses");
        assert!(repos_allow(
            &repos,
            &at("/-/api/tree/acme/api/-/extensions"),
            true
        ));
        assert!(repos_allow(&repos, &at("/-/api/tree/acme/api"), true));
        assert!(!repos_allow(
            &repos,
            &at("/-/api/tree/acme/web/-/extensions"),
            true
        ));
        assert!(repos_allow(
            &repos,
            &at("/-/api/tree/acme/platform/tools/lint/-/extensions"),
            true
        ));
        assert!(repos_allow(
            &repos,
            &at("/-/api/tree/acme/platform/tools/lint/-/extensions/issues/tools/create"),
            false
        ));
        assert!(
            repos_allow(&repos, &at("/-/api/tree/acme"), true),
            "a group above"
        );
        assert!(repos_allow(&repos, &at("/-/api/tree/acme/platform"), true));
        assert!(
            !repos_allow(&repos, &at("/-/api/tree/acme"), false),
            "create"
        );
        assert!(
            !repos_allow(&repos, &at("/-/api/tree/acme/platform/tools"), false),
            "create below the group"
        );
        assert!(
            !repos_allow(&repos, &at("/-/api/tree"), true),
            "the top level"
        );
        assert!(!repos_allow(
            &repos,
            &parse("/-/api/tree", Some("flat=1")).expect("parses"),
            true
        ));
        assert!(!repos_allow(&repos, &at("/-/api/tree/beta"), true));
        assert!(!repos_allow(
            &repos,
            &at("/-/api/tree/BAD/-/signatures"),
            true
        ));
    }

    #[test]
    fn body_limits_reject_bodies_on_reads_and_cap_mutations() {
        assert_eq!(body_limit(&Method::GET, &Resource::Node), Some(0));
        assert_eq!(body_limit(&Method::HEAD, &Resource::Node), Some(0));
        assert_eq!(body_limit(&Method::DELETE, &Resource::Node), Some(0));
        assert_eq!(
            body_limit(&Method::POST, &Resource::Node),
            Some(JSON_MUTATION_BODY_MAX)
        );
        assert_eq!(body_limit(&Method::PUT, &Resource::Node), None);
        assert_eq!(
            body_limit(
                &Method::POST,
                &Resource::ExtensionCall {
                    extension: "issues".into(),
                    call: "render".into(),
                    name: "board".into(),
                }
            ),
            Some(EXTENSION_CALL_BODY_MAX)
        );
        assert_eq!(
            body_limit(
                &Method::GET,
                &Resource::ExtensionCall {
                    extension: "issues".into(),
                    call: "render".into(),
                    name: "board".into(),
                }
            ),
            None
        );
        assert_eq!(
            body_limit(&Method::POST, &Resource::Recheck("abc".into())),
            Some(JSON_MUTATION_BODY_MAX)
        );
        assert_eq!(
            body_limit(&Method::GET, &Resource::Recheck("abc".into())),
            None
        );
        assert_eq!(
            body_limit(&Method::POST, &Resource::CiRerun("run_1".into())),
            Some(JSON_MUTATION_BODY_MAX)
        );
        assert_eq!(
            body_limit(&Method::GET, &Resource::CiRerun("run_1".into())),
            None
        );
    }

    #[test]
    fn guest_node_view_strips_internal_metadata() {
        let node = NodeInfo {
            kind: NodeKind::Repo,
            id: "actor-123".into(),
            path: "acme/api".parse().expect("path"),
            parent_id: "group-456".into(),
            pool: Some("eu-west".into()),
            clone_url: Some("https://forge.example/acme/api.git".into()),
            git_location: Some("internal/loc".into()),
            open_issues: 3,
        };
        let guest = node_view_for(&node, true);
        assert!(guest.get("id").is_none());
        assert!(guest.get("parent_id").is_none());
        assert!(guest.get("pool").is_none());
        assert!(guest.get("git_location").is_none());
        assert_eq!(guest["slug"], "api");
        assert_eq!(guest["clone_url"], "https://forge.example/acme/api.git");

        let authed = node_view_for(&node, false);
        assert_eq!(authed["id"], "actor-123");
        assert_eq!(authed["parent_id"], "group-456");
        assert_eq!(authed["pool"], "eu-west");
        assert_eq!(authed["git_location"], "internal/loc");
    }
}
