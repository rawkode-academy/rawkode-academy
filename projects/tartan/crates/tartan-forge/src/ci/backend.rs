//! Shared [`RunnerBackend`] trait, [`DisabledRunnerBackend`], and deterministic fault-injecting
//! [`FakeRunnerBackend`].

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fmt;
use std::sync::Mutex;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::ci::report::{MAX_REPORT_BYTES, REPORT_SCHEMA_VERSION};
use crate::clock::now_ms;

/// Request passed to [`RunnerBackend::create`] to launch an ephemeral runner for one CI attempt.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateInstanceRequest {
    /// Immutable repository actor id.
    pub repo_id: String,
    /// Stable CI run id.
    pub run_id: String,
    /// Unique CI attempt id (used as idempotency/lookup label for `find_by_attempt`).
    pub attempt_id: String,
    /// 1-based attempt number on `run_id`.
    pub attempt_number: u32,
    /// Stable cuenv project name.
    pub project_name: String,
    /// Project root directory within the repository.
    pub project_root: String,
    /// Pipeline name to execute.
    pub pipeline_name: String,
    /// Public read-only Git clone URL for the repository.
    #[serde(default)]
    pub clone_url: String,
    /// Git ref name (e.g. `"refs/heads/main"`).
    #[serde(default)]
    pub ref_name: String,
    /// Trigger event name (e.g. `"push"` or `"manual"`).
    #[serde(default)]
    pub event: String,
    /// Full lowercase head commit SHA.
    pub head_sha: String,
    /// Full lowercase base commit SHA, mutually exclusive with `no_base_reason`.
    pub base_sha: Option<String>,
    /// Reason no base commit exists, mutually exclusive with `base_sha`.
    pub no_base_reason: Option<String>,
    /// Digest-pinned runner container image (`@sha256:...`).
    pub runner_image: String,
    /// Pinned cuenv version/digest.
    pub cuenv_pin: String,
    /// Trust tier label for the run.
    pub trust_tier: String,
    /// Hard attempt deadline in seconds.
    pub deadline_secs: u64,
    /// Lease token fencing this attempt.
    pub lease_token: String,
}

/// Handle identifying an ephemeral runner instance managed by a [`RunnerBackend`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstanceHandle {
    /// Backend-assigned instance identifier.
    pub instance_id: String,
    /// Attempt id tagged on the instance.
    pub attempt_id: String,
    /// Run id tagged on the instance.
    pub run_id: String,
    /// Repository id tagged on the instance.
    pub repo_id: String,
    /// Timestamp when the instance was created (milliseconds since Unix epoch).
    pub created_at_ms: i64,
    /// Optional backend-enforced instance deadline (milliseconds since Unix epoch).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deadline_at_ms: Option<i64>,
}

/// Observed lifecycle phase of a runner instance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstancePhase {
    /// Instance is provisioning / starting.
    Pending,
    /// Instance is actively running.
    Running,
    /// Instance exited with an exit code and optional report payload.
    Exited {
        /// Process exit code.
        exit_code: i32,
        /// Optional raw JSON report bytes produced by the runner.
        report_bytes: Option<Vec<u8>>,
        /// Whether the backend terminated the instance due to timeout.
        timed_out: bool,
        /// Whether the instance ended due to cancellation.
        cancelled: bool,
        /// Optional infrastructure error detail reported by the backend.
        infra_error: Option<String>,
    },
    /// Instance disappeared unexpectedly on the backend.
    Lost {
        /// Description of why the instance was lost.
        reason: String,
    },
}

/// Observation returned by [`RunnerBackend::observe`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstanceObservation {
    /// Observed instance id.
    pub instance_id: String,
    /// Current lifecycle phase.
    pub phase: InstancePhase,
}

/// Errors returned by [`RunnerBackend`] operations.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum BackendError {
    /// Runner backend is disabled in deployment configuration.
    #[error("CI runner backend is disabled")]
    Disabled,
    /// Runner backend refused creation due to quota / capacity limits.
    #[error("CI runner quota exceeded: {0}")]
    QuotaExceeded(String),
    /// Named instance does not exist.
    #[error("CI runner instance not found: {0}")]
    NotFound(String),
    /// Transient transport/network/5xx error (e.g. ambiguous create).
    #[error("CI runner backend transient error: {0}")]
    Transient(String),
    /// Non-retryable backend / configuration error.
    #[error("CI runner backend error: {0}")]
    Permanent(String),
}

/// Backend interface for creating, observing, cancelling, and reaping ephemeral CI runner instances.
#[async_trait]
pub trait RunnerBackend: Send + Sync + fmt::Debug {
    /// Backend name (`"disabled"`, `"fake"`, `"namespace"`, ...).
    fn name(&self) -> &'static str;

    /// Launches a new runner instance labelled with `req.attempt_id`.
    async fn create(&self, req: &CreateInstanceRequest) -> Result<InstanceHandle, BackendError>;

    /// Looks up a previously created instance by `attempt_id` (used for crash / ambiguous-create recovery).
    async fn find_by_attempt(
        &self,
        attempt_id: &str,
    ) -> Result<Option<InstanceHandle>, BackendError>;

    /// Observes the current status of `instance_id`.
    async fn observe(&self, instance_id: &str) -> Result<InstanceObservation, BackendError>;

    /// Requests cancellation of `instance_id`. Idempotent.
    async fn cancel(&self, instance_id: &str) -> Result<(), BackendError>;

    /// Reaps/destroys `instance_id` so no orphaned compute instances remain. Idempotent.
    async fn reap(&self, instance_id: &str) -> Result<(), BackendError>;

    /// Lists all live (not yet reaped) instances managed by this backend.
    async fn list_managed(&self) -> Result<Vec<InstanceHandle>, BackendError>;
}

/// Default no-op runner backend installed when CI execution is disabled.
#[derive(Clone, Copy, Debug, Default)]
pub struct DisabledRunnerBackend;

#[async_trait]
impl RunnerBackend for DisabledRunnerBackend {
    fn name(&self) -> &'static str {
        "disabled"
    }

    async fn create(&self, _req: &CreateInstanceRequest) -> Result<InstanceHandle, BackendError> {
        Err(BackendError::Disabled)
    }

    async fn find_by_attempt(
        &self,
        _attempt_id: &str,
    ) -> Result<Option<InstanceHandle>, BackendError> {
        Ok(None)
    }

    async fn observe(&self, instance_id: &str) -> Result<InstanceObservation, BackendError> {
        Err(BackendError::NotFound(instance_id.to_owned()))
    }

    async fn cancel(&self, _instance_id: &str) -> Result<(), BackendError> {
        Ok(())
    }

    async fn reap(&self, _instance_id: &str) -> Result<(), BackendError> {
        Ok(())
    }

    async fn list_managed(&self) -> Result<Vec<InstanceHandle>, BackendError> {
        Ok(Vec::new())
    }
}

/// One synthetic task entry used by [`FakeScript`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FakeTaskResult {
    /// Task name.
    pub name: String,
    /// Task status (`"passed"`, `"failed"`, `"cached"`, `"skipped"`).
    pub status: String,
    /// Optional duration in milliseconds.
    pub duration_ms: Option<u64>,
}

impl FakeTaskResult {
    /// Convenience constructor for a passing task.
    pub fn passed(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            status: "success".to_owned(),
            duration_ms: Some(42),
        }
    }

    /// Convenience constructor for a failing task.
    pub fn failed(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            status: "failed".to_owned(),
            duration_ms: Some(15),
        }
    }
}

/// Scripted behavior for an attempt executed by [`FakeRunnerBackend`].
#[derive(Clone, Debug)]
pub enum FakeScript {
    /// Exit 0 with a valid schema v1 report matching the request.
    Pass {
        /// Tasks recorded in the report (defaults to a single passing `"test"` task if empty).
        tasks: Vec<FakeTaskResult>,
    },
    /// Exit 0 with explicit `selection: "no_affected_tasks"`, `tasks: []`, and `no_base: None`.
    PassedNoWork,
    /// Non-zero exit code (task failure).
    TaskFailure {
        /// Non-zero exit code.
        exit_code: i32,
        /// Optional report payload.
        report_bytes: Option<Vec<u8>>,
    },
    /// Exit 0 with no report bytes (`report_invalid`).
    MissingReport,
    /// Exit 0 with corrupt / non-JSON bytes (`report_invalid`).
    CorruptReport(Vec<u8>),
    /// Exit 0 with a > 1 MiB report (`report_invalid`).
    OversizedReport,
    /// Exit 0 with a report containing one or more mismatched identity/context fields (`report_invalid`).
    MismatchedReport {
        /// Override `schema_version`.
        schema_version: Option<String>,
        /// Override `context.sha`.
        sha: Option<String>,
        /// Override `context.project_name`.
        project_name: Option<String>,
        /// Override `context.pipeline`.
        pipeline: Option<String>,
        /// Override `metadata.run_id`.
        run_id: Option<String>,
        /// Override `metadata.attempt_id`.
        attempt_id: Option<String>,
    },
    /// Exit 0 with a contradictory report (`report_invalid`).
    ContradictoryReport {
        /// Report `status` field.
        status: Option<String>,
        /// Report `selection` field.
        selection: String,
        /// Report `no_base` field.
        no_base: Option<String>,
        /// Report `tasks` field.
        tasks: Vec<FakeTaskResult>,
    },
    /// Creates the instance in backend state AND returns a transient transport error so
    /// crash/retry recovery must call `find_by_attempt`.
    AmbiguousCreate {
        /// Behavior of the created instance once recovered via `find_by_attempt`.
        inner: Box<FakeScript>,
    },
    /// Stays `Running` for `observations_before_exit` calls to `observe`, then finishes with `inner`.
    Slow {
        /// Number of `observe` calls that return `Running` before exiting.
        observations_before_exit: u32,
        /// Terminal script once `observations_before_exit` elapses.
        inner: Box<FakeScript>,
    },
    /// Stays `Running` indefinitely until cancelled, timed out, or manually completed via
    /// [`FakeRunnerBackend::complete_attempt`].
    Hanging,
    /// Fails `create` with [`BackendError::QuotaExceeded`] without creating an instance.
    QuotaFailure(String),
    /// Instance exits with an infrastructure error.
    InfraError(String),
    /// Instance is lost unexpectedly on observation.
    Lost(String),
    /// Exit with arbitrary exit code and raw report bytes.
    Custom {
        /// Exit code.
        exit_code: i32,
        /// Raw report bytes.
        report_bytes: Option<Vec<u8>>,
    },
}

impl Default for FakeScript {
    fn default() -> Self {
        Self::Pass {
            tasks: vec![FakeTaskResult::passed("test")],
        }
    }
}

#[derive(Clone, Debug)]
struct FakeInstance {
    handle: InstanceHandle,
    req: CreateInstanceRequest,
    script: FakeScript,
    observations: u32,
    cancelled: bool,
    reaped: bool,
    manual_exit: Option<InstancePhase>,
}

#[derive(Debug, Default)]
struct FakeState {
    next_id: u64,
    default_script: FakeScript,
    queued_scripts: VecDeque<FakeScript>,
    scripts_by_head_sha: HashMap<String, FakeScript>,
    instances: BTreeMap<String, FakeInstance>,
    by_attempt: HashMap<String, String>,
    create_calls: Vec<CreateInstanceRequest>,
    find_by_attempt_calls: Vec<String>,
    cancelled_instances: Vec<String>,
    reaped_instances: Vec<String>,
}

/// Deterministic, fault-injecting [`RunnerBackend`] for testing every M1 invariant.
pub struct FakeRunnerBackend {
    state: Mutex<FakeState>,
}

impl fmt::Debug for FakeRunnerBackend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FakeRunnerBackend").finish()
    }
}

impl Default for FakeRunnerBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeRunnerBackend {
    /// Creates a new fake backend whose default script is a valid passing run.
    pub fn new() -> Self {
        Self {
            state: Mutex::new(FakeState::default()),
        }
    }

    /// Sets the fallback script used when no queued or per-SHA script matches.
    pub fn set_default_script(&self, script: FakeScript) {
        self.lock().default_script = script;
    }

    /// Enqueues a script for the next `create` call (FIFO).
    pub fn push_script(&self, script: FakeScript) {
        self.lock().queued_scripts.push_back(script);
    }

    /// Binds a script to any `create` call targeting `head_sha` (useful for out-of-order tests).
    pub fn script_for_head(&self, head_sha: impl Into<String>, script: FakeScript) {
        self.lock()
            .scripts_by_head_sha
            .insert(head_sha.into().to_ascii_lowercase(), script);
    }

    /// Manually completes a hanging or slow instance (for deterministic out-of-order completion).
    pub fn complete_attempt(&self, attempt_id: &str, script: FakeScript) -> bool {
        let mut state = self.lock();
        let Some(instance_id) = state.by_attempt.get(attempt_id).cloned() else {
            return false;
        };
        let Some(inst) = state.instances.get_mut(&instance_id) else {
            return false;
        };
        inst.manual_exit = Some(script_to_exit_phase(&inst.req, &script));
        true
    }

    /// Returns all currently active (created and not yet reaped) instances.
    pub fn active_instances(&self) -> Vec<InstanceHandle> {
        self.lock()
            .instances
            .values()
            .filter(|inst| !inst.reaped)
            .map(|inst| inst.handle.clone())
            .collect()
    }

    /// Returns the IDs of all instances that were reaped.
    pub fn reaped_instances(&self) -> Vec<String> {
        self.lock().reaped_instances.clone()
    }

    /// Returns the IDs of all instances that had `cancel` called on them.
    pub fn cancelled_instances(&self) -> Vec<String> {
        self.lock().cancelled_instances.clone()
    }

    /// Returns all `create` requests received in order.
    pub fn create_calls(&self) -> Vec<CreateInstanceRequest> {
        self.lock().create_calls.clone()
    }

    /// Returns all `attempt_id`s looked up via `find_by_attempt`.
    pub fn find_by_attempt_calls(&self) -> Vec<String> {
        self.lock().find_by_attempt_calls.clone()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, FakeState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[async_trait]
impl RunnerBackend for FakeRunnerBackend {
    fn name(&self) -> &'static str {
        "fake"
    }

    async fn create(&self, req: &CreateInstanceRequest) -> Result<InstanceHandle, BackendError> {
        let mut state = self.lock();
        state.create_calls.push(req.clone());

        let script = state
            .scripts_by_head_sha
            .get(&req.head_sha)
            .cloned()
            .or_else(|| state.queued_scripts.pop_front())
            .unwrap_or_else(|| state.default_script.clone());

        if let FakeScript::QuotaFailure(msg) = script {
            return Err(BackendError::QuotaExceeded(msg));
        }

        let (ambiguous, effective_script) = match script {
            FakeScript::AmbiguousCreate { inner } => (true, *inner),
            other => (false, other),
        };

        state.next_id += 1;
        let instance_id = format!("fake-inst-{}", state.next_id);
        let handle = InstanceHandle {
            instance_id: instance_id.clone(),
            attempt_id: req.attempt_id.clone(),
            run_id: req.run_id.clone(),
            repo_id: req.repo_id.clone(),
            created_at_ms: now_ms(),
            deadline_at_ms: Some(
                now_ms().saturating_add(
                    i64::try_from(req.deadline_secs)
                        .unwrap_or(900)
                        .saturating_mul(1000),
                ),
            ),
        };
        state
            .by_attempt
            .insert(req.attempt_id.clone(), instance_id.clone());
        state.instances.insert(
            instance_id,
            FakeInstance {
                handle: handle.clone(),
                req: req.clone(),
                script: effective_script,
                observations: 0,
                cancelled: false,
                reaped: false,
                manual_exit: None,
            },
        );

        if ambiguous {
            return Err(BackendError::Transient(
                "simulated ambiguous transport timeout after instance creation".into(),
            ));
        }

        Ok(handle)
    }

    async fn find_by_attempt(
        &self,
        attempt_id: &str,
    ) -> Result<Option<InstanceHandle>, BackendError> {
        let mut state = self.lock();
        state.find_by_attempt_calls.push(attempt_id.to_owned());
        let found = state
            .by_attempt
            .get(attempt_id)
            .and_then(|id| state.instances.get(id))
            .filter(|inst| !inst.reaped)
            .map(|inst| inst.handle.clone());
        Ok(found)
    }

    async fn observe(&self, instance_id: &str) -> Result<InstanceObservation, BackendError> {
        let mut state = self.lock();
        let inst = state
            .instances
            .get_mut(instance_id)
            .ok_or_else(|| BackendError::NotFound(instance_id.to_owned()))?;
        inst.observations += 1;

        if inst.cancelled {
            return Ok(InstanceObservation {
                instance_id: instance_id.to_owned(),
                phase: InstancePhase::Exited {
                    exit_code: 137,
                    report_bytes: None,
                    timed_out: false,
                    cancelled: true,
                    infra_error: None,
                },
            });
        }

        if let Some(phase) = &inst.manual_exit {
            return Ok(InstanceObservation {
                instance_id: instance_id.to_owned(),
                phase: phase.clone(),
            });
        }

        let phase = match &inst.script {
            FakeScript::Hanging => InstancePhase::Running,
            FakeScript::Slow {
                observations_before_exit,
                inner,
            } => {
                if inst.observations <= *observations_before_exit {
                    InstancePhase::Running
                } else {
                    script_to_exit_phase(&inst.req, inner)
                }
            }
            other => script_to_exit_phase(&inst.req, other),
        };

        Ok(InstanceObservation {
            instance_id: instance_id.to_owned(),
            phase,
        })
    }

    async fn cancel(&self, instance_id: &str) -> Result<(), BackendError> {
        let mut state = self.lock();
        if let Some(inst) = state.instances.get_mut(instance_id) {
            inst.cancelled = true;
            if !state.cancelled_instances.iter().any(|id| id == instance_id) {
                state.cancelled_instances.push(instance_id.to_owned());
            }
        }
        Ok(())
    }

    async fn reap(&self, instance_id: &str) -> Result<(), BackendError> {
        let mut state = self.lock();
        if let Some(inst) = state.instances.get_mut(instance_id)
            && !inst.reaped
        {
            inst.reaped = true;
            state.reaped_instances.push(instance_id.to_owned());
        }
        Ok(())
    }

    async fn list_managed(&self) -> Result<Vec<InstanceHandle>, BackendError> {
        Ok(self.active_instances())
    }
}

fn script_to_exit_phase(req: &CreateInstanceRequest, script: &FakeScript) -> InstancePhase {
    match script {
        FakeScript::Pass { tasks } => {
            let tasks = if tasks.is_empty() {
                vec![FakeTaskResult::passed("test")]
            } else {
                tasks.clone()
            };
            let report = build_report_bytes(req, "success", "executed", None, &tasks);
            InstancePhase::Exited {
                exit_code: 0,
                report_bytes: Some(report),
                timed_out: false,
                cancelled: false,
                infra_error: None,
            }
        }
        FakeScript::PassedNoWork => {
            let report = build_report_bytes(req, "success", "no_affected_tasks", None, &[]);
            InstancePhase::Exited {
                exit_code: 0,
                report_bytes: Some(report),
                timed_out: false,
                cancelled: false,
                infra_error: None,
            }
        }
        FakeScript::TaskFailure {
            exit_code,
            report_bytes,
        } => InstancePhase::Exited {
            exit_code: if *exit_code == 0 { 1 } else { *exit_code },
            report_bytes: report_bytes.clone(),
            timed_out: false,
            cancelled: false,
            infra_error: None,
        },
        FakeScript::MissingReport => InstancePhase::Exited {
            exit_code: 0,
            report_bytes: None,
            timed_out: false,
            cancelled: false,
            infra_error: None,
        },
        FakeScript::CorruptReport(bytes) => InstancePhase::Exited {
            exit_code: 0,
            report_bytes: Some(bytes.clone()),
            timed_out: false,
            cancelled: false,
            infra_error: None,
        },
        FakeScript::OversizedReport => InstancePhase::Exited {
            exit_code: 0,
            report_bytes: Some(vec![b'x'; MAX_REPORT_BYTES + 128]),
            timed_out: false,
            cancelled: false,
            infra_error: None,
        },
        FakeScript::MismatchedReport {
            schema_version,
            sha,
            project_name,
            pipeline,
            run_id,
            attempt_id,
        } => {
            let val = json!({
                "schema_version": schema_version.as_deref().unwrap_or(REPORT_SCHEMA_VERSION),
                "project_name": project_name.as_deref().unwrap_or(&req.project_name),
                "pipeline": pipeline.as_deref().unwrap_or(&req.pipeline_name),
                "selection": "executed",
                "status": "success",
                "context": {
                    "sha": sha.as_deref().unwrap_or(&req.head_sha),
                    "base_sha": req.base_sha,
                    "metadata": {
                        "run_id": run_id.as_deref().unwrap_or(&req.run_id),
                        "attempt_id": attempt_id.as_deref().unwrap_or(&req.attempt_id),
                    },
                },
                "tasks": [{"name": "test", "status": "success"}],
            });
            InstancePhase::Exited {
                exit_code: 0,
                report_bytes: Some(serde_json::to_vec(&val).unwrap_or_default()),
                timed_out: false,
                cancelled: false,
                infra_error: None,
            }
        }
        FakeScript::ContradictoryReport {
            status,
            selection,
            no_base,
            tasks,
        } => {
            let report = build_report_bytes(
                req,
                status.as_deref().unwrap_or("success"),
                selection,
                no_base.as_deref(),
                tasks,
            );
            InstancePhase::Exited {
                exit_code: 0,
                report_bytes: Some(report),
                timed_out: false,
                cancelled: false,
                infra_error: None,
            }
        }
        FakeScript::InfraError(reason) => InstancePhase::Exited {
            exit_code: 1,
            report_bytes: None,
            timed_out: false,
            cancelled: false,
            infra_error: Some(reason.clone()),
        },
        FakeScript::Lost(reason) => InstancePhase::Lost {
            reason: reason.clone(),
        },
        FakeScript::Custom {
            exit_code,
            report_bytes,
        } => InstancePhase::Exited {
            exit_code: *exit_code,
            report_bytes: report_bytes.clone(),
            timed_out: false,
            cancelled: false,
            infra_error: None,
        },
        FakeScript::AmbiguousCreate { inner } | FakeScript::Slow { inner, .. } => {
            script_to_exit_phase(req, inner)
        }
        FakeScript::Hanging => InstancePhase::Running,
        FakeScript::QuotaFailure(msg) => InstancePhase::Exited {
            exit_code: 1,
            report_bytes: None,
            timed_out: false,
            cancelled: false,
            infra_error: Some(format!("quota_exceeded: {msg}")),
        },
    }
}

fn build_report_bytes(
    req: &CreateInstanceRequest,
    status: &str,
    selection: &str,
    no_base: Option<&str>,
    tasks: &[FakeTaskResult],
) -> Vec<u8> {
    let tasks_json: Vec<Value> = tasks
        .iter()
        .map(|t| {
            let mut map = serde_json::Map::new();
            map.insert("name".into(), Value::String(t.name.clone()));
            map.insert("status".into(), Value::String(t.status.clone()));
            if let Some(ms) = t.duration_ms {
                map.insert("duration_ms".into(), Value::from(ms));
            }
            Value::Object(map)
        })
        .collect();

    let mut context = serde_json::Map::new();
    context.insert("sha".into(), Value::String(req.head_sha.clone()));
    if let Some(base) = &req.base_sha {
        context.insert("base_sha".into(), Value::String(base.clone()));
    }
    if let Some(no_base) = no_base {
        context.insert("no_base".into(), Value::String(no_base.to_owned()));
    }
    context.insert(
        "metadata".into(),
        json!({
            "run_id": req.run_id,
            "attempt_id": req.attempt_id,
        }),
    );

    let mut root = serde_json::Map::new();
    root.insert(
        "schema_version".into(),
        Value::String(REPORT_SCHEMA_VERSION.to_owned()),
    );
    root.insert(
        "project_name".into(),
        Value::String(req.project_name.clone()),
    );
    root.insert("pipeline".into(), Value::String(req.pipeline_name.clone()));
    root.insert("selection".into(), Value::String(selection.to_owned()));
    root.insert("status".into(), Value::String(status.to_owned()));
    root.insert("context".into(), Value::Object(context));
    root.insert("tasks".into(), Value::Array(tasks_json));
    serde_json::to_vec(&Value::Object(root)).unwrap_or_default()
}
