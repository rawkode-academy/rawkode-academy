//! A repository's projects (spec monorepo-projects): the cuenv projects of its CUE module at
//! the applied `main`, kept by the repository actor, and the configuration of each, applied to
//! the project's own installations.

use anyhow::Result;
use rivetkit::SqliteTransaction;
use rivetkit::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

use tartan_config::inputs::PipelineInput;
use tartan_telemetry::step;

use crate::actors::installations::{InstallationInfo, Packages, Plan, ProjectRef, wanted};
use crate::actors::repo::{Reconciled, Repo, RepoNode};
use crate::event_log::append;
use crate::outbox::SubscriberSource;
use crate::services::services;
use crate::sql::{integer, optional_text, param_text, text};

/// The operation of applying each project's configuration.
const APPLY: &str = "projects.apply";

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

/// A directory-level problem needn't hide other projects. Keep a bounded summary for
/// clients while the detailed diagnostics remain in the repository's activity log.
fn report(problems: &[String]) -> Value {
    let examples: Vec<String> = problems
        .iter()
        .take(5)
        .map(|p| p.chars().take(320).collect())
        .collect();
    json!({"problemCount": problems.len(), "problems": examples})
}

/// Configuration can apply before the repository actor finishes scanning cuenv and
/// reconciling project installations. Report the head checked, independently of the
/// commit that produced the current map, including the zero-project case.
pub(crate) async fn status(ctx: &Ctx<Repo>, applied: Option<&str>) -> Result<Value> {
    let rows = ctx
        .sql()
        .query(
            "SELECT h.sha, h.applied, d.sha, d.checked_sha, d.report,
            (SELECT COUNT(*) FROM projects WHERE present = 1)
         FROM config_head h LEFT JOIN project_discovery d ON h.id = d.id WHERE h.id = 1",
            None,
        )
        .await?;
    let Some(row) = rows.rows.first() else {
        return Ok(Value::Null);
    };
    let commit = text(row, 0)?;
    let map = optional_text(row, 2)?;
    let checked = optional_text(row, 3)?;
    let mut issues = report(&[]);
    let state = if integer(row, 1)? == 0 {
        "pending"
    } else if checked.as_deref() == Some(&commit) {
        if let Some(details) = optional_text(row, 4)? {
            issues = serde_json::from_str(&details)?;
        }
        if issues["problemCount"] == 0 {
            "ready"
        } else {
            "partial"
        }
    } else {
        // Only look at the log for a head without a successful check. Older
        // deployments did not store the checked head on cache hits.
        let last = ctx.sql().query(
            "SELECT data FROM _tartan_events WHERE type = 'projects.refused' ORDER BY seq DESC LIMIT 1",
            None,
        ).await?;
        let refusal = last
            .rows
            .first()
            .map(|r| -> Result<Value> { Ok(serde_json::from_str(&text(r, 0)?)?) })
            .transpose()?;
        if let Some(failure) = refusal.filter(|d| d["sha"] == commit) {
            issues = report(&serde_json::from_value::<Vec<String>>(
                failure["problems"].clone(),
            )?);
            "refused"
        } else if applied != Some(commit.as_str()) {
            "blocked"
        } else {
            "unknown"
        }
    };
    Ok(json!({
        "state": state,
        "commit": commit,
        "mapCommit": map,
        "count": integer(row, 5)?,
        "problemCount": issues["problemCount"],
        "problems": issues["problems"],
    }))
}

/// Cuengine timeouts left the head marked applied even though discovery never finished.
/// Reopen only the current failed head after the evaluator upgrade. A successful discovery
/// stores its SHA, and any new refusal supersedes the old timeout.
pub(crate) async fn resume_timed_out_discovery(ctx: &Ctx<Repo>) -> Result<()> {
    let rows = ctx
        .sql()
        .query(
            "SELECT sha, (SELECT data FROM _tartan_events WHERE type = 'projects.refused'
                      ORDER BY seq DESC LIMIT 1)
         FROM config_head WHERE id = 1 AND applied = 1
         AND NOT EXISTS (SELECT 1 FROM project_discovery WHERE sha = config_head.sha)",
            None,
        )
        .await?;
    if let Some(row) = rows.rows.first()
        && let Some(data) = optional_text(row, 1)?
    {
        let sha = text(row, 0)?;
        if timed_out(&sha, &serde_json::from_str(&data)?) {
            ctx.sql()
                .execute(
                    "UPDATE config_head SET applied = 0 WHERE id = 1 AND sha = ?",
                    Some(vec![param_text(sha)]),
                )
                .await?;
        }
    }
    Ok(())
}

fn timed_out(sha: &str, data: &Value) -> bool {
    data["sha"] == sha
        && data["problems"][0].as_str().is_some_and(|reason| {
            reason.starts_with(
                "FFI operation failed in cue_eval_module: CUE evaluation timed out after ",
            )
        })
}

/// A project of the repository, with its enabled installations.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectInfo {
    /// Its name.
    pub name: String,
    /// Its directory, relative to the repository root, `""` for the root.
    pub root: String,
    /// Human-readable label, independent of the stable name.
    #[serde(
        default,
        rename = "displayName",
        skip_serializing_if = "Option::is_none"
    )]
    pub display_name: Option<String>,
    /// Optional group inherited from the cuenv package.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// The image file the project's `tartan.cue` names, as a path from the repository's root,
    /// read at `sha`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// The cuenv pipelines only the forge runs (providers include `tartan`), found at `sha`.
    #[serde(default, rename = "ciPipelines", skip_serializing_if = "Vec::is_empty")]
    pub ci_pipelines: Vec<String>,
    /// The refs a push must change to run one of those pipelines (globs of full names); one
    /// that is not here runs for every branch and tag.
    #[serde(default, rename = "ciRefs", skip_serializing_if = "BTreeMap::is_empty")]
    pub ci_refs: BTreeMap<String, Vec<String>>,
    /// The environment of each of those pipelines that names one.
    #[serde(
        default,
        rename = "ciEnvironments",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub ci_environments: BTreeMap<String, String>,
    /// The cron expressions (UTC) of each of those pipelines that has any.
    #[serde(
        default,
        rename = "ciSchedules",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub ci_schedules: BTreeMap<String, Vec<String>>,
    /// Those of the pipelines that people may start.
    #[serde(default, rename = "ciManual", skip_serializing_if = "Vec::is_empty")]
    pub ci_manual: Vec<String>,
    /// What people may set when they start one of those, where it declares something.
    #[serde(
        default,
        rename = "ciInputs",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub ci_inputs: BTreeMap<String, Vec<PipelineInput>>,
    /// The commit it was found at.
    pub sha: String,
    /// Open issues reported by enabled installations of this project.
    #[serde(default)]
    pub open_issues: u64,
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
                ..Default::default()
            })
        })
        .collect()
}

/// Raised when discovery starts to read something it did not, so the next push reads it even if
/// it changes no CUE.
const DISCOVERY_VERSION: u32 = 6;

/// Include projects with no enabled extensions. Keep the enabled check in the join so
/// disabling the last installation never removes a project from the switcher.
const PROJECTS: &str =
    "SELECT p.name, p.root, p.sha, i.extension_id, i.installation_id, i.version, i.digest, p.display_name, p.group_name,
        COALESCE(c.count, 0), p.image, p.ci_pipelines, p.ci_refs, i.revision, p.ci_environments,
        p.ci_schedules, p.ci_manual, p.ci_inputs
    FROM projects AS p LEFT JOIN installations AS i ON i.project = p.name AND i.enabled = 1
    LEFT JOIN _tartan_open_issues AS c ON c.child = i.installation_id
    WHERE p.present = 1";

/// Rows are ordered first by project, then by extension as in `installations::list`.
fn project_rows(rows: &[Vec<rivetkit::ColumnValue>]) -> Result<Vec<ProjectInfo>> {
    let mut projects: Vec<ProjectInfo> = Vec::new();
    for row in rows {
        let name = text(row, 0)?;
        let project = match projects.last_mut() {
            Some(project) if project.name == name => project,
            _ => {
                projects.push(ProjectInfo {
                    name,
                    root: text(row, 1)?,
                    sha: text(row, 2)?,
                    display_name: optional_text(row, 7)?,
                    group: optional_text(row, 8)?,
                    image: optional_text(row, 10)?,
                    ci_pipelines: optional_text(row, 11)?
                        .and_then(|list| serde_json::from_str(&list).ok())
                        .unwrap_or_default(),
                    ci_refs: optional_text(row, 12)?
                        .and_then(|refs| serde_json::from_str(&refs).ok())
                        .unwrap_or_default(),
                    ci_environments: optional_text(row, 14)?
                        .and_then(|named| serde_json::from_str(&named).ok())
                        .unwrap_or_default(),
                    ci_schedules: optional_text(row, 15)?
                        .and_then(|crons| serde_json::from_str(&crons).ok())
                        .unwrap_or_default(),
                    ci_manual: optional_text(row, 16)?
                        .and_then(|list| serde_json::from_str(&list).ok())
                        .unwrap_or_default(),
                    ci_inputs: optional_text(row, 17)?
                        .and_then(|declared| serde_json::from_str(&declared).ok())
                        .unwrap_or_default(),
                    open_issues: 0,
                    installations: Vec::new(),
                });
                projects.last_mut().expect("just inserted a project")
            }
        };
        if let Some(extension_id) = optional_text(row, 3)? {
            project.open_issues += u64::try_from(integer(row, 9)?)?;
            project.installations.push(InstallationInfo {
                project: project.name.clone(),
                extension_id,
                installation_id: text(row, 4)?,
                version: text(row, 5)?,
                digest: text(row, 6)?,
                revision: integer(row, 13)?,
            });
        }
    }
    Ok(projects)
}

/// Every present project with its installations, in a single read regardless of project count.
pub(crate) async fn list<A: Actor>(ctx: &Ctx<A>) -> Result<Vec<ProjectInfo>> {
    let result = ctx
        .sql()
        .query(format!("{PROJECTS} ORDER BY p.name, i.extension_id"), None)
        .await?;
    project_rows(&result.rows)
}

/// The present project `name`, with its installations.
pub(crate) async fn get<A: Actor>(ctx: &Ctx<A>, name: &str) -> Result<Option<ProjectInfo>> {
    let result = ctx
        .sql()
        .query(
            format!("{PROJECTS} AND p.name = ? ORDER BY i.extension_id"),
            Some(vec![param_text(name)]),
        )
        .await?;
    Ok(project_rows(&result.rows)?.pop())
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

/// The present projects whose configuration at commit `sha` is applied already.
async fn applied_at(ctx: &Ctx<Repo>, sha: &str) -> Result<BTreeSet<String>> {
    let result = ctx
        .sql()
        .query(
            "SELECT name FROM projects WHERE present = 1 AND applied_sha = ?",
            Some(vec![param_text(sha)]),
        )
        .await?;
    result.rows.iter().map(|row| text(row, 0)).collect()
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
                    ..Default::default()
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
                ..Default::default()
            });
        }
    }
    change
}

/// A project's row, but for what its own configuration says.
fn project_row(project: &tartan_config::Project) -> Value {
    json!({
        "name": project.name,
        "root": project.root,
        "display_name": project.display_name,
        "group": project.group,
        "ci_pipelines": (!project.ci_pipelines.is_empty())
            .then(|| json!(project.ci_pipelines).to_string()),
        "ci_refs": (!project.ci_refs.is_empty()).then(|| json!(project.ci_refs).to_string()),
        "ci_environments": (!project.ci_environments.is_empty())
            .then(|| json!(project.ci_environments).to_string()),
        "ci_schedules": (!project.ci_schedules.is_empty())
            .then(|| json!(project.ci_schedules).to_string()),
        "ci_manual": (!project.ci_manual.is_empty()).then(|| json!(project.ci_manual).to_string()),
        "ci_inputs": (!project.ci_inputs.is_empty()).then(|| json!(project.ci_inputs).to_string()),
    })
}

/// Stores the projects `found` at `sha`, and what the configuration of those that have one says.
async fn store_projects(
    tx: &SqliteTransaction,
    sha: &str,
    found: Vec<Value>,
    configured: Vec<Value>,
) -> Result<()> {
    tx.execute("UPDATE projects SET present = 0", None).await?;
    tx.execute(
        "INSERT INTO projects
           (name, root, sha, present, display_name, group_name, ci_pipelines, ci_refs,
            ci_environments, ci_schedules, ci_manual, ci_inputs)
         SELECT value ->> 'name', value ->> 'root', ?1, 1, value ->> 'display_name',
                value ->> 'group', value ->> 'ci_pipelines', value ->> 'ci_refs',
                value ->> 'ci_environments', value ->> 'ci_schedules', value ->> 'ci_manual',
                value ->> 'ci_inputs'
         FROM json_each(?2) WHERE true
         ON CONFLICT (name) DO UPDATE SET root = excluded.root, sha = excluded.sha, present = 1,
           display_name = excluded.display_name, group_name = excluded.group_name,
           ci_pipelines = excluded.ci_pipelines, ci_refs = excluded.ci_refs,
           ci_environments = excluded.ci_environments, ci_schedules = excluded.ci_schedules,
           ci_manual = excluded.ci_manual, ci_inputs = excluded.ci_inputs",
        Some(vec![
            param_text(sha),
            param_text(Value::Array(found).to_string()),
        ]),
    )
    .await?;
    tx.execute(
        "UPDATE projects SET image = configured.value ->> 'image',
           applied_sha = CASE WHEN configured.value ->> 'applied' THEN ?1 ELSE applied_sha END
         FROM json_each(?2) AS configured WHERE projects.name = configured.value ->> 'name'",
        Some(vec![
            param_text(sha),
            param_text(Value::Array(configured).to_string()),
        ]),
    )
    .await?;
    Ok(())
}

impl Repo {
    /// Finds the repository's projects at `sha` and applies each one's configuration to its
    /// installations; `defaults` is the root configuration's `projects` field. Nothing is
    /// evaluated again when the module's CUE is what it was the last time this succeeded.
    ///
    /// `plan` holds the repository's own changes. Once the projects' are added to it, it is taken
    /// and stored with them, in one transaction whatever the number of projects.
    pub(crate) async fn apply_projects(
        &self,
        ctx: &Ctx<Self>,
        node: &RepoNode,
        sha: &str,
        defaults: Option<Value>,
        available: &BTreeSet<String>,
        plan: &mut Option<Plan>,
    ) -> Result<Reconciled> {
        let limits = tartan_config::TREE_LIMITS;
        let reading = services()?.git_host.files(
            &node.git_owner,
            &node.git_name,
            sha,
            tartan_config::tree_wants,
            limits.files,
            limits.dirs,
            limits.bytes,
        );
        let cue = match step(APPLY, "read_cue", reading).await {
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
        let files = match step(
            APPLY,
            "load_tree",
            tartan_config::load_tree(&source, cue, limits),
        )
        .await
        {
            Ok(files) => files,
            Err(error) if error.is_transient() => return Ok(Reconciled::Later(error.to_string())),
            Err(error) => {
                self.record_projects_refused(ctx, sha, vec![error.to_string()])
                    .await?;
                return Ok(Reconciled::Done);
            }
        };
        // What discovery finds in the same files changes with its version.
        let digest = format!("{DISCOVERY_VERSION}:{}", files.digest());
        let last = ctx
            .sql()
            .query(
                "SELECT digest FROM project_discovery WHERE id = 1 AND report IS NOT NULL",
                None,
            )
            .await?;
        if last
            .rows
            .first()
            .map(|row| text(row, 0))
            .transpose()?
            .as_deref()
            == Some(digest.as_str())
        {
            // No CUE input changed. Preserve the map's provenance and any warnings.
            ctx.sql()
                .execute(
                    "UPDATE project_discovery SET checked_sha = ? WHERE id = 1",
                    Some(vec![param_text(sha)]),
                )
                .await?;
            return Ok(Reconciled::Done);
        }
        let discovered = match step(APPLY, "discover", tartan_config::discover(files.clone())).await
        {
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
                ..Default::default()
            })
            .collect();
        let before = present(ctx).await?;
        let change = graph_change(&before, &after);
        let graph = (!change.is_empty() || !discovered.problems.is_empty()).then(|| {
            json!({
                "sha": sha,
                "added": change.added,
                "removed": change.removed,
                "moved": change.moved.iter().map(|(from, to)| json!({
                    "name": from.name, "from": from.root, "to": to,
                })).collect::<Vec<_>>(),
                "problems": discovered.problems,
            })
        });
        let found: Vec<Value> = discovered.projects.iter().map(project_row).collect();

        let mut problems = discovered.problems;
        let skipped = discovered.skipped;
        let mut changed = match plan.take() {
            Some(plan) => plan,
            None => Plan::load(ctx).await?,
        };
        let mut packages = Packages::new(available);
        // A project that could not be read does not keep the others waiting, and an attempt that
        // follows goes on with the projects still to do.
        let done = applied_at(ctx, sha).await?;
        let mut unfinished: Vec<String> = Vec::new();
        let mut configured: Vec<Value> = Vec::new();
        let mut claims = crate::actors::issue_keys::Claims::load(ctx).await?;
        let mut candidates = Vec::new();
        for project in after.iter().filter(|p| !done.contains(&p.name)) {
            let evaluating =
                tartan_config::evaluate_project(files.clone(), &project.root, defaults.clone());
            let config = match step(APPLY, "evaluate", evaluating).await {
                Ok(config) => config,
                Err(error) if error.is_transient() => {
                    unfinished.push(format!("{}: {error}", project.name));
                    continue;
                }
                Err(error) => {
                    problems.push(format!("{}: {error}", project.name));
                    changed.refuse(&project.name, sha, &[error.to_string()]);
                    continue;
                }
            };
            let image = config.image.map(|image| match project.root.as_str() {
                "" => image,
                root => format!("{root}/{image}"),
            });
            let wanted = wanted(config.extensions);
            match packages.resolve(ctx, &wanted).await? {
                Ok(packages) => {
                    if let Some(prefix) = crate::actors::issue_keys::prefix(&wanted) {
                        claims.add(prefix, &project.name);
                    }
                    candidates.push((project, image, wanted, packages));
                }
                Err(refused) => {
                    changed.refuse(&project.name, sha, &refused);
                    problems.push(format!(
                        "{}: the forge refused the project's extension configuration",
                        project.name
                    ));
                    configured.push(json!({"name":project.name,"image":image,"applied":false}));
                }
            }
        }
        // A pending evaluation may have a competing first claim. It cannot displace a
        // recorded owner. Revisit new, unassigned prefixes on the next complete pass.
        for (project, image, wanted, packages) in candidates {
            if let Some(prefix) = crate::actors::issue_keys::prefix(&wanted) {
                match claims.check(prefix, &project.name) {
                    Err(problem) => {
                        problems.push(format!("{}: {problem}", project.name));
                        changed.refuse(&project.name, sha, &[problem]);
                        continue;
                    }
                    Ok(true) if !unfinished.is_empty() => continue,
                    Ok(true) => changed.reserve(prefix, &project.name),
                    Ok(false) => {}
                }
            }
            changed.configure(Some(project), sha, &wanted, &packages)?;
            configured.push(json!({"name":project.name,"image":image,"applied":true}));
        }
        // A project that is gone has its installations disabled, with their data kept.
        let present_names: BTreeSet<&str> = after.iter().map(|p| p.name.as_str()).collect();
        for name in changed.projects() {
            if !present_names.contains(name.as_str()) {
                let root = before
                    .iter()
                    .find(|p| p.name == name)
                    .map_or_else(String::new, |p| p.root.clone());
                let gone = ProjectRef {
                    name,
                    root,
                    ..Default::default()
                };
                changed.configure(Some(&gone), sha, &BTreeMap::new(), &BTreeMap::new())?;
            }
        }

        let summary = report(&problems).to_string();
        // Never cache the input digest when problems occurred, so retries or subsequent pushes
        // re-evaluate instead of short-circuiting on a partial/failed discovery result.
        let digest = if problems.is_empty() {
            digest
        } else {
            String::new()
        };
        // Emit a completion event even if a display name was the only change.
        // Do not fill the activity log of repositories that have no cuenv packages.
        let indexed =
            (!after.is_empty() || !before.is_empty() || !problems.is_empty()).then(|| {
                let mut data = json!({
                    "sha": sha, "count": after.len(), "problemCount": problems.len(),
                });
                if !skipped.is_empty() {
                    data["skippedPipelines"] = json!(skipped);
                }
                data
            });
        let announced = indexed.is_some();
        let (source, checked, changes) = (self.source(), sha.to_owned(), changed.finish(sha));
        let complete = unfinished.is_empty();
        let storing = crate::sql::run_tx(ctx.sql(), "apply_projects", move |tx| async move {
            store_projects(&tx, &checked, found, configured).await?;
            if let Some(data) = graph {
                append(&tx, &source, "projects.changed", data).await?;
            }
            changes.store(&tx).await?;
            if !complete {
                return Ok(());
            }
            tx.execute(
                "INSERT INTO project_discovery (id, digest, sha, checked_sha, report)
                 VALUES (1, ?, ?, ?, ?)
                 ON CONFLICT (id) DO UPDATE SET digest = excluded.digest, sha = excluded.sha,
                    checked_sha = excluded.checked_sha, report = excluded.report",
                Some(vec![
                    param_text(digest),
                    param_text(checked.as_str()),
                    param_text(checked.as_str()),
                    param_text(summary),
                ]),
            )
            .await?;
            if let Some(data) = indexed {
                append(&tx, &source, "projects.indexed", data).await?;
            }
            Ok(())
        });
        step(APPLY, "store", storing).await?;
        self.outbox.flush_later(ctx, SubscriberSource::Forge);
        if complete {
            if announced {
                // CI read the push before the projects were; it starts the pipelines that the
                // commit adds, and reports those that are skipped.
                self.wake_ci_later(ctx);
            }
            Ok(Reconciled::Done)
        } else {
            Ok(Reconciled::Later(format!(
                "could not configure every project: {}",
                unfinished.join("; ")
            )))
        }
    }

    /// Records that the projects at `sha` could not be found; the previous ones stay.
    async fn record_projects_refused(
        &self,
        ctx: &Ctx<Self>,
        sha: &str,
        problems: Vec<String>,
    ) -> Result<()> {
        let (source, data) = (self.source(), json!({ "sha": sha, "problems": problems }));
        crate::sql::run_tx(ctx.sql(), "projects_refused", move |tx| async move {
            append(&tx, &source, "projects.refused", data).await?;
            Ok(())
        })
        .await?;
        self.outbox.flush_later(ctx, SubscriberSource::Forge);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_reopens_a_timeout_for_the_current_head() {
        let timeout = json!({"sha": "abc", "problems": ["FFI operation failed in cue_eval_module: CUE evaluation timed out after 60s for module /tmp/example"]});
        assert!(timed_out("abc", &timeout));
        assert!(!timed_out("def", &timeout));
        assert!(!timed_out(
            "abc",
            &json!({"sha":"abc", "problems":["invalid module"]})
        ));
    }

    #[test]
    fn joined_installations_stay_with_their_project() {
        use rivetkit::ColumnValue::{Null, Text};

        let row = |name: &str, extension: &str| {
            vec![
                Text(name.into()),
                Text(format!("apps/{name}")),
                Text("sha".into()),
                Text(extension.into()),
                Text(format!("id-{extension}")),
                Text("v1".into()),
                Text("digest".into()),
                Text("API".into()),
                Text("Services".into()),
                rivetkit::ColumnValue::Integer(if extension == "issues" { 5 } else { 0 }),
                Text(format!("apps/{name}/logo.svg")),
                Text(r#"["image"]"#.into()),
                Text(r#"{"image":["refs/heads/main"]}"#.into()),
                rivetkit::ColumnValue::Integer(3),
                Text(r#"{"image":"production"}"#.into()),
                Text(r#"{"image":["17 5 * * *"]}"#.into()),
                Text(r#"["image"]"#.into()),
                Text(r#"{"image":[{"name":"tag","type":"string","required":true}]}"#.into()),
            ]
        };
        let mut empty = row("site", "");
        empty[3..].fill(Null);
        let projects = project_rows(&[row("api", "issues"), row("api", "kanban"), empty])
            .expect("valid project rows");
        assert_eq!(projects.len(), 2);
        assert_eq!(projects[0].display_name.as_deref(), Some("API"));
        assert_eq!(projects[0].group.as_deref(), Some("Services"));
        assert!(projects[1].group.is_none());
        assert_eq!(projects[0].image.as_deref(), Some("apps/api/logo.svg"));
        assert_eq!(projects[0].ci_pipelines, vec!["image".to_owned()]);
        assert_eq!(projects[0].ci_refs["image"], vec!["refs/heads/main"]);
        assert!(projects[1].ci_pipelines.is_empty());
        assert!(projects[1].ci_refs.is_empty());
        assert_eq!(projects[0].ci_environments["image"], "production");
        assert!(projects[1].ci_environments.is_empty());
        assert_eq!(projects[0].ci_schedules["image"], ["17 5 * * *"]);
        assert_eq!(projects[0].ci_manual, ["image"]);
        assert!(projects[0].ci_inputs["image"][0].required);
        assert!(projects[1].image.is_none());
        assert_eq!(projects[0].open_issues, 5);
        assert_eq!(projects[1].open_issues, 0);
        assert_eq!(projects[0].installations.len(), 2);
        assert_eq!(projects[0].installations[0].extension_id, "issues");
        assert_eq!(projects[0].installations[1].installation_id, "id-kanban");
        assert_eq!(projects[0].installations[1].project, "api");
        assert_eq!(projects[1].root, "apps/site");
        assert!(projects[1].installations.is_empty());
        assert!(project_rows(&[]).expect("no projects").is_empty());
    }

    fn project(name: &str, root: &str) -> ProjectRef {
        ProjectRef {
            name: name.into(),
            root: root.into(),
            ..Default::default()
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
