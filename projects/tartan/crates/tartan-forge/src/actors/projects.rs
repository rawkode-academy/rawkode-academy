//! A repository's projects (spec monorepo-projects): the cuenv projects of its CUE module at
//! the applied `main`, kept by the repository actor, and the configuration of each, applied to
//! the project's own installations.

use std::collections::{BTreeMap, BTreeSet};
use anyhow::Result;
use rivetkit::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::actors::installations::{self, InstallTarget, InstallationInfo, ProjectRef, Wanted};
use crate::actors::repo::{Reconciled, Repo, RepoNode};
use crate::event_log::append;
use crate::outbox::SubscriberSource;
use crate::services::services;
use crate::sql::{param_text, text};

/// The projects table. A project that is gone keeps its row (`present` 0), so its
/// installations are found again if it comes back under the same name. `discovery` records the
/// digest of the CUE the projects and their configuration were last applied from.
pub(crate) const PROJECTS_SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS projects (
        name TEXT PRIMARY KEY,
        root TEXT NOT NULL,
        sha TEXT NOT NULL,
        present INTEGER NOT NULL DEFAULT 1
    );
    CREATE TABLE IF NOT EXISTS project_discovery (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        digest TEXT NOT NULL,
        sha TEXT NOT NULL
    );
";

/// A project of the repository, with its enabled installations.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectInfo {
    /// Its name.
    pub name: String,
    /// Its directory, relative to the repository root, `""` for the root.
    pub root: String,
    /// The commit it was found at.
    pub sha: String,
    /// Its enabled installations.
    pub installations: Vec<InstallationInfo>,
}

/// The repository's projects, sorted by name.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ListProjects {}

impl Action for ListProjects {
    type Output = Vec<ProjectInfo>;

    const NAME: &'static str = "listProjects";
}

/// One project of the repository, by name.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProjectQuery {
    /// The project's name.
    pub name: String,
}

impl Action for ProjectQuery {
    type Output = Option<ProjectInfo>;

    const NAME: &'static str = "project";
}

/// The present projects, without their installations.
pub(crate) async fn present<A: Actor>(ctx: &Ctx<A>) -> Result<Vec<ProjectRef>> {
    let result = ctx
        .sql()
        .query(
            "SELECT name, root FROM projects WHERE present = 1 ORDER BY name",
            None,
        )
        .await?;
    result
        .rows
        .iter()
        .map(|row| {
            Ok(ProjectRef {
                name: text(row, 0)?,
                root: text(row, 1)?,
            })
        })
        .collect()
}

/// Every present project with its installations.
pub(crate) async fn list<A: Actor>(ctx: &Ctx<A>) -> Result<Vec<ProjectInfo>> {
    let result = ctx
        .sql()
        .query(
            "SELECT name, root, sha FROM projects WHERE present = 1 ORDER BY name",
            None,
        )
        .await?;
    let mut projects = Vec::new();
    for row in &result.rows {
        let name = text(row, 0)?;
        projects.push(ProjectInfo {
            installations: installations::list(ctx, &name).await?,
            name,
            root: text(row, 1)?,
            sha: text(row, 2)?,
        });
    }
    Ok(projects)
}

/// The present project `name`, with its installations.
pub(crate) async fn get<A: Actor>(ctx: &Ctx<A>, name: &str) -> Result<Option<ProjectInfo>> {
    let result = ctx
        .sql()
        .query(
            "SELECT name, root, sha FROM projects WHERE present = 1 AND name = ?",
            Some(vec![param_text(name)]),
        )
        .await?;
    let Some(row) = result.rows.first() else {
        return Ok(None);
    };
    Ok(Some(ProjectInfo {
        installations: installations::list(ctx, name).await?,
        name: text(row, 0)?,
        root: text(row, 1)?,
        sha: text(row, 2)?,
    }))
}

/// How the project graph changed: projects added, removed, and moved (old root, new root).
#[derive(Debug, Default, PartialEq, Eq)]
struct GraphChange {
    added: Vec<ProjectRef>,
    removed: Vec<ProjectRef>,
    moved: Vec<(ProjectRef, String)>,
}

impl GraphChange {
    fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty() && self.moved.is_empty()
    }
}

/// What changes when the present projects `before` become `after`.
fn graph_change(before: &[ProjectRef], after: &[ProjectRef]) -> GraphChange {
    let before: BTreeMap<&str, &str> = before
        .iter()
        .map(|p| (p.name.as_str(), p.root.as_str()))
        .collect();
    let after_names: BTreeSet<&str> = after.iter().map(|p| p.name.as_str()).collect();
    let mut change = GraphChange::default();
    for project in after {
        match before.get(project.name.as_str()) {
            None => change.added.push(project.clone()),
            Some(root) if *root != project.root => change.moved.push((
                ProjectRef {
                    name: project.name.clone(),
                    root: (*root).to_owned(),
                },
                project.root.clone(),
            )),
            Some(_) => {}
        }
    }
    for (name, root) in before {
        if !after_names.contains(name) {
            change.removed.push(ProjectRef {
                name: name.to_owned(),
                root: root.to_owned(),
            });
        }
    }
    change
}

impl Repo {
    /// Finds the repository's projects at `sha` and applies each one's configuration to its
    /// installations; `defaults` is the root configuration's `projects` field. Nothing is
    /// evaluated again when the module's CUE is what it was the last time this succeeded.
    pub(crate) async fn apply_projects(
        &self,
        ctx: &Ctx<Self>,
        node: &RepoNode,
        sha: &str,
        defaults: Option<Value>,
        available: &BTreeSet<String>,
    ) -> Result<Reconciled> {
        let limits = tartan_config::TREE_LIMITS;
        let cue = match services()?
            .git_host
            .files(
                &node.git_owner,
                &node.git_name,
                sha,
                tartan_config::tree_wants,
                limits.files,
                limits.dirs,
                limits.bytes,
            )
            .await
        {
            Ok(cue) => cue,
            Err(error) => {
                return Ok(Reconciled::Later(format!(
                    "could not read the module's CUE: {error:#}"
                )));
            }
        };
        let source = crate::actors::repo::HostSource {
            owner: node.git_owner.clone(),
            name: node.git_name.clone(),
            rev: sha.to_owned(),
        };
        let files = match tartan_config::load_tree(&source, cue, limits).await {
            Ok(files) => files,
            Err(error) if error.is_transient() => return Ok(Reconciled::Later(error.to_string())),
            Err(error) => {
                self.record_projects_refused(ctx, sha, vec![error.to_string()])
                    .await?;
                return Ok(Reconciled::Done);
            }
        };
        let digest = files.digest();
        let last = ctx
            .sql()
            .query("SELECT digest FROM project_discovery WHERE id = 1", None)
            .await?;
        if last
            .rows
            .first()
            .map(|row| text(row, 0))
            .transpose()?
            .as_deref()
            == Some(digest.as_str())
        {
            return Ok(Reconciled::Done);
        }
        let discovered = match tartan_config::discover(files.clone()).await {
            Ok(discovered) => discovered,
            Err(error) if error.is_transient() => return Ok(Reconciled::Later(error.to_string())),
            Err(error) => {
                self.record_projects_refused(ctx, sha, vec![error.to_string()])
                    .await?;
                return Ok(Reconciled::Done);
            }
        };
        let after: Vec<ProjectRef> = discovered
            .projects
            .iter()
            .map(|p| ProjectRef {
                name: p.name.clone(),
                root: p.root.clone(),
            })
            .collect();
        let before = present(ctx).await?;
        let change = graph_change(&before, &after);
        self.record_graph(ctx, sha, &after, &change, &discovered.problems)
            .await?;

        let target = |project: Option<ProjectRef>| InstallTarget {
            parent_id: node.parent_id.clone(),
            repo_id: self.id.clone(),
            path: node.path.to_string(),
            project,
        };
        for project in &after {
            let config = match tartan_config::evaluate_project(
                files.clone(),
                &project.root,
                defaults.clone(),
            )
            .await
            {
                Ok(config) => config,
                Err(error) if error.is_transient() => {
                    return Ok(Reconciled::Later(error.to_string()));
                }
                Err(error) => {
                    installations::refuse(
                        ctx,
                        &self.outbox,
                        &self.source(),
                        sha,
                        &project.name,
                        vec![error.to_string()],
                    )
                    .await?;
                    continue;
                }
            };
            let wanted = config
                .extensions
                .into_iter()
                .map(|(id, entry)| {
                    let wanted = Wanted {
                        version: entry.version,
                        config: entry.settings,
                    };
                    (id, wanted)
                })
                .collect();
            installations::reconcile(
                ctx,
                &self.outbox,
                &self.source(),
                &target(Some(project.clone())),
                sha,
                wanted,
                available,
                None,
            )
            .await?;
        }
        // A project that is gone has its installations disabled, with their data kept.
        let present_names: BTreeSet<&str> = after.iter().map(|p| p.name.as_str()).collect();
        for scope in installations::scopes(ctx).await? {
            if present_names.contains(scope.as_str())
                || installations::list(ctx, &scope).await?.is_empty()
            {
                continue;
            }
            let root = before
                .iter()
                .find(|p| p.name == scope)
                .map_or_else(String::new, |p| p.root.clone());
            installations::reconcile(
                ctx,
                &self.outbox,
                &self.source(),
                &target(Some(ProjectRef { name: scope, root })),
                sha,
                BTreeMap::new(),
                available,
                None,
            )
            .await?;
        }
        ctx.sql()
            .execute(
                "INSERT INTO project_discovery (id, digest, sha) VALUES (1, ?, ?)
                 ON CONFLICT (id) DO UPDATE SET digest = excluded.digest, sha = excluded.sha",
                Some(vec![param_text(digest.as_str()), param_text(sha)]),
            )
            .await?;
        Ok(Reconciled::Done)
    }

    /// Stores the projects found at `sha` and records `projects.changed` when the graph
    /// changed, with the problems that kept directories out.
    async fn record_graph(
        &self,
        ctx: &Ctx<Self>,
        sha: &str,
        after: &[ProjectRef],
        change: &GraphChange,
        problems: &[String],
    ) -> Result<()> {
        let (source, sha) = (self.source(), sha.to_owned());
        let after = after.to_vec();
        let event = (!change.is_empty() || !problems.is_empty()).then(|| {
            json!({
                "sha": sha,
                "added": change.added,
                "removed": change.removed,
                "moved": change.moved.iter().map(|(from, to)| json!({
                    "name": from.name, "from": from.root, "to": to,
                })).collect::<Vec<_>>(),
                "problems": problems,
            })
        });
        ctx.sql()
            .transaction(
                move |tx| async move {
                    tx.execute("UPDATE projects SET present = 0", None).await?;
                    for project in &after {
                        tx.execute(
                            "INSERT INTO projects (name, root, sha, present) VALUES (?, ?, ?, 1)
                             ON CONFLICT (name) DO UPDATE SET root = excluded.root,
                               sha = excluded.sha, present = 1",
                            Some(vec![
                                param_text(project.name.as_str()),
                                param_text(project.root.as_str()),
                                param_text(sha.as_str()),
                            ]),
                        )
                        .await?;
                    }
                    if let Some(data) = event {
                        append(&tx, &source, "projects.changed", data).await?;
                    }
                    Ok(())
                },
                SqliteTransactionOptions {
                    name: Some("projects_changed"),
                    timeout: None,
                },
            )
            .await?;
        self.outbox.flush_later(ctx, SubscriberSource::Forge);
        Ok(())
    }

    /// Records that the projects at `sha` could not be found; the previous ones stay.
    async fn record_projects_refused(
        &self,
        ctx: &Ctx<Self>,
        sha: &str,
        problems: Vec<String>,
    ) -> Result<()> {
        let (source, data) = (self.source(), json!({ "sha": sha, "problems": problems }));
        ctx.sql()
            .transaction(
                move |tx| async move {
                    append(&tx, &source, "projects.refused", data).await?;
                    Ok(())
                },
                SqliteTransactionOptions {
                    name: Some("projects_refused"),
                    timeout: None,
                },
            )
            .await?;
        self.outbox.flush_later(ctx, SubscriberSource::Forge);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(name: &str, root: &str) -> ProjectRef {
        ProjectRef {
            name: name.into(),
            root: root.into(),
        }
    }

    #[test]
    fn moves_keep_the_name() {
        let before = vec![project("chat", "apps/chat"), project("old", "apps/old")];
        let after = vec![project("chat", "chat"), project("web", "apps/web")];
        let change = graph_change(&before, &after);
        assert_eq!(change.added, vec![project("web", "apps/web")]);
        assert_eq!(change.removed, vec![project("old", "apps/old")]);
        assert_eq!(
            change.moved,
            vec![(project("chat", "apps/chat"), "chat".to_owned())]
        );
        assert!(graph_change(&after, &after).is_empty());
    }
}
