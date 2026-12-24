//! Importing from GitHub (`/-/api/imports`): a repository's code, or its issues.
//!
//! An owner names a GitHub repository. The forge then, as a job the web follows, does one of:
//!
//! - **Code** (`code: true`): creates a repository where the owner says, clones the source bare
//!   and pushes every branch and tag to the Git host, naming the owner as the pusher. Tartan
//!   applies configuration from `main`, so a default branch with another name is pushed as
//!   `main` when the source has no `main`. Nothing is added: the repository installs
//!   extensions from its own `tartan.cue`, as any other does.
//! - **Refresh** (`code: true`, `refresh` from a preview): advances only an existing
//!   `main` to the selected GitHub commit, after verifying ancestry and the expected old tip.
//! - **Issues** (`issues: true`): into a repository or project with Issues installed, imports
//!   the issues (pull requests are left out) with their comments, numbers, states, times and
//!   authors through Issues' `import` tool, as the owner. Labels become the `labels` property
//!   where the repository's Issues configuration offers them. Numbers already taken are
//!   skipped, so importing again adds only the issues that are new.
//!
//! Issue import is offered only once a repository runs Issues.
//!
//! Jobs live in the gateway's memory: they are lost on restart, and the repository and what was
//! imported so far stay. A GitHub token, when given, is used for this import only and never
//! stored or logged.

mod config;
pub(crate) mod git;
mod github;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tartan_forge::{
    InstallationQuery, NodeInfo, NodeKind, NodePath, Slug, git_host_forwarding_token,
    git_host_local_objects, git_host_url, repo_handle,
};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

use crate::access::{AuthenticatedPrincipal, Principal};
use crate::gateway::GatewayState;
use crate::{ApiError, gateway::create_child};

use github::{GitHub, GitHubError, RepoMeta};

/// External forge provider abstraction so import orchestration is decoupled from GitHub and
/// testable without network calls.
#[async_trait]
pub(crate) trait ImportProvider: Send + Sync {
    /// Source identifier recorded on jobs and issue payloads (e.g. `"github"`).
    fn kind(&self) -> &'static str;

    /// Fetches repository metadata.
    async fn repo(&self, repository: &str) -> Result<RepoMeta, GitHubError>;

    /// Builds the validated Git remote for cloning or refreshing `meta`.
    fn remote(&self, meta: &RepoMeta) -> Result<git::Remote, GitHubError>;

    /// Lists label names on `repository`.
    async fn labels(&self, repository: &str) -> Result<Vec<String>, GitHubError>;

    /// Fetches specific issue numbers from `repository`.
    async fn selected_issues(
        &self,
        repository: &str,
        numbers: Vec<u32>,
    ) -> Result<Vec<Value>, GitHubError>;

    /// Fetches one page of non-PR issues starting at `cursor` (or the first page when `None`),
    /// returning `(issues, next_cursor)`.
    async fn issues_page(
        &self,
        repository: &str,
        cursor: Option<&str>,
    ) -> Result<(Vec<Value>, Option<String>), GitHubError>;

    /// Fetches comment threads for `issues` in input order.
    async fn comments_for(
        &self,
        repository: &str,
        issues: &[Value],
    ) -> Result<Vec<Vec<Value>>, GitHubError>;
}

/// The Issues extension.
const ISSUES: &str = "issues.tartan.rawkode.academy";
/// The branch Tartan applies configuration from.
const CONFIG_BRANCH: &str = "main";
/// Issues sent to Issues' `import` tool at once (its limit is 50).
const BATCH: usize = 25;
/// Jobs kept in memory; the oldest finished ones go first.
const JOBS_KEPT: usize = 100;
/// Maximum concurrent import jobs running in one gateway process.
const MAX_CONCURRENT_IMPORTS: usize = 4;
/// Maximum pages read from an issue provider listing.
const MAX_ISSUE_PAGES: usize = 2_000;

/// The gateway's import jobs.
pub struct Imports {
    jobs: Mutex<HashMap<String, Arc<Mutex<Job>>>>,
    github_api: String,
    slots: Arc<Semaphore>,
    shutdown: CancellationToken,
}

impl Imports {
    /// Use a GitHub API root supplied by the operator, never by an import request.
    pub fn with_github_api(github_api: String) -> Self {
        Self {
            jobs: Mutex::default(),
            github_api,
            slots: Arc::new(Semaphore::new(MAX_CONCURRENT_IMPORTS)),
            shutdown: CancellationToken::new(),
        }
    }

    /// Associates a graceful-shutdown token so running imports stop cleanly on `SIGTERM`/`SIGINT`.
    #[must_use]
    pub fn with_shutdown(mut self, shutdown: CancellationToken) -> Self {
        self.shutdown = shutdown;
        self
    }

    fn provider(&self, token: Option<String>) -> Arc<dyn ImportProvider> {
        Arc::new(GitHub::new(&self.github_api, token))
    }
}

impl Default for Imports {
    fn default() -> Self {
        Self::with_github_api(
            std::env::var("TARTAN_GITHUB_API_URL")
                .unwrap_or_else(|_| github::DEFAULT_API.to_owned()),
        )
    }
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
    #[serde(skip_serializing_if = "Option::is_none")]
    project: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    issue_numbers: Option<Vec<u32>>,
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
#[derive(Deserialize)]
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
    /// Stable cuenv project to receive the issues. Git is always repository-wide.
    #[serde(default)]
    project: Option<String>,
    /// Whether to import the code; without it, issues go into the existing repository at
    /// `into/slug`.
    #[serde(default = "yes")]
    code: bool,
    /// Whether to import the issues.
    #[serde(default = "yes")]
    issues: bool,
    /// When present, fetch only these issues. Only omission means every issue.
    #[serde(default, deserialize_with = "issue_numbers")]
    issue_numbers: Option<Vec<u32>>,
    /// The exact previously compared tips for an in-place update.
    #[serde(default)]
    refresh: Option<git::Preview>,
    /// A GitHub token, for private repositories and GitHub's higher rate limit.
    #[serde(default)]
    token: Option<String>,
}

// Reject null and empty selections. A malformed selection must never become a full import.
fn issue_numbers<'de, D: serde::Deserializer<'de>>(
    decoder: D,
) -> Result<Option<Vec<u32>>, D::Error> {
    let numbers = Vec::<u32>::deserialize(decoder)?;
    if numbers.is_empty()
        || numbers.len() > BATCH
        || numbers.contains(&0)
        || numbers.iter().collect::<HashSet<_>>().len() != numbers.len()
    {
        return Err(serde::de::Error::custom(format!(
            "choose 1 to {BATCH} distinct, positive GitHub issue numbers"
        )));
    }
    Ok(Some(numbers))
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
        .route("/imports/preview", post(preview))
        .route("/imports/{id}", get(read))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// `GET /-/api/imports`: the caller's imports, newest first.
async fn list(
    State(state): State<GatewayState>,
    AuthenticatedPrincipal(principal): AuthenticatedPrincipal,
) -> Result<Json<Value>, ApiError> {
    let account = &principal.account;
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
    AuthenticatedPrincipal(principal): AuthenticatedPrincipal,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let account = &principal.account;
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

/// Resolve the names for a preview and for a job identically. No repository creation here.
struct Selection {
    slug: Slug,
    parent_path: NodePath,
    path: NodePath,
    provider: Arc<dyn ImportProvider>,
    meta: RepoMeta,
}

async fn select(state: &GatewayState, body: &mut ImportBody) -> Result<Selection, ApiError> {
    if body.source != "github" {
        return Err(ApiError::BadRequest(
            "only GitHub can be imported from".to_owned(),
        ));
    }
    if body.code == body.issues || (body.refresh.is_some() && !body.code) {
        return Err(ApiError::BadRequest(
            "Choose code or issues. A refresh can update code only.".to_owned(),
        ));
    }
    if body.code && body.issue_numbers.is_some() {
        return Err(ApiError::BadRequest(
            "Issue numbers apply to issue imports only.".into(),
        ));
    }
    if body.code && body.project.is_some() {
        return Err(ApiError::BadRequest(
            "Git history belongs to the repository. Only issues can be imported to a project."
                .into(),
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

    let provider = state.imports.provider(body.token.take());
    let meta = provider.repo(&repository).await.map_err(upstream)?;
    if body.code {
        // Check the clone origin before creating any repository on the forge.
        provider.remote(&meta).map_err(upstream)?;
    }
    if body.issues && !meta.has_issues {
        return Err(ApiError::BadRequest(format!(
            "{} has issues switched off on GitHub",
            meta.full_name
        )));
    }

    Ok(Selection {
        slug,
        parent_path,
        path,
        provider,
        meta,
    })
}

fn location(repo: &NodeInfo) -> anyhow::Result<(&str, &str)> {
    repo.git_location
        .as_deref()
        .and_then(|location| location.split_once('/'))
        .ok_or_else(|| anyhow::anyhow!("the repository has no Git host location"))
}

fn destination(repo: &NodeInfo, principal: &Principal) -> anyhow::Result<git::Remote> {
    let (owner, name) = location(repo)?;
    let url = git_host_url(owner, name)?;
    let mut headers = Vec::new();
    if let Some(token) = git_host_forwarding_token()? {
        headers.push(format!("Authorization: Bearer {token}"));
        headers.push(format!("X-Walgit-Principal: {};import", principal.account));
    }
    let (traceparent, tracestate) = tartan_telemetry::current_trace_headers();
    if let Some(tp) = traceparent {
        headers.push(format!("{}: {tp}", tartan_telemetry::TRACEPARENT_HEADER));
    }
    if let Some(ts) = tracestate {
        headers.push(format!("{}: {ts}", tartan_telemetry::TRACESTATE_HEADER));
    }
    Ok(git::Remote { url, headers })
}

/// `POST /-/api/imports/preview` reads both tips. It neither creates a job nor changes Git.
#[tracing::instrument(name = "import.preview", skip_all, fields(repository = %body.repository))]
async fn preview(
    State(state): State<GatewayState>,
    AuthenticatedPrincipal(principal): AuthenticatedPrincipal,
    Json(mut body): Json<ImportBody>,
) -> Result<Json<git::Preview>, ApiError> {
    if !body.code || body.issues || body.refresh.is_some() {
        return Err(ApiError::BadRequest(
            "Compare main before submitting a code refresh.".into(),
        ));
    }
    let Selection {
        path,
        provider,
        meta,
        ..
    } = select(&state, &mut body).await?;
    let repo = state.tree.repo(&state.client, &path).await?;
    let target = destination(&repo, &principal)?;
    let source = provider.remote(&meta).map_err(upstream)?;
    git::Preview::read(meta.full_name, path.to_string(), repo.id, &source, &target)
        .await
        .map(Json)
        .map_err(|e| ApiError::Upstream(format!("{e:#}")))
}

/// `POST /-/api/imports`: start an owner-authorized job.
#[tracing::instrument(name = "import.start", skip_all, fields(repository = %body.repository))]
async fn start(
    State(state): State<GatewayState>,
    AuthenticatedPrincipal(principal): AuthenticatedPrincipal,
    Json(mut body): Json<ImportBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    if state.imports.shutdown.is_cancelled() {
        return Err(ApiError::Unavailable(anyhow::anyhow!(
            "gateway is shutting down"
        )));
    }
    let principal = principal.as_owner();
    let Selection {
        slug,
        parent_path,
        path,
        provider,
        meta,
    } = select(&state, &mut body).await?;
    let repo = if let Some(preview) = &body.refresh {
        let repo = state.tree.repo(&state.client, &path).await?;
        if !preview.matches(&meta.full_name, &path.to_string(), &repo.id) {
            return Err(ApiError::Conflict(
                "The repositories or tips no longer match. Compare main again.".into(),
            ));
        }
        repo
    } else if body.code {
        if state.tree.resolve(&state.client, &path).await?.is_some() {
            return Err(ApiError::Conflict(format!(
                "{path} already exists. Open that repository to refresh main or import issues."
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
        let repo = state.tree.repo(&state.client, &path).await?;
        let place = if let Some(name) = &body.project {
            crate::project_routes::project(&state, &repo, name).await?;
            format!("{path} project {name}")
        } else {
            path.to_string()
        };
        let installed = repo_handle(&state.client, &repo.id, repo.pool.clone())?
            .send(InstallationQuery {
                project: body.project.clone().unwrap_or_default(),
                extension_id: ISSUES.to_owned(),
            })
            .await?;
        if installed.is_none() {
            return Err(ApiError::BadRequest(format!(
                "Install Issues in {place} before importing issues."
            )));
        }
        repo
    };

    let issues = body.issues;
    // Only the steps this import takes: a code import never shows Issues, nor an issues import
    // the branches and tags.
    let step = |id, title| Step {
        id,
        title,
        state: StepState::Pending,
        detail: None,
    };
    let mut steps = vec![Step {
        state: StepState::Done,
        detail: Some(if body.refresh.is_some() {
            format!("Updating {path}")
        } else if body.code {
            format!("Created {path}")
        } else if let Some(project) = &body.project {
            format!("Importing into {path} project {project}")
        } else {
            format!("Importing into {path}")
        }),
        ..step("repository", "Repository")
    }];
    if body.refresh.is_some() {
        steps.push(step("code", "Fast-forward main"));
    } else if body.code {
        steps.push(step("code", "Branches and tags"));
    }
    if issues {
        steps.push(step("issues", "Issues"));
    }
    let job = Job {
        id: format!("imp_{}", random_id()?),
        account: principal.account.clone(),
        source: provider.kind(),
        repository: meta.full_name.clone(),
        path: path.to_string(),
        project: body.project.clone(),
        issue_numbers: body.issue_numbers.clone(),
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
        provider,
        meta,
        repo,
        job: shared,
        project: body.project.unwrap_or_default(),
        issue_numbers: body.issue_numbers,
        refresh: body.refresh,
        code: body.code,
        issues,
    };
    tartan_telemetry::spawn_instrumented(run.run());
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

fn random_id() -> Result<String, ApiError> {
    let mut bytes = [0u8; 10];
    getrandom::fill(&mut bytes)
        .map_err(|error| ApiError::Unavailable(anyhow::anyhow!("no randomness: {error}")))?;
    Ok(hex::encode(bytes))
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
    provider: Arc<dyn ImportProvider>,
    meta: RepoMeta,
    repo: NodeInfo,
    job: Arc<Mutex<Job>>,
    project: String,
    issue_numbers: Option<Vec<u32>>,
    refresh: Option<git::Preview>,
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
        use tracing::Instrument as _;

        let (id, path) = {
            let job = self.job.lock().unwrap_or_else(|e| e.into_inner());
            (job.id.clone(), job.path.clone())
        };
        let span = tracing::info_span!(
            "import.job",
            job_id = %id,
            %path,
            repository = %self.meta.full_name,
            code = self.code,
            issues = self.issues,
            refresh = self.refresh.is_some(),
        );
        async move {
            tracing::info!(%id, %path, repository = %self.meta.full_name, "import started");
            let shutdown = self.state.imports.shutdown.clone();
            let outcome = tokio::select! {
                () = shutdown.cancelled() => Err("import cancelled during gateway shutdown".to_owned()),
                result = async {
                    let _permit = self
                        .state
                        .imports
                        .slots
                        .acquire()
                        .await
                        .map_err(|_| "import runner unavailable".to_owned())?;
                    self.steps().await
                } => result,
            };
            if let Err(error) = &outcome {
                tracing::warn!(%id, %path, %error, "import failed");
            } else {
                tracing::info!(%id, %path, "import finished");
            }
            self.finish(outcome.err());
        }
        .instrument(span)
        .await
    }

    async fn steps(&self) -> StepResult<()> {
        let labels = if self.issues {
            self.provider
                .labels(&self.meta.full_name)
                .await
                .map_err(|e| e.to_string())?
        } else {
            Vec::new()
        };
        if let Some(preview) = &self.refresh {
            let result = self.refresh(preview).await;
            if let Err(error) = result {
                let message = format!("{error:#}");
                self.update("code", StepState::Failed, Some(message.clone()));
                return Err(message);
            }
        } else if self.code {
            self.code().await?;
        }
        if self.issues {
            self.import_issues(&labels).await?;
        }
        Ok(())
    }

    #[tracing::instrument(name = "import.refresh", skip_all, fields(repository = %self.meta.full_name))]
    async fn refresh(&self, preview: &git::Preview) -> anyhow::Result<()> {
        self.update(
            "code",
            StepState::Running,
            Some("Checking Tartan main".into()),
        );
        let source = self.provider.remote(&self.meta)?;
        let target = destination(&self.repo, &self.principal)?;
        let (owner, name) = location(&self.repo)?;
        let objects = git_host_local_objects(owner, name);
        git::refresh_main(preview, &source, &target, objects.as_deref(), |detail| {
            self.update("code", StepState::Running, Some(detail));
        })
        .await?;
        self.update(
            "code",
            StepState::Done,
            Some(format!(
                "Updated main from {} to {}. Follow configuration in repository activity.",
                &preview.from[..10],
                &preview.to[..10]
            )),
        );
        Ok(())
    }

    /// Clones the source and pushes it.
    #[tracing::instrument(name = "import.code", skip_all, fields(repository = %self.meta.full_name))]
    async fn code(&self) -> StepResult<()> {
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
            &self
                .provider
                .remote(&self.meta)
                .map_err(|e| fail("code", e.into()))?,
            &std::env::temp_dir(),
            |detail| {
                self.update(
                    "code",
                    StepState::Running,
                    Some(format!("Cloning from GitHub · {detail}")),
                )
            },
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
        self.push(&clone, &refs, renamed).await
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
        let target =
            destination(&self.repo, &self.principal).map_err(|e| fail(format!("{e:#}")))?;
        clone
            .push(
                &target.url,
                &target.headers,
                &git::refspecs(refs, renamed),
                |detail| {
                    self.update(
                        "code",
                        StepState::Running,
                        Some(format!("Pushing to Tartan · {detail}")),
                    )
                },
            )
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

    /// A retry can skip GitHub comment reads for occupied numbers. The import tool
    /// still checks for races. Older installations without pagination can import too.
    async fn existing_numbers(&self) -> HashSet<u64> {
        let mut numbers = HashSet::new();
        let mut before = u64::MAX;
        loop {
            let mut args = json!({"state":"all","limit":100});
            if before != u64::MAX {
                args["before"] = json!(before);
            }
            let Ok(reply) = crate::extension_routes::call_extension(
                &self.state,
                &self.repo,
                &self.project,
                ISSUES,
                crate::extension_routes::Operation::tool("list"),
                args,
                &self.principal,
            )
            .await
            else {
                break;
            };
            let Some(page) = reply.0["issues"].as_array() else {
                break;
            };
            numbers.extend(page.iter().filter_map(|issue| issue["number"].as_u64()));
            let Some(next) = reply.0["nextBefore"]
                .as_u64()
                .filter(|n| *n > 0 && *n < before)
            else {
                break;
            };
            before = next;
        }
        numbers
    }

    /// Reads the issues and their comments from GitHub and imports them in batches.
    #[tracing::instrument(name = "import.issues", skip_all, fields(repository = %self.meta.full_name))]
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
        let existing = self.existing_numbers().await;
        let options = config::label_options(labels);
        let (mut imported, mut skipped, mut page) = (0usize, 0usize, 0usize);
        // A selection is at most one batch. Resolve every requested number before
        // writing. A missing issue or a pull request stops the entire selection.
        enum Source {
            Listing {
                started: bool,
                next_cursor: Option<String>,
                remaining: usize,
            },
            Selection(Option<Vec<Value>>),
        }
        let mut source = match &self.issue_numbers {
            Some(numbers) => {
                let missing: Vec<_> = numbers
                    .iter()
                    .copied()
                    .filter(|n| !existing.contains(&u64::from(*n)))
                    .collect();
                skipped = numbers.len() - missing.len();
                let issues = self
                    .provider
                    .selected_issues(repository, missing)
                    .await
                    .map_err(|e| fail(e.to_string()))?;
                Source::Selection(Some(issues))
            }
            None => Source::Listing {
                started: false,
                next_cursor: None,
                remaining: MAX_ISSUE_PAGES,
            },
        };
        loop {
            let next = match &mut source {
                Source::Listing {
                    started,
                    next_cursor,
                    remaining,
                } => {
                    if *started && next_cursor.is_none() {
                        None
                    } else {
                        *remaining = remaining.checked_sub(1).ok_or_else(|| {
                            fail(format!(
                                "{repository} exceeded {MAX_ISSUE_PAGES} issue pages"
                            ))
                        })?;
                        let cursor = next_cursor.take();
                        *started = true;
                        let (issues, next) = self
                            .provider
                            .issues_page(repository, cursor.as_deref())
                            .await
                            .map_err(|e| fail(e.to_string()))?;
                        *next_cursor = next;
                        Some(issues)
                    }
                }
                Source::Selection(selection) => selection.take(),
            };
            let Some(mut issues) = next else {
                break;
            };
            page += 1;
            let read = issues.len();
            issues.retain(|issue| {
                !issue["number"]
                    .as_u64()
                    .is_some_and(|n| existing.contains(&n))
            });
            skipped += read - issues.len();
            let progress = |imported: usize, skipped: usize| {
                self.update(
                    "issues",
                    StepState::Running,
                    Some(format!(
                        "{} · {imported} imported · {skipped} already there",
                        if self.issue_numbers.is_some() {
                            "Selected issues".to_owned()
                        } else {
                            format!("GitHub page {page}")
                        }
                    )),
                );
            };
            progress(imported, skipped);
            for chunk in issues.chunks(BATCH) {
                let comments = self
                    .provider
                    .comments_for(repository, chunk)
                    .await
                    .map_err(|e| fail(e.to_string()))?;
                let batch: Vec<_> = chunk
                    .iter()
                    .zip(comments)
                    .map(|(issue, thread)| issue_args(issue, &thread, &options))
                    .collect();
                let reply = crate::extension_routes::call_extension(
                    &self.state,
                    &self.repo,
                    &self.project,
                    ISSUES,
                    crate::extension_routes::Operation::tool("import"),
                    json!({ "source": self.provider.kind(), "issues": batch }),
                    &self.principal,
                )
                .await
                .map_err(|error| fail(format!("Issues refused the import: {error}")))?;
                imported += reply.0["imported"].as_array().map_or(0, Vec::len);
                skipped += reply.0["skipped"].as_array().map_or(0, Vec::len);
                progress(imported, skipped);
            }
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
    fn invalid_selections_cannot_expand_into_whole_repository_imports() {
        let body = json!({"repository":"acme/mono","issues":true,"code":false});
        let decode = |n: Value| {
            let mut selected = body.clone();
            selected["issue_numbers"] = n;
            serde_json::from_value::<ImportBody>(selected)
        };
        assert!(
            serde_json::from_value::<ImportBody>(body.clone())
                .expect("all")
                .issue_numbers
                .is_none()
        );
        assert_eq!(
            decode(json!([42, 7])).expect("valid").issue_numbers,
            Some(vec![42, 7])
        );
        for bad in [
            Value::Null,
            json!([]),
            json!(["7"]),
            json!([1, 0]),
            json!([1, 1]),
            json!([-1]),
            json!([4_294_967_296_u64]),
            json!((1..=BATCH + 1).collect::<Vec<_>>()),
        ] {
            assert!(decode(bad.clone()).is_err(), "{bad}");
        }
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
