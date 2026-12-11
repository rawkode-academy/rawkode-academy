//! Importing a repository from GitHub (`/-/api/imports`): its code and its issues.
//!
//! An owner names a GitHub repository and where it goes in the tree. The forge then, as a job
//! the web follows:
//!
//! 1. creates the repository (unless only issues are imported into one that exists);
//! 2. clones the source bare and pushes every branch and tag to the Git host, naming the owner
//!    as the pusher. Tartan applies configuration from `main`, so a default branch with another
//!    name is pushed as `main` when the source has no `main`;
//! 3. when issues are imported and the source has no Tartan configuration, commits one on
//!    `main`: a CUE module and a `tartan.cue` installing Issues, with the source's labels as a
//!    `labels` property. Installations come only from configuration, so this keeps the
//!    repository configured as code. A source that is already a CUE module (such as a cuenv
//!    monorepo) keeps its `cue.mod/` and gets only a `tartan.cue` that imports nothing. A source
//!    that already has `tartan.cue` keeps it, and must install Issues itself;
//! 4. waits for the forge to apply the configuration, then imports the issues (pull requests
//!    are left out) with their comments, numbers, states, times and authors through Issues'
//!    `import` tool, as the owner. Numbers already taken are skipped, so importing issues again
//!    (`code: false`) adds only those that are new.
//!
//! Jobs live in the gateway's memory: they are lost on restart, and the repository and what was
//! imported so far stay. A GitHub token, when given, is used for this import only and never
//! stored or logged.

mod config;
mod git;
mod github;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Extension, Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tartan_forge::{
    InstallationQuery, NodeInfo, NodeKind, NodePath, Slug, git_host_forwarding_token, git_host_url,
    repo_handle,
};

use crate::access::{Principal, RequestPrincipal};
use crate::gateway::GatewayState;
use crate::{ApiError, gateway::create_child};

use config::ModuleVersions;
use github::{GitHub, GitHubError, RepoMeta};

/// The Issues extension.
const ISSUES: &str = "issues.tartan.rawkode.academy";
/// The modules the generated configuration depends on.
const ISSUES_MODULE: &str = "tartan.rawkode.academy/issues";
const TYPES_MODULE: &str = "tartan.rawkode.academy/types";
/// The branch Tartan applies configuration from.
const CONFIG_BRANCH: &str = "main";
/// How long an import waits for the forge to install Issues after the push.
const INSTALL_WAIT: Duration = Duration::from_secs(180);
/// Issues sent to Issues' `import` tool at once (its limit is 50).
const BATCH: usize = 25;
/// Jobs kept in memory; the oldest finished ones go first.
const JOBS_KEPT: usize = 100;

/// The gateway's import jobs.
#[derive(Default)]
pub struct Imports {
    jobs: Mutex<HashMap<String, Arc<Mutex<Job>>>>,
}

/// A job's state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum JobState {
    Running,
    Done,
    Failed,
}

/// A step's state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum StepState {
    Pending,
    Running,
    Done,
    Skipped,
    Failed,
}

#[derive(Clone, Debug, Serialize)]
struct Step {
    id: &'static str,
    title: &'static str,
    state: StepState,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
}

/// One import, as `GET /-/api/imports/<id>` shows it.
#[derive(Clone, Debug, Serialize)]
struct Job {
    id: String,
    #[serde(skip)]
    account: String,
    source: &'static str,
    repository: String,
    path: String,
    code: bool,
    issues: bool,
    state: JobState,
    steps: Vec<Step>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    started_at: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    finished_at: Option<u64>,
}

impl Job {
    fn step(&mut self, id: &str) -> Option<&mut Step> {
        self.steps.iter_mut().find(|step| step.id == id)
    }
}

/// `POST /-/api/imports`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ImportBody {
    /// Only `github`.
    #[serde(default = "github_source")]
    source: String,
    /// `owner/name`, or a GitHub URL.
    repository: String,
    /// The group to import into; empty or absent for the top level.
    #[serde(default)]
    into: String,
    /// The new repository's slug; the source's name, lowercased, when absent.
    #[serde(default)]
    slug: Option<String>,
    /// Whether to import the code; without it, issues go into the existing repository at
    /// `into/slug`.
    #[serde(default = "yes")]
    code: bool,
    /// Whether to import the issues.
    #[serde(default = "yes")]
    issues: bool,
    /// A GitHub token, for private repositories and GitHub's higher rate limit.
    #[serde(default)]
    token: Option<String>,
}

fn github_source() -> String {
    "github".to_owned()
}

fn yes() -> bool {
    true
}

pub(crate) fn routes() -> Router<GatewayState> {
    Router::new()
        .route("/imports", get(list).post(start))
        .route("/imports/{id}", get(read))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn principal(caller: &RequestPrincipal) -> Result<&Principal, ApiError> {
    caller.0.as_ref().ok_or(ApiError::Unauthorized)
}

/// `GET /-/api/imports`: the caller's imports, newest first.
async fn list(
    State(state): State<GatewayState>,
    Extension(caller): Extension<RequestPrincipal>,
) -> Result<Json<Value>, ApiError> {
    let account = &principal(&caller)?.account;
    let jobs = state.imports.jobs.lock().unwrap_or_else(|e| e.into_inner());
    let mut mine: Vec<Job> = jobs
        .values()
        .map(|job| job.lock().unwrap_or_else(|e| e.into_inner()).clone())
        .filter(|job| &job.account == account)
        .collect();
    mine.sort_by_key(|job| std::cmp::Reverse(job.started_at));
    Ok(Json(json!({ "imports": mine })))
}

/// `GET /-/api/imports/<id>`: one of the caller's imports.
async fn read(
    State(state): State<GatewayState>,
    Extension(caller): Extension<RequestPrincipal>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let account = &principal(&caller)?.account;
    let job = state
        .imports
        .jobs
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&id)
        .map(|job| job.lock().unwrap_or_else(|e| e.into_inner()).clone())
        .filter(|job| &job.account == account)
        .ok_or_else(|| ApiError::NotFound(format!("import {id}")))?;
    Ok(Json(json!(job)))
}

/// The slug a GitHub repository's name becomes: lowercased, with any run of other characters
/// written `-`.
fn slug_of(name: &str) -> Option<Slug> {
    let mut slug = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    slug.trim_matches('-').parse().ok()
}

/// `POST /-/api/imports`: checks the request and the source, creates the repository, and starts
/// the job (202, with the job). An owner only: the route is administration.
async fn start(
    State(state): State<GatewayState>,
    Extension(caller): Extension<RequestPrincipal>,
    Json(body): Json<ImportBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let principal = principal(&caller)?.clone();
    if body.source != "github" {
        return Err(ApiError::BadRequest(
            "only GitHub (source github) can be imported from".to_owned(),
        ));
    }
    if !body.code && !body.issues {
        return Err(ApiError::BadRequest(
            "choose code, issues or both to import".to_owned(),
        ));
    }
    let repository = github::repository_of(&body.repository).ok_or_else(|| {
        ApiError::BadRequest(format!(
            "{:?} is not a GitHub repository: give owner/name or its URL",
            body.repository
        ))
    })?;
    let slug: Slug = match &body.slug {
        Some(slug) => slug
            .parse()
            .map_err(|error| ApiError::BadRequest(format!("{error}")))?,
        None => repository
            .split_once('/')
            .and_then(|(_, name)| slug_of(name))
            .ok_or_else(|| {
                ApiError::BadRequest(format!(
                    "name the new repository: {repository}'s name is not a slug"
                ))
            })?,
    };
    let parent_path: NodePath = match body.into.trim_matches('/') {
        "" => NodePath::root(),
        into => into
            .parse()
            .map_err(|error| ApiError::BadRequest(format!("{error}")))?,
    };
    let path = parent_path
        .child(&slug)
        .map_err(|error| ApiError::BadRequest(format!("{error}")))?;

    let api =
        std::env::var("TARTAN_GITHUB_API_URL").unwrap_or_else(|_| github::DEFAULT_API.to_owned());
    let github = GitHub::new(&api, body.token.clone());
    let meta = github.repo(&repository).await.map_err(upstream)?;
    if body.issues && !body.code && !meta.has_issues {
        return Err(ApiError::BadRequest(format!(
            "{} has issues switched off on GitHub",
            meta.full_name
        )));
    }

    let repo = if body.code {
        if state.tree.resolve(&state.client, &path).await?.is_some() {
            return Err(ApiError::Conflict(format!(
                "{path} already exists: import into a new name, or import only the issues into it"
            )));
        }
        let parent = if parent_path.segments().is_empty() {
            None
        } else {
            let node = state
                .tree
                .resolve(&state.client, &parent_path)
                .await?
                .ok_or_else(|| ApiError::NotFound(format!("group {parent_path}")))?;
            if node.kind == NodeKind::Repo {
                return Err(ApiError::BadRequest(format!(
                    "{parent_path} is a repository, and a repository holds nothing"
                )));
            }
            Some(node)
        };
        let node = create_child(&state, parent.as_ref(), NodeKind::Repo, slug).await?;
        state.tree.remember(&node);
        node
    } else {
        state.tree.repo(&state.client, &path).await?
    };

    // A source with issues switched off has none to import.
    let issues = body.issues && meta.has_issues;
    let mut steps = Vec::new();
    let step = |id, title, wanted: bool| Step {
        id,
        title,
        state: if wanted {
            StepState::Pending
        } else {
            StepState::Skipped
        },
        detail: None,
    };
    steps.push(Step {
        detail: Some(if body.code {
            format!("Created {path}")
        } else {
            format!("Importing into {path}")
        }),
        ..step("repository", "Repository", true)
    });
    steps.push(step("code", "Branches and tags", body.code));
    // Only a new repository gets configuration; an existing one keeps its own.
    steps.push(step("configuration", "Configuration", issues && body.code));
    steps.push(step("issues", "Issues", issues));
    steps[0].state = StepState::Done;
    if body.issues && !issues {
        steps[3].detail = Some("Issues are switched off on GitHub".to_owned());
    }
    let job = Job {
        id: format!("imp_{}", random_id()),
        account: principal.account.clone(),
        source: "github",
        repository: meta.full_name.clone(),
        path: path.to_string(),
        code: body.code,
        issues,
        state: JobState::Running,
        steps,
        error: None,
        started_at: now_ms(),
        finished_at: None,
    };
    let view = json!(job);
    let shared = Arc::new(Mutex::new(job));
    remember(&state.imports, &shared);
    let run = Run {
        state: state.clone(),
        principal,
        github,
        meta,
        repo,
        job: shared,
        code: body.code,
        issues,
    };
    tokio::spawn(run.run());
    Ok((StatusCode::ACCEPTED, Json(view)))
}

fn remember(imports: &Imports, job: &Arc<Mutex<Job>>) {
    let id = job.lock().unwrap_or_else(|e| e.into_inner()).id.clone();
    let mut jobs = imports.jobs.lock().unwrap_or_else(|e| e.into_inner());
    if jobs.len() >= JOBS_KEPT {
        let oldest = jobs
            .iter()
            .filter_map(|(id, job)| {
                let job = job.lock().unwrap_or_else(|e| e.into_inner());
                (job.state != JobState::Running).then(|| (job.started_at, id.clone()))
            })
            .min();
        if let Some((_, oldest)) = oldest {
            jobs.remove(&oldest);
        }
    }
    jobs.insert(id, job.clone());
}

fn random_id() -> String {
    let mut bytes = [0u8; 10];
    getrandom::fill(&mut bytes).unwrap_or_default();
    hex::encode(bytes)
}

fn upstream(error: GitHubError) -> ApiError {
    match error {
        GitHubError::NotFound(_) | GitHubError::BadToken => ApiError::BadRequest(error.to_string()),
        _ => ApiError::Upstream(error.to_string()),
    }
}

/// One running import.
struct Run {
    state: GatewayState,
    principal: Principal,
    github: GitHub,
    meta: RepoMeta,
    repo: NodeInfo,
    job: Arc<Mutex<Job>>,
    code: bool,
    issues: bool,
}

/// Why a step stopped the import.
type StepResult<T> = Result<T, String>;

impl Run {
    fn update(&self, id: &str, state: StepState, detail: Option<String>) {
        let mut job = self.job.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(step) = job.step(id) {
            step.state = state;
            if detail.is_some() {
                step.detail = detail;
            }
        }
    }

    fn finish(&self, error: Option<String>) {
        let mut job = self.job.lock().unwrap_or_else(|e| e.into_inner());
        job.state = if error.is_some() {
            JobState::Failed
        } else {
            JobState::Done
        };
        for step in &mut job.steps {
            if matches!(step.state, StepState::Pending | StepState::Running) {
                step.state = if error.is_some() {
                    StepState::Skipped
                } else {
                    StepState::Done
                };
            }
        }
        job.error = error;
        job.finished_at = Some(now_ms());
    }

    async fn run(self) {
        let (id, path) = {
            let job = self.job.lock().unwrap_or_else(|e| e.into_inner());
            (job.id.clone(), job.path.clone())
        };
        tracing::info!(%id, %path, repository = %self.meta.full_name, "import started");
        let outcome = self.steps().await;
        if let Err(error) = &outcome {
            tracing::warn!(%id, %path, %error, "import failed");
        } else {
            tracing::info!(%id, %path, "import finished");
        }
        self.finish(outcome.err());
    }

    async fn steps(&self) -> StepResult<()> {
        let labels = if self.issues {
            self.github
                .labels(&self.meta.full_name)
                .await
                .map_err(|e| e.to_string())?
        } else {
            Vec::new()
        };
        if self.code {
            self.code_and_configuration(&labels).await?;
        }
        if self.issues {
            self.wait_for_issues().await?;
            self.import_issues(&labels).await?;
        }
        Ok(())
    }

    /// Clones the source, adds the configuration when it is needed, and pushes.
    async fn code_and_configuration(&self, labels: &[String]) -> StepResult<()> {
        self.update(
            "code",
            StepState::Running,
            Some("Cloning from GitHub".to_owned()),
        );
        let fail = |step: &str, error: anyhow::Error| {
            let message = format!("{error:#}");
            self.update(step, StepState::Failed, Some(message.clone()));
            message
        };
        let clone = git::Clone::bare(
            &self.meta.clone_url,
            self.github.git_header(),
            &std::env::temp_dir(),
        )
        .await
        .map_err(|e| fail("code", e))?;
        let refs = clone.refs().await.map_err(|e| fail("code", e))?;
        let has = |name: &str| refs.iter().any(|r| r == &format!("refs/heads/{name}"));
        let default = self.meta.default_branch.as_str();
        // Tartan reads configuration from `main`: the default branch becomes `main` unless the
        // source already has one.
        let renamed = (!default.is_empty()
            && default != CONFIG_BRANCH
            && has(default)
            && !has(CONFIG_BRANCH))
        .then_some((default, CONFIG_BRANCH));
        // The local branch that will be pushed as `main`.
        let main_source = match renamed {
            Some((from, _)) => from,
            None => CONFIG_BRANCH,
        };
        let mut pushed: Vec<String> = refs.clone();

        if self.issues {
            self.update("configuration", StepState::Running, None);
            let main_exists = has(main_source);
            let rev = format!("refs/heads/{main_source}");
            let has_file = |file: &'static str| {
                let rev = rev.clone();
                let clone = &clone;
                async move {
                    if main_exists {
                        clone.has_file(&rev, file).await
                    } else {
                        Ok(false)
                    }
                }
            };
            if has_file("tartan.cue")
                .await
                .map_err(|e| fail("configuration", e))?
            {
                self.update(
                    "configuration",
                    StepState::Done,
                    Some("Kept the repository's own tartan.cue: it must install Issues".to_owned()),
                );
            } else {
                let versions = self.module_versions().inspect_err(|message| {
                    self.update("configuration", StepState::Failed, Some(message.clone()));
                })?;
                let options = config::label_options(labels);
                let source = format!("github.com/{}", self.meta.full_name);
                // A repository that is already a CUE module (a cuenv monorepo, say) keeps its
                // `cue.mod/` as it is: its `tartan.cue` spells the installation out, importing
                // nothing, so the module needs no new dependencies.
                let module = has_file("cue.mod/module.cue")
                    .await
                    .map_err(|e| fail("configuration", e))?;
                let files: Vec<(&str, String)> = if module {
                    vec![(
                        "tartan.cue",
                        config::standalone_tartan_cue(&source, &versions.issues, &options),
                    )]
                } else {
                    vec![
                        (
                            "cue.mod/module.cue",
                            config::module_cue(&self.repo.path.to_string(), &versions),
                        ),
                        ("tartan.cue", config::tartan_cue(&source, &options)),
                    ]
                };
                let signature = self.signature();
                let message = format!(
                    "Configure Tartan: install Issues for the issues imported from {}",
                    self.meta.html_url
                );
                clone
                    .commit_files(
                        main_source,
                        main_exists.then_some(rev.as_str()),
                        &files,
                        &message,
                        &signature,
                    )
                    .await
                    .map_err(|e| fail("configuration", e))?;
                if !main_exists {
                    pushed.push(rev.clone());
                }
                let labelled = if options.is_empty() {
                    String::new()
                } else {
                    format!(", with {} labels", options.len())
                };
                self.update(
                    "configuration",
                    StepState::Done,
                    Some(format!("Committed tartan.cue installing Issues{labelled}")),
                );
            }
        }

        self.push(&clone, &pushed, renamed).await
    }

    async fn push(
        &self,
        clone: &git::Clone,
        refs: &[String],
        renamed: Option<(&str, &str)>,
    ) -> StepResult<()> {
        let fail = |message: String| {
            self.update("code", StepState::Failed, Some(message.clone()));
            message
        };
        if refs.is_empty() {
            self.update(
                "code",
                StepState::Done,
                Some("The GitHub repository is empty".to_owned()),
            );
            return Ok(());
        }
        self.update(
            "code",
            StepState::Running,
            Some("Pushing to Tartan".to_owned()),
        );
        let (owner, name) = self
            .repo
            .git_location
            .as_deref()
            .and_then(|location| location.split_once('/'))
            .ok_or_else(|| fail("the repository has no Git host location".to_owned()))?;
        let url = git_host_url(owner, name).map_err(|e| fail(format!("{e:#}")))?;
        let mut headers = Vec::new();
        if let Some(token) = git_host_forwarding_token().map_err(|e| fail(format!("{e:#}")))? {
            headers.push(format!("Authorization: Bearer {token}"));
            headers.push(format!("X-Walgit-Principal: {}", self.principal.account));
        }
        clone
            .push(&url, &headers, &git::refspecs(refs, renamed))
            .await
            .map_err(|e| fail(format!("{e:#}")))?;
        let branches = refs.iter().filter(|r| r.starts_with("refs/heads/")).count();
        let tags = refs.len() - branches;
        let mut detail = format!(
            "Pushed {branches} {} and {tags} {}",
            plural(branches, "branch", "branches"),
            plural(tags, "tag", "tags")
        );
        if let Some((from, to)) = renamed {
            detail.push_str(&format!("; {from} is now {to}"));
        }
        self.update("code", StepState::Done, Some(detail));
        Ok(())
    }

    fn signature(&self) -> git::Signature {
        let host = self
            .state
            .access
            .config
            .public_url
            .origin()
            .split("://")
            .nth(1)
            .unwrap_or("tartan.invalid")
            .split(':')
            .next()
            .unwrap_or("tartan.invalid")
            .to_owned();
        git::Signature {
            name: self
                .principal
                .name
                .clone()
                .unwrap_or_else(|| self.principal.account.clone()),
            email: format!("{}@users.noreply.{host}", self.principal.account),
        }
    }

    fn module_versions(&self) -> StepResult<ModuleVersions> {
        let version = |module: &str| {
            config::highest(&self.state.registry.listed_versions(module)).ok_or_else(|| {
                format!("this forge does not serve {module}, so Issues cannot be installed")
            })
        };
        Ok(ModuleVersions {
            types: version(TYPES_MODULE)?,
            issues: version(ISSUES_MODULE)?,
        })
    }

    /// Waits until the repository has Issues installed.
    async fn wait_for_issues(&self) -> StepResult<()> {
        self.update(
            "issues",
            StepState::Running,
            Some("Waiting for Tartan to install Issues".to_owned()),
        );
        // A repository that existed before the import has its configuration already applied.
        let wait = if self.code {
            INSTALL_WAIT
        } else {
            Duration::ZERO
        };
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            let installed =
                match repo_handle(&self.state.client, &self.repo.id, self.repo.pool.clone()) {
                    Ok(handle) => handle
                        .send(InstallationQuery {
                            extension_id: ISSUES.to_owned(),
                        })
                        .await
                        .ok()
                        .flatten()
                        .is_some(),
                    Err(_) => false,
                };
            if installed {
                return Ok(());
            }
            if tokio::time::Instant::now() >= deadline {
                let message = format!(
                    "Issues is not installed on {}: check its configuration status, install Issues in tartan.cue on main, then import the issues again",
                    self.repo.path
                );
                self.update("issues", StepState::Failed, Some(message.clone()));
                return Err(message);
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }

    /// Reads the issues and their comments from GitHub and imports them in batches.
    async fn import_issues(&self, labels: &[String]) -> StepResult<()> {
        let fail = |message: String| {
            self.update("issues", StepState::Failed, Some(message.clone()));
            message
        };
        self.update(
            "issues",
            StepState::Running,
            Some("Reading issues from GitHub".to_owned()),
        );
        let repository = &self.meta.full_name;
        let issues = self
            .github
            .issues(repository)
            .await
            .map_err(|e| fail(e.to_string()))?;
        let options = config::label_options(labels);
        let (mut imported, mut skipped) = (0usize, 0usize);
        let total = issues.len();
        for chunk in issues.chunks(BATCH) {
            let mut batch = Vec::with_capacity(chunk.len());
            for issue in chunk {
                let number = issue["number"].as_u64().unwrap_or_default();
                let comments = if issue["comments"].as_u64().unwrap_or(0) > 0 {
                    self.github
                        .comments(repository, number)
                        .await
                        .map_err(|e| fail(e.to_string()))?
                } else {
                    Vec::new()
                };
                batch.push(issue_args(issue, &comments, &options));
            }
            let reply = crate::extension_routes::call_extension(
                &self.state,
                &self.repo,
                ISSUES,
                "tools",
                "import".to_owned(),
                json!({ "source": "github", "issues": batch }),
                &self.principal,
            )
            .await
            .map_err(|error| fail(format!("Issues refused the import: {error}")))?;
            imported += reply.0["imported"].as_array().map_or(0, Vec::len);
            skipped += reply.0["skipped"].as_array().map_or(0, Vec::len);
            self.update(
                "issues",
                StepState::Running,
                Some(format!("Imported {} of {total}", imported + skipped)),
            );
        }
        let mut detail = format!(
            "Imported {imported} {}",
            plural(imported, "issue", "issues")
        );
        if skipped > 0 {
            detail.push_str(&format!("; {skipped} already there"));
        }
        self.update("issues", StepState::Done, Some(detail));
        Ok(())
    }
}

fn plural(n: usize, one: &'static str, many: &'static str) -> &'static str {
    if n == 1 { one } else { many }
}

fn login(user: &Value) -> String {
    user["login"]
        .as_str()
        .filter(|login| !login.is_empty())
        .unwrap_or("ghost")
        .to_owned()
}

fn time(value: &Value) -> Option<u64> {
    value.as_str().and_then(github::timestamp_ms)
}

/// One GitHub issue and its comments as Issues' `import` tool takes them. The body ends with a
/// link back to the issue on GitHub; labels that are `options` become the `labels` property.
fn issue_args(issue: &Value, comments: &[Value], options: &[String]) -> Value {
    let created = time(&issue["created_at"]).unwrap_or(0);
    let mut body = issue["body"]
        .as_str()
        .unwrap_or_default()
        .trim_end()
        .to_owned();
    if let Some(url) = issue["html_url"].as_str() {
        if !body.is_empty() {
            body.push_str("\n\n");
        }
        body.push_str(&format!("_Imported from [GitHub]({url})._"));
    }
    let labels: Vec<&str> = issue["labels"]
        .as_array()
        .map(|labels| {
            labels
                .iter()
                .filter_map(|label| label["name"].as_str().or_else(|| label.as_str()))
                .filter(|name| options.iter().any(|option| option == name))
                .collect()
        })
        .unwrap_or_default();
    let mut args = json!({
        "number": issue["number"],
        "title": issue["title"].as_str().unwrap_or_default(),
        "body": body,
        "state": if issue["state"] == "closed" { "closed" } else { "open" },
        "author": login(&issue["user"]),
        "createdAt": created,
        "comments": comments
            .iter()
            .map(|comment| json!({
                "author": login(&comment["user"]),
                "body": comment["body"].as_str().unwrap_or_default(),
                "createdAt": time(&comment["created_at"]).unwrap_or(created),
            }))
            .collect::<Vec<_>>(),
    });
    if let Some(updated) = time(&issue["updated_at"]) {
        args["updatedAt"] = json!(updated);
    }
    if let Some(closed) = time(&issue["closed_at"]) {
        args["closedAt"] = json!(closed);
    }
    if !labels.is_empty() {
        args["properties"] = json!({ "labels": labels });
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_become_slugs() {
        assert_eq!(
            slug_of("Tartan.RS").map(|s| s.to_string()).as_deref(),
            Some("tartan-rs")
        );
        assert_eq!(
            slug_of("my__repo-").map(|s| s.to_string()).as_deref(),
            Some("my-repo")
        );
        assert_eq!(slug_of("___"), None);
    }

    #[test]
    fn a_github_issue_becomes_import_arguments() {
        let issue = json!({
            "number": 7,
            "title": "Crash",
            "body": "It crashed.",
            "state": "closed",
            "user": {"login": "octocat"},
            "labels": [{"name": "bug"}, {"name": "wontfix"}],
            "created_at": "2024-01-01T00:00:00Z",
            "updated_at": "2024-01-03T00:00:00Z",
            "closed_at": "2024-01-02T00:00:00Z",
            "html_url": "https://github.com/acme/api/issues/7",
            "comments": 1,
        });
        let comments = vec![json!({
            "user": null,
            "body": "Me too",
            "created_at": "2024-01-01T12:00:00Z",
        })];
        let args = issue_args(&issue, &comments, &["bug".to_owned()]);
        assert_eq!(args["number"], 7);
        assert_eq!(args["state"], "closed");
        assert_eq!(args["author"], "octocat");
        assert_eq!(args["createdAt"], 1_704_067_200_000u64);
        assert_eq!(args["closedAt"], 1_704_153_600_000u64);
        assert_eq!(args["properties"], json!({"labels": ["bug"]}));
        assert_eq!(
            args["body"],
            "It crashed.\n\n_Imported from [GitHub](https://github.com/acme/api/issues/7)._"
        );
        assert_eq!(
            args["comments"][0]["author"], "ghost",
            "a deleted user is GitHub's ghost"
        );
        let bare = issue_args(
            &json!({"number": 1, "title": "t", "user": {"login": "a"}}),
            &[],
            &[],
        );
        assert!(bare.get("properties").is_none());
        assert_eq!(bare["state"], "open");
    }
}
