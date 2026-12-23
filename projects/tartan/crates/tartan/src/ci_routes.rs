//! Native CI HTTP routes:
//!
//! - `POST /-/api/tree/<repo>/-/ci/dispatch` (`builds.run`: manual run dispatch)
//! - `POST /-/api/tree/<repo>/-/ci/runs/<run_id>/rerun` (`builds.run`: create new attempt on same head)
//! - `POST /-/api/tree/<repo>/-/ci/runs/<run_id>/cancel` (`builds.run`: cancel active attempt)
//! - `GET  /-/api/tree/<repo>/-/ci/runs` (`builds.read`: list runs)
//! - `GET  /-/api/tree/<repo>/-/ci/runs/<run_id>` (`builds.read`: get run + attempts)
//! - `GET  /-/api/tree/<repo>/-/ci/checks` (reader: list advisory checks)
//! - `PUT  /-/api/ci/admissions` (owner-only: global stop/drain switch)
//! - `GET  /-/api/ci/admissions` (owner-only: inspect global admissions state)
//! - `POST /-/ci/attempts/<attempt_id>/result` (runner: push its result with the attempt's
//!   result secret; outside `/-/api` authentication)
//! - `POST /-/ci/attempts/<attempt_id>/identity` (job: get a signed identity token with the
//!   attempt's identity secret; outside `/-/api` authentication)

use axum::body::Bytes;
use axum::extract::{Extension, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;
use tartan_config::access::BUILDS_TRUSTED;
use tartan_forge::{
    CancelCiRun, CiAdmissionsStatus, CiCheckView, CiRunDetail, CiRunMutationReply, CiRunSummary,
    DispatchCiReply, GetCiAdmissions, GetCiRun, IdentifyAttempt, IdentifyAttemptReply,
    ListCiChecks, ListCiRuns, ManualDispatchCi, NodeInfo, RerunCiRun, SetCiAdmissions,
    UNTRUSTED_TIER, ci_control_handle, ci_ledger_handle,
};

use crate::ApiError;
use crate::access::{Principal, RequestPrincipal};
use crate::gateway::GatewayState;

/// Maximum page size accepted on CI list HTTP endpoints (`GET /-/api/tree/<repo>/-/ci/runs`).
const MAX_CI_LIST_LIMIT: u32 = 200;

/// Largest runner result accepted. A `BootstrapEnvelope` carries at most a 1 MiB report as
/// base64 and must also fit the ledger actor's 1 MiB incoming message limit, so a runner whose
/// envelope is larger sends one without the report instead.
pub(crate) const MAX_RUNNER_RESULT_BYTES: usize = 960 * 1024;

/// `POST /-/ci/attempts/<attempt_id>/result`: a runner pushes its `BootstrapEnvelope` JSON,
/// authenticated by `Authorization: Bearer <result secret>` for that attempt. 204 when recorded;
/// 401 when the secret is wrong or the attempt has ended (the runner stops retrying); 503 when
/// the forge cannot record it now (the runner retries).
pub(crate) async fn runner_result(
    State(state): State<GatewayState>,
    axum::extract::Path(attempt_id): axum::extract::Path<String>,
    headers: axum::http::HeaderMap,
    body: Bytes,
) -> Response {
    let Some(secret) = crate::git_proxy::presented_secret(&headers) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    if body.len() > MAX_RUNNER_RESULT_BYTES {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    }
    let Ok(result) = String::from_utf8(body.to_vec()) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    if !serde_json::from_str::<serde_json::Value>(&result).is_ok_and(|value| value.is_object()) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let ledger = match attempt_ledger(&state, &attempt_id).await {
        Ok(Some(ledger)) => ledger,
        Ok(None) => return StatusCode::UNAUTHORIZED.into_response(),
        Err(error) => return runner_unavailable(&attempt_id, &error),
    };
    let recorded = ledger
        .send(tartan_forge::RecordRunnerResult {
            attempt_id: attempt_id.clone(),
            secret,
            result,
        })
        .await;
    match recorded {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => StatusCode::UNAUTHORIZED.into_response(),
        Err(error) => runner_unavailable(&attempt_id, &error),
    }
}

/// Largest batch of runner events accepted: the events themselves, plus the batch's framing.
pub(crate) const MAX_RUNNER_EVENTS_BODY_BYTES: usize =
    tartan_forge::MAX_RUNNER_EVENTS_BATCH_BYTES + 1024;

/// A batch of cuenv events a runner streams while its attempt runs.
#[derive(Debug, Deserialize)]
struct RunnerEventsBody {
    /// The batch's number, from 1.
    seq: i64,
    /// cuenv's events, one object each.
    events: Vec<serde_json::Value>,
}

/// `POST /-/ci/attempts/<attempt_id>/events`: a runner streams the cuenv events of its attempt
/// in numbered batches, authenticated like its result. 204 when recorded (or already recorded);
/// 401 when the secret is wrong or the attempt has ended; 503 when the forge cannot record it
/// now (the runner retries).
pub(crate) async fn runner_events(
    State(state): State<GatewayState>,
    axum::extract::Path(attempt_id): axum::extract::Path<String>,
    headers: axum::http::HeaderMap,
    body: Bytes,
) -> Response {
    let Some(secret) = crate::git_proxy::presented_secret(&headers) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    if body.len() > MAX_RUNNER_EVENTS_BODY_BYTES {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    }
    let Ok(batch) = serde_json::from_slice::<RunnerEventsBody>(&body) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    if batch.seq < 1 || !batch.events.iter().all(serde_json::Value::is_object) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let ledger = match attempt_ledger(&state, &attempt_id).await {
        Ok(Some(ledger)) => ledger,
        Ok(None) => return StatusCode::UNAUTHORIZED.into_response(),
        Err(error) => return runner_unavailable(&attempt_id, &error),
    };
    let recorded = ledger
        .send(tartan_forge::RecordRunnerEvents {
            attempt_id: attempt_id.clone(),
            secret,
            seq: batch.seq,
            events: batch.events,
        })
        .await;
    match recorded {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => StatusCode::UNAUTHORIZED.into_response(),
        Err(error) => runner_unavailable(&attempt_id, &error),
    }
}

/// Largest identity request accepted: it holds one audience.
pub(crate) const MAX_IDENTITY_BODY_BYTES: usize = 4 * 1024;

#[derive(Debug, Deserialize)]
struct IdentityBody {
    /// Whom the token is for, such as the address of the service the job signs in to.
    audience: String,
}

/// `POST /-/ci/attempts/<attempt_id>/identity`: a job asks for a signed token that says which job
/// it is, authenticated by the attempt's identity secret. 200 with `{token, expires_at_ms}`; 401
/// when the secret is wrong or the attempt has ended; 403 with the reason when the run gets no
/// identity or the audience is the forge's own; 404 when the forge signs no tokens; 503 when it
/// can't answer now.
pub(crate) async fn job_identity(
    State(state): State<GatewayState>,
    axum::extract::Path(attempt_id): axum::extract::Path<String>,
    headers: axum::http::HeaderMap,
    body: Bytes,
) -> Response {
    let Some(secret) = crate::git_proxy::presented_secret(&headers) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let Some(signer) = &state.ci_job_signer else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(request) = serde_json::from_slice::<IdentityBody>(&body) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let ledger = match attempt_ledger(&state, &attempt_id).await {
        Ok(Some(ledger)) => ledger,
        Ok(None) => return StatusCode::UNAUTHORIZED.into_response(),
        Err(error) => return runner_unavailable(&attempt_id, &error),
    };
    let reply = ledger
        .send(IdentifyAttempt {
            attempt_id: attempt_id.clone(),
            secret,
        })
        .await;
    let refused = |reason: String| {
        tracing::info!(%attempt_id, audience = %request.audience, %reason, "refused a CI job an identity");
        (StatusCode::FORBIDDEN, Json(json!({ "error": reason }))).into_response()
    };
    let job = match reply {
        Ok(IdentifyAttemptReply::Job(job)) => job,
        Ok(IdentifyAttemptReply::Unauthorized) => return StatusCode::UNAUTHORIZED.into_response(),
        Ok(IdentifyAttemptReply::Refused(reason)) => return refused(reason),
        Err(error) => return runner_unavailable(&attempt_id, &error),
    };
    if !signer.allows(&request.audience) {
        return refused(format!("no job gets a token for {:?}", request.audience));
    }
    match signer.sign(&job, &request.audience) {
        Ok(signed) => {
            tracing::info!(
                %attempt_id,
                audience = %request.audience,
                ref_name = %job.ref_name,
                project = %job.project,
                pipeline = %job.pipeline,
                "signed a CI job's identity"
            );
            (
                [(axum::http::header::CACHE_CONTROL, "no-store")],
                Json(json!({
                    "token": signed.token,
                    "expires_at_ms": signed.expires_at_ms,
                })),
            )
                .into_response()
        }
        Err(error) => runner_unavailable(&attempt_id, &error),
    }
}

/// The ledger of the repository whose attempt `attempt_id` holds a CI slot, or `None` when no
/// live attempt has that id.
async fn attempt_ledger(
    state: &GatewayState,
    attempt_id: &str,
) -> anyhow::Result<Option<tartan_forge::TypedActorHandle<tartan_forge::CiLedger>>> {
    let slots = ci_control_handle(&state.client)?
        .send(tartan_forge::ListCiSlots {})
        .await?;
    let Some(slot) = slots.into_iter().find(|slot| slot.attempt_id == attempt_id) else {
        return Ok(None);
    };
    Ok(Some(ci_ledger_handle(
        &state.client,
        &slot.repo_id,
        slot.pool,
    )?))
}

fn runner_unavailable(attempt_id: &str, error: &anyhow::Error) -> Response {
    tracing::warn!(%attempt_id, %error, "could not record what a CI runner sent");
    StatusCode::SERVICE_UNAVAILABLE.into_response()
}

/// Global (non-tree) CI routes, nested under `/-/api`.
pub(crate) fn global_routes() -> Router<GatewayState> {
    Router::new().route("/ci/admissions", get(get_admissions).put(set_admissions))
}

#[derive(Debug, Deserialize)]
struct DispatchBody {
    project: String,
    #[serde(default)]
    project_root: Option<String>,
    pipeline: String,
    ref_name: String,
    head_sha: String,
    #[serde(default)]
    base_sha: Option<String>,
    #[serde(default)]
    no_base_reason: Option<String>,
    #[serde(default)]
    idempotency_key: Option<String>,
    #[serde(default)]
    deadline_secs: Option<u64>,
    #[serde(default)]
    policy_revision: Option<String>,
    #[serde(default)]
    trust_tier: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct CancelBody {
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Debug, Deserialize)]
struct AdmissionsBody {
    admissions_enabled: bool,
    #[serde(default)]
    drain_cancel_inflight: bool,
    #[serde(default)]
    max_concurrent: Option<u32>,
}

#[derive(Debug, Default)]
struct CiListFilter {
    ref_name: Option<String>,
    project_name: Option<String>,
    pipeline_name: Option<String>,
    head_sha: Option<String>,
    limit: Option<u32>,
}

fn parse_filter(raw_query: Option<&str>) -> CiListFilter {
    let mut filter = CiListFilter::default();
    let Some(query) = raw_query else {
        return filter;
    };
    for (key, value) in reqwest::Url::parse(&format!("http://localhost/?{query}"))
        .ok()
        .into_iter()
        .flat_map(|url| url.query_pairs().into_owned().collect::<Vec<_>>())
    {
        if value.is_empty() {
            continue;
        }
        match key.as_str() {
            "ref" | "ref_name" => filter.ref_name = Some(value),
            "project" | "project_name" => filter.project_name = Some(value),
            "pipeline" | "pipeline_name" => filter.pipeline_name = Some(value),
            "head_sha" | "sha" => filter.head_sha = Some(value),
            "limit" | "n" => {
                if let Ok(n) = value.parse::<u32>() {
                    filter.limit = Some(n.clamp(1, MAX_CI_LIST_LIMIT));
                }
            }
            _ => {}
        }
    }
    filter
}

/// `POST /-/api/tree/<repo>/-/ci/dispatch`
pub(crate) async fn dispatch(
    state: &GatewayState,
    principal: &Principal,
    repo: &NodeInfo,
    body: &Bytes,
) -> Result<Response, ApiError> {
    let parsed: DispatchBody = serde_json::from_slice(body)
        .map_err(|error| ApiError::BadRequest(format!("body: {error}")))?;
    let reply = ci_ledger_handle(&state.client, &repo.id, repo.pool.clone())?
        .send(ManualDispatchCi {
            project: parsed.project,
            project_root: parsed.project_root,
            pipeline: parsed.pipeline,
            ref_name: parsed.ref_name,
            head_sha: parsed.head_sha,
            base_sha: parsed.base_sha,
            no_base_reason: parsed.no_base_reason,
            idempotency_key: parsed.idempotency_key,
            deadline_secs: parsed.deadline_secs,
            policy_revision: parsed.policy_revision,
            // A dispatch may name any commit, also one that somebody untrusted pushed.
            trust_tier: if principal.permissions.allow(BUILDS_TRUSTED) {
                parsed.trust_tier
            } else {
                Some(UNTRUSTED_TIER.to_owned())
            },
            requested_by: principal.account.clone(),
            schedule_reconcile: true,
        })
        .await?;
    match reply {
        DispatchCiReply::Created(detail) => {
            Ok((StatusCode::CREATED, Json(detail.redacted())).into_response())
        }
        DispatchCiReply::Existing(detail) => {
            Ok((StatusCode::OK, Json(detail.redacted())).into_response())
        }
        DispatchCiReply::Invalid(message) => Err(ApiError::BadRequest(message)),
        DispatchCiReply::Forbidden(message) => Err(ApiError::Forbidden(message)),
    }
}

/// `POST /-/api/tree/<repo>/-/ci/runs/<run_id>/rerun`
pub(crate) async fn rerun(
    state: &GatewayState,
    principal: &Principal,
    repo: &NodeInfo,
    run_id: &str,
) -> Result<Json<CiRunDetail>, ApiError> {
    let reply = ci_ledger_handle(&state.client, &repo.id, repo.pool.clone())?
        .send(RerunCiRun {
            run_id: run_id.to_owned(),
            requested_by: principal.account.clone(),
        })
        .await?;
    match reply {
        CiRunMutationReply::Updated(detail) => Ok(Json((*detail).redacted())),
        CiRunMutationReply::NotFound => Err(ApiError::NotFound(format!("ci run {run_id}"))),
    }
}

/// `POST /-/api/tree/<repo>/-/ci/runs/<run_id>/cancel`
pub(crate) async fn cancel(
    state: &GatewayState,
    principal: &Principal,
    repo: &NodeInfo,
    run_id: &str,
    body: &Bytes,
) -> Result<Json<CiRunDetail>, ApiError> {
    let parsed: CancelBody = if body.is_empty() {
        CancelBody::default()
    } else {
        serde_json::from_slice(body)
            .map_err(|error| ApiError::BadRequest(format!("body: {error}")))?
    };
    let reply = ci_ledger_handle(&state.client, &repo.id, repo.pool.clone())?
        .send(CancelCiRun {
            run_id: run_id.to_owned(),
            requested_by: principal.account.clone(),
            reason: parsed.reason,
        })
        .await?;
    match reply {
        CiRunMutationReply::Updated(detail) => Ok(Json((*detail).redacted())),
        CiRunMutationReply::NotFound => Err(ApiError::NotFound(format!("ci run {run_id}"))),
    }
}

/// `GET /-/api/tree/<repo>/-/ci/runs`
pub(crate) async fn list_runs(
    state: &GatewayState,
    repo: &NodeInfo,
    raw_query: Option<&str>,
) -> Result<Json<Vec<CiRunSummary>>, ApiError> {
    let filter = parse_filter(raw_query);
    let runs = ci_ledger_handle(&state.client, &repo.id, repo.pool.clone())?
        .send(ListCiRuns {
            ref_name: filter.ref_name,
            project_name: filter.project_name,
            pipeline_name: filter.pipeline_name,
            head_sha: filter.head_sha,
            limit: filter.limit.map(|n| n.clamp(1, MAX_CI_LIST_LIMIT)),
        })
        .await?;
    Ok(Json(runs))
}

/// `GET /-/api/tree/<repo>/-/ci/runs/<run_id>`
pub(crate) async fn get_run(
    state: &GatewayState,
    repo: &NodeInfo,
    run_id: &str,
) -> Result<Json<CiRunDetail>, ApiError> {
    let run = ci_ledger_handle(&state.client, &repo.id, repo.pool.clone())?
        .send(GetCiRun {
            run_id: run_id.to_owned(),
        })
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("ci run {run_id}")))?;
    Ok(Json(run.redacted()))
}

/// `GET /-/api/tree/<repo>/-/ci/checks`
pub(crate) async fn list_checks(
    state: &GatewayState,
    repo: &NodeInfo,
    raw_query: Option<&str>,
) -> Result<Json<Vec<CiCheckView>>, ApiError> {
    let filter = parse_filter(raw_query);
    let checks = ci_ledger_handle(&state.client, &repo.id, repo.pool.clone())?
        .send(ListCiChecks {
            ref_name: filter.ref_name,
            project_name: filter.project_name,
            pipeline_name: filter.pipeline_name,
            head_sha: filter.head_sha,
            limit: filter.limit.map(|n| n.clamp(1, MAX_CI_LIST_LIMIT)),
        })
        .await?;
    Ok(Json(checks))
}

/// `GET /-/api/ci/admissions` (owner-only).
async fn get_admissions(
    State(state): State<GatewayState>,
    Extension(caller): Extension<RequestPrincipal>,
) -> Result<Json<CiAdmissionsStatus>, ApiError> {
    let principal = caller.0.as_ref().ok_or(ApiError::Unauthorized)?;
    if !principal.owner || !principal.rights.admin {
        return Err(ApiError::Forbidden(
            "only forge owners may inspect CI admissions".to_owned(),
        ));
    }
    let status = ci_control_handle(&state.client)?
        .send(GetCiAdmissions {})
        .await?;
    Ok(Json(status))
}

/// `PUT /-/api/ci/admissions` (owner-only global stop/drain switch).
async fn set_admissions(
    State(state): State<GatewayState>,
    Extension(caller): Extension<RequestPrincipal>,
    Json(body): Json<AdmissionsBody>,
) -> Result<Response, ApiError> {
    let principal = caller.0.as_ref().ok_or(ApiError::Unauthorized)?;
    if !principal.owner || !principal.rights.admin {
        return Err(ApiError::Forbidden(
            "only forge owners may change CI admissions".to_owned(),
        ));
    }
    if let Some(0) = body.max_concurrent {
        return Err(ApiError::BadRequest(
            "max_concurrent must be >= 1".to_owned(),
        ));
    }
    let status = ci_control_handle(&state.client)?
        .send(SetCiAdmissions {
            admissions_enabled: body.admissions_enabled,
            drain_cancel_inflight: body.drain_cancel_inflight,
            max_concurrent: body.max_concurrent,
            actor: principal.account.clone(),
        })
        .await?;
    Ok((StatusCode::OK, Json(json!(status))).into_response())
}

#[cfg(test)]
mod tests {
    use tartan_forge::CiRunDetail;

    #[test]
    fn readers_never_see_an_attempts_lease_token() {
        let attempt = serde_json::json!({
            "attempt_id": "att_1", "run_id": "run_1", "repo_id": "repo", "attempt_number": 1,
            "state": "running", "lease_token": "secret", "lease_expires_at_ms": 1,
            "created_at_ms": 1, "updated_at_ms": 1,
        });
        let detail: CiRunDetail = serde_json::from_value(serde_json::json!({
            "run": {
                "run_id": "run_1", "repo_id": "repo", "dedupe_key": "k", "trigger_kind": "push",
                "ref_name": "refs/heads/main", "host_seq": 1, "head_sha": "a".repeat(40),
                "project_name": "p", "project_root": "", "pipeline_name": "default",
                "policy_revision": "r", "runner_image": "i", "cuenv_pin": "c",
                "trust_tier": "t", "deadline_secs": 900, "state": "running",
                "latest_attempt": 1, "created_at_ms": 1, "updated_at_ms": 1,
            },
            "attempts": [attempt],
        }))
        .expect("detail");
        let shown = serde_json::to_value(detail.redacted()).expect("json");
        assert!(shown["attempts"][0].get("lease_token").is_none());
        assert_eq!(shown["attempts"][0]["state"], "running");
    }
}
