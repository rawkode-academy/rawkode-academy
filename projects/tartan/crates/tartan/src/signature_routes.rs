//! Signature results, proof bundles, re-checks and configuration status (design D8, D11, D15).
//! These are repository resources of the tree API (`/-/api/tree/<repo path>/-/…`); the tree
//! dispatcher resolves the repository and calls the functions here.

use axum::Json;
use axum::http::header;
use axum::response::{IntoResponse, Response};
use object_store::ObjectStoreExt;
use serde_json::{Value, json};
use tartan_forge::{
    BranchSignatures, ConfigStatusQuery, NodeInfo, ProofReferenced, RecheckOutcome,
    RecheckSignature, RefSignatures, SignatureQuery, repo_handle,
};

use crate::ApiError;
use crate::access::Principal;
use crate::gateway::GatewayState;

/// Whether `text` is a full hex object id.
fn check_oid(text: &str) -> Result<String, ApiError> {
    let valid = matches!(text.len(), 40 | 64) && text.bytes().all(|b| b.is_ascii_hexdigit());
    if valid {
        Ok(text.to_ascii_lowercase())
    } else {
        Err(ApiError::BadRequest(format!(
            "{text:?} is not a full object id"
        )))
    }
}

/// Adds the proof download URL to a stored result.
fn with_proof_url(repo: &NodeInfo, mut view: Value) -> Value {
    if let Some(sha) = view.get("proof_sha256").and_then(Value::as_str) {
        view["proof_url"] = json!(format!("/-/api/tree/{}/-/proofs/{sha}", repo.path));
    }
    view
}

pub(crate) async fn signature(
    state: &GatewayState,
    repo: &NodeInfo,
    sha: &str,
) -> Result<Json<Value>, ApiError> {
    let oid = check_oid(sha)?;
    let view = repo_handle(&state.client, &repo.id, repo.pool.clone())?
        .send(SignatureQuery { oid: oid.clone() })
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("no signature result for {oid}")))?;
    Ok(Json(with_proof_url(repo, view)))
}

/// `POST …/commits/{sha}/signature/recheck`: an owner (`write`) re-queues an `unverifiable`
/// or unchecked result; anyone else may re-check only a result stored with their own DID, and
/// their call is counted by the per-DID `self` rate limit.
pub(crate) async fn recheck(
    state: &GatewayState,
    principal: &Principal,
    repo: Result<NodeInfo, ApiError>,
    sha: &str,
) -> Result<Json<Value>, ApiError> {
    let owner = principal.owner && principal.rights.write;
    if owner {
        return requeue(state, &repo?, sha, None).await;
    }
    let not_found =
        || ApiError::NotFound(format!("no unverifiable result signed by you for {sha}"));
    // Only a signer can have a result of their own: an account with no linked DID has none.
    let Some(did) = principal.did.clone() else {
        return Err(not_found());
    };
    state
        .access
        .self_calls
        .take(&principal.account)
        .map_err(|retry_after| ApiError::TooManyRequests {
            message: "too many signature re-checks for this account; try again later".to_owned(),
            retry_after,
        })?;
    // Anyone who signs in may call this route, including people who may not read the forge, so
    // every way of not finding their result (an unknown group or repository, a malformed path or
    // object id, or no result of theirs) gets the same answer: it reveals nothing about which
    // groups and repositories exist.
    let Ok(repo) = repo else {
        return Err(not_found());
    };
    match requeue(state, &repo, sha, Some(did)).await {
        Err(ApiError::NotFound(_) | ApiError::BadRequest(_)) => Err(not_found()),
        other => other,
    }
}

async fn requeue(
    state: &GatewayState,
    repo: &NodeInfo,
    sha: &str,
    signer: Option<String>,
) -> Result<Json<Value>, ApiError> {
    let oid = check_oid(sha)?;
    let outcome = repo_handle(&state.client, &repo.id, repo.pool.clone())?
        .send(RecheckSignature {
            oid: oid.clone(),
            signer,
        })
        .await?;
    match outcome {
        RecheckOutcome::Requeued { updates } => Ok(Json(json!({
            "oid": oid, "status": "pending", "updates": updates,
        }))),
        RecheckOutcome::Conflict => Err(ApiError::Conflict(format!(
            "{oid} has no result that can be checked again"
        ))),
        RecheckOutcome::NotFound => Err(ApiError::NotFound(format!(
            "no unverifiable result signed by you for {oid}"
        ))),
    }
}

pub(crate) async fn proof(
    state: &GatewayState,
    repo: &NodeInfo,
    sha256: &str,
) -> Result<Response, ApiError> {
    let valid = sha256.len() == 64 && sha256.bytes().all(|b| b.is_ascii_hexdigit());
    if !valid {
        return Err(ApiError::BadRequest(format!(
            "{sha256:?} is not a SHA-256 digest"
        )));
    }
    let sha256 = sha256.to_ascii_lowercase();
    let referenced = repo_handle(&state.client, &repo.id, repo.pool.clone())?
        .send(ProofReferenced {
            sha256: sha256.clone(),
        })
        .await?;
    let missing = || ApiError::NotFound(format!("proof bundle {sha256} in {}", repo.path));
    if !referenced {
        return Err(missing());
    }
    let path = object_store::path::Path::from(format!("proofs/sha256/{sha256}.json"));
    let bytes = match state.registry.objects().get(&path).await {
        Ok(found) => found
            .bytes()
            .await
            .map_err(|error| ApiError::Unavailable(error.into()))?,
        Err(object_store::Error::NotFound { .. }) => return Err(missing()),
        Err(error) => return Err(ApiError::Unavailable(error.into())),
    };
    Ok(([(header::CONTENT_TYPE, "application/json")], bytes).into_response())
}

/// `GET …/signatures?ref=<ref>` answers one ref (404 when it was never checked); without
/// `ref`, it lists every branch head (design D15, *Answer shapes the web UI reads*).
pub(crate) async fn ref_signatures(
    state: &GatewayState,
    repo: &NodeInfo,
    ref_name: Option<String>,
) -> Result<Json<Value>, ApiError> {
    let handle = repo_handle(&state.client, &repo.id, repo.pool.clone())?;
    let Some(ref_name) = ref_name else {
        let branches = handle.send(BranchSignatures {}).await?;
        return Ok(Json(Value::Array(
            branches
                .into_iter()
                .map(|view| with_proof_url(repo, view))
                .collect(),
        )));
    };
    let ref_name = if ref_name.starts_with("refs/") {
        ref_name
    } else {
        format!("refs/heads/{ref_name}")
    };
    let view = handle
        .send(RefSignatures {
            ref_name: ref_name.clone(),
        })
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("no signature check of {ref_name}")))?;
    Ok(Json(with_proof_url(repo, view)))
}

pub(crate) async fn config_status(
    state: &GatewayState,
    repo: &NodeInfo,
) -> Result<Json<Value>, ApiError> {
    let status = repo_handle(&state.client, &repo.id, repo.pool.clone())?
        .send(ConfigStatusQuery {})
        .await?;
    Ok(Json(status))
}
