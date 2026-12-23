//! Renaming and moving groups and repositories (spec forge-tree, *Renaming and moving*), for forge
//! owners who are signed in.
//!
//! - `POST /-/api/moves/preview` with `{ "from", "to" }` answers what would change:
//!   `{ changes: [{ kind, from, to }], creates, removes, builds }`, and changes nothing.
//! - `POST /-/api/moves` with the same starts the move and answers it with 202.
//! - `GET /-/api/moves/active` answers `{ move }`, the one that has not ended or `null`.
//! - `GET /-/api/moves/{id}` answers a move, and `DELETE` calls it off while it waits for builds.

use std::time::Duration;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use rivetkit::client::Client;
use serde::Deserialize;
use serde_json::{Value, json};
use tartan_forge::{
    CancelMove, MoveQuery, MoveRefusal, MoveState, NodeMove, NodePath, PreviewMove, StartMove,
    forge_handle,
};

use crate::ApiError;
use crate::access::AuthenticatedPrincipal;
use crate::gateway::GatewayState;

/// How often a gateway looks whether a move it started has ended.
const WATCH_EVERY: Duration = Duration::from_millis(500);

/// The routes, relative to `/-/api`.
pub(crate) fn routes() -> Router<GatewayState> {
    Router::new()
        .route("/moves", post(start))
        .route("/moves/preview", post(preview))
        .route("/moves/active", get(active))
        .route("/moves/{id}", get(read).delete(cancel))
}

#[derive(Debug, Deserialize)]
struct MoveBody {
    from: String,
    to: String,
}

impl MoveBody {
    fn paths(&self) -> Result<(NodePath, NodePath), ApiError> {
        let parse = |text: &str| {
            text.parse()
                .map_err(|error| ApiError::BadRequest(format!("{error}")))
        };
        Ok((parse(&self.from)?, parse(&self.to)?))
    }
}

fn refused(refusal: MoveRefusal, from: &NodePath) -> ApiError {
    match refusal {
        MoveRefusal::NotFound => ApiError::NotFound(format!("{from}")),
        MoveRefusal::Invalid(message) => ApiError::BadRequest(message),
        MoveRefusal::Conflict(message) => ApiError::Conflict(message),
    }
}

async fn preview(
    State(state): State<GatewayState>,
    Json(body): Json<MoveBody>,
) -> Result<Json<Value>, ApiError> {
    let (from, to) = body.paths()?;
    let preview = forge_handle(&state.client)?
        .send(PreviewMove {
            from: from.clone(),
            to,
        })
        .await?
        .map_err(|refusal| refused(refusal, &from))?;
    Ok(Json(json!(preview)))
}

async fn start(
    State(state): State<GatewayState>,
    AuthenticatedPrincipal(principal): AuthenticatedPrincipal,
    Json(body): Json<MoveBody>,
) -> Result<Response, ApiError> {
    let (from, to) = body.paths()?;
    let started = forge_handle(&state.client)?
        .send(StartMove {
            from: from.clone(),
            to,
            by: principal.account,
        })
        .await?
        .map_err(|refusal| refused(refusal, &from))?;
    tokio::spawn(forget_when_moved(state, started.id.clone()));
    Ok((StatusCode::ACCEPTED, Json(json!(started))).into_response())
}

/// Drops the addresses this gateway knows once they have changed. One that started after the move
/// did, or another replica, drops them when they expire.
async fn forget_when_moved(state: GatewayState, id: String) {
    let mut seen = None;
    loop {
        tokio::time::sleep(WATCH_EVERY).await;
        // A forge that restarts answers later.
        let Ok(found) = find(&state.client, &id).await else {
            continue;
        };
        if seen != Some(found.state) || found.state == MoveState::Moving {
            forget(&state, &found).await;
        }
        seen = Some(found.state);
        if found.state.is_final() {
            return;
        }
    }
}

async fn forget(state: &GatewayState, moved: &NodeMove) {
    if matches!(moved.state, MoveState::Moving | MoveState::Done) {
        state.tree.forget(&moved.from);
        state.tree.forget(&moved.to);
        state.tree.changed().await;
    }
}

async fn find(client: &Client, id: &str) -> Result<NodeMove, ApiError> {
    forge_handle(client)?
        .send(MoveQuery {
            id: Some(id.to_owned()),
        })
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("move {id}")))
}

async fn active(State(state): State<GatewayState>) -> Result<Json<Value>, ApiError> {
    let active = forge_handle(&state.client)?
        .send(MoveQuery::default())
        .await?;
    Ok(Json(json!({ "move": active })))
}

async fn read(
    State(state): State<GatewayState>,
    Path(id): Path<String>,
) -> Result<Json<NodeMove>, ApiError> {
    let found = find(&state.client, &id).await?;
    // Whoever reads that it is done opens the new address next.
    forget(&state, &found).await;
    Ok(Json(found))
}

async fn cancel(
    State(state): State<GatewayState>,
    Path(id): Path<String>,
) -> Result<Json<NodeMove>, ApiError> {
    let left = forge_handle(&state.client)?
        .send(CancelMove { id: id.clone() })
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("move {id}")))?;
    if matches!(left.state, MoveState::Moving | MoveState::Done) {
        return Err(ApiError::Conflict(format!(
            "{} is already moving to {}; move it back afterwards",
            left.from, left.to
        )));
    }
    Ok(Json(left))
}

/// Refuses to delete what is moving, or a group that something moves out of or into.
pub(crate) async fn check_not_moving(client: &Client, path: &NodePath) -> Result<(), ApiError> {
    let Some(active) = forge_handle(client)?.send(MoveQuery::default()).await? else {
        return Ok(());
    };
    let related = [&active.from, &active.to].into_iter().any(|moving| {
        moving.segments().starts_with(path.segments())
            || path.segments().starts_with(moving.segments())
    });
    if related {
        return Err(ApiError::Conflict(format!(
            "{} is moving to {}; delete it afterwards",
            active.from, active.to
        )));
    }
    Ok(())
}
