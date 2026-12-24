//! Per-repository [`CiLedger`] actor (keyed by immutable `repo_id`).
//!
//! Owns `ci_runs`, `ci_attempts`, `ci_checks`, and `ci_ingest_cursor` in per-repo SQLite,
//! enforces persist-before-create, crash recovery via `find_by_attempt`, strict schema v1 report
//! validation, bounded report storage in `Services::objects`, 4-way stale-success fencing on
//! advisory checks, and `Repo` event-log cursor reconciliation.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use anyhow::{Result, anyhow};
use async_trait::async_trait;
use object_store::ObjectStoreExt as _;
use rivetkit::prelude::*;
use rivetkit::{Handler, SqliteTransaction, action};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use tartan_config::{SkippedPipeline, inputs};
use tartan_extensions::contributions::glob_matches;

use crate::actors::ci::control::{AcquireCiSlot, ReleaseCiSlot, RenewCiSlot, SlotAcquireResult};
use crate::actors::ci::trim;
use crate::actors::oci::{ListOciTagged, PromoteOciImage};
use crate::actors::projects::{ListProjects, ProjectInfo, ProjectQuery};
use crate::actors::repo::RepoStatusQuery;
use crate::actors::signing::CONFIG_BRANCH;
use crate::actors::{CallerSpan, trace_actor_rpc};
use crate::actors::{Destroy, add_column, apply_schema, key_id};
use crate::branch_updates::{PROPOSALS, is_approved_proposal};
use crate::ci::backend::{
    BackendError, CreateInstanceRequest, ExitDiagnostics, InstancePhase, RunnerBackend,
};
use crate::ci::report::{AttemptOutcome, ExpectedReportContext, MAX_REPORT_BYTES, classify_exit};
use crate::clients::{ci_control_handle, repo_handle};
use crate::clock::real_time_ms;
use crate::event_log::{
    self, EVENT_LOG_SCHEMA, ReadEvents, ReadRecentEvents, append, read, read_recent,
};
use crate::outbox::{Flush, Outbox, SubscriberSource};
use crate::ref_gates::GatedRepo;
use crate::run_gates::{GatedRun, RunGateReply, RunStart, ask_run_gates};
use crate::services::services;
use crate::sql::{
    integer, now_ms, optional_integer, optional_text, param_integer, param_optional_text,
    param_text, text,
};
use crate::{PullEvents, Pulled};

/// Default concurrency lease TTL (5 minutes), renewed while an attempt is running. It also
/// bounds how long a slot stays taken after a forge dies mid-attempt.
const LEASE_TTL_MS: i64 = 300_000;
/// Renew a running attempt's lease when fewer than 2 minutes remain, so a reconcile loop held
/// up by a slow backend call or a busy actor still renews in time.
const LEASE_RENEW_MARGIN_MS: i64 = 120_000;
/// Reconciliation poll interval when active CI attempts exist (5 seconds).
const RECONCILE_POLL_MS: i64 = 5_000;
/// How often it asks again whether a run may start in its environment, when nothing else runs.
const HELD_POLL_MS: i64 = 30_000;
/// How long after a failed reconcile the next one is due.
const RECONCILE_RETRY_MS: i64 = 30_000;
/// How long queued attempts wait after the runner backend had no machine for one of them.
const NO_MACHINE_RETRY_MS: i64 = 30_000;
/// An attempt fails when there has been no machine at all for this long: then somebody has to look.
const NO_MACHINE_GIVE_UP_MS: i64 = 2 * 60 * 60 * 1000;
/// How often the ledger looks whether it has to delete old build output. The six builds that may
/// run at once can print 96 MiB, less than the 128 MiB left when it starts deleting.
const TRIM_EVERY_MS: i64 = 10 * 60 * 1000;
/// Maximum retry attempts for pending OCI image promotions before stopping automatic retries.
const MAX_PROMOTION_RETRIES: i64 = 20;
/// Where an event's data names the project it concerns.
const EVENT_PROJECT: &[&str] = &["$.run.project_name", "$.project_name"];
/// Default project name when a repository has no discovered cuenv projects.
const DEFAULT_PROJECT_NAME: &str = "default";
/// Default project root when a repository has no discovered cuenv projects.
const DEFAULT_PROJECT_ROOT: &str = ".";
/// Default pipeline name for push-triggered CI runs.
const DEFAULT_PIPELINE_NAME: &str = "default";

/// The pipelines a push runs for a discovered cuenv project: only those whose cuenv
/// `providers` include `tartan`, each once. The rest (`default` included) belong to the
/// providers cuenv assigns them, such as GitHub, and a monorepo push must not fan out to
/// every project on the runner backend. A repository without discovered projects runs
/// `default` (see [`FALLBACK_PIPELINES`]).
#[derive(Default)]
struct Pipelines {
    names: Vec<String>,
    /// The environment of each pipeline that names one.
    environments: BTreeMap<String, String>,
    /// The globs of the refs a pipeline runs for; one that is not here runs for all.
    refs: BTreeMap<String, Vec<String>>,
    /// What each pipeline's inputs are when nobody chose any.
    defaults: BTreeMap<String, BTreeMap<String, String>>,
}

impl Pipelines {
    fn of(project: ProjectInfo) -> Self {
        let mut names = project.ci_pipelines;
        names.sort();
        names.dedup();
        Self {
            names,
            environments: project.ci_environments,
            refs: project.ci_refs,
            defaults: project
                .ci_inputs
                .into_iter()
                .map(|(pipeline, declared)| (pipeline, inputs::defaults(&declared)))
                .collect(),
        }
    }

    fn fallback() -> Self {
        Self {
            names: FALLBACK_PIPELINES.iter().map(|p| (*p).to_owned()).collect(),
            environments: BTreeMap::new(),
            refs: BTreeMap::new(),
            defaults: BTreeMap::new(),
        }
    }

    /// The values that the inputs of `pipeline` have when nobody chose any.
    fn defaults(&self, pipeline: &str) -> BTreeMap<String, String> {
        self.defaults.get(pipeline).cloned().unwrap_or_default()
    }

    /// The pipelines a push to `ref_name` runs.
    fn on<'a>(&'a self, ref_name: &'a str) -> impl Iterator<Item = &'a String> {
        self.names.iter().filter(move |name| {
            self.refs
                .get(*name)
                .is_none_or(|globs| globs.iter().any(|glob| glob_matches(glob, ref_name)))
        })
    }
}

/// A ref that a push moved, and where that push is in the host's log.
struct PushedRef<'a> {
    ref_name: &'a str,
    old_sha: &'a str,
    new_sha: &'a str,
    host_seq: i64,
}

/// The project whose `pipeline` may start for `origin`, or why it may not.
fn startable(
    found: Option<ProjectInfo>,
    pipeline: &str,
    origin: RunOrigin,
) -> std::result::Result<ProjectInfo, &'static str> {
    let project = found
        .filter(|project| project.ci_pipelines.iter().any(|name| name == pipeline))
        .ok_or("is not a pipeline that Tartan runs")?;
    match origin {
        RunOrigin::Schedule if !project.ci_schedules.contains_key(pipeline) => {
            Err("has no schedule")
        }
        RunOrigin::Person if !project.ci_manual.iter().any(|name| name == pipeline) => {
            Err("can't be started by hand: its `when` has no `manual`")
        }
        _ => Ok(project),
    }
}

/// Whether `ref_name` holds work meant for main: another branch, or an approved proposal.
fn is_topic(ref_name: &str) -> bool {
    (ref_name.starts_with("refs/heads/") && ref_name != CONFIG_BRANCH)
        || is_approved_proposal(ref_name)
}

/// Whether a push to `ref_name` starts CI. A commit from another repository does only once
/// somebody approved it, which gives it a ref of its own.
fn runs_ci(ref_name: &str) -> bool {
    ref_name.starts_with("refs/heads/")
        || ref_name.starts_with("refs/tags/")
        || is_approved_proposal(ref_name)
}

/// How far a run for `ref_name` is trusted, which is not at all once somebody whose work CI must
/// not trust has pushed there (`marked`). What reaches the default branch was let in by somebody
/// who may land it.
fn push_trust_tier(ref_name: &str, marked: bool) -> &'static str {
    if ref_name.starts_with(PROPOSALS) || marked && ref_name != CONFIG_BRANCH {
        UNTRUSTED_TIER
    } else {
        DEFAULT_TRUST_TIER
    }
}

/// What a `ref.updated` does to the mark of a ref that CI must not trust. It stays from the
/// first push by somebody without `builds.trusted` until the ref is deleted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RefMark {
    Set,
    Clear,
    Keep,
}

impl RefMark {
    fn of(update: &serde_json::Value) -> Self {
        if update["new"].as_str().is_some_and(is_zero_sha) {
            Self::Clear
        } else if update["trusted"] == false {
            Self::Set
        } else {
            Self::Keep
        }
    }

    fn then(self, next: Self) -> Self {
        if next == Self::Keep { self } else { next }
    }
}

/// Whether somebody whose work CI must not trust pushed to `ref_name` since it was created.
async fn is_marked(tx: &SqliteTransaction, ref_name: &str) -> Result<bool> {
    let found = tx
        .execute(
            "SELECT 1 FROM ci_untrusted_refs WHERE ref_name = ?",
            Some(vec![param_text(ref_name)]),
        )
        .await?;
    Ok(!found.rows.is_empty())
}

/// The runs a push or a deletion leaves behind.
struct Outdated<'a> {
    ref_name: &'a str,
    /// The change's place in the host's log: only runs of earlier pushes are outdated.
    before: i64,
    deleted: bool,
}

/// The pipelines a push runs in a repository without discovered cuenv projects.
const FALLBACK_PIPELINES: &[&str] = &[DEFAULT_PIPELINE_NAME];

/// Default policy revision stored on runs.
const DEFAULT_POLICY_REVISION: &str = "v1";
/// Default trust tier stored on runs.
const DEFAULT_TRUST_TIER: &str = "standard";
/// Trust tier of runs for commits from other repositories, and from people without
/// `builds.trusted`. What they build is not published.
pub const UNTRUSTED_TIER: &str = "untrusted";

/// Per-repository CI ledger actor (keyed by immutable `repo_id`).
#[derive(Debug)]
pub struct CiLedger {
    repo_id: String,
    outbox: Arc<Outbox>,
    driving: tokio::sync::Mutex<()>,
    schedule_lock: tokio::sync::Mutex<()>,
    /// When the ledger last looked whether it has to delete old build output, in milliseconds.
    trimmed_at: AtomicI64,
    /// The runner backend had no machine to give: none is asked for before this.
    no_machine_until: AtomicI64,
}

const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS ci_run_snapshots_backfilled (
        id INTEGER PRIMARY KEY CHECK (id = 1)
    );
    CREATE TABLE IF NOT EXISTS ci_held (
        id INTEGER PRIMARY KEY CHECK (id = 1)
    );
    CREATE TABLE IF NOT EXISTS ci_main_head (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        sha TEXT NOT NULL,
        host_seq INTEGER NOT NULL
    );
    CREATE TABLE IF NOT EXISTS ci_untrusted_refs (
        ref_name TEXT PRIMARY KEY
    );
    CREATE TABLE IF NOT EXISTS ci_ingest_cursor (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        last_repo_event_seq INTEGER NOT NULL DEFAULT 0,
        updated_at_ms INTEGER NOT NULL DEFAULT 0
    );
    CREATE TABLE IF NOT EXISTS ci_reconcile_schedule (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        event_id TEXT NOT NULL,
        at INTEGER NOT NULL
    );
    CREATE TABLE IF NOT EXISTS ci_runs (
        run_id TEXT PRIMARY KEY,
        repo_id TEXT NOT NULL,
        dedupe_key TEXT NOT NULL UNIQUE,
        trigger_kind TEXT NOT NULL CHECK (trigger_kind IN ('push', 'manual')),
        ref_name TEXT NOT NULL,
        host_seq INTEGER NOT NULL DEFAULT 0,
        head_sha TEXT NOT NULL CHECK (length(head_sha) IN (40, 64) AND head_sha = lower(head_sha)),
        base_sha TEXT CHECK (base_sha IS NULL OR (length(base_sha) IN (40, 64) AND base_sha = lower(base_sha))),
        no_base_reason TEXT CHECK (no_base_reason IS NULL OR length(trim(no_base_reason)) > 0),
        project_name TEXT NOT NULL,
        project_root TEXT NOT NULL,
        pipeline_name TEXT NOT NULL,
        policy_revision TEXT NOT NULL,
        runner_image TEXT NOT NULL,
        cuenv_pin TEXT NOT NULL,
        trust_tier TEXT NOT NULL,
        deadline_secs INTEGER NOT NULL CHECK (deadline_secs >= 60 AND deadline_secs <= 3600),
        state TEXT NOT NULL,
        latest_attempt INTEGER NOT NULL DEFAULT 0,
        created_at_ms INTEGER NOT NULL,
        updated_at_ms INTEGER NOT NULL,
        requested_by TEXT,
        CHECK ((base_sha IS NOT NULL) != (no_base_reason IS NOT NULL))
    );
    CREATE INDEX IF NOT EXISTS ci_runs_by_created ON ci_runs (created_at_ms DESC, run_id DESC);
    CREATE INDEX IF NOT EXISTS ci_runs_by_key ON ci_runs (ref_name, project_name, pipeline_name, host_seq DESC);
    CREATE TABLE IF NOT EXISTS ci_attempts (
        attempt_id TEXT PRIMARY KEY,
        run_id TEXT NOT NULL REFERENCES ci_runs(run_id),
        repo_id TEXT NOT NULL,
        attempt_number INTEGER NOT NULL,
        state TEXT NOT NULL,
        lease_token TEXT NOT NULL,
        lease_expires_at_ms INTEGER NOT NULL,
        instance_id TEXT,
        exit_code INTEGER,
        report_object_key TEXT,
        report_sha256 TEXT,
        summary TEXT,
        failure_reason TEXT,
        dispatched_at_ms INTEGER,
        completed_at_ms INTEGER,
        created_at_ms INTEGER NOT NULL,
        updated_at_ms INTEGER NOT NULL,
        UNIQUE(run_id, attempt_number)
    );
    CREATE INDEX IF NOT EXISTS ci_attempts_by_run ON ci_attempts (run_id, attempt_number DESC);
    CREATE INDEX IF NOT EXISTS ci_attempts_by_state ON ci_attempts (state, created_at_ms ASC);
    CREATE TABLE IF NOT EXISTS ci_checks (
        ref_name TEXT NOT NULL,
        project_name TEXT NOT NULL,
        pipeline_name TEXT NOT NULL,
        repo_id TEXT NOT NULL,
        head_sha TEXT NOT NULL,
        head_seq INTEGER NOT NULL,
        active_run_id TEXT NOT NULL REFERENCES ci_runs(run_id),
        active_attempt_id TEXT,
        active_attempt_number INTEGER NOT NULL DEFAULT 0,
        state TEXT NOT NULL,
        advisory INTEGER NOT NULL DEFAULT 1 CHECK (advisory = 1),
        report_object_key TEXT,
        summary TEXT,
        updated_at_ms INTEGER NOT NULL,
        PRIMARY KEY (ref_name, project_name, pipeline_name)
    );
    CREATE TABLE IF NOT EXISTS ci_pending_reaps (
        instance_id TEXT PRIMARY KEY,
        attempt_id TEXT NOT NULL,
        lease_token TEXT NOT NULL,
        created_at_ms INTEGER NOT NULL,
        last_error TEXT
    );
    CREATE TABLE IF NOT EXISTS ci_pending_promotions (
        attempt_id TEXT PRIMARY KEY,
        head_sha TEXT NOT NULL,
        created_at_ms INTEGER NOT NULL,
        attempts INTEGER NOT NULL DEFAULT 0,
        last_error TEXT
    );
";

/// Summary view of one CI run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiRunSummary {
    /// Stable run id.
    pub run_id: String,
    /// Immutable repository actor id.
    pub repo_id: String,
    /// Deduplication key.
    pub dedupe_key: String,
    /// `"push"` or `"manual"`.
    pub trigger_kind: String,
    /// Git ref name (e.g. `"refs/heads/main"`).
    pub ref_name: String,
    /// Host push sequence number (0 for manual dispatches).
    pub host_seq: i64,
    /// Full lowercase head commit SHA.
    pub head_sha: String,
    /// Full lowercase base commit SHA (mutually exclusive with `no_base_reason`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_sha: Option<String>,
    /// Reason no base commit exists (mutually exclusive with `base_sha`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub no_base_reason: Option<String>,
    /// Stable cuenv project name.
    pub project_name: String,
    /// Project root directory within the repository.
    pub project_root: String,
    /// Pipeline name.
    pub pipeline_name: String,
    /// Policy revision active when the run was created.
    pub policy_revision: String,
    /// Digest-pinned runner container image.
    pub runner_image: String,
    /// Pinned cuenv version/digest.
    pub cuenv_pin: String,
    /// Trust tier label.
    pub trust_tier: String,
    /// Hard attempt deadline in seconds.
    pub deadline_secs: u64,
    /// Current run state.
    pub state: String,
    /// Highest attempt number created on this run.
    pub latest_attempt: u32,
    /// Creation time in milliseconds since Unix epoch.
    pub created_at_ms: i64,
    /// Last update time in milliseconds since Unix epoch.
    pub updated_at_ms: i64,
    /// Principal that requested a manual run, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_by: Option<String>,
    /// What started it, for a run that [`StartCiRun`] made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<RunOrigin>,
    /// The values of the inputs its pipeline declares: a person's choice, or the defaults.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub inputs: BTreeMap<String, String>,
}

/// What started a run of a declared pipeline on the default branch, other than a push.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunOrigin {
    /// The time that the pipeline's `when.scheduled` names.
    Schedule,
    /// A person, which the pipeline's `when.manual` lets them.
    Person,
}

impl RunOrigin {
    fn as_str(self) -> &'static str {
        match self {
            Self::Schedule => "schedule",
            Self::Person => "person",
        }
    }

    fn parse(stored: &str) -> Option<Self> {
        [Self::Schedule, Self::Person]
            .into_iter()
            .find(|origin| origin.as_str() == stored)
    }
}

/// The name of the event that started a run, for the runner and its identity token.
fn event_name(trigger_kind: &str, origin: Option<RunOrigin>) -> &str {
    match origin {
        Some(RunOrigin::Schedule) => "schedule",
        _ => trigger_kind,
    }
}

/// View of one CI attempt row.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiAttemptView {
    /// Unique attempt id.
    pub attempt_id: String,
    /// Parent run id.
    pub run_id: String,
    /// Immutable repository actor id.
    pub repo_id: String,
    /// 1-based attempt number on `run_id`.
    pub attempt_number: u32,
    /// Current attempt state.
    pub state: String,
    /// Lease expiration time in milliseconds since Unix epoch.
    pub lease_expires_at_ms: i64,
    /// Runner backend instance id, once created or recovered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_id: Option<String>,
    /// Exit code, once observed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    /// Object store key for the stored bounded report JSON, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_object_key: Option<String>,
    /// SHA-256 hex digest of the stored report JSON, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_sha256: Option<String>,
    /// Human-readable summary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// Failure / invalidation / cancellation detail.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_reason: Option<String>,
    /// Dispatch timestamp in milliseconds since Unix epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dispatched_at_ms: Option<i64>,
    /// The environment the attempt waits for, or was allowed to start in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<String>,
    /// Who asked for the attempt, if it is not the run's first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_by: Option<String>,
    /// Completion timestamp in milliseconds since Unix epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at_ms: Option<i64>,
    /// Creation timestamp in milliseconds since Unix epoch.
    pub created_at_ms: i64,
    /// Update timestamp in milliseconds since Unix epoch.
    pub updated_at_ms: i64,
}

/// Detailed view of a run and all of its attempts (newest first).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiRunDetail {
    /// The run record.
    pub run: CiRunSummary,
    /// Attempts belonging to `run`, ordered newest first.
    pub attempts: Vec<CiAttemptView>,
}

impl CiRunDetail {
    /// The run as anyone who can read the repository sees it, in the API and in
    /// `ci.run.updated`. `CiAttemptView` omits `lease_token` structurally so callers
    /// can never observe an attempt's fencing token.
    #[must_use]
    pub fn redacted(self) -> Self {
        self
    }
}

/// Advisory CI check view for `(ref_name, project_name, pipeline_name)`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiCheckView {
    /// Git ref name.
    pub ref_name: String,
    /// Stable cuenv project name.
    pub project_name: String,
    /// Pipeline name.
    pub pipeline_name: String,
    /// Immutable repository actor id.
    pub repo_id: String,
    /// Full lowercase head commit SHA this check represents.
    pub head_sha: String,
    /// Host push sequence number for `head_sha`.
    pub head_seq: i64,
    /// Active run id for this check.
    pub active_run_id: String,
    /// Active attempt id, if dispatched/completed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_attempt_id: Option<String>,
    /// Active attempt number.
    pub active_attempt_number: u32,
    /// Current check state (`queued`, `dispatching`, `running`, `passed`, `passed_no_work`,
    /// `report_invalid`, `failed`, `timed_out`, `cancelled`, `infra_error`).
    pub state: String,
    /// Always `true`: CI checks are strictly advisory and never block Git pushes.
    pub advisory: bool,
    /// Object store key for the active attempt's report JSON, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_object_key: Option<String>,
    /// Short human-readable summary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// Last update timestamp in milliseconds since Unix epoch.
    pub updated_at_ms: i64,
}

/// Manual CI run dispatch request (`POST /-/api/tree/<repo>/-/ci/dispatch`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ManualDispatchCi {
    /// Target cuenv project name.
    pub project: String,
    /// Optional project root directory (defaults to `"."`).
    #[serde(default)]
    pub project_root: Option<String>,
    /// Target pipeline name.
    pub pipeline: String,
    /// Target Git ref name (e.g. `"refs/heads/main"`).
    pub ref_name: String,
    /// Full 40- or 64-character hex commit SHA.
    pub head_sha: String,
    /// Full hex base commit SHA (mutually exclusive with `no_base_reason`).
    #[serde(default)]
    pub base_sha: Option<String>,
    /// Explicit reason no base commit exists (mutually exclusive with `base_sha`).
    #[serde(default)]
    pub no_base_reason: Option<String>,
    /// Optional caller-provided idempotency key.
    #[serde(default)]
    pub idempotency_key: Option<String>,
    /// Optional attempt deadline in seconds (`60..=3600`).
    #[serde(default)]
    pub deadline_secs: Option<u64>,
    /// Optional policy revision override.
    #[serde(default)]
    pub policy_revision: Option<String>,
    /// Optional trust tier override.
    #[serde(default)]
    pub trust_tier: Option<String>,
    /// Account / principal requesting the dispatch.
    pub requested_by: String,
    /// Whether to schedule background reconciliation immediately (default `true`).
    #[serde(default = "default_true")]
    pub schedule_reconcile: bool,
}

fn default_true() -> bool {
    true
}

impl Action for ManualDispatchCi {
    type Output = DispatchCiReply;

    const NAME: &'static str = "manualDispatchCi";
}

/// Starts a pipeline that the default branch declares, at the commit that branch has now. Unlike
/// [`ManualDispatchCi`] the caller names no ref, commit or directory, so the run is trusted like
/// one that a push to the branch started.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StartCiRun {
    /// The request's name: a second one with it starts nothing.
    pub key: String,
    /// The cuenv project.
    pub project: String,
    /// Its pipeline.
    pub pipeline: String,
    /// The person who asked, or `None` for a schedule.
    pub principal: Option<String>,
    /// What the person chose for the inputs the pipeline declares.
    #[serde(default)]
    pub inputs: BTreeMap<String, String>,
}

impl Action for StartCiRun {
    type Output = StartCiReply;

    const NAME: &'static str = "startCiRun";
}

/// Reply to [`StartCiRun`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartCiReply {
    /// This run was created, or one that covers the request was there.
    Started {
        /// Its id.
        run_id: String,
    },
    /// The pipeline can't be started this way.
    Refused(String),
}

/// A run to create that no push started.
struct NewRun {
    dedupe_key: String,
    project: String,
    project_root: String,
    pipeline: String,
    ref_name: String,
    head_sha: String,
    base_sha: Option<String>,
    no_base_reason: Option<String>,
    policy_revision: String,
    trust_tier: Option<String>,
    deadline_secs: u64,
    requested_by: Option<String>,
    origin: Option<RunOrigin>,
    inputs: BTreeMap<String, String>,
    schedule_reconcile: bool,
}

/// Reply to [`ManualDispatchCi`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DispatchCiReply {
    /// A new run and attempt #1 were created.
    Created(CiRunDetail),
    /// An existing run matched the idempotency key and was returned unchanged.
    Existing(CiRunDetail),
    /// The request failed input validation (400).
    Invalid(String),
    /// Repository is not permitted by `ci.allowed_repos` (403).
    Forbidden(String),
}

/// Direct push ref-update ingestion action (also driven by [`ReconcileCi`] reading `Repo` events).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IngestRefUpdate {
    /// Monotonic host push sequence number.
    pub host_seq: i64,
    /// Ref name (e.g. `"refs/heads/main"`).
    pub ref_name: String,
    /// Previous commit SHA (all zeros on branch creation).
    pub old_sha: String,
    /// New commit SHA (non-zero).
    pub new_sha: String,
    /// Stable project name.
    pub project_name: String,
    /// Project root path.
    pub project_root: String,
    /// Pipeline name.
    pub pipeline_name: String,
    /// The values of its inputs, which are the defaults.
    #[serde(default)]
    pub inputs: BTreeMap<String, String>,
}

impl Action for IngestRefUpdate {
    type Output = Option<CiRunDetail>;

    const NAME: &'static str = "ingestRefUpdate";
}

/// Creates a new attempt on an existing run (same `run_id` and `head_sha`) and cancels any prior
/// active attempt.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RerunCiRun {
    /// Existing run id.
    pub run_id: String,
    /// Principal requesting the rerun.
    pub requested_by: String,
}

impl Action for RerunCiRun {
    type Output = CiRunMutationReply;

    const NAME: &'static str = "rerunCiRun";
}

/// Cancels any active attempt on `run_id`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CancelCiRun {
    /// Run id to cancel.
    pub run_id: String,
    /// Principal requesting cancellation.
    pub requested_by: String,
    /// Optional cancellation reason.
    #[serde(default)]
    pub reason: Option<String>,
}

impl Action for CancelCiRun {
    type Output = CiRunMutationReply;

    const NAME: &'static str = "cancelCiRun";
}

/// Reply to [`RerunCiRun`] and [`CancelCiRun`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CiRunMutationReply {
    /// Run updated.
    Updated(Box<CiRunDetail>),
    /// No such run in this repository.
    NotFound,
}

/// Lists CI runs for this repository, newest first.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ListCiRuns {
    /// Optional ref filter.
    #[serde(default)]
    pub ref_name: Option<String>,
    /// Optional project filter.
    #[serde(default)]
    pub project_name: Option<String>,
    /// Optional pipeline filter.
    #[serde(default)]
    pub pipeline_name: Option<String>,
    /// Optional head SHA filter.
    #[serde(default)]
    pub head_sha: Option<String>,
    /// Maximum rows to return (default 50, capped at 200).
    #[serde(default)]
    pub limit: Option<u32>,
}

impl Action for ListCiRuns {
    type Output = Vec<CiRunSummary>;

    const NAME: &'static str = "listCiRuns";
}

/// Reads one CI run and all of its attempts.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GetCiRun {
    /// Run id.
    pub run_id: String,
}

impl Action for GetCiRun {
    type Output = Option<CiRunDetail>;

    const NAME: &'static str = "getCiRun";
}

/// Lists advisory CI checks for this repository, the last updated first.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ListCiChecks {
    /// Optional ref filter.
    #[serde(default)]
    pub ref_name: Option<String>,
    /// Optional project filter.
    #[serde(default)]
    pub project_name: Option<String>,
    /// Optional pipeline filter.
    #[serde(default)]
    pub pipeline_name: Option<String>,
    /// Optional head SHA filter.
    #[serde(default)]
    pub head_sha: Option<String>,
    /// Maximum rows to return (default 50, capped at 200).
    #[serde(default)]
    pub limit: Option<u32>,
}

impl Action for ListCiChecks {
    type Output = Vec<CiCheckView>;

    const NAME: &'static str = "listCiChecks";
}

/// Whether a registry grant presented by an attempt's workload is good now: the attempt is this
/// repository's, it is dispatching or running, it is inside its deadline, and the secret is the
/// one derived from its lease token.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CheckRegistryGrant {
    /// The attempt the grant names.
    pub attempt_id: String,
    /// The grant's secret part.
    pub secret: String,
}

impl Action for CheckRegistryGrant {
    type Output = bool;

    const NAME: &'static str = "checkRegistryGrant";
}

/// Asks which job a live attempt is, for the identity token its workload wants signed.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IdentifyAttempt {
    /// The attempt whose workload asks.
    pub attempt_id: String,
    /// The attempt's [`crate::ci::registry::identity_secret`].
    pub secret: String,
}

impl Action for IdentifyAttempt {
    type Output = IdentifyAttemptReply;

    const NAME: &'static str = "identifyAttempt";
}

/// Reply to [`IdentifyAttempt`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum IdentifyAttemptReply {
    /// The secret is wrong, or the attempt has ended or passed its deadline.
    Unauthorized,
    /// The attempt is live, but its run gets no identity; the text says why.
    Refused(String),
    /// The job the attempt runs.
    Job(Box<JobIdentity>),
}

/// The job a live attempt runs, as the forge recorded it: nothing here comes from the workload.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobIdentity {
    /// The repository's current path.
    pub repository: String,
    /// The repository's immutable id, which a rename keeps and a new repository never gets.
    pub repository_id: String,
    /// cuenv project name.
    pub project: String,
    /// The project's directory in the repository.
    pub project_root: String,
    /// Pipeline name.
    pub pipeline: String,
    /// The ref whose push started the run.
    #[serde(rename = "ref")]
    pub ref_name: String,
    /// The commit the job runs.
    pub sha: String,
    /// The environment an extension let the attempt start in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<String>,
    /// What started the run.
    pub event: String,
    /// CI run id.
    pub run_id: String,
    /// CI attempt id.
    pub attempt_id: String,
}

/// Records the result a runner pushed for one of its attempts (`POST /-/ci/attempts/<id>/result`)
/// and schedules a reconcile, which decodes it through the attempt's backend like any other
/// exit. Returns `false` when the secret is wrong, the attempt is no longer live, or a result is
/// already recorded.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RecordRunnerResult {
    /// The attempt the runner ran.
    pub attempt_id: String,
    /// The runner's [`crate::ci::registry::result_secret`].
    pub secret: String,
    /// The runner's `BootstrapEnvelope` JSON.
    pub result: String,
}

impl Action for RecordRunnerResult {
    type Output = bool;

    const NAME: &'static str = "recordRunnerResult";
}

/// The most bytes of one batch of runner events: the batch becomes one `ci.attempt.events`
/// event, and an event must fit a log read ([`crate::event_log`] reads at most 48 KiB).
pub const MAX_RUNNER_EVENTS_BATCH_BYTES: usize = 32 * 1024;

/// The most bytes of runner events one attempt may publish. Past it, only events that are not
/// task output (the graph, lifecycle and cache results) are kept, so a build that floods its
/// log still shows which tasks ran and how they ended.
pub const MAX_RUNNER_EVENTS_BYTES: i64 = 16 * 1024 * 1024;

/// Records a batch of the cuenv events a runner streams while its attempt runs
/// (`POST /-/ci/attempts/<id>/events`) and publishes it as `ci.attempt.events`. Batches are
/// numbered from 1; one already recorded is accepted again without being published twice.
/// Returns `false` when the secret is wrong or the attempt is no longer live.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RecordRunnerEvents {
    /// The attempt the runner runs.
    pub attempt_id: String,
    /// The runner's [`crate::ci::registry::result_secret`].
    pub secret: String,
    /// The batch's number, from 1.
    pub seq: i64,
    /// cuenv's events, as it wrote them to `--events-fd`.
    pub events: Vec<serde_json::Value>,
}

impl Action for RecordRunnerEvents {
    type Output = bool;

    const NAME: &'static str = "recordRunnerEvents";
}

/// Fire-and-forget wake sent by `Repo::handle(RecordRefEvents)` when new ref updates arrive.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct WakeFromRepo {}

impl Action for WakeFromRepo {
    type Output = ReconcileSummary;

    const NAME: &'static str = "wakeFromRepo";
}

/// Holds the builds of a repository that is about to get another address, or lets them go on.
/// While they are held, queued ones wait and running ones finish. Answers how many still run.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct HoldBuilds {
    /// Whether to hold them; `None` only counts.
    pub hold: Option<bool>,
}

impl Action for HoldBuilds {
    type Output = u32;

    const NAME: &'static str = "holdBuilds";
}

/// Runs one deterministic reconciliation pass:
/// 1. Pull missed `ref.updated` events from `Repo` since `last_repo_event_seq`.
/// 2. Recover `dispatching` attempts via `backend.find_by_attempt`.
/// 3. Cancel & reap `cancelling` attempts.
/// 4. Observe `running` attempts (timeouts, report validation, object store upload, reap, fenced check update, slot release).
/// 5. Dispatch `queued` attempts (acquire `CiControl` slot, persist-before-create, `backend.create`).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ReconcileCi {
    /// When `true`, also pulls new `ref.updated` events from `Repo::ReadEvents`.
    #[serde(default = "default_true")]
    pub sync_repo_events: bool,
}

impl Action for ReconcileCi {
    type Output = ReconcileSummary;

    const NAME: &'static str = "reconcileCi";
}

/// Summary of work performed during one [`ReconcileCi`] pass.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReconcileSummary {
    /// Number of `Repo` events scanned from `last_repo_event_seq`.
    pub repo_events_scanned: u32,
    /// Number of new runs ingested from push events.
    pub runs_ingested: u32,
    /// Number of `dispatching` attempts recovered or failed.
    pub dispatching_reconciled: u32,
    /// Number of `cancelling` attempts cancelled & reaped.
    pub cancelling_reconciled: u32,
    /// Number of `running` attempts observed to completion/timeout/loss.
    pub running_completed: u32,
    /// Number of `queued` attempts dispatched to the runner backend.
    pub queued_dispatched: u32,
}

/// The annotations of the manifest stored as blob `digest`.
async fn manifest_annotations(digest: &str) -> Result<std::collections::BTreeMap<String, String>> {
    let hex = digest
        .strip_prefix("sha256:")
        .ok_or_else(|| anyhow!("unsupported digest {digest}"))?;
    let path = object_store::path::Path::from(format!("registry/blobs/sha256/{hex}"));
    let bytes = services()?
        .objects
        .get(&path)
        .await
        .map_err(|e| anyhow!("read manifest {digest}: {e}"))?
        .bytes()
        .await
        .map_err(|e| anyhow!("read manifest {digest}: {e}"))?;
    if hex::encode(Sha256::digest(&bytes)) != hex {
        return Err(anyhow!("manifest {digest} does not match its digest"));
    }
    #[derive(Deserialize)]
    struct Manifest {
        #[serde(default)]
        annotations: std::collections::BTreeMap<String, String>,
    }
    let manifest: Manifest = serde_json::from_slice(&bytes)?;
    Ok(manifest.annotations)
}

type CiLedgerActions = (
    ManualDispatchCi,
    StartCiRun,
    IngestRefUpdate,
    RerunCiRun,
    CancelCiRun,
    ListCiRuns,
    GetCiRun,
    ListCiChecks,
    CheckRegistryGrant,
    IdentifyAttempt,
    RecordRunnerResult,
    RecordRunnerEvents,
    WakeFromRepo,
    ReconcileCi,
    HoldBuilds,
    ReadEvents,
    ReadRecentEvents,
    crate::ReadWebhookEvents,
    Flush,
    PullEvents,
    Destroy,
);

#[async_trait]
impl Actor for CiLedger {
    type Input = ();
    type Actions = CiLedgerActions;
    type Events = ();
    type ConnParams = ();
    type Action = action::Raw;

    crate::actors::note_callers!();

    async fn create(ctx: &Ctx<Self>) -> Result<Self> {
        apply_schema(ctx.sql(), EVENT_LOG_SCHEMA).await?;
        event_log::index(ctx.sql(), EVENT_PROJECT).await?;
        apply_schema(ctx.sql(), SCHEMA).await?;
        add_column(ctx.sql(), "ci_attempts", "runner_result", "TEXT").await?;
        add_column(
            ctx.sql(),
            "ci_attempts",
            "events_seq",
            "INTEGER NOT NULL DEFAULT 0",
        )
        .await?;
        add_column(
            ctx.sql(),
            "ci_attempts",
            "events_bytes",
            "INTEGER NOT NULL DEFAULT 0",
        )
        .await?;
        add_column(ctx.sql(), "ci_attempts", "runner_log_read_at_ms", "INTEGER").await?;
        add_column(ctx.sql(), "ci_attempts", "refused_since_ms", "INTEGER").await?;
        add_column(ctx.sql(), "ci_runs", "origin", "TEXT").await?;
        add_column(ctx.sql(), "ci_runs", "inputs", "TEXT").await?;
        for column in ["environment", "extra_hosts", "requested_by"] {
            add_column(ctx.sql(), "ci_attempts", column, "TEXT").await?;
        }
        add_column(
            ctx.sql(),
            "ci_attempts",
            "events_published",
            "INTEGER NOT NULL DEFAULT 0",
        )
        .await?;
        let repo_id = key_id(ctx.key())?;
        let outbox = Outbox::new(format!("ci_ledger:{repo_id}"));
        // The repository's installations receive the ledger's events, a build extension's
        // `ci.run.updated` among them.
        outbox.set_repo(repo_id.clone());
        outbox.set_event_project(EVENT_PROJECT);
        Ok(Self {
            repo_id,
            outbox,
            driving: tokio::sync::Mutex::new(()),
            schedule_lock: tokio::sync::Mutex::new(()),
            trimmed_at: AtomicI64::new(0),
            no_machine_until: AtomicI64::new(0),
        })
    }

    async fn on_start(self: Arc<Self>, ctx: Ctx<Self>) -> Result<()> {
        self.trim_later(&ctx);
        if let Err(error) = self.backfill_run_snapshots(&ctx).await {
            tracing::warn!(repo_id = %self.repo_id, %error, "could not backfill CI run snapshots");
        }
        self.outbox.flush_later(&ctx, SubscriberSource::Forge);
        if self.has_active_attempts(&ctx).await.unwrap_or(false) {
            let _ = self.ensure_reconcile_at(&ctx, now_ms()).await;
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
struct ActiveAttemptRow {
    attempt_id: String,
    run_id: String,
    attempt_number: u32,
    lease_token: String,
    lease_expires_at_ms: i64,
    instance_id: Option<String>,
    dispatched_at_ms: Option<i64>,
    // Run fields needed for backend requests, report validation, and fencing:
    trigger_kind: String,
    ref_name: String,
    head_sha: String,
    base_sha: Option<String>,
    no_base_reason: Option<String>,
    project_name: String,
    project_root: String,
    pipeline_name: String,
    runner_image: String,
    cuenv_pin: String,
    trust_tier: String,
    deadline_secs: u64,
    failure_reason: Option<String>,
    /// The result the runner pushed for this attempt, if it has.
    runner_result: Option<String>,
    /// The last batch of events the runner sent; 0 while it has sent none.
    events_seq: i64,
    /// When the forge last read the runner's log while the attempt was silent.
    runner_log_read_at_ms: Option<i64>,
    /// The hosts it may reach besides those every attempt may, once it was allowed to start.
    extra_hosts: BTreeSet<String>,
    /// Who asked for it, if it is not the run's first.
    requested_by: Option<String>,
    /// What started the run, if [`StartCiRun`] made it.
    origin: Option<RunOrigin>,
    /// The values of the run's inputs.
    inputs: BTreeMap<String, String>,
}

impl ActiveAttemptRow {
    /// Whether the forge itself found the run's commit and directory. A manual dispatch names its
    /// own, so they say nothing about what the ref holds.
    fn is_declared(&self) -> bool {
        self.trigger_kind == "push" || self.origin.is_some()
    }

    /// Whether a push to main started it.
    fn is_main_push(&self) -> bool {
        self.trigger_kind == "push" && self.ref_name == CONFIG_BRANCH
    }
}

/// What an attempt starts with, from the extensions that decide about its environment. Empty for
/// a pipeline without one.
#[derive(Clone, Debug, Default)]
struct Clearance {
    environment: Option<String>,
    hosts: BTreeSet<String>,
}

/// Whether a queued attempt may start now.
enum Cleared {
    Yes(Clearance),
    /// It stays queued, and shows why.
    Waits(String),
    Never(String),
}

/// What [`CiLedger::dispatch_queued`] did.
#[derive(Clone, Copy, Debug, Default)]
struct Dispatched {
    started: u32,
    /// Attempts that wait for an environment or a machine, which nothing in the ledger moves on.
    held: u32,
}

impl CiLedger {
    pub(crate) fn source(&self) -> String {
        format!("ci_ledger:{}", self.repo_id)
    }

    fn pool(&self, ctx: &Ctx<Self>) -> Option<String> {
        ctx.inner().client_pool_name().map(str::to_owned)
    }

    /// Deletes old build output in the background when the database has grown too large, see
    /// [`trim`]. It looks every [`TRIM_EVERY_MS`] at most.
    fn trim_later(self: &Arc<Self>, ctx: &Ctx<Self>) {
        let now = now_ms();
        let last = self.trimmed_at.load(Ordering::Acquire);
        if now < last.saturating_add(TRIM_EVERY_MS)
            || self
                .trimmed_at
                .compare_exchange(last, now, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
        {
            return;
        }
        let ledger = Arc::clone(self);
        let ctx = ctx.clone();
        ctx.clone().wait_until(async move {
            let repo_id = &ledger.repo_id;
            let trimming = async {
                let archive = &services()?.objects;
                trim::trim(ctx.sql(), archive.as_ref(), repo_id, now).await
            };
            // `wait_until` alone lets an idle actor sleep in the middle of it.
            match ctx.keep_awake(trimming).await {
                Ok(None) => {}
                Ok(Some(trim::Trimmed { before, after })) => {
                    tracing::info!(%repo_id, before, after, "deleted old build output");
                    // What could not be written before may have stopped the builds.
                    ledger.reconcile_soon(&ctx, now_ms()).await;
                }
                Err(error) => {
                    tracing::warn!(%repo_id, %error, "could not delete old build output");
                }
            }
        });
    }

    /// Reconciles, if anything is under way, at `at` or before.
    async fn reconcile_soon(&self, ctx: &Ctx<Self>, at: i64) {
        if self.has_active_attempts(ctx).await.unwrap_or(false)
            && let Err(error) = self.ensure_reconcile_at(ctx, at).await
        {
            tracing::warn!(repo_id = %self.repo_id, %error, "could not schedule a reconcile");
        }
    }

    /// [`CiLedger::run_reconcile`], which schedules the next one only when it succeeds: after a
    /// failure another is due later, or nothing would go on with the builds.
    async fn reconcile(
        self: &Arc<Self>,
        ctx: &Ctx<Self>,
        sync_repo_events: bool,
    ) -> Result<ReconcileSummary> {
        self.trim_later(ctx);
        let result = self.run_reconcile(ctx, sync_repo_events).await;
        if result.is_err() {
            self.reconcile_soon(ctx, now_ms().saturating_add(RECONCILE_RETRY_MS))
                .await;
        }
        result
    }

    fn default_deadline_secs() -> u64 {
        services()
            .ok()
            .and_then(|s| s.ci_config.as_ref())
            .map_or(tartan_config::deployment::DEFAULT_CI_DEADLINE_SECS, |c| {
                c.default_deadline_secs
            })
    }

    fn configured_runner_image() -> String {
        services()
            .ok()
            .and_then(|s| s.ci_config.as_ref())
            .and_then(|c| c.runner_image.clone())
            .unwrap_or_else(|| {
                "disabled@sha256:0000000000000000000000000000000000000000000000000000000000000000"
                    .to_owned()
            })
    }

    fn configured_cuenv_pin() -> String {
        services()
            .ok()
            .and_then(|s| s.ci_config.as_ref())
            .and_then(|c| c.cuenv_pin.clone())
            .unwrap_or_else(|| "unpinned".to_owned())
    }

    async fn has_active_attempts(&self, ctx: &Ctx<Self>) -> Result<bool> {
        self.has_more_to_do(ctx, 0).await
    }

    /// Whether the ledger has more to follow up than `held` attempts.
    async fn has_more_to_do(&self, ctx: &Ctx<Self>, held: u32) -> Result<bool> {
        let rows = ctx
            .sql()
            .query(
                "SELECT 1 FROM ci_attempts
                 WHERE state IN ('queued', 'dispatching', 'running', 'cancelling')
                 UNION ALL
                 SELECT 1 FROM ci_pending_reaps
                 UNION ALL
                 SELECT 1 FROM ci_pending_promotions WHERE attempts < ?
                 LIMIT ?",
                Some(vec![
                    param_integer(MAX_PROMOTION_RETRIES),
                    param_integer(i64::from(held) + 1),
                ]),
            )
            .await?;
        Ok(rows.rows.len() > usize::try_from(held)?)
    }

    async fn cancel_reconcile_schedule(&self, ctx: &Ctx<Self>) {
        let _lock = self.schedule_lock.lock().await;
        if let Ok(stored) = ctx
            .sql()
            .query(
                "SELECT event_id FROM ci_reconcile_schedule WHERE id = 1",
                None,
            )
            .await
            && let Some(row) = stored.rows.first()
            && let Ok(event_id) = text(row, 0)
        {
            let _ = ctx.schedule().cancel(&event_id).await;
            let _ = ctx
                .sql()
                .execute("DELETE FROM ci_reconcile_schedule WHERE id = 1", None)
                .await;
        }
    }

    async fn ensure_reconcile_at(&self, ctx: &Ctx<Self>, at: i64) -> Result<()> {
        let _lock = self.schedule_lock.lock().await;
        let stored = ctx
            .sql()
            .query(
                "SELECT event_id, at FROM ci_reconcile_schedule WHERE id = 1",
                None,
            )
            .await?;
        if let Some(row) = stored.rows.first() {
            let (event_id, pending_at) = (text(row, 0)?, integer(row, 1)?);
            if ctx.schedule().get(&event_id).await?.is_some() {
                if pending_at <= at {
                    return Ok(());
                }
                ctx.schedule().cancel(&event_id).await?;
            }
            ctx.sql()
                .execute("DELETE FROM ci_reconcile_schedule WHERE id = 1", None)
                .await?;
        }
        let real = real_time_ms(services()?.clock.as_ref(), at);
        let args = rivetkit::action::encode_positional(&ReconcileCi {
            sync_repo_events: true,
        })?;
        let event_id = ctx.schedule().at(real, ReconcileCi::NAME, &args).await?;
        ctx.sql()
            .execute(
                "INSERT INTO ci_reconcile_schedule (id, event_id, at) VALUES (1, ?, ?)
                 ON CONFLICT (id) DO UPDATE SET event_id = excluded.event_id, at = excluded.at",
                Some(vec![param_text(event_id.as_str()), param_integer(at)]),
            )
            .await?;
        Ok(())
    }

    fn is_repo_allowed(&self, is_manual: bool) -> Result<bool> {
        let svc = services()?;
        let Some(cfg) = svc.ci_config.as_ref() else {
            return Ok(is_manual || svc.ci_runner.name() != "disabled");
        };
        Ok(cfg.is_repo_allowed(&self.repo_id))
    }

    async fn load_run_detail_tx(
        tx: &SqliteTransaction,
        run_id: &str,
    ) -> Result<Option<CiRunDetail>> {
        let run_rows = tx
            .execute(
                "SELECT run_id, repo_id, dedupe_key, trigger_kind, ref_name, host_seq, head_sha,
                        base_sha, no_base_reason, project_name, project_root, pipeline_name,
                        policy_revision, runner_image, cuenv_pin, trust_tier, deadline_secs,
                        state, latest_attempt, created_at_ms, updated_at_ms, requested_by,
                        origin, inputs
                 FROM ci_runs WHERE run_id = ?",
                Some(vec![param_text(run_id)]),
            )
            .await?;
        let Some(row) = run_rows.rows.first() else {
            return Ok(None);
        };
        let run = row_to_run_summary(row)?;
        let attempt_rows = tx
            .execute(
                "SELECT attempt_id, run_id, repo_id, attempt_number, state,
                        lease_expires_at_ms, instance_id, exit_code, report_object_key,
                        report_sha256, summary, failure_reason, dispatched_at_ms,
                        completed_at_ms, created_at_ms, updated_at_ms, environment, requested_by
                 FROM ci_attempts WHERE run_id = ? ORDER BY attempt_number DESC",
                Some(vec![param_text(run_id)]),
            )
            .await?;
        let mut attempts = Vec::with_capacity(attempt_rows.rows.len());
        for arow in &attempt_rows.rows {
            attempts.push(row_to_attempt_view(arow)?);
        }
        Ok(Some(CiRunDetail { run, attempts }))
    }

    /// Once per ledger, appends `ci.run.updated` for every run recorded before the ledger
    /// emitted them, oldest first, so a build extension also shows the runs from before.
    async fn backfill_run_snapshots(&self, ctx: &Ctx<Self>) -> Result<()> {
        apply_schema(ctx.sql(), SCHEMA).await?;
        let source = self.source();
        crate::sql::run_tx(
            ctx.sql(),
            "backfill_ci_run_snapshots",
            move |tx| async move {
                let done = tx
                    .execute("SELECT 1 FROM ci_run_snapshots_backfilled", None)
                    .await?;
                if !done.rows.is_empty() {
                    return Ok(());
                }
                let runs = tx
                    .execute(
                        "SELECT run_id FROM ci_runs ORDER BY created_at_ms ASC, run_id ASC",
                        None,
                    )
                    .await?;
                for row in &runs.rows {
                    Self::append_run_snapshot(&tx, &source, &text(row, 0)?).await?;
                }
                tx.execute(
                    "INSERT INTO ci_run_snapshots_backfilled (id) VALUES (1)",
                    None,
                )
                .await?;
                Ok(())
            },
        )
        .await
    }

    /// Appends `ci.run.updated` in `tx`: the run and its attempts as readers see them
    /// ([`CiRunDetail::redacted`]), after every change to either, so a subscriber such as a
    /// build extension can keep its own copy of every run.
    async fn append_run_snapshot(tx: &SqliteTransaction, source: &str, run_id: &str) -> Result<()> {
        if let Some(detail) = Self::load_run_detail_tx(tx, run_id).await? {
            append(
                tx,
                source,
                "ci.run.updated",
                serde_json::to_value(detail.redacted())?,
            )
            .await?;
        }
        Ok(())
    }

    async fn load_run_detail(&self, ctx: &Ctx<Self>, run_id: &str) -> Result<Option<CiRunDetail>> {
        let run_id = run_id.to_owned();
        crate::sql::run_tx(ctx.sql(), "load_ci_run_detail", move |tx| async move {
            Self::load_run_detail_tx(&tx, &run_id).await
        })
        .await
    }

    async fn load_attempts_by_state(
        &self,
        ctx: &Ctx<Self>,
        state: &str,
    ) -> Result<Vec<ActiveAttemptRow>> {
        let rows = ctx
            .sql()
            .query(
                "SELECT a.attempt_id, a.run_id, a.attempt_number, a.lease_token,
                        a.lease_expires_at_ms, a.instance_id, a.dispatched_at_ms,
                        r.trigger_kind, r.ref_name, r.head_sha, r.base_sha, r.no_base_reason,
                        r.project_name, r.project_root, r.pipeline_name,
                        r.runner_image, r.cuenv_pin, r.trust_tier, r.deadline_secs,
                        a.failure_reason, a.runner_result, a.events_seq, a.runner_log_read_at_ms,
                        a.extra_hosts, a.requested_by, r.origin, r.inputs
                 FROM ci_attempts a
                 JOIN ci_runs r ON r.run_id = a.run_id
                 WHERE a.state = ?
                 ORDER BY a.created_at_ms ASC, a.attempt_id ASC",
                Some(vec![param_text(state)]),
            )
            .await?;
        let mut out = Vec::with_capacity(rows.rows.len());
        for row in &rows.rows {
            out.push(ActiveAttemptRow {
                attempt_id: text(row, 0)?,
                run_id: text(row, 1)?,
                attempt_number: u32::try_from(integer(row, 2)?.max(0))?,
                lease_token: text(row, 3)?,
                lease_expires_at_ms: integer(row, 4)?,
                instance_id: optional_text(row, 5)?,
                dispatched_at_ms: optional_integer(row, 6)?,
                trigger_kind: text(row, 7)?,
                ref_name: text(row, 8)?,
                head_sha: text(row, 9)?,
                base_sha: optional_text(row, 10)?,
                no_base_reason: optional_text(row, 11)?,
                project_name: text(row, 12)?,
                project_root: text(row, 13)?,
                pipeline_name: text(row, 14)?,
                runner_image: text(row, 15)?,
                cuenv_pin: text(row, 16)?,
                trust_tier: text(row, 17)?,
                deadline_secs: u64::try_from(integer(row, 18)?.max(60))?,
                failure_reason: optional_text(row, 19)?,
                runner_result: optional_text(row, 20)?,
                events_seq: integer(row, 21)?,
                runner_log_read_at_ms: optional_integer(row, 22)?,
                extra_hosts: optional_text(row, 23)?
                    .map(|hosts| serde_json::from_str(&hosts))
                    .transpose()?
                    .unwrap_or_default(),
                requested_by: optional_text(row, 24)?,
                origin: optional_text(row, 25)?.and_then(|stored| RunOrigin::parse(&stored)),
                inputs: stored_inputs(optional_text(row, 26)?)?,
            });
        }
        Ok(out)
    }

    /// Queues the first attempt of a run that no push started, unless its key has one.
    async fn create_run(&self, ctx: &Ctx<Self>, run: NewRun) -> Result<DispatchCiReply> {
        let NewRun {
            dedupe_key,
            project,
            project_root,
            pipeline,
            ref_name,
            head_sha,
            base_sha,
            no_base_reason,
            policy_revision,
            trust_tier,
            deadline_secs,
            requested_by,
            origin,
            inputs,
            schedule_reconcile,
        } = run;
        let unread = self.unread_mark(ctx, &ref_name).await?;
        let runner_image = Self::configured_runner_image();
        let cuenv_pin = Self::configured_cuenv_pin();
        let repo_id = self.repo_id.clone();
        let source = self.source();

        let (reply, created_new) =
                crate::sql::run_tx(ctx.sql(), "manual_dispatch_ci", move |tx| async move {
                    let existing = tx
                        .execute(
                            "SELECT run_id FROM ci_runs WHERE dedupe_key = ?",
                            Some(vec![param_text(dedupe_key.as_str())]),
                        )
                        .await?;
                    if let Some(row) = existing.rows.first() {
                        let existing_id = text(row, 0)?;
                        let detail = Self::load_run_detail_tx(&tx, &existing_id)
                            .await?
                            .ok_or_else(|| anyhow!("missing existing run {existing_id}"))?;
                        return Ok((DispatchCiReply::Existing(detail), false));
                    }

                    // A schedule that comes round while its last run still waits adds nothing.
                    if origin == Some(RunOrigin::Schedule) {
                        let waiting = tx
                            .execute(
                                "SELECT run_id FROM ci_runs
                                 WHERE origin = 'schedule' AND state = 'queued'
                                   AND project_name = ? AND pipeline_name = ?",
                                Some(vec![
                                    param_text(project.as_str()),
                                    param_text(pipeline.as_str()),
                                ]),
                            )
                            .await?;
                        if let Some(row) = waiting.rows.first() {
                            let waiting_id = text(row, 0)?;
                            let detail = Self::load_run_detail_tx(&tx, &waiting_id)
                                .await?
                                .ok_or_else(|| anyhow!("missing waiting run {waiting_id}"))?;
                            return Ok((DispatchCiReply::Existing(detail), false));
                        }
                    }

                    let marked = match unread {
                        RefMark::Set => true,
                        RefMark::Clear => false,
                        RefMark::Keep => is_marked(&tx, &ref_name).await?,
                    };
                    let own_tier = push_trust_tier(&ref_name, marked);
                    let trust_tier = trust_tier
                        .filter(|_| own_tier != UNTRUSTED_TIER)
                        .unwrap_or_else(|| own_tier.to_owned());
                    let now = now_ms();
                    let run_id = format!("run_{}", ulid::Ulid::new().to_string().to_lowercase());
                    let attempt_id =
                        format!("att_{}", ulid::Ulid::new().to_string().to_lowercase());
                    let lease_token = generate_lease_token()?;

                    // Preserve monotonic ci_checks fencing: if a push has already established a
                    // canonical ref tip (head_seq > 0), a manual dispatch for a different commit
                    // MUST NOT regress or overwrite ci_checks!
                    let existing_check = tx
                        .execute(
                            "SELECT head_seq, head_sha FROM ci_checks
                             WHERE ref_name = ? AND project_name = ? AND pipeline_name = ?",
                            Some(vec![
                                param_text(ref_name.as_str()),
                                param_text(project.as_str()),
                                param_text(pipeline.as_str()),
                            ]),
                        )
                        .await?;
                    let (existing_seq, existing_sha) = match existing_check.rows.first() {
                        Some(r) => (integer(r, 0)?, Some(text(r, 1)?)),
                        None => (0, None),
                    };
                    let run_host_seq = if existing_sha.as_deref() == Some(head_sha.as_str()) {
                        existing_seq
                    } else {
                        0
                    };

                    tx.execute(
                        "INSERT INTO ci_runs (
                            run_id, repo_id, dedupe_key, trigger_kind, ref_name, host_seq,
                            head_sha, base_sha, no_base_reason, project_name, project_root,
                            pipeline_name, policy_revision, runner_image, cuenv_pin,
                            trust_tier, deadline_secs, state, latest_attempt,
                            created_at_ms, updated_at_ms, requested_by, origin, inputs
                         ) VALUES (?, ?, ?, 'manual', ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'queued', 1, ?, ?, ?, ?, ?)",
                        Some(vec![
                            param_text(run_id.as_str()),
                            param_text(repo_id.as_str()),
                            param_text(dedupe_key.as_str()),
                            param_text(ref_name.as_str()),
                            param_integer(run_host_seq),
                            param_text(head_sha.as_str()),
                            param_optional_text(base_sha.clone()),
                            param_optional_text(no_base_reason.clone()),
                            param_text(project.as_str()),
                            param_text(project_root.as_str()),
                            param_text(pipeline.as_str()),
                            param_text(policy_revision.as_str()),
                            param_text(runner_image.as_str()),
                            param_text(cuenv_pin.as_str()),
                            param_text(trust_tier.as_str()),
                            param_integer(i64::try_from(deadline_secs)?),
                            param_integer(now),
                            param_integer(now),
                            param_optional_text(requested_by.clone()),
                            param_optional_text(origin.map(|origin| origin.as_str().to_owned())),
                            param_optional_text(inputs_to_store(&inputs)),
                        ]),
                    )
                    .await?;

                    tx.execute(
                        "INSERT INTO ci_attempts (
                            attempt_id, run_id, repo_id, attempt_number, state,
                            lease_token, lease_expires_at_ms, created_at_ms, updated_at_ms
                         ) VALUES (?, ?, ?, 1, 'queued', ?, 0, ?, ?)",
                        Some(vec![
                            param_text(attempt_id.as_str()),
                            param_text(run_id.as_str()),
                            param_text(repo_id.as_str()),
                            param_text(lease_token.as_str()),
                            param_integer(now),
                            param_integer(now),
                        ]),
                    )
                    .await?;

                    let check_updated = tx
                        .execute(
                            "INSERT INTO ci_checks (
                                ref_name, project_name, pipeline_name, repo_id, head_sha, head_seq,
                                active_run_id, active_attempt_id, active_attempt_number, state,
                                advisory, report_object_key, summary, updated_at_ms
                             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, 1, 'queued', 1, NULL, NULL, ?)
                             ON CONFLICT (ref_name, project_name, pipeline_name) DO UPDATE SET
                                head_sha = excluded.head_sha,
                                head_seq = MAX(ci_checks.head_seq, excluded.head_seq),
                                active_run_id = excluded.active_run_id,
                                active_attempt_id = excluded.active_attempt_id,
                                active_attempt_number = excluded.active_attempt_number,
                                state = excluded.state,
                                advisory = 1,
                                report_object_key = NULL,
                                summary = NULL,
                                updated_at_ms = excluded.updated_at_ms
                             WHERE ci_checks.head_seq = 0 OR ci_checks.head_sha = excluded.head_sha",
                            Some(vec![
                                param_text(ref_name.as_str()),
                                param_text(project.as_str()),
                                param_text(pipeline.as_str()),
                                param_text(repo_id.as_str()),
                                param_text(head_sha.as_str()),
                                param_integer(run_host_seq),
                                param_text(run_id.as_str()),
                                param_text(attempt_id.as_str()),
                                param_integer(now),
                            ]),
                        )
                        .await?;

                    append(
                        &tx,
                        &source,
                        "ci.run.created",
                        json!({
                            "run_id": run_id,
                            "repo_id": repo_id,
                            "trigger_kind": "manual",
                            "ref_name": ref_name,
                            "head_sha": head_sha,
                            "project_name": project,
                            "pipeline_name": pipeline,
                            "requested_by": requested_by,
                            "state": "queued",
                        }),
                    )
                    .await?;

                    if check_updated.changes == 1 {
                        append(
                            &tx,
                            &source,
                            "ci.check.updated",
                            json!({
                                "repo_id": repo_id,
                                "ref_name": ref_name,
                                "project_name": project,
                                "pipeline_name": pipeline,
                                "head_sha": head_sha,
                                "run_id": run_id,
                                "attempt_id": attempt_id,
                                "state": "queued",
                                "advisory": true,
                            }),
                        )
                        .await?;
                    }

                    Self::append_run_snapshot(&tx, &source, &run_id).await?;
                    let detail = Self::load_run_detail_tx(&tx, &run_id)
                        .await?
                        .ok_or_else(|| anyhow!("missing created run {run_id}"))?;
                    Ok((DispatchCiReply::Created(detail), true))
                })
                .await?;

        if created_new {
            self.outbox.flush_later(ctx, SubscriberSource::Forge);
            if schedule_reconcile
                && services()
                    .ok()
                    .is_some_and(|s| s.ci_runner.name() != "disabled")
            {
                let _ = self.ensure_reconcile_at(ctx, now_ms()).await;
            }
        }
        Ok(reply)
    }

    async fn ingest_push_run(
        &self,
        ctx: &Ctx<Self>,
        input: IngestRefUpdate,
    ) -> Result<(Option<CiRunDetail>, bool)> {
        let Some(head_sha) = normalize_sha(&input.new_sha) else {
            return Ok((None, false));
        };
        if is_zero_sha(&head_sha) {
            return Ok((None, false));
        }

        let dedupe_key = format!(
            "push:{}:{}:{}:{}:{}",
            input.host_seq, input.ref_name, head_sha, input.project_name, input.pipeline_name
        );
        let repo_id = self.repo_id.clone();
        let source = self.source();
        let runner_image = Self::configured_runner_image();
        let cuenv_pin = Self::configured_cuenv_pin();
        let deadline_secs = Self::default_deadline_secs();

        let (detail, created_new) =
            crate::sql::run_tx(ctx.sql(), "ingest_push_run", move |tx| async move {
                // Idempotency check via dedupe_key.
                    let existing = tx
                        .execute(
                            "SELECT run_id FROM ci_runs WHERE dedupe_key = ?",
                            Some(vec![param_text(dedupe_key.as_str())]),
                        )
                        .await?;
                    if let Some(row) = existing.rows.first() {
                        let existing_id = text(row, 0)?;
                        return Ok((Self::load_run_detail_tx(&tx, &existing_id).await?, false));
                    }

                    // A push is never compared with the one before it, whose run may have failed
                    // or been replaced in the queue: "nothing to do" would then hide work that
                    // never passed. A branch is compared with main, so its checks cover all of
                    // it; where main has moved on, that also holds main's changes, which can only
                    // run more. Main and tags are compared with their last commit that passed.
                    let base = if is_topic(&input.ref_name) {
                        tx.execute(
                            "SELECT head_sha FROM ci_checks WHERE ref_name = ?
                             ORDER BY head_seq DESC LIMIT 1",
                            Some(vec![param_text(CONFIG_BRANCH)]),
                        )
                        .await?
                    } else {
                        tx.execute(
                            "SELECT head_sha FROM ci_runs
                             WHERE ref_name = ? AND project_name = ? AND pipeline_name = ?
                               AND trigger_kind = 'push' AND host_seq < ?
                               AND state IN ('passed', 'passed_no_work')
                             ORDER BY host_seq DESC LIMIT 1",
                            Some(vec![
                                param_text(input.ref_name.as_str()),
                                param_text(input.project_name.as_str()),
                                param_text(input.pipeline_name.as_str()),
                                param_integer(input.host_seq),
                            ]),
                        )
                        .await?
                    };
                    let base_sha = base.rows.first().map(|row| text(row, 0)).transpose()?;
                    let no_base_reason = base_sha.is_none().then(|| {
                        if is_zero_sha(&input.old_sha) {
                            "new_ref".to_owned()
                        } else {
                            "never_passed".to_owned()
                        }
                    });

                    let marked = is_marked(&tx, &input.ref_name).await?;
                    let trust_tier = push_trust_tier(&input.ref_name, marked);
                    let now = now_ms();
                    // Check existing ci_checks head_seq for out-of-order protection.
                    let check_row = tx
                        .execute(
                            "SELECT head_seq, head_sha, active_run_id FROM ci_checks
                             WHERE ref_name = ? AND project_name = ? AND pipeline_name = ?",
                            Some(vec![
                                param_text(input.ref_name.as_str()),
                                param_text(input.project_name.as_str()),
                                param_text(input.pipeline_name.as_str()),
                            ]),
                        )
                        .await?;
                    let is_out_of_order = check_row
                        .rows
                        .first()
                        .map(|row| integer(row, 0).map(|seq| input.host_seq <= seq))
                        .transpose()?
                        .unwrap_or(false);

                    let run_id = format!("run_{}", ulid::Ulid::new().to_string().to_lowercase());
                    if is_out_of_order {
                        // Record the superseded run for auditability, NEVER regress ci_checks or dispatch.
                        tx.execute(
                            "INSERT INTO ci_runs (
                                run_id, repo_id, dedupe_key, trigger_kind, ref_name, host_seq,
                                head_sha, base_sha, no_base_reason, project_name, project_root,
                                pipeline_name, policy_revision, runner_image, cuenv_pin,
                                trust_tier, deadline_secs, state, latest_attempt,
                                created_at_ms, updated_at_ms, requested_by
                             ) VALUES (?, ?, ?, 'push', ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'superseded', 0, ?, ?, NULL)",
                            Some(vec![
                                param_text(run_id.as_str()),
                                param_text(repo_id.as_str()),
                                param_text(dedupe_key.as_str()),
                                param_text(input.ref_name.as_str()),
                                param_integer(input.host_seq),
                                param_text(head_sha.as_str()),
                                param_optional_text(base_sha.clone()),
                                param_optional_text(no_base_reason.clone()),
                                param_text(input.project_name.as_str()),
                                param_text(input.project_root.as_str()),
                                param_text(input.pipeline_name.as_str()),
                                param_text(DEFAULT_POLICY_REVISION),
                                param_text(runner_image.as_str()),
                                param_text(cuenv_pin.as_str()),
                                param_text(trust_tier),
                                param_integer(i64::try_from(deadline_secs)?),
                                param_integer(now),
                                param_integer(now),
                            ]),
                        )
                        .await?;
                        append(
                            &tx,
                            &source,
                            "ci.run.created",
                            json!({
                                "run_id": run_id,
                                "repo_id": repo_id,
                                "trigger_kind": "push",
                                "ref_name": input.ref_name,
                                "host_seq": input.host_seq,
                                "head_sha": head_sha,
                                "project_name": input.project_name,
                                "pipeline_name": input.pipeline_name,
                                "state": "superseded",
                            }),
                        )
                        .await?;
                        Self::append_run_snapshot(&tx, &source, &run_id).await?;
                        return Ok((Self::load_run_detail_tx(&tx, &run_id).await?, true));
                    }

                    // Mark older queued runs/attempts for the same check key as superseded, but for
                    // what a person started: they chose it, and may have chosen its inputs.
                    let superseded = tx
                        .execute(
                            "SELECT run_id FROM ci_runs
                             WHERE state = 'queued' AND ref_name = ? AND project_name = ?
                               AND pipeline_name = ? AND (trigger_kind = 'push' OR origin = 'schedule')",
                            Some(vec![
                                param_text(input.ref_name.as_str()),
                                param_text(input.project_name.as_str()),
                                param_text(input.pipeline_name.as_str()),
                            ]),
                        )
                        .await?
                        .rows
                        .iter()
                        .map(|row| text(row, 0))
                        .collect::<Result<Vec<_>>>()?;
                    tx.execute(
                        "UPDATE ci_attempts SET state = 'superseded', updated_at_ms = ?
                         WHERE state = 'queued' AND run_id IN (
                             SELECT run_id FROM ci_runs
                             WHERE ref_name = ? AND project_name = ? AND pipeline_name = ?
                               AND (trigger_kind = 'push' OR origin = 'schedule')
                         )",
                        Some(vec![
                            param_integer(now),
                            param_text(input.ref_name.as_str()),
                            param_text(input.project_name.as_str()),
                            param_text(input.pipeline_name.as_str()),
                        ]),
                    )
                    .await?;
                    tx.execute(
                        "UPDATE ci_runs SET state = 'superseded', updated_at_ms = ?
                         WHERE state = 'queued' AND ref_name = ? AND project_name = ? AND pipeline_name = ?
                           AND (trigger_kind = 'push' OR origin = 'schedule')",
                        Some(vec![
                            param_integer(now),
                            param_text(input.ref_name.as_str()),
                            param_text(input.project_name.as_str()),
                            param_text(input.pipeline_name.as_str()),
                        ]),
                    )
                    .await?;

                    let attempt_id =
                        format!("att_{}", ulid::Ulid::new().to_string().to_lowercase());
                    let lease_token = generate_lease_token()?;

                    tx.execute(
                        "INSERT INTO ci_runs (
                            run_id, repo_id, dedupe_key, trigger_kind, ref_name, host_seq,
                            head_sha, base_sha, no_base_reason, project_name, project_root,
                            pipeline_name, policy_revision, runner_image, cuenv_pin,
                            trust_tier, deadline_secs, state, latest_attempt,
                            created_at_ms, updated_at_ms, requested_by, inputs
                         ) VALUES (?, ?, ?, 'push', ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'queued', 1, ?, ?, NULL, ?)",
                        Some(vec![
                            param_text(run_id.as_str()),
                            param_text(repo_id.as_str()),
                            param_text(dedupe_key.as_str()),
                            param_text(input.ref_name.as_str()),
                            param_integer(input.host_seq),
                            param_text(head_sha.as_str()),
                            param_optional_text(base_sha.clone()),
                            param_optional_text(no_base_reason.clone()),
                            param_text(input.project_name.as_str()),
                            param_text(input.project_root.as_str()),
                            param_text(input.pipeline_name.as_str()),
                            param_text(DEFAULT_POLICY_REVISION),
                            param_text(runner_image.as_str()),
                            param_text(cuenv_pin.as_str()),
                            param_text(trust_tier),
                            param_integer(i64::try_from(deadline_secs)?),
                            param_integer(now),
                            param_integer(now),
                            param_optional_text(inputs_to_store(&input.inputs)),
                        ]),
                    )
                    .await?;

                    tx.execute(
                        "INSERT INTO ci_attempts (
                            attempt_id, run_id, repo_id, attempt_number, state,
                            lease_token, lease_expires_at_ms, created_at_ms, updated_at_ms
                         ) VALUES (?, ?, ?, 1, 'queued', ?, 0, ?, ?)",
                        Some(vec![
                            param_text(attempt_id.as_str()),
                            param_text(run_id.as_str()),
                            param_text(repo_id.as_str()),
                            param_text(lease_token.as_str()),
                            param_integer(now),
                            param_integer(now),
                        ]),
                    )
                    .await?;

                    tx.execute(
                        "INSERT INTO ci_checks (
                            ref_name, project_name, pipeline_name, repo_id, head_sha, head_seq,
                            active_run_id, active_attempt_id, active_attempt_number, state,
                            advisory, report_object_key, summary, updated_at_ms
                         ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, 1, 'queued', 1, NULL, NULL, ?)
                         ON CONFLICT (ref_name, project_name, pipeline_name) DO UPDATE SET
                            head_sha = excluded.head_sha,
                            head_seq = excluded.head_seq,
                            active_run_id = excluded.active_run_id,
                            active_attempt_id = excluded.active_attempt_id,
                            active_attempt_number = excluded.active_attempt_number,
                            state = excluded.state,
                            advisory = 1,
                            report_object_key = NULL,
                            summary = NULL,
                            updated_at_ms = excluded.updated_at_ms
                         WHERE excluded.head_seq > ci_checks.head_seq",
                        Some(vec![
                            param_text(input.ref_name.as_str()),
                            param_text(input.project_name.as_str()),
                            param_text(input.pipeline_name.as_str()),
                            param_text(repo_id.as_str()),
                            param_text(head_sha.as_str()),
                            param_integer(input.host_seq),
                            param_text(run_id.as_str()),
                            param_text(attempt_id.as_str()),
                            param_integer(now),
                        ]),
                    )
                    .await?;

                    append(
                        &tx,
                        &source,
                        "ci.run.created",
                        json!({
                            "run_id": run_id,
                            "repo_id": repo_id,
                            "trigger_kind": "push",
                            "ref_name": input.ref_name,
                            "host_seq": input.host_seq,
                            "head_sha": head_sha,
                            "project_name": input.project_name,
                            "pipeline_name": input.pipeline_name,
                            "state": "queued",
                        }),
                    )
                    .await?;

                    append(
                        &tx,
                        &source,
                        "ci.check.updated",
                        json!({
                            "repo_id": repo_id,
                            "ref_name": input.ref_name,
                            "project_name": input.project_name,
                            "pipeline_name": input.pipeline_name,
                            "head_sha": head_sha,
                            "head_seq": input.host_seq,
                            "run_id": run_id,
                            "attempt_id": attempt_id,
                            "state": "queued",
                            "advisory": true,
                        }),
                    )
                    .await?;

                    for older in &superseded {
                        Self::append_run_snapshot(&tx, &source, older).await?;
                    }
                Self::append_run_snapshot(&tx, &source, &run_id).await?;
                Ok((Self::load_run_detail_tx(&tx, &run_id).await?, true))
            })
            .await?;

        if created_new {
            self.outbox.flush_later(ctx, SubscriberSource::Forge);
        }
        Ok((detail, created_new))
    }

    /// Cancels a run's queued attempt, and marks one that is in flight for its backend to stop.
    /// Answers whether the run exists and whether [`Self::reconcile_cancelling`] has work.
    async fn mark_cancelled(
        &self,
        ctx: &Ctx<Self>,
        run_id: &str,
        reason: &str,
    ) -> Result<(bool, bool)> {
        let source = self.source();
        let repo_id = self.repo_id.clone();
        let run_id = run_id.to_owned();
        let reason = reason.to_owned();
        crate::sql::run_tx(ctx.sql(), "cancel_ci_run", move |tx| async move {
            let run_rows = tx
                .execute(
                    "SELECT ref_name, project_name, pipeline_name, head_sha, latest_attempt
                             FROM ci_runs WHERE run_id = ?",
                    Some(vec![param_text(run_id.as_str())]),
                )
                .await?;
            let Some(row) = run_rows.rows.first() else {
                return Ok((false, false));
            };
            let ref_name = text(row, 0)?;
            let project_name = text(row, 1)?;
            let pipeline_name = text(row, 2)?;
            let head_sha = text(row, 3)?;
            let latest = u32::try_from(integer(row, 4)?.max(0))?;
            let now = now_ms();

            let cancelled_queued = tx
                .execute(
                    "UPDATE ci_attempts
                             SET state = 'cancelled', summary = ?, failure_reason = ?,
                                 completed_at_ms = ?, updated_at_ms = ?
                             WHERE run_id = ? AND state = 'queued'",
                    Some(vec![
                        param_text(reason.as_str()),
                        param_text(reason.as_str()),
                        param_integer(now),
                        param_integer(now),
                        param_text(run_id.as_str()),
                    ]),
                )
                .await?;

            let cancelling_inflight = tx
                .execute(
                    "UPDATE ci_attempts
                             SET state = 'cancelling', summary = ?, failure_reason = ?,
                                 updated_at_ms = ?
                             WHERE run_id = ? AND state IN ('dispatching', 'running')",
                    Some(vec![
                        param_text(reason.as_str()),
                        param_text(reason.as_str()),
                        param_integer(now),
                        param_text(run_id.as_str()),
                    ]),
                )
                .await?;

            if cancelled_queued.changes > 0 && cancelling_inflight.changes == 0 {
                tx.execute(
                    "UPDATE ci_runs SET state = 'cancelled', updated_at_ms = ?
                             WHERE run_id = ?",
                    Some(vec![param_integer(now), param_text(run_id.as_str())]),
                )
                .await?;

                append(
                    &tx,
                    &source,
                    "ci.attempt.completed",
                    json!({
                        "repo_id": repo_id,
                        "run_id": run_id,
                        "attempt_number": latest,
                        "head_sha": head_sha,
                        "state": "cancelled",
                        "summary": reason,
                        "failure_reason": reason,
                    }),
                )
                .await?;

                let check_updated = tx
                    .execute(
                        "UPDATE ci_checks
                                 SET state = 'cancelled', summary = ?, updated_at_ms = ?
                                 WHERE ref_name = ? AND project_name = ? AND pipeline_name = ?
                                   AND head_sha = ? AND active_run_id = ?",
                        Some(vec![
                            param_text(reason.as_str()),
                            param_integer(now),
                            param_text(ref_name.as_str()),
                            param_text(project_name.as_str()),
                            param_text(pipeline_name.as_str()),
                            param_text(head_sha.as_str()),
                            param_text(run_id.as_str()),
                        ]),
                    )
                    .await?;
                if check_updated.changes == 1 {
                    append(
                        &tx,
                        &source,
                        "ci.check.updated",
                        json!({
                            "repo_id": repo_id,
                            "ref_name": ref_name,
                            "project_name": project_name,
                            "pipeline_name": pipeline_name,
                            "head_sha": head_sha,
                            "run_id": run_id,
                            "state": "cancelled",
                            "advisory": true,
                            "summary": reason,
                        }),
                    )
                    .await?;
                }
            }

            Self::append_run_snapshot(&tx, &source, &run_id).await?;
            Ok((true, cancelling_inflight.changes > 0))
        })
        .await
    }

    /// Cancels what a branch's or tag's older pushes still have to run, once it is deleted. A
    /// new push to a branch stops them as well; it replaces the queued ones itself. Main keeps
    /// what is running, because its image is still wanted.
    async fn cancel_outdated(&self, ctx: &Ctx<Self>, outdated: Outdated<'_>) -> Result<()> {
        let (states, reason) = if outdated.deleted {
            (
                "'queued', 'dispatching', 'running'",
                "its branch was deleted",
            )
        } else {
            ("'dispatching', 'running'", "superseded by a newer push")
        };
        let rows = ctx
            .sql()
            .query(
                &format!(
                    "SELECT DISTINCT r.run_id FROM ci_runs r
                     JOIN ci_attempts a ON a.run_id = r.run_id
                     WHERE r.ref_name = ? AND r.trigger_kind = 'push' AND r.host_seq < ?
                       AND a.state IN ({states})"
                ),
                Some(vec![
                    param_text(outdated.ref_name),
                    param_integer(outdated.before),
                ]),
            )
            .await?;
        for row in &rows.rows {
            self.mark_cancelled(ctx, &text(row, 0)?, reason).await?;
        }
        if !rows.rows.is_empty() {
            self.outbox.flush_later(ctx, SubscriberSource::Forge);
        }
        Ok(())
    }

    /// Keeps, in the order of the repository's log, which refs CI must not trust.
    async fn mark_ref(&self, ctx: &Ctx<Self>, ref_name: &str, mark: RefMark) -> Result<()> {
        let statement = match mark {
            RefMark::Clear => "DELETE FROM ci_untrusted_refs WHERE ref_name = ?",
            RefMark::Set => "INSERT OR IGNORE INTO ci_untrusted_refs (ref_name) VALUES (?)",
            RefMark::Keep => return Ok(()),
        };
        ctx.sql()
            .execute(statement, Some(vec![param_text(ref_name)]))
            .await?;
        Ok(())
    }

    /// What pushes to `ref_name` that the ledger has yet to read make of its mark.
    async fn unread_mark(&self, ctx: &Ctx<Self>, ref_name: &str) -> Result<RefMark> {
        let read = ctx
            .sql()
            .query(
                "SELECT last_repo_event_seq FROM ci_ingest_cursor WHERE id = 1",
                None,
            )
            .await?;
        let mut after = match read.rows.first() {
            Some(row) => u64::try_from(integer(row, 0)?)?,
            None => 0,
        };
        let repo = repo_handle(&ctx.client()?, &self.repo_id, self.pool(ctx))?;
        let mut mark = RefMark::Keep;
        loop {
            let events = repo.send(ReadEvents { after, limit: 500 }).await?;
            let Some(last) = events.last() else {
                return Ok(mark);
            };
            after = last.seq;
            for event in &events {
                if event.kind == "ref.updated" && event.data["ref_name"] == ref_name {
                    mark = mark.then(RefMark::of(&event.data));
                }
            }
        }
    }

    async fn reconcile_repo_events(&self, ctx: &Ctx<Self>) -> Result<(u32, u32)> {
        let Ok(client) = ctx.client() else {
            return Ok((0, 0));
        };
        let repo = repo_handle(&client, &self.repo_id, self.pool(ctx))?;
        let allowed = self.is_repo_allowed(false)?;

        let cursor_rows = ctx
            .sql()
            .query(
                "SELECT last_repo_event_seq FROM ci_ingest_cursor WHERE id = 1",
                None,
            )
            .await?;
        let mut cursor = cursor_rows
            .rows
            .first()
            .map(|r| integer(r, 0).map(|v| u64::try_from(v.max(0)).unwrap_or(0)))
            .transpose()?
            .unwrap_or(0);

        let mut scanned = 0_u32;
        let mut ingested = 0_u32;

        loop {
            let events = repo
                .send(ReadEvents {
                    after: cursor,
                    limit: 500,
                })
                .await?;
            if events.is_empty() {
                break;
            }

            let projects = if allowed {
                match repo.send(ListProjects {}).await {
                    Ok(list) if !list.is_empty() => list
                        .into_iter()
                        .map(|p| (p.name.clone(), p.root.clone(), Pipelines::of(p)))
                        .collect::<Vec<_>>(),
                    _ => vec![(
                        DEFAULT_PROJECT_NAME.to_owned(),
                        DEFAULT_PROJECT_ROOT.to_owned(),
                        Pipelines::fallback(),
                    )],
                }
            } else {
                Vec::new()
            };

            for envelope in &events {
                scanned += 1;
                cursor = cursor.max(envelope.seq);
                if envelope.kind == "projects.indexed" && allowed {
                    ingested += self.start_found_pipelines(ctx, &projects).await?;
                    self.report_skipped_pipelines(ctx, &envelope.data).await?;
                    continue;
                }
                if envelope.kind != "ref.updated" {
                    continue;
                }
                let Some(ref_name) = envelope.data.get("ref_name").and_then(|v| v.as_str()) else {
                    continue;
                };
                let Some(new_sha) = envelope.data.get("new").and_then(|v| v.as_str()) else {
                    continue;
                };
                self.mark_ref(ctx, ref_name, RefMark::of(&envelope.data))
                    .await?;
                if !allowed || !runs_ci(ref_name) {
                    continue;
                }
                let deleted = is_zero_sha(new_sha);
                let old_sha = envelope
                    .data
                    .get("old")
                    .and_then(|v| v.as_str())
                    .unwrap_or("0000000000000000000000000000000000000000");
                let host_seq = envelope
                    .data
                    .get("host_seq")
                    .and_then(|v| v.as_i64())
                    .unwrap_or_else(|| i64::try_from(envelope.seq).unwrap_or(i64::MAX));
                if ref_name == CONFIG_BRANCH && !deleted {
                    self.remember_main(ctx, new_sha, host_seq).await?;
                }

                if deleted || is_topic(ref_name) {
                    self.cancel_outdated(
                        ctx,
                        Outdated {
                            ref_name,
                            before: host_seq,
                            deleted,
                        },
                    )
                    .await?;
                }
                if deleted {
                    continue;
                }
                let pushed = PushedRef {
                    ref_name,
                    old_sha,
                    new_sha,
                    host_seq,
                };
                ingested += self.start_pipelines(ctx, pushed, &projects).await?;
            }

            let now = now_ms();
            let cursor_i64 = i64::try_from(cursor)?;
            ctx.sql()
                .execute(
                    "INSERT INTO ci_ingest_cursor (id, last_repo_event_seq, updated_at_ms)
                     VALUES (1, ?, ?)
                     ON CONFLICT (id) DO UPDATE SET
                        last_repo_event_seq = MAX(ci_ingest_cursor.last_repo_event_seq, excluded.last_repo_event_seq),
                        updated_at_ms = excluded.updated_at_ms",
                    Some(vec![param_integer(cursor_i64), param_integer(now)]),
                )
                .await?;
        }

        Ok((scanned, ingested))
    }

    /// Queues a run of each pipeline that a push triggers, and says how many are new. One that
    /// has a run for this push already gets no other.
    async fn start_pipelines(
        &self,
        ctx: &Ctx<Self>,
        pushed: PushedRef<'_>,
        projects: &[(String, String, Pipelines)],
    ) -> Result<u32> {
        let mut started = 0;
        for (project_name, project_root, pipelines) in projects {
            for pipeline_name in pipelines.on(pushed.ref_name) {
                let (_, created) = self
                    .ingest_push_run(
                        ctx,
                        IngestRefUpdate {
                            host_seq: pushed.host_seq,
                            ref_name: pushed.ref_name.to_owned(),
                            old_sha: pushed.old_sha.to_owned(),
                            new_sha: pushed.new_sha.to_owned(),
                            project_name: project_name.clone(),
                            project_root: project_root.clone(),
                            pipeline_name: pipeline_name.clone(),
                            inputs: pipelines.defaults(pipeline_name),
                        },
                    )
                    .await?;
                if created {
                    started += 1;
                }
            }
        }
        Ok(started)
    }

    /// Starts what the default branch's newest commit triggers in `projects`, once they have been
    /// read anew. The push itself was read before that, with the projects of the commit before it,
    /// so a pipeline that it adds, or lets run on the default branch, has no run yet.
    async fn start_found_pipelines(
        &self,
        ctx: &Ctx<Self>,
        projects: &[(String, String, Pipelines)],
    ) -> Result<u32> {
        let head = ctx
            .sql()
            .query("SELECT sha, host_seq FROM ci_main_head WHERE id = 1", None)
            .await?;
        let Some(row) = head.rows.first() else {
            return Ok(0);
        };
        let sha = text(row, 0)?;
        let pushed = PushedRef {
            ref_name: CONFIG_BRANCH,
            old_sha: "",
            new_sha: &sha,
            host_seq: integer(row, 1)?,
        };
        self.start_pipelines(ctx, pushed, projects).await
    }

    /// Keeps where the default branch's newest commit is in the host's log.
    async fn remember_main(&self, ctx: &Ctx<Self>, sha: &str, host_seq: i64) -> Result<()> {
        ctx.sql()
            .execute(
                "INSERT INTO ci_main_head (id, sha, host_seq) VALUES (1, ?, ?)
                 ON CONFLICT (id) DO UPDATE SET sha = excluded.sha, host_seq = excluded.host_seq
                 WHERE excluded.host_seq > ci_main_head.host_seq",
                Some(vec![param_text(sha), param_integer(host_seq)]),
            )
            .await?;
        Ok(())
    }

    /// Fails a check on the default branch's commit for each pipeline that project discovery
    /// (`projects.indexed`) had to skip there. Without it nobody would see that it never runs. The
    /// check needs no machine. A commit that is no longer the newest gets none: the newest one's
    /// own discovery reports what is still skipped.
    async fn report_skipped_pipelines(
        &self,
        ctx: &Ctx<Self>,
        indexed: &serde_json::Value,
    ) -> Result<()> {
        let Some(skipped) = indexed.get("skippedPipelines") else {
            return Ok(());
        };
        let skipped: Vec<SkippedPipeline> = serde_json::from_value(skipped.clone())?;
        let sha = indexed["sha"].as_str().unwrap_or_default();
        let head = ctx
            .sql()
            .query(
                "SELECT host_seq FROM ci_main_head WHERE sha = ?",
                Some(vec![param_text(sha)]),
            )
            .await?;
        let Some(host_seq) = head.rows.first().map(|row| integer(row, 0)).transpose()? else {
            return Ok(());
        };
        for SkippedPipeline {
            project,
            root,
            pipeline,
            reason,
        } in skipped
        {
            let (run, _) = self
                .ingest_push_run(
                    ctx,
                    IngestRefUpdate {
                        host_seq,
                        ref_name: CONFIG_BRANCH.to_owned(),
                        old_sha: String::new(),
                        new_sha: sha.to_owned(),
                        project_name: project,
                        project_root: root,
                        pipeline_name: pipeline,
                        inputs: BTreeMap::new(),
                    },
                )
                .await?;
            let Some(run) = run.map(|detail| detail.run) else {
                continue;
            };
            // Also one that an interrupted attempt at this left queued.
            let queued = self.load_attempts_by_state(ctx, "queued").await?;
            for attempt in queued.iter().filter(|a| a.run_id == run.run_id) {
                let outcome = AttemptOutcome::Failed {
                    exit_code: 1,
                    summary: reason.clone(),
                };
                self.commit_attempt_outcome(ctx, attempt, outcome, None, None, None, None)
                    .await?;
            }
        }
        Ok(())
    }

    async fn reconcile_dispatching(&self, ctx: &Ctx<Self>) -> Result<u32> {
        let backend = services()?.ci_runner.clone();
        let attempts = self.load_attempts_by_state(ctx, "dispatching").await?;
        let mut count = 0_u32;

        for attempt in attempts {
            count += 1;
            // Crash recovery invariant: ALWAYS check `find_by_attempt` before retrying or failing!
            match backend.find_by_attempt(&attempt.attempt_id).await {
                Ok(Some(handle)) => {
                    self.mark_attempt_running(ctx, &attempt, &handle.instance_id)
                        .await?;
                }
                Ok(None) => {
                    if now_ms() >= attempt.lease_expires_at_ms {
                        self.commit_attempt_outcome(
                            ctx,
                            &attempt,
                            AttemptOutcome::InfraError {
                                reason: "dispatch lease expired before runner instance was found"
                                    .to_owned(),
                            },
                            None,
                            None,
                            None,
                            None,
                        )
                        .await?;
                        self.release_slot(ctx, &attempt.lease_token).await;
                    } else {
                        let Some(req) = self.build_create_request(ctx, &attempt).await else {
                            continue;
                        };
                        match backend.create(&req).await {
                            Ok(handle) => {
                                self.mark_attempt_running(ctx, &attempt, &handle.instance_id)
                                    .await?;
                            }
                            Err(BackendError::QuotaExceeded(msg)) => {
                                self.wait_for_machine(ctx, &attempt, &msg).await?;
                            }
                            Err(BackendError::Permanent(msg) | BackendError::NotFound(msg)) => {
                                self.commit_attempt_outcome(
                                    ctx,
                                    &attempt,
                                    AttemptOutcome::InfraError { reason: msg },
                                    None,
                                    None,
                                    None,
                                    None,
                                )
                                .await?;
                                self.release_slot(ctx, &attempt.lease_token).await;
                            }
                            Err(BackendError::Transient(msg)) => {
                                tracing::warn!(
                                    repo_id = %self.repo_id,
                                    attempt_id = %attempt.attempt_id,
                                    error = %msg,
                                    "retry create during dispatch reconciliation hit transient error"
                                );
                            }
                            Err(BackendError::Disabled) => {
                                self.commit_attempt_outcome(
                                    ctx,
                                    &attempt,
                                    AttemptOutcome::InfraError {
                                        reason: "CI runner backend is disabled".to_owned(),
                                    },
                                    None,
                                    None,
                                    None,
                                    None,
                                )
                                .await?;
                                self.release_slot(ctx, &attempt.lease_token).await;
                            }
                        }
                    }
                }
                Err(error) => {
                    tracing::warn!(
                        repo_id = %self.repo_id,
                        attempt_id = %attempt.attempt_id,
                        %error,
                        "find_by_attempt failed during crash recovery; will retry"
                    );
                }
            }
        }

        Ok(count)
    }

    async fn reconcile_cancelling(&self, ctx: &Ctx<Self>) -> Result<u32> {
        let backend = services()?.ci_runner.clone();
        let attempts = self.load_attempts_by_state(ctx, "cancelling").await?;
        let mut count = 0_u32;

        for attempt in attempts {
            count += 1;
            let instance_id = match &attempt.instance_id {
                Some(id) => Some(id.clone()),
                None => backend
                    .find_by_attempt(&attempt.attempt_id)
                    .await
                    .ok()
                    .flatten()
                    .map(|h| h.instance_id),
            };
            if let Some(id) = &instance_id
                && let Err(error) = backend.cancel(id).await
            {
                tracing::warn!(
                    repo_id = %self.repo_id,
                    attempt_id = %attempt.attempt_id,
                    instance_id = %id,
                    %error,
                    "cancel failed during cancelling reconciliation; will track reap"
                );
            }
            let reason = attempt
                .failure_reason
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "attempt cancelled".to_owned());
            self.commit_attempt_outcome(
                ctx,
                &attempt,
                AttemptOutcome::Cancelled { reason },
                None,
                None,
                None,
                None,
            )
            .await?;
            self.reap_and_release(
                ctx,
                instance_id.as_deref(),
                &attempt.attempt_id,
                &attempt.lease_token,
            )
            .await;
        }

        Ok(count)
    }

    async fn reconcile_running(&self, ctx: &Ctx<Self>) -> Result<u32> {
        let backend = services()?.ci_runner.clone();
        let attempts = self.load_attempts_by_state(ctx, "running").await?;
        let mut completed = 0_u32;

        for attempt in attempts {
            let Some(instance_id) = attempt.instance_id.as_deref() else {
                self.commit_attempt_outcome(
                    ctx,
                    &attempt,
                    AttemptOutcome::InfraError {
                        reason: "running attempt missing instance_id".to_owned(),
                    },
                    None,
                    None,
                    None,
                    None,
                )
                .await?;
                self.release_slot(ctx, &attempt.lease_token).await;
                completed += 1;
                continue;
            };

            let now = now_ms();
            let dispatched_at = attempt.dispatched_at_ms.unwrap_or(now);
            let deadline_ms = i64::try_from(attempt.deadline_secs)
                .unwrap_or(900)
                .saturating_mul(1000);
            if now >= dispatched_at.saturating_add(deadline_ms) {
                self.publish_runner_log(
                    ctx,
                    backend.as_ref(),
                    &attempt,
                    instance_id,
                    LogRead::Deadline,
                )
                .await;
                let _ = backend.cancel(instance_id).await;
                self.commit_attempt_outcome(
                    ctx,
                    &attempt,
                    AttemptOutcome::TimedOut {
                        reason: format!("attempt exceeded {}s deadline", attempt.deadline_secs),
                    },
                    None,
                    None,
                    None,
                    None,
                )
                .await?;
                self.reap_and_release(
                    ctx,
                    Some(instance_id),
                    &attempt.attempt_id,
                    &attempt.lease_token,
                )
                .await;
                completed += 1;
                continue;
            }

            // A runner that has sent nothing for a while: show its own log, so the build is
            // never a blank page while it runs.
            if attempt.events_seq == 0
                && now >= dispatched_at.saturating_add(SILENT_RUNNER_MS)
                && attempt
                    .runner_log_read_at_ms
                    .is_none_or(|at| now >= at.saturating_add(SILENT_RUNNER_REREAD_MS))
            {
                self.publish_runner_log(
                    ctx,
                    backend.as_ref(),
                    &attempt,
                    instance_id,
                    LogRead::Silent,
                )
                .await;
            }

            // Renew lease if nearing expiry; abort/cancel attempt if the lease was lost or
            // expired so we never violate `max_concurrent`.
            if attempt.lease_expires_at_ms.saturating_sub(now) <= LEASE_RENEW_MARGIN_MS {
                match self.renew_slot(ctx, &attempt).await {
                    RenewOutcome::Renewed => {}
                    RenewOutcome::Lost => {
                        tracing::warn!(
                            repo_id = %self.repo_id,
                            attempt_id = %attempt.attempt_id,
                            instance_id = %instance_id,
                            "concurrency lease lost in CiControl; cancelling attempt"
                        );
                        let _ = backend.cancel(instance_id).await;
                        self.commit_attempt_outcome(
                            ctx,
                            &attempt,
                            AttemptOutcome::InfraError {
                                reason: "concurrency lease lost or expired; attempt cancelled"
                                    .to_owned(),
                            },
                            None,
                            None,
                            None,
                            None,
                        )
                        .await?;
                        self.reap_and_release(
                            ctx,
                            Some(instance_id),
                            &attempt.attempt_id,
                            &attempt.lease_token,
                        )
                        .await;
                        completed += 1;
                        continue;
                    }
                    RenewOutcome::Error(error) => {
                        tracing::warn!(
                            repo_id = %self.repo_id,
                            attempt_id = %attempt.attempt_id,
                            %error,
                            "failed to renew concurrency lease"
                        );
                        if now >= attempt.lease_expires_at_ms {
                            let _ = backend.cancel(instance_id).await;
                            self.commit_attempt_outcome(
                                ctx,
                                &attempt,
                                AttemptOutcome::InfraError {
                                    reason: format!(
                                        "concurrency lease expired during renewal failure: {error}"
                                    ),
                                },
                                None,
                                None,
                                None,
                                None,
                            )
                            .await?;
                            self.reap_and_release(
                                ctx,
                                Some(instance_id),
                                &attempt.attempt_id,
                                &attempt.lease_token,
                            )
                            .await;
                            completed += 1;
                            continue;
                        }
                    }
                }
            }

            let Some(launch_req) = self.build_create_request(ctx, &attempt).await else {
                continue;
            };
            match backend.observe(instance_id, Some(&launch_req)).await {
                Ok(obs) => match obs.phase {
                    InstancePhase::Pending | InstancePhase::Running => {}
                    InstancePhase::Lost { reason } => {
                        self.commit_attempt_outcome(
                            ctx,
                            &attempt,
                            AttemptOutcome::InfraError { reason },
                            None,
                            None,
                            None,
                            None,
                        )
                        .await?;
                        backend.ack_result(instance_id).await;
                        self.reap_and_release(
                            ctx,
                            Some(instance_id),
                            &attempt.attempt_id,
                            &attempt.lease_token,
                        )
                        .await;
                        completed += 1;
                    }
                    InstancePhase::Exited {
                        exit_code,
                        report_bytes,
                        timed_out,
                        cancelled,
                        infra_error,
                        diagnostics,
                    } => {
                        let (report_key, report_sha) = if diagnostics.report_oversized {
                            (None, None)
                        } else {
                            match report_bytes.as_deref() {
                                Some(bytes)
                                    if !bytes.is_empty() && bytes.len() <= MAX_REPORT_BYTES =>
                                {
                                    self.store_report_bytes(&attempt, bytes).await?
                                }
                                _ => (None, None),
                            }
                        };

                        let outcome = if diagnostics.report_oversized
                            && exit_code == 0
                            && !timed_out
                            && !cancelled
                            && infra_error.is_none()
                        {
                            AttemptOutcome::ReportInvalid {
                                reason: diagnostics.report_error.clone().unwrap_or_else(|| {
                                    format!("CI report exceeded maximum {MAX_REPORT_BYTES} bytes")
                                }),
                            }
                        } else {
                            classify_exit(
                                exit_code,
                                report_bytes.as_deref(),
                                timed_out,
                                cancelled,
                                infra_error,
                                ExpectedReportContext {
                                    run_id: &attempt.run_id,
                                    attempt_id: &attempt.attempt_id,
                                    head_sha: &attempt.head_sha,
                                    base_sha: attempt.base_sha.as_deref(),
                                    no_base_reason: attempt.no_base_reason.as_deref(),
                                    project_name: &attempt.project_name,
                                    pipeline_name: &attempt.pipeline_name,
                                },
                            )
                        };

                        // Persist report to S3 and commit SQLite BEFORE acking/reaping the
                        // backend so transient persistence errors never lose a completed result.
                        self.commit_attempt_outcome(
                            ctx,
                            &attempt,
                            outcome,
                            Some(exit_code),
                            report_key,
                            report_sha,
                            Some(&diagnostics),
                        )
                        .await?;
                        backend.ack_result(instance_id).await;
                        self.reap_and_release(
                            ctx,
                            Some(instance_id),
                            &attempt.attempt_id,
                            &attempt.lease_token,
                        )
                        .await;
                        completed += 1;
                    }
                },
                Err(BackendError::NotFound(msg)) => {
                    self.commit_attempt_outcome(
                        ctx,
                        &attempt,
                        AttemptOutcome::InfraError {
                            reason: format!("runner instance disappeared: {msg}"),
                        },
                        None,
                        None,
                        None,
                        None,
                    )
                    .await?;
                    backend.ack_result(instance_id).await;
                    self.reap_and_release(
                        ctx,
                        Some(instance_id),
                        &attempt.attempt_id,
                        &attempt.lease_token,
                    )
                    .await;
                    completed += 1;
                }
                Err(error) => {
                    tracing::warn!(
                        repo_id = %self.repo_id,
                        attempt_id = %attempt.attempt_id,
                        %error,
                        "observe failed; will retry on next reconcile"
                    );
                }
            }
        }

        Ok(completed)
    }

    /// Whether the repository's builds wait until it has its new address.
    async fn is_held(&self, ctx: &Ctx<Self>) -> Result<bool> {
        let held = ctx.sql().query("SELECT 1 FROM ci_held", None).await?;
        Ok(!held.rows.is_empty())
    }

    async fn hold_builds(&self, ctx: &Ctx<Self>, hold: Option<bool>) -> Result<u32> {
        // Nothing starts between the hold and the count.
        let _driving = self.driving.lock().await;
        match hold {
            Some(true) => {
                ctx.sql()
                    .execute("INSERT OR IGNORE INTO ci_held (id) VALUES (1)", None)
                    .await?;
            }
            Some(false) => {
                ctx.sql().execute("DELETE FROM ci_held", None).await?;
                self.ensure_reconcile_at(ctx, now_ms()).await?;
            }
            None => {}
        }
        let running = ctx
            .sql()
            .query(
                "SELECT COUNT(*) FROM ci_attempts
                 WHERE state IN ('dispatching', 'running', 'cancelling')",
                None,
            )
            .await?;
        let running = running
            .rows
            .first()
            .map(|row| integer(row, 0))
            .transpose()?;
        Ok(u32::try_from(running.unwrap_or(0))?)
    }

    async fn dispatch_queued(&self, ctx: &Ctx<Self>) -> Result<Dispatched> {
        let backend = services()?.ci_runner.clone();
        let mut dispatched = Dispatched::default();
        if backend.name() == "disabled" {
            return Ok(dispatched);
        }
        let Ok(client) = ctx.client() else {
            return Ok(dispatched);
        };
        let control = ci_control_handle(&client)?;
        let attempts = self.load_attempts_by_state(ctx, "queued").await?;
        if attempts.is_empty() || self.is_held(ctx).await? {
            return Ok(dispatched);
        }
        if now_ms() < self.no_machine_until.load(Ordering::Acquire) {
            dispatched.held = u32::try_from(attempts.len())?;
            return Ok(dispatched);
        }
        let native = match self.native_pipelines(ctx, &client).await {
            Ok(native) => native,
            Err(error) => {
                // Without them nobody knows which environment a run is for.
                tracing::warn!(
                    repo_id = %self.repo_id,
                    %error,
                    "the repository did not list its pipelines; its CI waits for the next reconcile"
                );
                return Ok(dispatched);
            }
        };

        let queued = attempts.len();
        for (place, mut attempt) in attempts.into_iter().enumerate() {
            if attempt.is_declared()
                && let Some(native) = &native
                && !native
                    .get(&attempt.project_name)
                    .is_some_and(|pipelines| pipelines.names.contains(&attempt.pipeline_name))
            {
                // Queued before pushes ran only the `tartan` pipelines: never start it.
                self.commit_attempt_outcome(
                    ctx,
                    &attempt,
                    AttemptOutcome::Cancelled {
                        reason: format!(
                            "{}/{} is not a pipeline that Tartan runs: its cuenv providers do not include \
                             tartan, or its name is not allowed",
                            attempt.project_name, attempt.pipeline_name
                        ),
                    },
                    None,
                    None,
                    None,
                    None,
                )
                .await?;
                continue;
            }
            let environment = native
                .as_ref()
                .and_then(|native| native.get(&attempt.project_name))
                .and_then(|pipelines| pipelines.environments.get(&attempt.pipeline_name));
            let clearance = match self.clear(ctx, &attempt, environment).await? {
                Cleared::Yes(clearance) => clearance,
                Cleared::Waits(reason) => {
                    self.record_hold(ctx, &attempt, environment, reason).await?;
                    dispatched.held += 1;
                    continue;
                }
                Cleared::Never(reason) => {
                    self.commit_attempt_outcome(
                        ctx,
                        &attempt,
                        AttemptOutcome::Cancelled { reason },
                        None,
                        None,
                        None,
                        None,
                    )
                    .await?;
                    continue;
                }
            };
            if let Some(environment) = &clearance.environment
                && attempt.is_main_push()
            {
                (attempt.base_sha, attempt.no_base_reason) =
                    self.deployed_base(ctx, &attempt, environment).await?;
            }
            // Before the slot, so that nothing is held while the repository can't answer.
            let Some(mut req) = self.build_create_request(ctx, &attempt).await else {
                break;
            };
            req.extra_hosts.clone_from(&clearance.hosts);
            let slot = control
                .send(AcquireCiSlot {
                    repo_id: self.repo_id.clone(),
                    run_id: attempt.run_id.clone(),
                    attempt_id: attempt.attempt_id.clone(),
                    lease_token: attempt.lease_token.clone(),
                    lease_ttl_ms: LEASE_TTL_MS,
                    pool: self.pool(ctx),
                })
                .await?;

            let expires_at_ms = match slot {
                SlotAcquireResult::Acquired { expires_at_ms } => expires_at_ms,
                SlotAcquireResult::AdmissionsDisabled | SlotAcquireResult::CapacityFull { .. } => {
                    break;
                }
            };

            // PERSIST-BEFORE-CREATE: commit `state = 'dispatching'`, `lease_token`, and
            // `lease_expires_at_ms` BEFORE invoking `backend.create`.
            let committed = self
                .mark_attempt_dispatching(ctx, &attempt, expires_at_ms, clearance)
                .await?;
            if !committed {
                // Attempt was concurrently superseded or cancelled before dispatch commit.
                self.release_slot(ctx, &attempt.lease_token).await;
                continue;
            }
            dispatched.started += 1;

            let creating = std::time::Instant::now();
            let created = backend.create(&req).await;
            let outcome = if created.is_ok() { "ok" } else { "error" };
            tartan_telemetry::metrics().ci_dispatch_duration.record(
                creating.elapsed().as_secs_f64(),
                &[tartan_telemetry::KeyValue::new("outcome", outcome)],
            );
            match created {
                Ok(handle) => {
                    self.mark_attempt_running(ctx, &attempt, &handle.instance_id)
                        .await?;
                }
                Err(BackendError::QuotaExceeded(msg)) => {
                    self.wait_for_machine(ctx, &attempt, &msg).await?;
                    // The others would be refused as well.
                    dispatched.held += u32::try_from(queued - place)?;
                    break;
                }
                Err(BackendError::Permanent(msg) | BackendError::NotFound(msg)) => {
                    self.commit_attempt_outcome(
                        ctx,
                        &attempt,
                        AttemptOutcome::InfraError { reason: msg },
                        None,
                        None,
                        None,
                        None,
                    )
                    .await?;
                    self.release_slot(ctx, &attempt.lease_token).await;
                }
                Err(BackendError::Transient(msg)) => {
                    // Ambiguous create: leave in `state = 'dispatching'` with `instance_id IS NULL`.
                    // Next reconcile will call `backend.find_by_attempt(attempt_id)` first!
                    tracing::warn!(
                        repo_id = %self.repo_id,
                        attempt_id = %attempt.attempt_id,
                        error = %msg,
                        "ambiguous runner create; leaving attempt in dispatching for find_by_attempt recovery"
                    );
                }
                Err(BackendError::Disabled) => {
                    self.commit_attempt_outcome(
                        ctx,
                        &attempt,
                        AttemptOutcome::InfraError {
                            reason: "CI runner backend is disabled".to_owned(),
                        },
                        None,
                        None,
                        None,
                        None,
                    )
                    .await?;
                    self.release_slot(ctx, &attempt.lease_token).await;
                }
            }
        }

        Ok(dispatched)
    }

    /// Whether `attempt` may start, and with what, in the environment its pipeline names.
    async fn clear(
        &self,
        ctx: &Ctx<Self>,
        attempt: &ActiveAttemptRow,
        environment: Option<&String>,
    ) -> Result<Cleared> {
        let Some(environment) = environment else {
            return Ok(Cleared::Yes(Clearance::default()));
        };
        if attempt.trust_tier == UNTRUSTED_TIER {
            return Ok(Cleared::Never(format!(
                "a run of untrusted work can't use {environment}"
            )));
        }
        if !attempt.is_declared() {
            return Ok(Cleared::Never(format!(
                "a run that was dispatched by hand can't use {environment}"
            )));
        }
        let start = RunStart {
            environment: environment.clone(),
            run: GatedRun {
                run_id: attempt.run_id.clone(),
                attempt_id: attempt.attempt_id.clone(),
                project: attempt.project_name.clone(),
                pipeline: attempt.pipeline_name.clone(),
                ref_name: attempt.ref_name.clone(),
                sha: attempt.head_sha.clone(),
            },
            attempt: attempt.attempt_number,
            requested_by: attempt.requested_by.clone(),
            in_flight: self.in_flight(ctx, environment).await?,
        };
        let repo = GatedRepo {
            id: &self.repo_id,
            pool: self.pool(ctx),
        };
        let answer = ask_run_gates(&ctx.client()?, &repo, &start).await;
        Ok(match answer {
            Ok(RunGateReply::Allow { hosts }) => Cleared::Yes(Clearance {
                environment: Some(start.environment),
                hosts,
            }),
            Ok(RunGateReply::Hold(reason)) => Cleared::Waits(reason),
            Ok(RunGateReply::Refuse(reason)) => Cleared::Never(reason),
            Err(error) => {
                tracing::warn!(
                    repo_id = %self.repo_id,
                    attempt_id = %attempt.attempt_id,
                    %error,
                    "could not ask who may start a run"
                );
                Cleared::Waits(format!("{environment} could not be checked"))
            }
        })
    }

    /// What a push to main is compared with in `environment`: its `base_sha`, or its
    /// `no_base_reason`. Chosen when the attempt may start, since the last commit that passed when
    /// it was pushed need not be what is deployed: another deploy may have been running then, or
    /// have stopped halfway. Reverting that one would look like nothing to do.
    async fn deployed_base(
        &self,
        ctx: &Ctx<Self>,
        attempt: &ActiveAttemptRow,
        environment: &str,
    ) -> Result<(Option<String>, Option<String>)> {
        let everything = |reason: &str| Ok((None, Some(reason.to_owned())));
        if attempt.attempt_number > 1 {
            // Whoever runs a deploy again wants it deployed, also when it is what is live.
            return everything("run_again");
        }
        let last = ctx
            .sql()
            .query(
                "SELECT a.state, r.ref_name, r.head_sha
                 FROM ci_attempts a JOIN ci_runs r ON r.run_id = a.run_id
                 WHERE a.environment = ? AND r.project_name = ? AND r.pipeline_name = ?
                   AND a.dispatched_at_ms IS NOT NULL AND a.state != 'passed_no_work'
                 ORDER BY a.dispatched_at_ms DESC, a.attempt_id DESC LIMIT 1",
                Some(vec![
                    param_text(environment),
                    param_text(attempt.project_name.as_str()),
                    param_text(attempt.pipeline_name.as_str()),
                ]),
            )
            .await?;
        let Some(row) = last.rows.first() else {
            return everything("never_deployed");
        };
        if text(row, 0)? != "passed" || text(row, 1)? != CONFIG_BRANCH {
            return everything("last_deploy_unclear");
        }
        Ok((Some(text(row, 2)?), None))
    }

    /// The attempts that started in `environment` and have not ended.
    async fn in_flight(&self, ctx: &Ctx<Self>, environment: &str) -> Result<Vec<GatedRun>> {
        let rows = ctx
            .sql()
            .query(
                "SELECT a.run_id, a.attempt_id, r.project_name, r.pipeline_name, r.ref_name,
                        r.head_sha
                 FROM ci_attempts a JOIN ci_runs r ON r.run_id = a.run_id
                 WHERE a.state IN ('dispatching', 'running', 'cancelling') AND a.environment = ?
                 ORDER BY a.created_at_ms, a.attempt_id",
                Some(vec![param_text(environment)]),
            )
            .await?;
        rows.rows
            .iter()
            .map(|row| {
                Ok(GatedRun {
                    run_id: text(row, 0)?,
                    attempt_id: text(row, 1)?,
                    project: text(row, 2)?,
                    pipeline: text(row, 3)?,
                    ref_name: text(row, 4)?,
                    sha: text(row, 5)?,
                })
            })
            .collect()
    }

    /// Shows on a queued attempt what it waits for. Says nothing when that is shown already.
    async fn record_hold(
        &self,
        ctx: &Ctx<Self>,
        attempt: &ActiveAttemptRow,
        environment: Option<&String>,
        reason: String,
    ) -> Result<()> {
        let source = self.source();
        let attempt_id = attempt.attempt_id.clone();
        let run_id = attempt.run_id.clone();
        let environment = environment.cloned();
        let changed = crate::sql::run_tx(ctx.sql(), "record_ci_hold", move |tx| async move {
            let updated = tx
                .execute(
                    "UPDATE ci_attempts SET environment = ?1, summary = ?2, updated_at_ms = ?3
                     WHERE attempt_id = ?4 AND state = 'queued'
                       AND (environment IS NOT ?1 OR summary IS NOT ?2)",
                    Some(vec![
                        param_optional_text(environment.clone()),
                        param_text(reason.as_str()),
                        param_integer(now_ms()),
                        param_text(attempt_id.as_str()),
                    ]),
                )
                .await?;
            if updated.changes == 1 {
                Self::append_run_snapshot(&tx, &source, &run_id).await?;
            }
            Ok(updated.changes == 1)
        })
        .await?;
        if changed {
            self.outbox.flush_later(ctx, SubscriberSource::Forge);
        }
        Ok(())
    }

    /// Queues `attempt` again, because the runner backend had no machine for it. A refusal starts
    /// nothing, and others may use the same account, so it says nothing about the attempt: it
    /// keeps its place, shows why it waits, and gives its slot back. After
    /// [`NO_MACHINE_GIVE_UP_MS`] without a machine for anything here, it fails.
    async fn wait_for_machine(
        &self,
        ctx: &Ctx<Self>,
        attempt: &ActiveAttemptRow,
        refusal: &str,
    ) -> Result<()> {
        self.no_machine_until.store(
            now_ms().saturating_add(NO_MACHINE_RETRY_MS),
            Ordering::Release,
        );
        tracing::warn!(
            repo_id = %self.repo_id,
            attempt_id = %attempt.attempt_id,
            error = %refusal,
            "no machine for an attempt; it waits in the queue"
        );
        let attempt_id = attempt.attempt_id.clone();
        let refused_for = crate::sql::run_tx(ctx.sql(), "refused_machine", move |tx| async move {
            let now = now_ms();
            // The refusal holds for every attempt in the queue.
            tx.execute(
                "UPDATE ci_attempts SET refused_since_ms = ?1
                 WHERE refused_since_ms IS NULL AND (state = 'queued' OR attempt_id = ?2)",
                Some(vec![param_integer(now), param_text(attempt_id.as_str())]),
            )
            .await?;
            let since = tx
                .execute(
                    "SELECT refused_since_ms FROM ci_attempts WHERE attempt_id = ?",
                    Some(vec![param_text(attempt_id.as_str())]),
                )
                .await?;
            let since = since.rows.first().map(|row| integer(row, 0)).transpose()?;
            Ok(now.saturating_sub(since.unwrap_or(now)))
        })
        .await?;
        if refused_for >= NO_MACHINE_GIVE_UP_MS {
            let hours = NO_MACHINE_GIVE_UP_MS / (60 * 60 * 1000);
            self.commit_attempt_outcome(
                ctx,
                attempt,
                AttemptOutcome::InfraError {
                    reason: format!("quota_exceeded: no machine for {hours} hours: {refusal}"),
                },
                None,
                None,
                None,
                None,
            )
            .await?;
            self.release_slot(ctx, &attempt.lease_token).await;
            return Ok(());
        }
        let source = self.source();
        let repo_id = self.repo_id.clone();
        let row = attempt.clone();
        let reason = format!("waiting for a machine: {refusal}");
        crate::sql::run_tx(ctx.sql(), "wait_for_machine", move |tx| async move {
            let now = now_ms();
            let updated = tx
                .execute(
                    "UPDATE ci_attempts
                     SET state = 'queued', lease_expires_at_ms = 0, dispatched_at_ms = NULL,
                         summary = ?, updated_at_ms = ?
                     WHERE attempt_id = ? AND state = 'dispatching' AND lease_token = ?",
                    Some(vec![
                        param_text(reason.as_str()),
                        param_integer(now),
                        param_text(row.attempt_id.as_str()),
                        param_text(row.lease_token.as_str()),
                    ]),
                )
                .await?;
            if updated.changes != 1 {
                // Cancelled meanwhile.
                return Ok(());
            }
            tx.execute(
                "UPDATE ci_runs SET state = 'queued', updated_at_ms = ?
                 WHERE run_id = ? AND latest_attempt = ?",
                Some(vec![
                    param_integer(now),
                    param_text(row.run_id.as_str()),
                    param_integer(i64::from(row.attempt_number)),
                ]),
            )
            .await?;
            let check = tx
                .execute(
                    "UPDATE ci_checks SET state = 'queued', updated_at_ms = ?
                     WHERE active_attempt_id = ? AND state = 'dispatching'",
                    Some(vec![
                        param_integer(now),
                        param_text(row.attempt_id.as_str()),
                    ]),
                )
                .await?;
            Self::append_run_snapshot(&tx, &source, &row.run_id).await?;
            if check.changes > 0 {
                append(
                    &tx,
                    &source,
                    "ci.check.updated",
                    json!({
                        "repo_id": repo_id,
                        "ref_name": row.ref_name,
                        "project_name": row.project_name,
                        "pipeline_name": row.pipeline_name,
                        "head_sha": row.head_sha,
                        "run_id": row.run_id,
                        "attempt_id": row.attempt_id,
                        "state": "queued",
                        "advisory": true,
                    }),
                )
                .await?;
            }
            Ok(())
        })
        .await?;
        self.release_slot(ctx, &attempt.lease_token).await;
        self.outbox.flush_later(ctx, SubscriberSource::Forge);
        Ok(())
    }

    /// Each discovered project's Tartan pipelines, or `None` when the repository has no
    /// discovered projects (pushes then run [`FALLBACK_PIPELINES`]).
    async fn native_pipelines(
        &self,
        ctx: &Ctx<Self>,
        client: &rivetkit::client::Client,
    ) -> Result<Option<BTreeMap<String, Pipelines>>> {
        let repo = repo_handle(client, &self.repo_id, self.pool(ctx))?;
        let projects = repo.send(ListProjects {}).await?;
        Ok((!projects.is_empty()).then(|| {
            projects
                .into_iter()
                .map(|p| (p.name.clone(), Pipelines::of(p)))
                .collect()
        }))
    }

    /// Where a runner clones the repository from. A repository has no address but its path, so
    /// one that can't say its path now has to be asked again.
    async fn resolve_clone_url(&self, ctx: &Ctx<Self>) -> Result<String> {
        let repo = repo_handle(&ctx.client()?, &self.repo_id, self.pool(ctx))?;
        let status = repo.send(RepoStatusQuery {}).await?;
        Ok(services()?.clone_url(&status.path))
    }

    /// What the runner backend needs to start or find `attempt`, or `None` when the repository
    /// can't answer now: the next reconcile asks again.
    async fn build_create_request(
        &self,
        ctx: &Ctx<Self>,
        attempt: &ActiveAttemptRow,
    ) -> Option<CreateInstanceRequest> {
        let clone_url = self
            .resolve_clone_url(ctx)
            .await
            .inspect_err(|error| {
                tracing::warn!(
                    repo_id = %self.repo_id,
                    attempt_id = %attempt.attempt_id,
                    error = %error,
                    "the repository did not say its path; its CI waits for the next reconcile"
                );
            })
            .ok()?;
        Some(CreateInstanceRequest {
            repo_id: self.repo_id.clone(),
            run_id: attempt.run_id.clone(),
            attempt_id: attempt.attempt_id.clone(),
            attempt_number: attempt.attempt_number,
            project_name: attempt.project_name.clone(),
            project_root: attempt.project_root.clone(),
            pipeline_name: attempt.pipeline_name.clone(),
            clone_url,
            ref_name: attempt.ref_name.clone(),
            event: event_name(&attempt.trigger_kind, attempt.origin).to_owned(),
            head_sha: attempt.head_sha.clone(),
            base_sha: attempt.base_sha.clone(),
            no_base_reason: attempt.no_base_reason.clone(),
            runner_image: attempt.runner_image.clone(),
            cuenv_pin: attempt.cuenv_pin.clone(),
            trust_tier: attempt.trust_tier.clone(),
            deadline_secs: attempt.deadline_secs,
            lease_token: attempt.lease_token.clone(),
            pool: self.pool(ctx),
            runner_result: attempt.runner_result.clone(),
            extra_hosts: attempt.extra_hosts.clone(),
            inputs: attempt.inputs.clone(),
        })
    }

    async fn mark_attempt_dispatching(
        &self,
        ctx: &Ctx<Self>,
        attempt: &ActiveAttemptRow,
        lease_expires_at_ms: i64,
        clearance: Clearance,
    ) -> Result<bool> {
        let source = self.source();
        let repo_id = self.repo_id.clone();
        let attempt = attempt.clone();

        let created_at_ms = crate::sql::run_tx(
            ctx.sql(),
            "mark_attempt_dispatching",
            move |tx| async move {
                let now = now_ms();
                let updated = tx
                    .execute(
                        "UPDATE ci_attempts
                             SET state = 'dispatching', lease_expires_at_ms = ?,
                                 dispatched_at_ms = ?, updated_at_ms = ?, environment = ?,
                                 extra_hosts = ?, summary = NULL
                             WHERE attempt_id = ? AND state = 'queued' AND lease_token = ?",
                        Some(vec![
                            param_integer(lease_expires_at_ms),
                            param_integer(now),
                            param_integer(now),
                            param_optional_text(clearance.environment.clone()),
                            param_optional_text(
                                (!clearance.hosts.is_empty())
                                    .then(|| json!(clearance.hosts).to_string()),
                            ),
                            param_text(attempt.attempt_id.as_str()),
                            param_text(attempt.lease_token.as_str()),
                        ]),
                    )
                    .await?;
                if updated.changes != 1 {
                    return Ok(None);
                }
                let created = tx
                    .execute(
                        "SELECT created_at_ms FROM ci_attempts WHERE attempt_id = ?",
                        Some(vec![param_text(attempt.attempt_id.as_str())]),
                    )
                    .await?;
                let created_at_ms = created
                    .rows
                    .first()
                    .map(|row| integer(row, 0))
                    .transpose()?;

                tx.execute(
                    "UPDATE ci_runs SET state = 'dispatching', updated_at_ms = ?,
                             base_sha = ?, no_base_reason = ?
                         WHERE run_id = ? AND latest_attempt = ?",
                    Some(vec![
                        param_integer(now),
                        param_optional_text(attempt.base_sha.clone()),
                        param_optional_text(attempt.no_base_reason.clone()),
                        param_text(attempt.run_id.as_str()),
                        param_integer(i64::from(attempt.attempt_number)),
                    ]),
                )
                .await?;

                // Fenced check update.
                let check_updated = tx
                    .execute(
                        "UPDATE ci_checks
                             SET state = 'dispatching', active_attempt_id = ?,
                                 active_attempt_number = ?, updated_at_ms = ?
                             WHERE ref_name = ? AND project_name = ? AND pipeline_name = ?
                               AND head_sha = ? AND active_run_id = ?
                               AND EXISTS (
                                   SELECT 1 FROM ci_runs
                                   WHERE run_id = ? AND latest_attempt = ?
                               )",
                        Some(vec![
                            param_text(attempt.attempt_id.as_str()),
                            param_integer(i64::from(attempt.attempt_number)),
                            param_integer(now),
                            param_text(attempt.ref_name.as_str()),
                            param_text(attempt.project_name.as_str()),
                            param_text(attempt.pipeline_name.as_str()),
                            param_text(attempt.head_sha.as_str()),
                            param_text(attempt.run_id.as_str()),
                            param_text(attempt.run_id.as_str()),
                            param_integer(i64::from(attempt.attempt_number)),
                        ]),
                    )
                    .await?;

                append(
                    &tx,
                    &source,
                    "ci.attempt.dispatched",
                    json!({
                        "repo_id": repo_id,
                        "run_id": attempt.run_id,
                        "attempt_id": attempt.attempt_id,
                        "attempt_number": attempt.attempt_number,
                        "head_sha": attempt.head_sha,
                        "lease_expires_at_ms": lease_expires_at_ms,
                    }),
                )
                .await?;
                Self::append_run_snapshot(&tx, &source, &attempt.run_id).await?;

                if check_updated.changes == 1 {
                    append(
                        &tx,
                        &source,
                        "ci.check.updated",
                        json!({
                            "repo_id": repo_id,
                            "ref_name": attempt.ref_name,
                            "project_name": attempt.project_name,
                            "pipeline_name": attempt.pipeline_name,
                            "head_sha": attempt.head_sha,
                            "run_id": attempt.run_id,
                            "attempt_id": attempt.attempt_id,
                            "state": "dispatching",
                            "advisory": true,
                        }),
                    )
                    .await?;
                }

                Ok(Some(created_at_ms.unwrap_or(now)))
            },
        )
        .await?;

        let Some(created_at_ms) = created_at_ms else {
            return Ok(false);
        };
        tartan_telemetry::metrics().ci_queue_duration.record(
            now_ms().saturating_sub(created_at_ms).max(0) as f64 / 1_000.0,
            &[],
        );
        self.outbox.flush_later(ctx, SubscriberSource::Forge);
        Ok(true)
    }

    async fn mark_attempt_running(
        &self,
        ctx: &Ctx<Self>,
        attempt: &ActiveAttemptRow,
        instance_id: &str,
    ) -> Result<()> {
        let source = self.source();
        let repo_id = self.repo_id.clone();
        let attempt = attempt.clone();
        let instance_id = instance_id.to_owned();

        crate::sql::run_tx(ctx.sql(), "mark_attempt_running", move |tx| async move {
            let now = now_ms();
            let updated = tx
                .execute(
                    "UPDATE ci_attempts
                             SET state = 'running', instance_id = ?, updated_at_ms = ?
                             WHERE attempt_id = ? AND state = 'dispatching' AND lease_token = ?",
                    Some(vec![
                        param_text(instance_id.as_str()),
                        param_integer(now),
                        param_text(attempt.attempt_id.as_str()),
                        param_text(attempt.lease_token.as_str()),
                    ]),
                )
                .await?;
            if updated.changes != 1 {
                // Still record instance_id if attempt transitioned to cancelling while create was in flight.
                tx.execute(
                    "UPDATE ci_attempts SET instance_id = ?, updated_at_ms = ?
                             WHERE attempt_id = ? AND instance_id IS NULL",
                    Some(vec![
                        param_text(instance_id.as_str()),
                        param_integer(now),
                        param_text(attempt.attempt_id.as_str()),
                    ]),
                )
                .await?;
                return Ok(());
            }

            // There are machines again.
            tx.execute(
                "UPDATE ci_attempts SET refused_since_ms = NULL WHERE refused_since_ms IS NOT NULL",
                None,
            )
            .await?;
            tx.execute(
                "UPDATE ci_runs SET state = 'running', updated_at_ms = ?
                         WHERE run_id = ? AND latest_attempt = ?",
                Some(vec![
                    param_integer(now),
                    param_text(attempt.run_id.as_str()),
                    param_integer(i64::from(attempt.attempt_number)),
                ]),
            )
            .await?;
            Self::append_run_snapshot(&tx, &source, &attempt.run_id).await?;

            let check_updated = tx
                .execute(
                    "UPDATE ci_checks
                             SET state = 'running', active_attempt_id = ?,
                                 active_attempt_number = ?, updated_at_ms = ?
                             WHERE ref_name = ? AND project_name = ? AND pipeline_name = ?
                               AND head_sha = ? AND active_run_id = ?
                               AND EXISTS (
                                   SELECT 1 FROM ci_runs
                                   WHERE run_id = ? AND latest_attempt = ?
                               )",
                    Some(vec![
                        param_text(attempt.attempt_id.as_str()),
                        param_integer(i64::from(attempt.attempt_number)),
                        param_integer(now),
                        param_text(attempt.ref_name.as_str()),
                        param_text(attempt.project_name.as_str()),
                        param_text(attempt.pipeline_name.as_str()),
                        param_text(attempt.head_sha.as_str()),
                        param_text(attempt.run_id.as_str()),
                        param_text(attempt.run_id.as_str()),
                        param_integer(i64::from(attempt.attempt_number)),
                    ]),
                )
                .await?;

            if check_updated.changes == 1 {
                append(
                    &tx,
                    &source,
                    "ci.check.updated",
                    json!({
                        "repo_id": repo_id,
                        "ref_name": attempt.ref_name,
                        "project_name": attempt.project_name,
                        "pipeline_name": attempt.pipeline_name,
                        "head_sha": attempt.head_sha,
                        "run_id": attempt.run_id,
                        "attempt_id": attempt.attempt_id,
                        "state": "running",
                        "advisory": true,
                    }),
                )
                .await?;
            }

            Ok(())
        })
        .await?;

        self.outbox.flush_later(ctx, SubscriberSource::Forge);
        Ok(())
    }

    async fn store_report_bytes(
        &self,
        attempt: &ActiveAttemptRow,
        bytes: &[u8],
    ) -> Result<(Option<String>, Option<String>)> {
        let key = format!(
            "ci/reports/{}/{}/{}.json",
            self.repo_id, attempt.run_id, attempt.attempt_id
        );
        let sha = hex::encode(Sha256::digest(bytes));
        let path = object_store::path::Path::from(key.as_str());
        services()?
            .objects
            .put(&path, bytes.to_vec().into())
            .await
            .map_err(|e| anyhow!("store CI report {key}: {e}"))?;
        Ok((Some(key), Some(sha)))
    }

    /// Commits a terminal attempt outcome and enforces 4-way stale-success fencing on `ci_checks`:
    /// 1. `ci_attempts.lease_token == attempt.lease_token`
    /// 2. `ci_checks.head_sha == run.head_sha`
    /// 3. `ci_checks.active_run_id == run.run_id`
    /// 4. `attempt.attempt_number == run.latest_attempt`
    #[allow(clippy::too_many_arguments)]
    async fn commit_attempt_outcome(
        &self,
        ctx: &Ctx<Self>,
        attempt: &ActiveAttemptRow,
        outcome: AttemptOutcome,
        exit_code: Option<i32>,
        report_object_key: Option<String>,
        report_sha256: Option<String>,
        diagnostics: Option<&ExitDiagnostics>,
    ) -> Result<bool> {
        let source = self.source();
        let repo_id = self.repo_id.clone();
        let attempt_id_for_promo = attempt.attempt_id.clone();
        let trusted = attempt.trust_tier != UNTRUSTED_TIER;
        let head_sha_for_promo = attempt.head_sha.clone();
        let dispatched_at_ms = attempt.dispatched_at_ms;
        let attempt = attempt.clone();
        let state_str = outcome.state_str().to_owned();
        let outcome_state = state_str.clone();
        let summary = outcome.summary().to_owned();
        let failure_reason = outcome.failure_reason().map(str::to_owned);
        let diagnostics_cloned = diagnostics.cloned();

        let (attempt_updated, check_was_updated) =
            crate::sql::run_tx(ctx.sql(), "commit_attempt_outcome", move |tx| async move {
                let now = now_ms();
                    let updated_attempt = tx
                        .execute(
                            "UPDATE ci_attempts
                             SET state = ?, exit_code = ?, report_object_key = ?,
                                 report_sha256 = ?, summary = ?, failure_reason = ?,
                                 completed_at_ms = ?, updated_at_ms = ?
                             WHERE attempt_id = ? AND lease_token = ?
                               AND state IN ('queued', 'dispatching', 'running', 'cancelling')",
                            Some(vec![
                                param_text(state_str.as_str()),
                                exit_code.map_or(rivetkit::BindParam::Null, |c| {
                                    param_integer(i64::from(c))
                                }),
                                param_optional_text(report_object_key.clone()),
                                param_optional_text(report_sha256.clone()),
                                param_optional_text(Some(summary.clone())),
                                param_optional_text(failure_reason.clone()),
                                param_integer(now),
                                param_integer(now),
                                param_text(attempt.attempt_id.as_str()),
                                param_text(attempt.lease_token.as_str()),
                            ]),
                        )
                        .await?;
                    if updated_attempt.changes != 1 {
                        return Ok((false, false));
                    }

                    // Update ci_runs only when this attempt is still the latest attempt.
                    tx.execute(
                        "UPDATE ci_runs SET state = ?, updated_at_ms = ?
                         WHERE run_id = ? AND latest_attempt = ?",
                        Some(vec![
                            param_text(state_str.as_str()),
                            param_integer(now),
                            param_text(attempt.run_id.as_str()),
                            param_integer(i64::from(attempt.attempt_number)),
                        ]),
                    )
                    .await?;

                    append(
                        &tx,
                        &source,
                        "ci.attempt.completed",
                        json!({
                            "repo_id": repo_id,
                            "run_id": attempt.run_id,
                            "attempt_id": attempt.attempt_id,
                            "attempt_number": attempt.attempt_number,
                            "head_sha": attempt.head_sha,
                            "state": state_str,
                            "exit_code": exit_code,
                            "report_object_key": report_object_key,
                            "summary": summary,
                            "failure_reason": failure_reason,
                            "signal": diagnostics_cloned.as_ref().and_then(|d| d.signal),
                            "elapsed_ms": diagnostics_cloned.as_ref().and_then(|d| d.elapsed_ms),
                            "report_error": diagnostics_cloned.as_ref().and_then(|d| d.report_error.as_deref()),
                        }),
                    )
                    .await?;
                    Self::append_run_snapshot(&tx, &source, &attempt.run_id).await?;

                    // 4-way stale-success fence on ci_checks:
                    // - attempt.lease_token matched above (and verified inside EXISTS below)
                    // - run.head_sha == ci_checks.head_sha
                    // - run.run_id == ci_checks.active_run_id
                    // - attempt.attempt_number == run.latest_attempt
                    let check_updated = tx
                        .execute(
                            "UPDATE ci_checks
                             SET state = ?, active_attempt_id = ?, active_attempt_number = ?,
                                 report_object_key = ?, summary = ?, updated_at_ms = ?
                             WHERE ref_name = ? AND project_name = ? AND pipeline_name = ?
                               AND head_sha = ? AND active_run_id = ?
                               AND EXISTS (
                                   SELECT 1 FROM ci_runs r
                                   JOIN ci_attempts a ON a.run_id = r.run_id
                                   WHERE r.run_id = ?
                                     AND r.head_sha = ?
                                     AND r.latest_attempt = ?
                                     AND a.attempt_id = ?
                                     AND a.attempt_number = r.latest_attempt
                                     AND a.lease_token = ?
                               )",
                            Some(vec![
                                param_text(state_str.as_str()),
                                param_text(attempt.attempt_id.as_str()),
                                param_integer(i64::from(attempt.attempt_number)),
                                param_optional_text(report_object_key.clone()),
                                param_optional_text(Some(summary.clone())),
                                param_integer(now),
                                param_text(attempt.ref_name.as_str()),
                                param_text(attempt.project_name.as_str()),
                                param_text(attempt.pipeline_name.as_str()),
                                param_text(attempt.head_sha.as_str()),
                                param_text(attempt.run_id.as_str()),
                                param_text(attempt.run_id.as_str()),
                                param_text(attempt.head_sha.as_str()),
                                param_integer(i64::from(attempt.attempt_number)),
                                param_text(attempt.attempt_id.as_str()),
                                param_text(attempt.lease_token.as_str()),
                            ]),
                        )
                        .await?;

                    if check_updated.changes == 1 {
                        if state_str == "passed" && trusted {
                            // Durability outbox: record pending image promotion in the same
                            // transaction so crashes or transient Repo errors never strand
                            // a passed build's quarantined images.
                            tx.execute(
                                "INSERT OR IGNORE INTO ci_pending_promotions
                                 (attempt_id, head_sha, created_at_ms, attempts)
                                 VALUES (?, ?, ?, 0)",
                                Some(vec![
                                    param_text(attempt.attempt_id.as_str()),
                                    param_text(attempt.head_sha.as_str()),
                                    param_integer(now),
                                ]),
                            )
                            .await?;
                        }
                        append(
                            &tx,
                            &source,
                            "ci.check.updated",
                            json!({
                                "repo_id": repo_id,
                                "ref_name": attempt.ref_name,
                                "project_name": attempt.project_name,
                                "pipeline_name": attempt.pipeline_name,
                                "head_sha": attempt.head_sha,
                                "run_id": attempt.run_id,
                                "attempt_id": attempt.attempt_id,
                                "attempt_number": attempt.attempt_number,
                                "state": state_str,
                                "advisory": true,
                                "report_object_key": report_object_key,
                                "summary": summary,
                            }),
                        )
                        .await?;
                        return Ok((true, true));
                    }
                Ok((true, false))
            })
            .await?;

        if attempt_updated {
            let duration_ms = dispatched_at_ms
                .map(|start| now_ms().saturating_sub(start).max(0) as u64)
                .unwrap_or(0);
            tartan_telemetry::metrics().record_ci_attempt(
                &outcome_state,
                std::time::Duration::from_millis(duration_ms),
            );
        }

        self.outbox.flush_later(ctx, SubscriberSource::Forge);
        if check_was_updated && outcome_state == "passed" && trusted {
            self.try_promote_pending(ctx, &attempt_id_for_promo, &head_sha_for_promo)
                .await;
        }
        Ok(check_was_updated)
    }

    async fn try_promote_pending(&self, ctx: &Ctx<Self>, attempt_id: &str, head_sha: &str) {
        match self.promote_images(ctx, attempt_id, head_sha).await {
            Ok(()) => {
                let _ = ctx
                    .sql()
                    .execute(
                        "DELETE FROM ci_pending_promotions WHERE attempt_id = ?",
                        Some(vec![param_text(attempt_id)]),
                    )
                    .await;
            }
            Err(error) => {
                tracing::warn!(
                    repo_id = %self.repo_id,
                    attempt_id = %attempt_id,
                    error = %error,
                    "could not promote the attempt's images; queued in ci_pending_promotions for retry"
                );
                let _ = ctx
                    .sql()
                    .execute(
                        "UPDATE ci_pending_promotions
                         SET attempts = attempts + 1, last_error = ?
                         WHERE attempt_id = ?",
                        Some(vec![
                            param_optional_text(Some(error.to_string())),
                            param_text(attempt_id),
                        ]),
                    )
                    .await;
            }
        }
    }

    /// Promotes each image the attempt pushed under its quarantine name, tagged with the head
    /// commit and annotated with it as its revision, to the same name without the
    /// `ci/<attempt_id>` prefix. Runs only after the attempt passed and its check was updated,
    /// so a stale or failed attempt never reaches a real tag.
    async fn promote_images(
        &self,
        ctx: &Ctx<Self>,
        attempt_id: &str,
        head_sha: &str,
    ) -> Result<()> {
        let client = ctx.client()?;
        let repo = repo_handle(&client, &self.repo_id, self.pool(ctx))?;
        let quarantine = crate::ci::registry::quarantine_name(attempt_id);
        let tagged = repo
            .send(ListOciTagged {
                prefix: quarantine,
                tag: head_sha.to_owned(),
            })
            .await?;
        for (name, digest) in tagged {
            let Some(target) = crate::ci::registry::promoted_name(attempt_id, &name) else {
                continue;
            };
            if crate::ci::registry::is_quarantine(&target) {
                continue;
            }
            let annotations = manifest_annotations(&digest).await?;
            let revision = annotations
                .get(crate::ci::registry::REVISION_ANNOTATION)
                .map(String::as_str);
            if revision != Some(head_sha) {
                tracing::warn!(
                    attempt_id = %attempt_id,
                    image = %name,
                    "not promoting an image whose revision annotation is not the head commit"
                );
                continue;
            }
            repo.send(PromoteOciImage {
                from: name,
                to: target,
                tag: head_sha.to_owned(),
                digest,
                annotations,
                pusher: format!("ci:{attempt_id}"),
            })
            .await?;
        }
        Ok(())
    }

    /// Attempts to reap `instance_id` and releases the concurrency slot ONLY once the instance is
    /// confirmed destroyed (or `NotFound`). On reap error, persists a durable `ci_pending_reaps`
    /// record and retains the concurrency slot until a subsequent reconcile reaps the instance.
    async fn reap_and_release(
        &self,
        ctx: &Ctx<Self>,
        instance_id: Option<&str>,
        attempt_id: &str,
        lease_token: &str,
    ) {
        let Some(instance_id) = instance_id else {
            self.release_slot(ctx, lease_token).await;
            return;
        };
        let Ok(svc) = services() else {
            return;
        };
        match svc.ci_runner.reap(instance_id).await {
            Ok(()) | Err(BackendError::NotFound(_)) => {
                let _ = ctx
                    .sql()
                    .execute(
                        "DELETE FROM ci_pending_reaps WHERE instance_id = ?",
                        Some(vec![param_text(instance_id)]),
                    )
                    .await;
                self.release_slot(ctx, lease_token).await;
            }
            Err(error) => {
                tracing::warn!(
                    repo_id = %self.repo_id,
                    attempt_id = %attempt_id,
                    instance_id = %instance_id,
                    %error,
                    "backend.reap failed; deferring slot release and queueing retry"
                );
                let _ = ctx
                    .sql()
                    .execute(
                        "INSERT INTO ci_pending_reaps
                         (instance_id, attempt_id, lease_token, created_at_ms, last_error)
                         VALUES (?, ?, ?, ?, ?)
                         ON CONFLICT (instance_id) DO UPDATE SET
                             last_error = excluded.last_error",
                        Some(vec![
                            param_text(instance_id),
                            param_text(attempt_id),
                            param_text(lease_token),
                            param_integer(now_ms()),
                            param_optional_text(Some(error.to_string())),
                        ]),
                    )
                    .await;
            }
        }
    }

    async fn reconcile_pending_reaps(&self, ctx: &Ctx<Self>) -> Result<()> {
        let rows = ctx
            .sql()
            .query(
                "SELECT instance_id, attempt_id, lease_token FROM ci_pending_reaps
                 ORDER BY created_at_ms ASC",
                None,
            )
            .await?;
        for row in &rows.rows {
            let instance_id = text(row, 0)?;
            let attempt_id = text(row, 1)?;
            let lease_token = text(row, 2)?;
            self.reap_and_release(ctx, Some(&instance_id), &attempt_id, &lease_token)
                .await;
        }
        Ok(())
    }

    async fn reconcile_pending_promotions(&self, ctx: &Ctx<Self>) -> Result<()> {
        let rows = ctx
            .sql()
            .query(
                "SELECT attempt_id, head_sha FROM ci_pending_promotions
                 WHERE attempts < ?
                 ORDER BY created_at_ms ASC",
                Some(vec![param_integer(MAX_PROMOTION_RETRIES)]),
            )
            .await?;
        for row in &rows.rows {
            let attempt_id = text(row, 0)?;
            let head_sha = text(row, 1)?;
            self.try_promote_pending(ctx, &attempt_id, &head_sha).await;
        }
        Ok(())
    }

    async fn renew_slot(&self, ctx: &Ctx<Self>, attempt: &ActiveAttemptRow) -> RenewOutcome {
        let Ok(client) = ctx.client() else {
            return RenewOutcome::Error("missing actor client".to_owned());
        };
        let control = match ci_control_handle(&client) {
            Ok(c) => c,
            Err(err) => return RenewOutcome::Error(err.to_string()),
        };
        match control
            .send(RenewCiSlot {
                lease_token: attempt.lease_token.clone(),
                lease_ttl_ms: LEASE_TTL_MS,
            })
            .await
        {
            Ok(true) => {
                let new_exp = now_ms().saturating_add(LEASE_TTL_MS);
                let _ = ctx
                    .sql()
                    .execute(
                        "UPDATE ci_attempts SET lease_expires_at_ms = ? WHERE attempt_id = ?",
                        Some(vec![
                            param_integer(new_exp),
                            param_text(attempt.attempt_id.as_str()),
                        ]),
                    )
                    .await;
                RenewOutcome::Renewed
            }
            Ok(false) => RenewOutcome::Lost,
            Err(err) => RenewOutcome::Error(err.to_string()),
        }
    }

    async fn release_slot(&self, ctx: &Ctx<Self>, lease_token: &str) {
        let Ok(client) = ctx.client() else {
            return;
        };
        let Ok(control) = ci_control_handle(&client) else {
            return;
        };
        let _ = control
            .send(ReleaseCiSlot {
                lease_token: lease_token.to_owned(),
            })
            .await;
    }

    async fn run_reconcile(
        &self,
        ctx: &Ctx<Self>,
        sync_repo_events: bool,
    ) -> Result<ReconcileSummary> {
        let _guard = self.driving.lock().await;
        let mut summary = ReconcileSummary::default();
        self.reconcile_pending_reaps(ctx).await?;
        self.reconcile_pending_promotions(ctx).await?;
        if sync_repo_events {
            let (scanned, ingested) = self.reconcile_repo_events(ctx).await?;
            summary.repo_events_scanned = scanned;
            summary.runs_ingested = ingested;
        }
        summary.dispatching_reconciled = self.reconcile_dispatching(ctx).await?;
        summary.cancelling_reconciled = self.reconcile_cancelling(ctx).await?;
        summary.running_completed = self.reconcile_running(ctx).await?;
        let dispatched = self.dispatch_queued(ctx).await?;
        summary.queued_dispatched = dispatched.started;

        if self.has_active_attempts(ctx).await.unwrap_or(false)
            && services()
                .ok()
                .is_some_and(|s| s.ci_runner.name() != "disabled")
        {
            let poll = if self
                .has_more_to_do(ctx, dispatched.held)
                .await
                .unwrap_or(true)
            {
                RECONCILE_POLL_MS
            } else {
                HELD_POLL_MS
            };
            let _ = self
                .ensure_reconcile_at(ctx, now_ms().saturating_add(poll))
                .await;
        } else {
            self.cancel_reconcile_schedule(ctx).await;
        }

        Ok(summary)
    }
}

enum RenewOutcome {
    Renewed,
    Lost,
    Error(String),
}

impl Handler<ManualDispatchCi> for CiLedger {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: ManualDispatchCi,
    ) -> Result<DispatchCiReply> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "ci_ledger", ManualDispatchCi::NAME, async move {
            let project = action.project.trim().to_owned();
            let pipeline = action.pipeline.trim().to_owned();
            let ref_name = action.ref_name.trim().to_owned();
            let project_root = action
                .project_root
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(DEFAULT_PROJECT_ROOT)
                .to_owned();

            if project.is_empty() {
                return Ok(DispatchCiReply::Invalid("project must not be empty".into()));
            }
            if pipeline.is_empty() {
                return Ok(DispatchCiReply::Invalid(
                    "pipeline must not be empty".into(),
                ));
            }
            if ref_name.is_empty() {
                return Ok(DispatchCiReply::Invalid(
                    "ref_name must not be empty".into(),
                ));
            }

            let Some(head_sha) = normalize_sha(&action.head_sha) else {
                return Ok(DispatchCiReply::Invalid(format!(
                    "head_sha {:?} must be a full 40- or 64-character hex commit SHA",
                    action.head_sha
                )));
            };
            if is_zero_sha(&head_sha) {
                return Ok(DispatchCiReply::Invalid(
                    "head_sha must not be the all-zero SHA".into(),
                ));
            }

            let base_sha = match action
                .base_sha
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(raw) => match normalize_sha(raw) {
                    Some(sha) if !is_zero_sha(&sha) => Some(sha),
                    _ => {
                        return Ok(DispatchCiReply::Invalid(format!(
                            "base_sha {raw:?} must be a full non-zero hex commit SHA"
                        )));
                    }
                },
                None => None,
            };
            let no_base_reason = action
                .no_base_reason
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);

            if base_sha.is_some() == no_base_reason.is_some() {
                return Ok(DispatchCiReply::Invalid(
                    "exactly one of base_sha or no_base_reason must be provided".into(),
                ));
            }

            let deadline_secs = action
                .deadline_secs
                .unwrap_or_else(Self::default_deadline_secs);
            if !(tartan_config::deployment::MIN_CI_DEADLINE_SECS
                ..=tartan_config::deployment::MAX_CI_DEADLINE_SECS)
                .contains(&deadline_secs)
            {
                return Ok(DispatchCiReply::Invalid(format!(
                    "deadline_secs {deadline_secs} must be between {} and {}",
                    tartan_config::deployment::MIN_CI_DEADLINE_SECS,
                    tartan_config::deployment::MAX_CI_DEADLINE_SECS
                )));
            }

            if !self.is_repo_allowed(true)? {
                return Ok(DispatchCiReply::Forbidden(
                    "repository is not enabled in ci.allowed_repos".into(),
                ));
            }

            let dedupe_key = match action
                .idempotency_key
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(key) => format!("manual:{key}"),
                None => format!("manual:{}", ulid::Ulid::new().to_string().to_lowercase()),
            };

            let policy_revision = action
                .policy_revision
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(DEFAULT_POLICY_REVISION)
                .to_owned();
            self.create_run(
                &ctx,
                NewRun {
                    dedupe_key,
                    project,
                    project_root,
                    pipeline,
                    ref_name,
                    head_sha,
                    base_sha,
                    no_base_reason,
                    policy_revision,
                    trust_tier: action
                        .trust_tier
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned),
                    deadline_secs,
                    requested_by: Some(action.requested_by),
                    origin: None,
                    inputs: BTreeMap::new(),
                    schedule_reconcile: action.schedule_reconcile,
                },
            )
            .await
        })
        .await
    }
}

impl Handler<StartCiRun> for CiLedger {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: StartCiRun) -> Result<StartCiReply> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "ci_ledger", StartCiRun::NAME, async move {
            if !self.is_repo_allowed(true)? {
                return Ok(StartCiReply::Refused(
                    "CI does not run for this repository".into(),
                ));
            }
            let repo = repo_handle(&ctx.client()?, &self.repo_id, self.pool(&ctx))?;
            let found = repo
                .send(ProjectQuery {
                    name: action.project.clone(),
                })
                .await?;
            let origin = match action.principal {
                Some(_) => RunOrigin::Person,
                None => RunOrigin::Schedule,
            };
            let refused = |reason: &str| {
                StartCiReply::Refused(format!("{}/{} {reason}", action.project, action.pipeline))
            };
            let project = match startable(found, &action.pipeline, origin) {
                Ok(project) => project,
                Err(reason) => return Ok(refused(reason)),
            };
            let declared = project
                .ci_inputs
                .get(&action.pipeline)
                .map(Vec::as_slice)
                .unwrap_or_default();
            let inputs = match origin {
                RunOrigin::Person => match inputs::chosen(declared, action.inputs.clone()) {
                    Ok(values) => values,
                    Err(reason) => {
                        return Ok(refused(&format!("can't be started by hand: {reason}")));
                    }
                },
                RunOrigin::Schedule => inputs::defaults(declared),
            };
            let location = repo.send(RepoStatusQuery {}).await?.git_location;
            let (owner, name) = location
                .split_once('/')
                .ok_or_else(|| anyhow!("the repository has no Git host location"))?;
            let tip = services()?.resolve_ref(owner, name, CONFIG_BRANCH).await?;
            let Some(head_sha) = tip.as_deref().and_then(normalize_sha) else {
                return Ok(StartCiReply::Refused(
                    "the default branch has no commit".into(),
                ));
            };
            let created = self
                .create_run(
                    &ctx,
                    NewRun {
                        dedupe_key: format!("start:{}", action.key),
                        project: project.name,
                        project_root: project.root,
                        pipeline: action.pipeline,
                        ref_name: CONFIG_BRANCH.to_owned(),
                        head_sha,
                        base_sha: None,
                        no_base_reason: Some(origin.as_str().to_owned()),
                        policy_revision: DEFAULT_POLICY_REVISION.to_owned(),
                        trust_tier: None,
                        deadline_secs: Self::default_deadline_secs(),
                        requested_by: action.principal,
                        origin: Some(origin),
                        inputs,
                        schedule_reconcile: true,
                    },
                )
                .await?;
            match created {
                DispatchCiReply::Created(detail) | DispatchCiReply::Existing(detail) => {
                    Ok(StartCiReply::Started {
                        run_id: detail.run.run_id,
                    })
                }
                DispatchCiReply::Invalid(reason) | DispatchCiReply::Forbidden(reason) => {
                    Ok(StartCiReply::Refused(reason))
                }
            }
        })
        .await
    }
}

impl Handler<IngestRefUpdate> for CiLedger {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: IngestRefUpdate,
    ) -> Result<Option<CiRunDetail>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "ci_ledger", IngestRefUpdate::NAME, async move {
            let (detail, _) = self.ingest_push_run(&ctx, action).await?;
            Ok(detail)
        })
        .await
    }
}

impl Handler<RerunCiRun> for CiLedger {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: RerunCiRun,
    ) -> Result<CiRunMutationReply> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "ci_ledger", RerunCiRun::NAME, async move {
            let source = self.source();
            let repo_id = self.repo_id.clone();
            let run_id = action.run_id.clone();
            let requested_by = action.requested_by.clone();

            let (found, needs_cancel_reconcile) =
                crate::sql::run_tx(ctx.sql(), "rerun_ci_run", move |tx| async move {
                    let run_rows = tx
                        .execute(
                            "SELECT ref_name, project_name, pipeline_name, head_sha, latest_attempt
                             FROM ci_runs WHERE run_id = ?",
                            Some(vec![param_text(run_id.as_str())]),
                        )
                        .await?;
                    let Some(row) = run_rows.rows.first() else {
                        return Ok((None, false));
                    };
                    let ref_name = text(row, 0)?;
                    let project_name = text(row, 1)?;
                    let pipeline_name = text(row, 2)?;
                    let head_sha = text(row, 3)?;
                    let latest = u32::try_from(integer(row, 4)?.max(0))?;
                    let now = now_ms();

                    // Cancel any prior queued attempt immediately; mark dispatching/running as cancelling.
                    tx.execute(
                        "UPDATE ci_attempts
                         SET state = 'cancelled', failure_reason = 'superseded by rerun',
                             completed_at_ms = ?, updated_at_ms = ?
                         WHERE run_id = ? AND state = 'queued'",
                        Some(vec![
                            param_integer(now),
                            param_integer(now),
                            param_text(run_id.as_str()),
                        ]),
                    )
                    .await?;
                    let active = tx
                        .execute(
                            "UPDATE ci_attempts
                             SET state = 'cancelling', failure_reason = 'superseded by rerun',
                                 updated_at_ms = ?
                             WHERE run_id = ? AND state IN ('dispatching', 'running')",
                            Some(vec![param_integer(now), param_text(run_id.as_str())]),
                        )
                        .await?;

                    let new_number = latest + 1;
                    let attempt_id =
                        format!("att_{}", ulid::Ulid::new().to_string().to_lowercase());
                    let lease_token = generate_lease_token()?;

                    tx.execute(
                        "UPDATE ci_runs SET state = 'queued', latest_attempt = ?, updated_at_ms = ?
                         WHERE run_id = ?",
                        Some(vec![
                            param_integer(i64::from(new_number)),
                            param_integer(now),
                            param_text(run_id.as_str()),
                        ]),
                    )
                    .await?;

                    tx.execute(
                        "INSERT INTO ci_attempts (
                            attempt_id, run_id, repo_id, attempt_number, state,
                            lease_token, lease_expires_at_ms, created_at_ms, updated_at_ms,
                            requested_by
                         ) VALUES (?, ?, ?, ?, 'queued', ?, 0, ?, ?, ?)",
                        Some(vec![
                            param_text(attempt_id.as_str()),
                            param_text(run_id.as_str()),
                            param_text(repo_id.as_str()),
                            param_integer(i64::from(new_number)),
                            param_text(lease_token.as_str()),
                            param_integer(now),
                            param_integer(now),
                            param_text(requested_by.as_str()),
                        ]),
                    )
                    .await?;

                    // Update ci_checks ONLY if this run is still the active run for the current head!
                    let check_updated = tx
                        .execute(
                            "UPDATE ci_checks
                             SET state = 'queued', active_attempt_id = ?,
                                 active_attempt_number = ?, report_object_key = NULL,
                                 summary = NULL, updated_at_ms = ?
                             WHERE ref_name = ? AND project_name = ? AND pipeline_name = ?
                               AND head_sha = ? AND active_run_id = ?",
                            Some(vec![
                                param_text(attempt_id.as_str()),
                                param_integer(i64::from(new_number)),
                                param_integer(now),
                                param_text(ref_name.as_str()),
                                param_text(project_name.as_str()),
                                param_text(pipeline_name.as_str()),
                                param_text(head_sha.as_str()),
                                param_text(run_id.as_str()),
                            ]),
                        )
                        .await?;

                    if check_updated.changes == 1 {
                        append(
                            &tx,
                            &source,
                            "ci.check.updated",
                            json!({
                                "repo_id": repo_id,
                                "ref_name": ref_name,
                                "project_name": project_name,
                                "pipeline_name": pipeline_name,
                                "head_sha": head_sha,
                                "run_id": run_id,
                                "attempt_id": attempt_id,
                                "attempt_number": new_number,
                                "state": "queued",
                                "advisory": true,
                                "requested_by": requested_by,
                            }),
                        )
                        .await?;
                    }

                    Self::append_run_snapshot(&tx, &source, &run_id).await?;
                    let detail = Self::load_run_detail_tx(&tx, &run_id).await?;
                    Ok((detail, active.changes > 0))
                })
                .await?;

            let Some(mut detail) = found else {
                return Ok(CiRunMutationReply::NotFound);
            };
            if needs_cancel_reconcile {
                let _guard = self.driving.lock().await;
                let _ = self.reconcile_cancelling(&ctx).await;
                if let Some(refreshed) = self.load_run_detail(&ctx, &action.run_id).await? {
                    detail = refreshed;
                }
            }
            self.outbox.flush_later(&ctx, SubscriberSource::Forge);
            if services()
                .ok()
                .is_some_and(|s| s.ci_runner.name() != "disabled")
            {
                let _ = self.ensure_reconcile_at(&ctx, now_ms()).await;
            }
            Ok(CiRunMutationReply::Updated(Box::new(detail)))
        })
        .await
    }
}

impl Handler<CancelCiRun> for CiLedger {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: CancelCiRun,
    ) -> Result<CiRunMutationReply> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "ci_ledger", CancelCiRun::NAME, async move {
            let reason = action
                .reason
                .clone()
                .unwrap_or_else(|| format!("cancelled by {}", action.requested_by));

            let (exists, needs_backend_cancel) =
                self.mark_cancelled(&ctx, &action.run_id, &reason).await?;

            if !exists {
                return Ok(CiRunMutationReply::NotFound);
            }

            if needs_backend_cancel {
                let _guard = self.driving.lock().await;
                let _ = self.reconcile_cancelling(&ctx).await;
            }
            self.outbox.flush_later(&ctx, SubscriberSource::Forge);

            match self.load_run_detail(&ctx, &action.run_id).await? {
                Some(detail) => Ok(CiRunMutationReply::Updated(Box::new(detail))),
                None => Ok(CiRunMutationReply::NotFound),
            }
        })
        .await
    }
}

impl Handler<ListCiRuns> for CiLedger {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: ListCiRuns,
    ) -> Result<Vec<CiRunSummary>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "ci_ledger", ListCiRuns::NAME, async move {
            let limit = i64::from(action.limit.unwrap_or(50).clamp(1, 200));
            let rows = ctx
                .sql()
                .query(
                    "SELECT run_id, repo_id, dedupe_key, trigger_kind, ref_name, host_seq, head_sha,
                            base_sha, no_base_reason, project_name, project_root, pipeline_name,
                            policy_revision, runner_image, cuenv_pin, trust_tier, deadline_secs,
                            state, latest_attempt, created_at_ms, updated_at_ms, requested_by,
                            origin, inputs
                     FROM ci_runs
                     WHERE (? IS NULL OR ref_name = ?)
                       AND (? IS NULL OR project_name = ?)
                       AND (? IS NULL OR pipeline_name = ?)
                       AND (? IS NULL OR head_sha = ?)
                     ORDER BY created_at_ms DESC, run_id DESC
                     LIMIT ?",
                    Some(vec![
                        param_optional_text(action.ref_name.clone()),
                        param_optional_text(action.ref_name),
                        param_optional_text(action.project_name.clone()),
                        param_optional_text(action.project_name),
                        param_optional_text(action.pipeline_name.clone()),
                        param_optional_text(action.pipeline_name),
                        param_optional_text(action.head_sha.as_deref().map(str::to_ascii_lowercase)),
                        param_optional_text(action.head_sha.as_deref().map(str::to_ascii_lowercase)),
                        param_integer(limit),
                    ]),
                )
                .await?;
            let mut out = Vec::with_capacity(rows.rows.len());
            for row in &rows.rows {
                out.push(row_to_run_summary(row)?);
            }
            Ok(out)
        })
        .await
    }
}

impl Handler<GetCiRun> for CiLedger {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: GetCiRun,
    ) -> Result<Option<CiRunDetail>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "ci_ledger", GetCiRun::NAME, async move {
            self.load_run_detail(&ctx, &action.run_id).await
        })
        .await
    }
}

impl Handler<CheckRegistryGrant> for CiLedger {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: CheckRegistryGrant) -> Result<bool> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "ci_ledger", CheckRegistryGrant::NAME, async move {
            let rows = ctx
                .sql()
                .query(
                    "SELECT a.lease_token, a.state, COALESCE(a.dispatched_at_ms, a.created_at_ms),
                            r.deadline_secs
                     FROM ci_attempts a JOIN ci_runs r ON r.run_id = a.run_id
                     WHERE a.attempt_id = ? AND a.repo_id = ?",
                    Some(vec![
                        param_text(action.attempt_id.as_str()),
                        param_text(self.repo_id.as_str()),
                    ]),
                )
                .await?;
            let Some(row) = rows.rows.first() else {
                return Ok(false);
            };
            let lease_token = text(row, 0)?;
            let state = text(row, 1)?;
            let started_at_ms = integer(row, 2)?;
            let deadline_ms = integer(row, 3)?.saturating_mul(1000);
            let live = matches!(state.as_str(), "dispatching" | "running")
                && now_ms() < started_at_ms.saturating_add(deadline_ms);
            let expected = crate::ci::registry::grant_secret(&action.attempt_id, &lease_token);
            Ok(live && crate::ci::registry::secrets_match(&action.secret, &expected))
        })
        .await
    }
}

impl Handler<IdentifyAttempt> for CiLedger {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: IdentifyAttempt,
    ) -> Result<IdentifyAttemptReply> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "ci_ledger", IdentifyAttempt::NAME, async move {
            let rows = ctx
                .sql()
                .query(
                    "SELECT a.lease_token, a.state, COALESCE(a.dispatched_at_ms, a.created_at_ms),
                            r.deadline_secs, r.trust_tier, r.trigger_kind, r.project_name,
                            r.project_root, r.pipeline_name, r.ref_name, r.head_sha, r.run_id,
                            a.environment, r.origin
                     FROM ci_attempts a JOIN ci_runs r ON r.run_id = a.run_id
                     WHERE a.attempt_id = ? AND a.repo_id = ?",
                    Some(vec![
                        param_text(action.attempt_id.as_str()),
                        param_text(self.repo_id.as_str()),
                    ]),
                )
                .await?;
            let Some(row) = rows.rows.first() else {
                return Ok(IdentifyAttemptReply::Unauthorized);
            };
            let lease_token = text(row, 0)?;
            let state = text(row, 1)?;
            let deadline_ms = integer(row, 3)?.saturating_mul(1000);
            let live = matches!(state.as_str(), "dispatching" | "running")
                && now_ms() < integer(row, 2)?.saturating_add(deadline_ms);
            let expected = crate::ci::registry::identity_secret(&action.attempt_id, &lease_token);
            if !live || !crate::ci::registry::secrets_match(&action.secret, &expected) {
                return Ok(IdentifyAttemptReply::Unauthorized);
            }
            if text(row, 4)? == UNTRUSTED_TIER {
                return Ok(IdentifyAttemptReply::Refused(
                    "a run of untrusted work gets no identity".into(),
                ));
            }
            // A manual dispatch names its own ref, commit and project directory, so they say
            // nothing about what the ref holds.
            let trigger_kind = text(row, 5)?;
            let origin = optional_text(row, 13)?.and_then(|stored| RunOrigin::parse(&stored));
            if trigger_kind != "push" && origin.is_none() {
                return Ok(IdentifyAttemptReply::Refused(
                    "a run that was dispatched by hand gets no identity".into(),
                ));
            }
            let event = event_name(&trigger_kind, origin).to_owned();
            let status = repo_handle(&ctx.client()?, &self.repo_id, self.pool(&ctx))?
                .send(RepoStatusQuery {})
                .await?;
            Ok(IdentifyAttemptReply::Job(Box::new(JobIdentity {
                repository: status.path.to_string(),
                repository_id: self.repo_id.clone(),
                project: text(row, 6)?,
                project_root: text(row, 7)?,
                pipeline: text(row, 8)?,
                ref_name: text(row, 9)?,
                sha: text(row, 10)?,
                environment: optional_text(row, 12)?,
                event,
                run_id: text(row, 11)?,
                attempt_id: action.attempt_id,
            })))
        })
        .await
    }
}

impl Handler<RecordRunnerResult> for CiLedger {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: RecordRunnerResult) -> Result<bool> {
        let rows = ctx
            .sql()
            .query(
                "SELECT lease_token, state, runner_result IS NOT NULL
                 FROM ci_attempts WHERE attempt_id = ? AND repo_id = ?",
                Some(vec![
                    param_text(action.attempt_id.as_str()),
                    param_text(self.repo_id.as_str()),
                ]),
            )
            .await?;
        let Some(row) = rows.rows.first() else {
            return Ok(false);
        };
        let lease_token = text(row, 0)?;
        let state = text(row, 1)?;
        let recorded = integer(row, 2)? != 0;
        let expected = crate::ci::registry::result_secret(&action.attempt_id, &lease_token);
        if recorded
            || !matches!(state.as_str(), "dispatching" | "running")
            || !crate::ci::registry::secrets_match(&action.secret, &expected)
        {
            return Ok(false);
        }
        ctx.sql()
            .execute(
                "UPDATE ci_attempts SET runner_result = ?, updated_at_ms = ?
                 WHERE attempt_id = ? AND lease_token = ? AND runner_result IS NULL
                   AND state IN ('dispatching', 'running')",
                Some(vec![
                    param_text(action.result.as_str()),
                    param_integer(now_ms()),
                    param_text(action.attempt_id.as_str()),
                    param_text(lease_token.as_str()),
                ]),
            )
            .await?;
        self.ensure_reconcile_at(&ctx, now_ms()).await?;
        Ok(true)
    }
}

impl Handler<RecordRunnerEvents> for CiLedger {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: RecordRunnerEvents) -> Result<bool> {
        self.record_runner_events(&ctx, action).await
    }
}

/// The task a runner's own log shows as, when the forge had to read it from the runner.
const RUNNER_LOG_TASK: &str = "tartan:runner-log";

/// The most lines of a runner's log the forge publishes.
const MAX_RUNNER_LOG_LINES: usize = 2000;

/// How long a runner may send nothing before the forge reads and shows its log.
const SILENT_RUNNER_MS: i64 = 3 * 60 * 1000;

/// How often the forge reads the log again while the runner stays silent.
const SILENT_RUNNER_REREAD_MS: i64 = 5 * 60 * 1000;

/// The batch number the forge gives events it publishes itself for an attempt: they are never
/// deduplicated against, and never advance, the runner's own batch numbers.
const FORGE_EVENTS_SEQ: i64 = 0;

/// Why the forge reads a runner's log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LogRead {
    /// The runner has sent nothing yet; the attempt goes on.
    Silent,
    /// The attempt ran out of time without a result.
    Deadline,
}

impl CiLedger {
    /// Reads the runner's own log from an attempt that never reported back and publishes it
    /// as the attempt's last events, so the build shows where the runner stopped.
    async fn publish_runner_log(
        &self,
        ctx: &Ctx<Self>,
        backend: &dyn RunnerBackend,
        attempt: &ActiveAttemptRow,
        instance_id: &str,
        read: LogRead,
    ) {
        if read == LogRead::Silent {
            let marked = ctx
                .sql()
                .execute(
                    "UPDATE ci_attempts SET runner_log_read_at_ms = ? WHERE attempt_id = ?",
                    Some(vec![
                        param_integer(now_ms()),
                        param_text(attempt.attempt_id.as_str()),
                    ]),
                )
                .await;
            if let Err(error) = marked {
                tracing::warn!(attempt_id = %attempt.attempt_id, %error, "could not mark the runner log read");
                return;
            }
        }
        let Some(log) = backend.runner_log(instance_id).await else {
            return;
        };
        let at = crate::actors::signing::object::rfc3339(now_ms());
        let task = |event: &str, data: serde_json::Value| {
            json!({
                "timestamp": at,
                "source": { "target": "tartan::ci" },
                "category": { "type": "Task", "data": { "event": event, "data": data } },
            })
        };
        let lines: Vec<&str> = log.lines().collect();
        let skip = lines.len().saturating_sub(MAX_RUNNER_LOG_LINES);
        let mut events = vec![task(
            "Started",
            json!({ "name": RUNNER_LOG_TASK, "command": "tartan-attempt-bootstrap --print-log", "hermetic": false }),
        )];
        events.extend(lines[skip..].iter().map(|line| {
            task(
                "Output",
                json!({ "name": RUNNER_LOG_TASK, "stream": "stdout", "content": line }),
            )
        }));
        events.push(task(
            "Completed",
            json!({ "name": RUNNER_LOG_TASK, "success": read == LogRead::Silent, "exit_code": null, "duration_ms": 0 }),
        ));
        let action = RecordRunnerEvents {
            secret: crate::ci::registry::result_secret(&attempt.attempt_id, &attempt.lease_token),
            attempt_id: attempt.attempt_id.clone(),
            seq: FORGE_EVENTS_SEQ,
            events,
        };
        if let Err(error) = self.record_runner_events(ctx, action).await {
            tracing::warn!(
                attempt_id = %attempt.attempt_id,
                %error,
                "could not publish the runner's log"
            );
        }
    }

    async fn record_runner_events(
        &self,
        ctx: &Ctx<Self>,
        action: RecordRunnerEvents,
    ) -> Result<bool> {
        let repo_id = self.repo_id.clone();
        let source = self.source();
        let published =
            crate::sql::run_tx(ctx.sql(), "record_runner_events", move |tx| async move {
                let rows = tx
                    .execute(
                        "SELECT a.lease_token, a.state, a.events_seq, a.events_bytes, a.run_id,
                            a.attempt_number, r.project_name, r.pipeline_name,
                            a.events_published
                     FROM ci_attempts a JOIN ci_runs r ON r.run_id = a.run_id
                     WHERE a.attempt_id = ? AND a.repo_id = ?",
                        Some(vec![
                            param_text(action.attempt_id.as_str()),
                            param_text(repo_id.as_str()),
                        ]),
                    )
                    .await?;
                let Some(row) = rows.rows.first() else {
                    return Ok(None);
                };
                let lease_token = text(row, 0)?;
                let state = text(row, 1)?;
                let expected = crate::ci::registry::result_secret(&action.attempt_id, &lease_token);
                if !matches!(state.as_str(), "dispatching" | "running")
                    || !crate::ci::registry::secrets_match(&action.secret, &expected)
                {
                    return Ok(None);
                }
                let recorded_seq = integer(row, 2)?;
                let forge_events = action.seq == FORGE_EVENTS_SEQ;
                if !forge_events && action.seq <= recorded_seq {
                    return Ok(Some(false));
                }
                let next_seq = if forge_events {
                    recorded_seq
                } else {
                    action.seq
                };
                let mut used = integer(row, 3)?;
                let events = keep_within(action.events, &mut used);
                // Published batches are numbered by the forge, so the runner's batches and the
                // forge's own (its reads of the runner's log) form one ordered stream.
                let published = integer(row, 8)? + i64::from(!events.is_empty());
                tx.execute(
                    "UPDATE ci_attempts SET events_seq = ?, events_bytes = ?, events_published = ?
                     WHERE attempt_id = ?",
                    Some(vec![
                        param_integer(next_seq),
                        param_integer(used),
                        param_integer(published),
                        param_text(action.attempt_id.as_str()),
                    ]),
                )
                .await?;
                if events.is_empty() {
                    return Ok(Some(false));
                }
                append(
                    &tx,
                    &source,
                    "ci.attempt.events",
                    json!({
                        "run_id": text(row, 4)?,
                        "attempt_id": action.attempt_id,
                        "attempt_number": integer(row, 5)?,
                        "project_name": text(row, 6)?,
                        "pipeline_name": text(row, 7)?,
                        "seq": published,
                        "events": events,
                    }),
                )
                .await?;
                Ok(Some(true))
            })
            .await?;
        match published {
            None => Ok(false),
            Some(appended) => {
                if appended {
                    self.outbox.flush_later(ctx, SubscriberSource::Forge);
                }
                Ok(true)
            }
        }
    }
}

/// The events of a batch an attempt may still publish, adding their size to `used`: all of
/// them while the attempt is within [`MAX_RUNNER_EVENTS_BYTES`], then only those that are not
/// task output.
fn keep_within(events: Vec<serde_json::Value>, used: &mut i64) -> Vec<serde_json::Value> {
    events
        .into_iter()
        .filter(|event| {
            let size = i64::try_from(event.to_string().len()).unwrap_or(i64::MAX);
            if *used + size <= MAX_RUNNER_EVENTS_BYTES || !is_task_output(event) {
                *used = used.saturating_add(size);
                true
            } else {
                false
            }
        })
        .collect()
}

/// Whether a cuenv event is a line of task output.
fn is_task_output(event: &serde_json::Value) -> bool {
    event["category"]["type"] == "Task" && event["category"]["data"]["event"] == "Output"
}

impl Handler<ListCiChecks> for CiLedger {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: ListCiChecks,
    ) -> Result<Vec<CiCheckView>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "ci_ledger", ListCiChecks::NAME, async move {
            let limit = i64::from(action.limit.unwrap_or(50).clamp(1, 200));
            let rows = ctx
                .sql()
                .query(
                    "SELECT ref_name, project_name, pipeline_name, repo_id, head_sha, head_seq,
                            active_run_id, active_attempt_id, active_attempt_number, state,
                            advisory, report_object_key, summary, updated_at_ms
                     FROM ci_checks
                     WHERE (? IS NULL OR ref_name = ?)
                       AND (? IS NULL OR project_name = ?)
                       AND (? IS NULL OR pipeline_name = ?)
                       AND (? IS NULL OR head_sha = ?)
                     ORDER BY updated_at_ms DESC, ref_name ASC, project_name ASC,
                              pipeline_name ASC
                     LIMIT ?",
                    Some(vec![
                        param_optional_text(action.ref_name.clone()),
                        param_optional_text(action.ref_name),
                        param_optional_text(action.project_name.clone()),
                        param_optional_text(action.project_name),
                        param_optional_text(action.pipeline_name.clone()),
                        param_optional_text(action.pipeline_name),
                        param_optional_text(action.head_sha.clone()),
                        param_optional_text(action.head_sha),
                        param_integer(limit),
                    ]),
                )
                .await?;
            let mut out = Vec::with_capacity(rows.rows.len());
            for row in &rows.rows {
                out.push(CiCheckView {
                    ref_name: text(row, 0)?,
                    project_name: text(row, 1)?,
                    pipeline_name: text(row, 2)?,
                    repo_id: text(row, 3)?,
                    head_sha: text(row, 4)?,
                    head_seq: integer(row, 5)?,
                    active_run_id: text(row, 6)?,
                    active_attempt_id: optional_text(row, 7)?,
                    active_attempt_number: u32::try_from(integer(row, 8)?.max(0))?,
                    state: text(row, 9)?,
                    advisory: integer(row, 10)? != 0,
                    report_object_key: optional_text(row, 11)?,
                    summary: optional_text(row, 12)?,
                    updated_at_ms: integer(row, 13)?,
                });
            }
            Ok(out)
        })
        .await
    }
}

impl Handler<WakeFromRepo> for CiLedger {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        _action: WakeFromRepo,
    ) -> Result<ReconcileSummary> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "ci_ledger", WakeFromRepo::NAME, async move {
            self.reconcile(&ctx, true).await
        })
        .await
    }
}

impl Handler<HoldBuilds> for CiLedger {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: HoldBuilds) -> Result<u32> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "ci_ledger", HoldBuilds::NAME, async move {
            self.hold_builds(&ctx, action.hold).await
        })
        .await
    }
}

impl Handler<ReconcileCi> for CiLedger {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: ReconcileCi,
    ) -> Result<ReconcileSummary> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "ci_ledger", ReconcileCi::NAME, async move {
            self.reconcile(&ctx, action.sync_repo_events).await
        })
        .await
    }
}

impl Handler<ReadEvents> for CiLedger {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: ReadEvents,
    ) -> Result<Vec<crate::Envelope>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "ci_ledger", ReadEvents::NAME, async move {
            read(ctx.sql(), &self.source(), action.after, action.limit).await
        })
        .await
    }
}

impl Handler<ReadRecentEvents> for CiLedger {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: ReadRecentEvents,
    ) -> Result<Vec<crate::Envelope>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "ci_ledger", ReadRecentEvents::NAME, async move {
            read_recent(ctx.sql(), &self.source(), action.before, action.limit).await
        })
        .await
    }
}

impl Handler<PullEvents> for CiLedger {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: PullEvents) -> Result<Pulled> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "ci_ledger", PullEvents::NAME, async move {
            self.outbox.pull(&ctx, action).await
        })
        .await
    }
}

impl Handler<Flush> for CiLedger {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, _action: Flush) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "ci_ledger", Flush::NAME, async move {
            self.outbox.flush(&ctx, SubscriberSource::Forge).await
        })
        .await
    }
}

impl Handler<Destroy> for CiLedger {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, _action: Destroy) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(
            caller,
            "ci_ledger",
            Destroy::NAME,
            async move { ctx.destroy() },
        )
        .await
    }
}

fn generate_lease_token() -> Result<String> {
    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes).map_err(|err| anyhow!("generate CI lease token: {err}"))?;
    Ok(format!("lease_{}", hex::encode(bytes)))
}

fn normalize_sha(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if matches!(trimmed.len(), 40 | 64) && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(trimmed.to_ascii_lowercase())
    } else {
        None
    }
}

fn is_zero_sha(sha: &str) -> bool {
    !sha.is_empty() && sha.bytes().all(|b| b == b'0')
}

/// The values of a run's inputs as its row holds them, or `None` when it has none.
fn inputs_to_store(inputs: &BTreeMap<String, String>) -> Option<String> {
    (!inputs.is_empty()).then(|| json!(inputs).to_string())
}

fn stored_inputs(stored: Option<String>) -> Result<BTreeMap<String, String>> {
    Ok(stored
        .map(|inputs| serde_json::from_str(&inputs))
        .transpose()?
        .unwrap_or_default())
}

fn row_to_run_summary(row: &[rivetkit::ColumnValue]) -> Result<CiRunSummary> {
    Ok(CiRunSummary {
        run_id: text(row, 0)?,
        repo_id: text(row, 1)?,
        dedupe_key: text(row, 2)?,
        trigger_kind: text(row, 3)?,
        ref_name: text(row, 4)?,
        host_seq: integer(row, 5)?,
        head_sha: text(row, 6)?,
        base_sha: optional_text(row, 7)?,
        no_base_reason: optional_text(row, 8)?,
        project_name: text(row, 9)?,
        project_root: text(row, 10)?,
        pipeline_name: text(row, 11)?,
        policy_revision: text(row, 12)?,
        runner_image: text(row, 13)?,
        cuenv_pin: text(row, 14)?,
        trust_tier: text(row, 15)?,
        deadline_secs: u64::try_from(integer(row, 16)?.max(60))?,
        state: text(row, 17)?,
        latest_attempt: u32::try_from(integer(row, 18)?.max(0))?,
        created_at_ms: integer(row, 19)?,
        updated_at_ms: integer(row, 20)?,
        requested_by: optional_text(row, 21)?,
        origin: optional_text(row, 22)?.and_then(|stored| RunOrigin::parse(&stored)),
        inputs: stored_inputs(optional_text(row, 23)?)?,
    })
}

fn row_to_attempt_view(row: &[rivetkit::ColumnValue]) -> Result<CiAttemptView> {
    Ok(CiAttemptView {
        attempt_id: text(row, 0)?,
        run_id: text(row, 1)?,
        repo_id: text(row, 2)?,
        attempt_number: u32::try_from(integer(row, 3)?.max(0))?,
        state: text(row, 4)?,
        lease_expires_at_ms: integer(row, 5)?,
        instance_id: optional_text(row, 6)?,
        exit_code: optional_integer(row, 7)?.and_then(|v| i32::try_from(v).ok()),
        report_object_key: optional_text(row, 8)?,
        report_sha256: optional_text(row, 9)?,
        summary: optional_text(row, 10)?,
        failure_reason: optional_text(row, 11)?,
        dispatched_at_ms: optional_integer(row, 12)?,
        completed_at_ms: optional_integer(row, 13)?,
        created_at_ms: integer(row, 14)?,
        updated_at_ms: integer(row, 15)?,
        environment: optional_text(row, 16)?,
        requested_by: optional_text(row, 17)?,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::{
        CiAttemptView, MAX_RUNNER_EVENTS_BYTES, Pipelines, RefMark, generate_lease_token,
        is_task_output, keep_within, push_trust_tier, runs_ci,
    };

    #[test]
    fn a_proposal_runs_only_once_approved_and_is_never_trusted() {
        for (name, runs, tier) in [
            ("refs/heads/main", true, "standard"),
            ("refs/heads/refs/pulls/7/head", true, "standard"),
            ("refs/tags/1.0.0", true, "standard"),
            ("refs/pulls/7/checks", true, "untrusted"),
            ("refs/pulls/7/head", false, "untrusted"),
            ("refs/pulls/7", false, "untrusted"),
            ("refs/notes/commits", false, "standard"),
        ] {
            assert_eq!(
                (runs_ci(name), push_trust_tier(name, false)),
                (runs, tier),
                "{name}"
            );
        }
    }

    #[test]
    fn a_ref_stays_untrusted_until_it_is_deleted() {
        let update = |new: &str, trusted: Option<bool>| {
            let mut data = serde_json::json!({"new": new});
            if let Some(trusted) = trusted {
                data["trusted"] = trusted.into();
            }
            RefMark::of(&data)
        };
        let (sha, zero) = ("a".repeat(40), "0".repeat(40));
        let after = |updates: &[RefMark]| updates.iter().fold(RefMark::Keep, |m, u| m.then(*u));
        let (theirs, ours) = (update(&sha, Some(false)), update(&sha, None));
        let gone = update(&zero, Some(false));
        assert_eq!(after(&[ours]), RefMark::Keep);
        assert_eq!(after(&[theirs, ours]), RefMark::Set);
        assert_eq!(after(&[theirs, gone, ours]), RefMark::Clear);
        assert_eq!(after(&[theirs, gone, theirs]), RefMark::Set);

        assert_eq!(push_trust_tier("refs/heads/fix", true), "untrusted");
        assert_eq!(push_trust_tier("refs/tags/v1", true), "untrusted");
        assert_eq!(push_trust_tier("refs/heads/main", true), "standard");
    }

    fn output(line: &str) -> serde_json::Value {
        serde_json::json!({"category": {"type": "Task", "data": {"event": "Output", "data": {
            "name": "build", "stream": "Stdout", "content": line}}}})
    }

    #[test]
    fn past_its_budget_an_attempt_keeps_everything_but_task_output() {
        let planned = serde_json::json!({"category": {"type": "Ci", "data": {
            "event": "PipelinePlanned", "data": {"tasks": []}}}});
        assert!(is_task_output(&output("x")));
        assert!(!is_task_output(&planned));

        let mut used = 0;
        assert_eq!(
            keep_within(vec![output("a"), planned.clone()], &mut used).len(),
            2
        );
        assert!(used > 0);

        let mut used = MAX_RUNNER_EVENTS_BYTES;
        let kept = keep_within(vec![output("a"), planned.clone()], &mut used);
        assert_eq!(kept, vec![planned]);
    }

    #[test]
    fn a_push_runs_the_pipelines_its_ref_triggers() {
        let pipelines = Pipelines {
            environments: BTreeMap::new(),
            defaults: BTreeMap::new(),
            names: vec!["image".into(), "release".into(), "test".into()],
            refs: BTreeMap::from([
                ("image".into(), vec!["refs/heads/main".into()]),
                (
                    "release".into(),
                    vec!["refs/heads/release/*".into(), "refs/tags/v*".into()],
                ),
            ]),
        };
        let on = |ref_name| pipelines.on(ref_name).cloned().collect::<Vec<_>>();
        assert_eq!(on("refs/heads/main"), ["image", "test"]);
        assert_eq!(on("refs/heads/claude/topic"), ["test"]);
        assert_eq!(on("refs/heads/release/1"), ["release", "test"]);
        assert_eq!(on("refs/tags/v1.0.0"), ["release", "test"]);
        assert_eq!(Pipelines::default().on("refs/heads/main").count(), 0);
    }

    #[test]
    fn lease_tokens_use_csprng_256_bit_entropy() {
        let a = generate_lease_token().expect("token a");
        let b = generate_lease_token().expect("token b");
        assert_ne!(a, b);
        let hex_part = a.strip_prefix("lease_").expect("lease_ prefix");
        assert_eq!(hex_part.len(), 64);
        assert!(
            hex_part
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        );
    }

    #[test]
    fn attempt_view_never_serializes_lease_token() {
        let view = CiAttemptView {
            environment: None,
            requested_by: None,
            attempt_id: "att_1".to_owned(),
            run_id: "run_1".to_owned(),
            repo_id: "repo_1".to_owned(),
            attempt_number: 1,
            state: "running".to_owned(),
            lease_expires_at_ms: 1000,
            instance_id: Some("inst_1".to_owned()),
            exit_code: None,
            report_object_key: None,
            report_sha256: None,
            summary: None,
            failure_reason: None,
            dispatched_at_ms: Some(500),
            completed_at_ms: None,
            created_at_ms: 400,
            updated_at_ms: 500,
        };
        let json = serde_json::to_value(&view).expect("serialize");
        assert!(json.get("lease_token").is_none());
    }
}
