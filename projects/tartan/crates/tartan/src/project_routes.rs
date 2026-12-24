//! A repository's cuenv projects (spec monorepo-projects): `-/projects` lists them and
//! `-/projects/<name>` answers one. A project's installations are reached below
//! `-/projects/<name>/extensions`, which `extension_routes` serves with the project's scope.

use axum::Json;
use tartan_forge::{ListProjects, NodeInfo, ProjectInfo, ProjectQuery, RepoImage, repo_handle};

use crate::ApiError;
use crate::gateway::GatewayState;

/// `GET …/-/projects`: the repository's projects, with their enabled installations.
pub(crate) async fn list(
    state: &GatewayState,
    repo: &NodeInfo,
) -> Result<Json<Vec<ProjectInfo>>, ApiError> {
    let projects = repo_handle(&state.client, &repo.id, repo.pool.clone())?
        .send(ListProjects {})
        .await?;
    Ok(Json(
        projects
            .into_iter()
            .map(|project| with_image_url(repo, project))
            .collect(),
    ))
}

/// `project` with its image file's path replaced by where the web reads it.
fn with_image_url(repo: &NodeInfo, mut project: ProjectInfo) -> ProjectInfo {
    // Before images were paths, a project's could be a URL; it waits for the next refresh.
    project.image = project
        .image
        .take()
        .filter(|path| !path.contains("://"))
        .map(|path| {
            let image = RepoImage {
                path,
                sha: project.sha.clone(),
            };
            crate::code_routes::image_url(&repo.path.to_string(), &image)
        });
    project
}

/// `GET …/-/projects/<name>`: one project, or 404.
pub(crate) async fn get(
    state: &GatewayState,
    repo: &NodeInfo,
    name: &str,
) -> Result<Json<ProjectInfo>, ApiError> {
    Ok(Json(with_image_url(
        repo,
        project(state, repo, name).await?,
    )))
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

/// Resolve static file ownership from the applied snapshot. Do not conflate this with a
/// dependency graph or claim to evaluate the cuenv configuration at a historical commit.
pub(crate) async fn impact(
    state: &GatewayState,
    repo: &NodeInfo,
    sha: &str,
    scope: Option<&str>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if !crate::code_routes::is_full_sha(sha) {
        return Err(ApiError::BadRequest("expected a full commit id".to_owned()));
    }
    let (owner, name) = crate::code_routes::location(repo)?;
    let paths = tartan_forge::git_host_changed_paths(&owner, &name, sha)
        .await
        .map_err(
            |e| match e.downcast_ref::<tartan_forge::ObjectNotServed>() {
                Some(_) => ApiError::NotFound(format!("commit {sha}")),
                None => ApiError::Unavailable(e),
            },
        )?;
    let Json(projects) = list(state, repo).await?;
    Ok(Json(ownership(sha, &projects, &paths, scope)))
}

fn ownership(
    sha: &str,
    projects: &[ProjectInfo],
    paths: &[String],
    scope: Option<&str>,
) -> serde_json::Value {
    use serde_json::json;
    use std::collections::{BTreeMap, HashMap};

    // Look up ancestors one segment at a time so web never owns website, and
    // a nested project wins over the directory containing it.
    let roots: HashMap<_, _> = projects.iter().map(|p| (p.root.as_str(), p)).collect();
    let mut owned = BTreeMap::<&str, Vec<&str>>::new();
    let mut other = Vec::new();
    for path in paths {
        let mut dir = path.rsplit_once('/').map_or("", |(parent, _)| parent);
        loop {
            if let Some(project) = roots.get(dir) {
                owned.entry(&project.name).or_default().push(path);
                break;
            }
            if dir.is_empty() {
                other.push(path.as_str());
                break;
            }
            dir = dir.rsplit_once('/').map_or("", |(parent, _)| parent);
        }
    }
    let sample = |files: &[&str]| {
        json!({
            "count": files.len(), "paths": &files[..files.len().min(10)]
        })
    };
    let mut count = 0;
    let touched: Vec<_> = projects
        .iter()
        .filter(|p| scope.is_none_or(|s| s == p.name))
        .filter_map(|p| {
            let files = owned.get(p.name.as_str())?;
            count += files.len();
            Some(json!({
                "name": p.name, "root": p.root, "displayName": p.display_name, "group": p.group,
                "files": sample(files),
            }))
        })
        .collect();
    let mut result = json!({
        "sha": sha, "projectMapCommit": projects.first().map(|p| &p.sha),
        "projects": touched, "changedPaths": count,
    });
    if scope.is_none() {
        result["unassigned"] = sample(&other);
        result["changedPaths"] = json!(paths.len());
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, root: &str) -> ProjectInfo {
        ProjectInfo {
            name: name.into(),
            root: root.into(),
            sha: "current".into(),
            display_name: Some(name.to_uppercase()),
            group: Some("Academy".into()),
            image: None,
            ci_pipelines: vec![],
            ci_refs: Default::default(),
            ci_environments: Default::default(),
            ci_schedules: Default::default(),
            ci_manual: Default::default(),
            ci_inputs: Default::default(),
            open_issues: 0,
            installations: vec![],
        }
    }

    #[test]
    fn longest_directory_boundary_wins_and_project_results_exclude_other_paths() {
        let projects = [entry("site", "web"), entry("child", "web/app")];
        let paths = [
            "web/env.cue",
            "web/app/src/lib.rs",
            "website/config",
            "README",
        ]
        .map(str::to_owned);
        let page = ownership("older", &projects, &paths, None);
        assert_eq!(page["changedPaths"], 4);
        assert_eq!(page["unassigned"]["count"], 2);
        assert_eq!(page["projects"][0]["files"]["count"], 1);
        assert_eq!(page["projects"][1]["files"]["count"], 1);
        assert_eq!(page["projectMapCommit"], "current");
        let one = ownership("older", &projects, &paths, Some("child"));
        assert!(one.get("unassigned").is_none());
        assert_eq!(one["changedPaths"], 1);
        assert_eq!(one["projects"][0]["displayName"], "CHILD");
        assert_eq!(
            one["projects"][0]["files"]["paths"][0],
            "web/app/src/lib.rs"
        );
    }

    #[test]
    fn root_project_and_bounded_examples() {
        let result = ownership(
            "head",
            &[entry("root", "")],
            &vec![String::from("top"); 12],
            None,
        );
        assert_eq!(result["projects"][0]["files"]["count"], 12);
        assert_eq!(
            result["projects"][0]["files"]["paths"]
                .as_array()
                .map(Vec::len),
            Some(10)
        );
    }
}
