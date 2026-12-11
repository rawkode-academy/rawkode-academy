//! A repository's cuenv projects (spec monorepo-projects): `-/projects` lists them and
//! `-/projects/<name>` answers one. A project's installations are reached below
//! `-/projects/<name>/extensions`, which `extension_routes` serves with the project's scope.

use axum::Json;
use tartan_forge::{ListProjects, NodeInfo, ProjectInfo, ProjectQuery, repo_handle};

use crate::ApiError;
use crate::gateway::GatewayState;

/// `GET …/-/projects`: the repository's projects, with their enabled installations.
pub(crate) async fn list(
    state: &GatewayState,
    repo: &NodeInfo,
) -> Result<Json<Vec<ProjectInfo>>, ApiError> {
    Ok(Json(
        repo_handle(&state.client, &repo.id, repo.pool.clone())?
            .send(ListProjects {})
            .await?,
    ))
}

/// `GET …/-/projects/<name>`: one project, or 404.
pub(crate) async fn get(
    state: &GatewayState,
    repo: &NodeInfo,
    name: &str,
) -> Result<Json<ProjectInfo>, ApiError> {
    Ok(Json(project(state, repo, name).await?))
}

/// The project `name` of `repo`; 404 when the repository has no such project.
pub(crate) async fn project(
    state: &GatewayState,
    repo: &NodeInfo,
    name: &str,
) -> Result<ProjectInfo, ApiError> {
    repo_handle(&state.client, &repo.id, repo.pool.clone())?
        .send(ProjectQuery {
            name: name.to_owned(),
        })
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("project {name} in {}", repo.path)))
}
