//! Tamper-resistant CI attempt bootstrapper for ephemeral Tartan runner instances.
//!
//! Runs inside an ephemeral runner container (typically as UID 0 before dropping privileges to an
//! unprivileged runner UID/GID), prepares a pristine detached Git checkout at an exact commit SHA,
//! optionally restores pre-baked read-only `cue.mod/gen` provider schemas, writes a read-only
//! (`0444`) generic M2 `--context-file` JSON document, passes a zero-`unsafe` inherited report pipe
//! (`--report-fd >= 3`) to `cuenv ci`, strips all ambient credentials/secrets from the child
//! environment, independently observes the child exit code / signal, caps the report channel at
//! `1 MiB`, and emits a single structured JSON [`BootstrapEnvelope`].

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::{self, Read, Write as _};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

pub mod events;
mod memory;

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};

/// Supported `cuenv ci --context-file` schema version (matches cuenv M2).
pub const CONTEXT_FILE_VERSION: &str = "1";
/// Provider name emitted into `context.json`.
pub const CONTEXT_PROVIDER_NAME: &str = "tartan";
/// Environment variable used to pass [`RegistryLogin::grant`] outside CLI argv (`--spec-b64`).
pub const REGISTRY_GRANT_ENV_VAR: &str = "TARTAN_BOOTSTRAP_REGISTRY_GRANT";
/// Environment variable carrying the secret the bootstrap presents when it pushes its result
/// to `--result-url` (never in CLI argv, never passed to `cuenv`).
pub const RESULT_TOKEN_ENV_VAR: &str = "TARTAN_BOOTSTRAP_RESULT_TOKEN";
/// Environment variable carrying the secret the job presents for a signed identity token
/// (never in CLI argv). `cuenv ci` gets it as [`ID_TOKEN_SECRET_ENV_VAR`].
pub const IDENTITY_SECRET_ENV_VAR: &str = "TARTAN_BOOTSTRAP_IDENTITY_SECRET";
/// Where `cuenv ci` asks the forge for a signed identity token: `POST {"audience": …}`.
pub const ID_TOKEN_URL_ENV_VAR: &str = "TARTAN_ID_TOKEN_URL";
/// The bearer secret `cuenv ci` presents to [`ID_TOKEN_URL_ENV_VAR`].
pub const ID_TOKEN_SECRET_ENV_VAR: &str = "TARTAN_ID_TOKEN_SECRET";
/// Environment variable carrying the variables of the run's inputs, a JSON object (never in CLI
/// argv). `cuenv ci` gets each of them.
pub const INPUTS_ENV_VAR: &str = "TARTAN_BOOTSTRAP_INPUTS";
/// What the variable of an input starts with. Nothing else is taken from [`INPUTS_ENV_VAR`].
const INPUT_VARIABLE_PREFIX: &str = "TARTAN_INPUT_";
/// Largest envelope pushed to the forge; a larger one is pushed without its report.
pub const MAX_PUSHED_RESULT_BYTES: usize = 960 * 1024;
/// How long the bootstrap keeps retrying a result push the forge has not yet accepted.
pub const RESULT_PUSH_WINDOW: Duration = Duration::from_secs(15 * 60);
/// Hard upper bound on report bytes drained from `--report-fd` (1 MiB).
pub const MAX_REPORT_BYTES: usize = 1024 * 1024;
/// Maximum combined stdout/stderr tail retained in [`BootstrapEnvelope::log_tail`].
pub const MAX_LOG_TAIL_BYTES: usize = 32 * 1024;
/// Hard upper bound on total bytes drained from a single `cuenv ci` stdout or stderr pipe before
/// closing the read end to prevent infinite-output CPU DoS (8 MiB).
const MAX_LOG_DRAIN_BYTES: usize = 8 * 1024 * 1024;
/// Hard upper bound on bytes captured from a single `git` stdout or stderr pipe (256 KiB).
const MAX_GIT_OUTPUT_BYTES: usize = 256 * 1024;
/// Default timeout for individual `git` commands (5 minutes).
pub const DEFAULT_GIT_TIMEOUT_SECS: u64 = 300;
/// Default timeout for `cuenv ci` execution when no `deadline_secs` is specified (15 minutes).
pub const DEFAULT_EXECUTION_TIMEOUT_SECS: u64 = 900;
/// Polling interval while waiting for a child process with a deadline.
const CHILD_WAIT_POLL_INTERVAL: Duration = Duration::from_millis(25);
/// Grace window for pipe reader threads to finish after the child process exits.
const PIPE_DRAIN_GRACE: Duration = Duration::from_secs(2);
/// Default sanitized `PATH` passed to `cuenv ci` when none is explicitly configured.
pub const DEFAULT_RUNNER_PATH: &str =
    "/nix/var/nix/profiles/default/bin:/usr/local/bin:/usr/bin:/bin";

/// Safe, non-secret system environment variables that may be forwarded if present.
const SAFE_PASSTHROUGH_ENV_VARS: &[&str] = &[
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "NIX_SSL_CERT_FILE",
    "NIX_PATH",
    "NIX_PROFILES",
    "NIX_REMOTE",
    "LANG",
    "LC_ALL",
    "TZ",
    "TRACEPARENT",
    "TRACESTATE",
];

/// How `HEAD` is compared against a base commit SHA in `context.json`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BaseCompareMode {
    /// Compare `base..HEAD` directly (`Since::Revision`).
    #[default]
    Revision,
    /// Compare `merge-base(base, HEAD)..HEAD` (`Since::MergeBaseWith`).
    MergeBase,
}

/// Policy when `base_sha` cannot be resolved in the checkout.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnresolvableBasePolicy {
    /// Fail the run (default).
    #[default]
    Fail,
    /// Fall back to running the full pipeline with a `NoBase` explanation.
    FullRun,
}

/// The forge registry login an attempt's image task pushes with. The grant is good only for
/// `image_prefix` (the attempt's `ci/<attempt_id>` quarantine image) and only while the attempt
/// runs; the forge promotes what the attempt pushed there after it passes.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistryLogin {
    /// The forge's registry host (`code.example.com`, with a port if it has one).
    pub host: String,
    /// The quarantine image prefix, `<host>/<repository path>/ci/<attempt_id>`.
    pub image_prefix: String,
    /// The attempt's registry grant (may be omitted in `--spec-b64` and supplied via
    /// [`REGISTRY_GRANT_ENV_VAR`]).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub grant: String,
}

impl std::fmt::Debug for RegistryLogin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RegistryLogin")
            .field("host", &self.host)
            .field("image_prefix", &self.image_prefix)
            .field("grant", &"<redacted>")
            .finish()
    }
}

impl RegistryLogin {
    fn validate(&self) -> Result<()> {
        if self.host.is_empty()
            || self.host.contains("://")
            || self.host.contains('/')
            || self.host.chars().any(char::is_whitespace)
        {
            bail!("registry host must be a bare host");
        }
        let Some(rest) = self.image_prefix.strip_prefix(&format!("{}/", self.host)) else {
            bail!("registry image_prefix must start with the registry host");
        };
        if rest.is_empty() || !rest.contains("/ci/") {
            bail!("registry image_prefix must name a ci/<attempt> quarantine image");
        }
        if !self.grant.starts_with("tartan_ci_") {
            bail!("registry grant is not a Tartan CI grant");
        }
        Ok(())
    }

    /// The Docker `config.json` that logs in to the forge with the grant.
    #[must_use]
    pub fn docker_config(&self) -> serde_json::Value {
        let auth = STANDARD.encode(format!("tartan:{}", self.grant));
        serde_json::json!({ "auths": { self.host.clone(): { "auth": auth } } })
    }
}

/// Non-secret attempt launch specification passed from Tartan's runner backend into the VM.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BootstrapLaunchSpec {
    /// Public read-only Git clone URL (must not contain embedded credentials).
    pub clone_url: String,
    /// Exact full lowercase commit SHA to check out (40 or 64 hex chars).
    pub head_sha: String,
    /// Optional base commit SHA (mutually exclusive with `no_base_reason`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_sha: Option<String>,
    /// Optional explicit no-base reason (mutually exclusive with `base_sha`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub no_base_reason: Option<String>,
    /// Comparison mode for `base_sha` (defaults to `"revision"`).
    #[serde(default)]
    pub base_mode: BaseCompareMode,
    /// Policy when `base_sha` cannot be resolved (defaults to `"fail"`).
    #[serde(default)]
    pub on_unresolvable: UnresolvableBasePolicy,
    /// Relative project root path inside the repository (e.g. `"."` or `"projects/tartan"`).
    pub project_root: String,
    /// Pipeline name to execute (e.g. `"default"`).
    pub pipeline_name: String,
    /// Ledger run identifier.
    pub run_id: String,
    /// Ledger attempt identifier.
    pub attempt_id: String,
    /// Git ref name (e.g. `"refs/heads/main"`).
    pub ref_name: String,
    /// Trigger event name (e.g. `"push"` or `"manual"`).
    pub event: String,
    /// The registry login for an attempt that pushes images, if the forge gave one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registry: Option<RegistryLogin>,
    /// Optional hard execution timeout in seconds enforced on `cuenv ci`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deadline_secs: Option<u64>,
    /// Optional W3C Trace Context `traceparent` propagated from the dispatching forge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub traceparent: Option<String>,
    /// Optional W3C Trace Context `tracestate` propagated from the dispatching forge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracestate: Option<String>,
}

impl BootstrapLaunchSpec {
    /// Validates every field of the launch specification before executing any commands.
    pub fn validate(&self) -> Result<()> {
        self.validate_with_options(false)
    }

    /// Validates the launch specification, optionally allowing bare local repository paths
    /// (for explicit offline test mode only).
    pub fn validate_with_options(&self, allow_local_clone_url: bool) -> Result<()> {
        validate_clone_url(&self.clone_url, allow_local_clone_url)?;
        validate_commit_sha("head_sha", &self.head_sha)?;
        match (&self.base_sha, &self.no_base_reason) {
            (Some(base), None) => validate_commit_sha("base_sha", base)?,
            (None, Some(reason)) => {
                if reason.trim().is_empty() {
                    bail!("no_base_reason must not be empty");
                }
            }
            (Some(_), Some(_)) => {
                bail!("base_sha and no_base_reason are mutually exclusive");
            }
            (None, None) => {
                bail!("either base_sha or no_base_reason must be provided");
            }
        }
        validate_project_root(&self.project_root)?;
        validate_non_empty("pipeline_name", &self.pipeline_name)?;
        validate_non_empty("run_id", &self.run_id)?;
        validate_non_empty("attempt_id", &self.attempt_id)?;
        validate_non_empty("ref_name", &self.ref_name)?;
        if self.ref_name.trim().eq_ignore_ascii_case("current") {
            bail!("ref_name must not be the placeholder value 'current'");
        }
        validate_non_empty("event", &self.event)?;
        if let Some(secs) = self.deadline_secs
            && secs == 0
        {
            bail!("deadline_secs must be >= 1");
        }
        if let Some(registry) = &self.registry {
            registry.validate()?;
        }
        if let Some(tp) = &self.traceparent {
            validate_no_control("traceparent", tp)?;
        }
        if let Some(ts) = &self.tracestate {
            validate_no_control("tracestate", ts)?;
        }
        Ok(())
    }

    /// Builds the M2 `cuenv ci --context-file` JSON document matching `ContextFileDocument`.
    pub fn to_context_file_document(&self) -> ContextFileDocument {
        let base = match (&self.base_sha, &self.no_base_reason) {
            (Some(sha), _) => ContextBaseSpec::Sha {
                sha: sha.clone(),
                mode: self.base_mode,
                ref_name: None,
                on_unresolvable: self.on_unresolvable,
            },
            (None, Some(reason)) => ContextBaseSpec::NoBase {
                reason: reason.clone(),
            },
            (None, None) => ContextBaseSpec::NoBase {
                reason: "unspecified".to_owned(),
            },
        };
        let mut metadata = BTreeMap::new();
        metadata.insert("run_id".to_owned(), self.run_id.clone());
        metadata.insert("attempt_id".to_owned(), self.attempt_id.clone());
        ContextFileDocument {
            version: CONTEXT_FILE_VERSION.to_owned(),
            provider: CONTEXT_PROVIDER_NAME.to_owned(),
            event: self.event.clone(),
            ref_name: self.ref_name.clone(),
            sha: self.head_sha.clone(),
            base,
            checkout: CheckoutSpec {
                require_clean: true,
            },
            metadata,
        }
    }
}

/// Generic M2 `--context-file` JSON document consumed by `cuenv ci`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextFileDocument {
    /// Context schema version (`"1"`).
    pub version: String,
    /// Provider name (`"tartan"`).
    pub provider: String,
    /// Trigger event (`"push"`, `"manual"`, ...).
    pub event: String,
    /// Git ref name (`"refs/heads/main"`).
    pub ref_name: String,
    /// Full lowercase commit SHA.
    pub sha: String,
    /// Base comparison specification.
    pub base: ContextBaseSpec,
    /// Checkout verification options.
    pub checkout: CheckoutSpec,
    /// Correlation metadata (`run_id`, `attempt_id`).
    pub metadata: BTreeMap<String, String>,
}

/// Base comparison specification inside [`ContextFileDocument`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ContextBaseSpec {
    /// Explicit base commit SHA comparison.
    Sha {
        /// Base commit SHA.
        sha: String,
        /// Revision or merge-base comparison mode.
        mode: BaseCompareMode,
        /// Optional base ref name.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ref_name: Option<String>,
        /// Behavior when `sha` cannot be resolved.
        on_unresolvable: UnresolvableBasePolicy,
    },
    /// No base commit exists for affected-task filtering.
    NoBase {
        /// Human-readable reason no base exists.
        reason: String,
    },
}

/// Checkout cleanliness options inside [`ContextFileDocument`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckoutSpec {
    /// Require the git working tree to have no uncommitted tracked changes.
    pub require_clean: bool,
}

/// Structured JSON envelope printed to stdout by `tartan-attempt-bootstrap`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BootstrapEnvelope {
    /// Independently observed exit code of `cuenv ci` (or bootstrap error exit code).
    pub exit_code: i32,
    /// POSIX termination signal number, if the child was killed by a signal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signal: Option<i32>,
    /// Base64-encoded raw JSON bytes received over `--report-fd` (guaranteed `<= 1 MiB`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_bytes_b64: Option<String>,
    /// Error describing why a valid report payload was not captured, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_error: Option<String>,
    /// True when the child attempted to write more than `1 MiB` to `--report-fd`.
    #[serde(default)]
    pub report_oversized: bool,
    /// True when `HEAD` was independently verified to equal `spec.head_sha` with a clean tree.
    pub head_sha_verified: bool,
    /// True when `spec.base_sha` was resolved in the local git object store (false when no base or unresolved).
    pub base_sha_resolved: bool,
    /// Wall-clock duration of the attempt bootstrap + execution in milliseconds.
    pub elapsed_ms: u64,
    /// Bounded tail of `cuenv ci` stdout/stderr for operator diagnostics.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_tail: Option<String>,
    /// True when `cuenv ci` was terminated by the bootstrapper for exceeding its execution timeout.
    #[serde(default)]
    pub timed_out: bool,
}

/// Runtime filesystem and process execution options for [`run_attempt`].
#[derive(Clone, Debug)]
pub struct BootstrapOptions {
    /// Directory into which the pristine Git repository is checked out.
    pub work_dir: PathBuf,
    /// Root-owned read-only control directory where `context.json` (`0444`) is placed.
    pub control_dir: PathBuf,
    /// Writable ephemeral runtime directory for the runner's `HOME`, `TMPDIR`, and `CUENV_STATE_DIR`.
    pub runtime_dir: PathBuf,
    /// Path to the pinned `cuenv` binary.
    pub cuenv_bin: PathBuf,
    /// Path to the `git` binary.
    pub git_bin: PathBuf,
    /// Optional pre-baked read-only `cue.mod/gen` directory to restore into `work_dir/cue.mod/gen`.
    pub prebaked_cue_gen: Option<PathBuf>,
    /// Optional read-only offline npm cache directory (`npm_config_cache` + `npm_config_offline=true`).
    pub npm_cache_dir: Option<PathBuf>,
    /// Unprivileged UID to drop to when running as root.
    pub runner_uid: Option<u32>,
    /// Unprivileged GID to drop to when running as root.
    pub runner_gid: Option<u32>,
    /// Whether to drop privileges when running as UID 0.
    pub drop_privs: bool,
    /// Optional explicit `PATH` for the sanitized child environment.
    pub runner_path: Option<String>,
    /// Hard timeout applied to each `git` subprocess.
    pub git_timeout: Duration,
    /// Hard timeout applied to `cuenv ci` when [`BootstrapLaunchSpec::deadline_secs`] is absent.
    pub execution_timeout: Duration,
    /// Explicit local-test escape hatch permitting bare local filesystem repository paths as
    /// `clone_url` (never `file://`/`ssh://`/non-loopback `http://`). Must remain `false` in production.
    pub allow_local_clone_url: bool,
    /// Where to stream `cuenv ci`'s events while the attempt runs, when the forge takes them
    /// and the pinned cuenv can write them (`--events-fd`).
    pub events: Option<events::EventsSink>,
    /// Where `cuenv ci` gets a signed identity token, when the forge gave the attempt a secret
    /// for one.
    pub identity: Option<IdentitySource>,
    /// The variables of the run's inputs, which `cuenv ci` gets.
    pub inputs: BTreeMap<String, String>,
}

/// Where a job gets a signed token that says which job it is, and the secret it presents.
#[derive(Clone)]
pub struct IdentitySource {
    /// `POST` target: the forge's `/-/ci/attempts/<id>/identity`.
    pub url: String,
    /// The attempt's identity secret.
    pub secret: String,
}

impl std::fmt::Debug for IdentitySource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IdentitySource")
            .field("url", &self.url)
            .field("secret", &"<redacted>")
            .finish()
    }
}

impl IdentitySource {
    /// The identity endpoint of the attempt whose result goes to `result_url`
    /// (`…/-/ci/attempts/<id>/result`). `None` without a secret.
    #[must_use]
    pub fn beside_result(result_url: &str, secret: String) -> Option<Self> {
        let base = result_url.strip_suffix("/result")?;
        (!secret.trim().is_empty()).then(|| Self {
            url: format!("{base}/identity"),
            secret,
        })
    }
}

/// Reads the variables in [`INPUTS_ENV_VAR`].
pub fn input_variables(json: &str) -> Result<BTreeMap<String, String>, String> {
    if json.trim().is_empty() {
        return Ok(BTreeMap::new());
    }
    let variables: BTreeMap<String, String> =
        serde_json::from_str(json).map_err(|error| format!("the run's inputs: {error}"))?;
    match variables
        .keys()
        .find(|name| !name.starts_with(INPUT_VARIABLE_PREFIX))
    {
        Some(name) => Err(format!("{name} is not the variable of an input")),
        None => Ok(variables),
    }
}

impl Default for BootstrapOptions {
    fn default() -> Self {
        Self {
            work_dir: PathBuf::from("/workspace/src"),
            control_dir: PathBuf::from("/run/tartan-control"),
            runtime_dir: PathBuf::from("/workspace/runtime"),
            cuenv_bin: PathBuf::from("/usr/local/bin/cuenv"),
            git_bin: PathBuf::from("git"),
            prebaked_cue_gen: None,
            npm_cache_dir: None,
            runner_uid: Some(1000),
            runner_gid: Some(1000),
            drop_privs: true,
            runner_path: None,
            git_timeout: Duration::from_secs(DEFAULT_GIT_TIMEOUT_SECS),
            execution_timeout: Duration::from_secs(DEFAULT_EXECUTION_TIMEOUT_SECS),
            allow_local_clone_url: false,
            events: None,
            identity: None,
            inputs: BTreeMap::new(),
        }
    }
}

/// Executes a single CI attempt end-to-end and always returns a structured [`BootstrapEnvelope`].
pub fn run_attempt(spec: &BootstrapLaunchSpec, opts: &BootstrapOptions) -> BootstrapEnvelope {
    let started = Instant::now();
    let mut head_sha_verified = false;
    let mut base_sha_resolved = false;
    let root_span = tracing::info_span!(
        "bootstrap.run_attempt",
        run_id = %spec.run_id,
        attempt_id = %spec.attempt_id,
        pipeline = %spec.pipeline_name,
        project_root = %spec.project_root,
    );
    tartan_telemetry::set_parent_from_traceparent(
        &root_span,
        spec.traceparent.as_deref(),
        spec.tracestate.as_deref(),
    );
    let _enter = root_span.enter();

    let stream = opts.events.clone().map(events::EventStream::open);
    let monitor = (cfg!(target_os = "linux") && stream.is_some()).then(memory::Monitor::start);
    let mut steps = Steps {
        emitter: stream.as_ref().map(events::EventStream::emitter),
        open: None,
    };
    let outcome = run_attempt_inner(
        spec,
        opts,
        &mut steps,
        &mut head_sha_verified,
        &mut base_sha_resolved,
        started,
    );
    if let Err(error) = &outcome {
        steps.fail(&format!("{error:#}"));
    }
    steps.end(true);
    drop(steps);
    if let Some(stream) = stream {
        if let Some(memory) = monitor.and_then(memory::Monitor::finish) {
            stream.emitter().memory(&memory);
        }
        stream.finish();
    }

    match outcome {
        Ok(envelope) => envelope,
        Err(error) => BootstrapEnvelope {
            exit_code: 2,
            signal: None,
            report_bytes_b64: None,
            report_error: Some(format!("{error:#}")),
            report_oversized: false,
            head_sha_verified,
            base_sha_resolved,
            elapsed_ms: elapsed_u64(started),
            log_tail: Some(format!("bootstrap error: {error:#}")),
            timed_out: false,
        },
    }
}

/// What the attempt is doing, reported to the build as a task of its own (`tartan:checkout`,
/// `tartan:cuenv`) when the forge takes events.
struct Steps {
    emitter: Option<events::Emitter>,
    open: Option<(&'static str, Instant)>,
}

impl Steps {
    /// Ends the open step, as passed, and starts `task`.
    fn begin(&mut self, task: &'static str, command: &str) {
        self.end(true);
        if let Some(emitter) = &self.emitter {
            emitter.started(task, command);
        }
        self.open = Some((task, Instant::now()));
    }

    /// A line of progress for the open step.
    fn say(&self, line: &str) {
        if let (Some(emitter), Some((task, _))) = (&self.emitter, &self.open) {
            emitter.output(task, "stdout", line);
        }
    }

    /// Ends the open step.
    fn end(&mut self, success: bool) {
        self.end_with(success, None);
    }

    fn end_with(&mut self, success: bool, exit_code: Option<i32>) {
        if let Some((task, at)) = self.open.take()
            && let Some(emitter) = &self.emitter
        {
            emitter.completed(task, success, exit_code, at.elapsed());
        }
    }

    /// The open step failed with `error`.
    fn fail(&mut self, error: &str) {
        if let (Some(emitter), Some((task, _))) = (&self.emitter, &self.open) {
            for line in error.lines() {
                emitter.output(task, "stderr", line);
            }
        }
        self.end(false);
    }
}

/// Time the runner keeps back from the attempt's deadline to stop `cuenv ci` and send its
/// result and log before the forge gives the attempt up.
pub const RESULT_MARGIN: Duration = Duration::from_secs(240);

/// When `cuenv ci` must be stopped: [`RESULT_MARGIN`] (at most a quarter of the deadline)
/// before the attempt's deadline, counted from when the runner started, or after
/// `execution_timeout` when the spec has no deadline.
fn cuenv_deadline(
    spec: &BootstrapLaunchSpec,
    opts: &BootstrapOptions,
    started: Instant,
) -> Instant {
    match spec.deadline_secs {
        Some(secs) => {
            let deadline = Duration::from_secs(secs);
            started + deadline - RESULT_MARGIN.min(deadline / 4)
        }
        None => Instant::now() + opts.execution_timeout,
    }
}

fn run_attempt_inner(
    spec: &BootstrapLaunchSpec,
    opts: &BootstrapOptions,
    steps: &mut Steps,
    head_sha_verified: &mut bool,
    base_sha_resolved: &mut bool,
    started: Instant,
) -> Result<BootstrapEnvelope> {
    spec.validate_with_options(opts.allow_local_clone_url)
        .context("validate attempt launch spec")?;

    // Resolve and validate privilege-drop invariants BEFORE touching untrusted repository content.
    let drop_target = resolve_drop_privs(opts).context("validate privilege drop configuration")?;

    prepare_clean_dir(&opts.work_dir).context("prepare pristine work_dir")?;
    prepare_clean_dir(&opts.control_dir).context("prepare control_dir")?;
    prepare_clean_dir(&opts.runtime_dir).context("prepare runtime_dir")?;

    let home_dir = opts.runtime_dir.join("home");
    let tmp_dir = opts.runtime_dir.join("tmp");
    let state_dir = opts.runtime_dir.join("cuenv-state");
    let cache_dir = opts.runtime_dir.join("cache");
    let config_dir = opts.runtime_dir.join("config");
    for dir in [&home_dir, &tmp_dir, &state_dir, &cache_dir, &config_dir] {
        fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
        // Private to the runner: cuenv refuses a state (hook) directory any looser than 0700.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
                .with_context(|| format!("make {} private", dir.display()))?;
        }
    }

    // The registry login, if any, goes where Docker and BuildKit read it (`DOCKER_CONFIG`),
    // readable only by the runner once the runtime dir is handed over below.
    let docker_config_dir = config_dir.join("docker");
    if let Some(registry) = &spec.registry {
        fs::create_dir_all(&docker_config_dir)
            .with_context(|| format!("create {}", docker_config_dir.display()))?;
        let path = docker_config_dir.join("config.json");
        fs::write(&path, serde_json::to_vec(&registry.docker_config())?)
            .with_context(|| format!("write {}", path.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600))
                .with_context(|| format!("chmod 0600 {}", path.display()))?;
        }
    }

    // 1. Write read-only (0444) generic M2 context.json inside root-owned control_dir (0555)
    //    BEFORE dropping privileges so the unprivileged runner can read but never tamper with it.
    let context_path = opts.control_dir.join("context.json");
    tracing::info_span!("bootstrap.write_context").in_scope(|| -> Result<()> {
        let context_doc = spec.to_context_file_document();
        let context_bytes =
            serde_json::to_vec_pretty(&context_doc).context("serialize M2 context.json")?;
        fs::write(&context_path, &context_bytes)
            .with_context(|| format!("write {}", context_path.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            fs::set_permissions(&context_path, fs::Permissions::from_mode(0o444))
                .with_context(|| format!("chmod 0444 {}", context_path.display()))?;
            if drop_target.is_some() {
                fs::set_permissions(&opts.control_dir, fs::Permissions::from_mode(0o555))
                    .with_context(|| format!("chmod 0555 {}", opts.control_dir.display()))?;
            }
        }
        Ok(())
    })?;

    // 2. Hand work_dir and runtime_dir to the unprivileged runner and permanently drop privileges
    //    BEFORE running `git` or touching any untrusted repository paths (`cue.mod/gen`).
    let child_drop_target = drop_privileges_before_untrusted_work(opts, drop_target)?;

    // 3. Pristine Git checkout of exact head_sha (and optional base_sha) with zero stored credentials.
    steps.begin(
        "tartan:checkout",
        &format!("git fetch {} {}", spec.clone_url, spec.head_sha),
    );
    let checkout_started = Instant::now();
    let checkout_info = tracing::info_span!("bootstrap.git_checkout").in_scope(|| {
        pristine_git_checkout(
            &opts.git_bin,
            &opts.work_dir,
            &home_dir,
            spec,
            opts,
            child_drop_target,
        )
    })?;
    tracing::info!(
        phase = "git_checkout",
        duration_ms = elapsed_u64(checkout_started),
        head_sha_verified = checkout_info.head_sha_verified,
        base_sha_resolved = checkout_info.base_sha_resolved,
        "bootstrap phase complete"
    );
    *head_sha_verified = checkout_info.head_sha_verified;
    *base_sha_resolved = checkout_info.base_sha_resolved;
    steps.say(&format!(
        "checked out {} in {}s",
        spec.head_sha,
        checkout_started.elapsed().as_secs()
    ));

    // 4. Restore optional pre-baked cue.mod/gen (gitignored Terraform provider schemas) only when
    //    the repository has a real (non-symlink) `cue.mod/` directory, copying strictly those files
    //    that `git check-ignore -z --stdin` confirms are ignored and rejecting symlinks on every
    //    component via O_NOFOLLOW.
    if let Some(gen_src) = &opts.prebaked_cue_gen
        && gen_src.exists()
    {
        let cue_mod_path = opts.work_dir.join("cue.mod");
        match fs::symlink_metadata(&cue_mod_path) {
            Ok(meta) if meta.file_type().is_symlink() => {
                bail!(
                    "refusing to follow symlink {} while restoring pre-baked cue.mod/gen",
                    cue_mod_path.display()
                );
            }
            Ok(meta) if meta.is_dir() => {
                let restore_started = Instant::now();
                let gen_dst = cue_mod_path.join("gen");
                let restored = tracing::info_span!("bootstrap.restore_cue_gen")
                    .in_scope(|| {
                        restore_gitignored_cue_gen(
                            gen_src,
                            &gen_dst,
                            &opts.git_bin,
                            &opts.work_dir,
                            &home_dir,
                            opts,
                            child_drop_target,
                        )
                    })
                    .with_context(|| {
                        format!(
                            "restore pre-baked cue.mod/gen from {} to {}",
                            gen_src.display(),
                            gen_dst.display()
                        )
                    })?;
                if restored > 0 {
                    verify_git_clean(
                        &opts.git_bin,
                        &opts.work_dir,
                        &home_dir,
                        opts,
                        child_drop_target,
                    )
                    .context("verify git status stays clean after restoring cue.mod/gen")?;
                }
                tracing::info!(
                    phase = "restore_cue_gen",
                    restored,
                    duration_ms = elapsed_u64(restore_started),
                    "bootstrap phase complete"
                );
            }
            _ => {}
        }
    }

    // 5. Build sanitized allowlist environment for `cuenv ci`.
    let mut child_env = build_sanitized_env(
        opts,
        &home_dir,
        &tmp_dir,
        &state_dir,
        &cache_dir,
        &config_dir,
    );
    // Propagate W3C trace context into `cuenv ci`: active span context when available, else the
    // launch spec's `traceparent`/`tracestate`.
    let (active_tp, active_ts) = tartan_telemetry::current_trace_headers();
    if let Some(tp) = active_tp.or_else(|| spec.traceparent.clone())
        && !tp.trim().is_empty()
    {
        child_env.insert("TRACEPARENT".to_owned(), tp);
    }
    if let Some(ts) = active_ts.or_else(|| spec.tracestate.clone())
        && !ts.trim().is_empty()
    {
        child_env.insert("TRACESTATE".to_owned(), ts);
    }
    if let Some(registry) = &spec.registry {
        child_env.extend(registry_env(registry, &spec.head_sha, &docker_config_dir));
    }
    if let Some(identity) = &opts.identity {
        child_env.insert(ID_TOKEN_URL_ENV_VAR.to_owned(), identity.url.clone());
        child_env.insert(ID_TOKEN_SECRET_ENV_VAR.to_owned(), identity.secret.clone());
    }
    child_env.extend(opts.inputs.clone());

    // 6. Create zero-unsafe inherited report pipe (FD >= 3, FD_CLOEXEC cleared via POSIX F_DUPFD).
    let cuenv_started = Instant::now();
    steps.begin(
        "tartan:cuenv",
        &format!(
            "cuenv ci --pipeline {} --path {}",
            spec.pipeline_name, spec.project_root
        ),
    );
    let outcome = tracing::info_span!(
        "bootstrap.cuenv_ci",
        pipeline = %spec.pipeline_name,
        project_root = %spec.project_root
    )
    .in_scope(|| {
        spawn_cuenv_with_report_fd(CuenvLaunch {
            spec,
            opts,
            context_path: &context_path,
            child_env: &child_env,
            drop_target: child_drop_target,
            head_sha_verified: *head_sha_verified,
            base_sha_resolved: *base_sha_resolved,
            started,
            steps,
        })
    })?;
    if outcome.timed_out {
        steps.say(&format!(
            "stopped: cuenv ci was still running {}s before the attempt's deadline",
            RESULT_MARGIN.as_secs()
        ));
    }
    steps.end_with(outcome.exit_code == 0, Some(outcome.exit_code));
    tracing::info!(
        phase = "cuenv_ci",
        exit_code = outcome.exit_code,
        duration_ms = elapsed_u64(cuenv_started),
        "bootstrap phase complete"
    );

    Ok(outcome)
}

struct CheckoutResult {
    head_sha_verified: bool,
    base_sha_resolved: bool,
}

/// How long to wait before each further try of a fetch. The forge can answer slowly or not at
/// all for a minute or two, and a build that waited in the queue should not be lost to that.
const FETCH_RETRY_WAITS: [Duration; 3] = [
    Duration::from_secs(10),
    Duration::from_secs(30),
    Duration::from_secs(60),
];

/// Runs `fetch` until it succeeds or [`FETCH_RETRY_WAITS`] is used up, then answers why the last
/// try failed. Only a forge over HTTPS is tried again: a local one is a test's.
fn with_retries(
    clone_url: &str,
    mut fetch: impl FnMut() -> Result<std::result::Result<(), String>>,
) -> Result<std::result::Result<(), String>> {
    let mut waits = FETCH_RETRY_WAITS
        .iter()
        .filter(|_| clone_url.starts_with("https://"));
    loop {
        let Err(stderr) = fetch()? else {
            return Ok(Ok(()));
        };
        let Some(wait) = waits.next() else {
            return Ok(Err(stderr));
        };
        tracing::warn!(wait_secs = wait.as_secs(), %stderr, "git fetch failed; trying again");
        std::thread::sleep(*wait);
    }
}

fn pristine_git_checkout(
    git_bin: &Path,
    work_dir: &Path,
    home_dir: &Path,
    spec: &BootstrapLaunchSpec,
    opts: &BootstrapOptions,
    child_drop_target: Option<(u32, u32)>,
) -> Result<CheckoutResult> {
    let git_env = build_git_env(opts, home_dir);
    let timeout = opts.git_timeout;

    run_git_checked(
        git_bin,
        work_dir,
        &git_env,
        &["init", "-q"],
        timeout,
        child_drop_target,
    )?;

    let mut fetch_prefix: Vec<&str> = vec![
        "-c",
        "credential.helper=",
        "-c",
        "core.askPass=",
        "-c",
        "protocol.ext.allow=never",
        "-c",
        "protocol.ssh.allow=never",
    ];
    if !opts.allow_local_clone_url {
        fetch_prefix.push("-c");
        fetch_prefix.push("protocol.file.allow=never");
    }

    // Fetch exact head_sha without adding a remote or persisting credentials: shallow, else its
    // full history when the server does not advertise a shallow direct-SHA want, else the ref.
    let fetch = |options: &[&str], what: &str| {
        let mut args = fetch_prefix.clone();
        args.extend(["fetch", "--no-tags"]);
        args.extend(options);
        args.extend(["--", &spec.clone_url, what]);
        run_git_status(
            git_bin,
            work_dir,
            &git_env,
            &args,
            timeout,
            child_drop_target,
        )
    };
    let shallow: &[&str] = &["--depth", "1"];
    with_retries(&spec.clone_url, || {
        for (options, what) in [(shallow, spec.head_sha.as_str()), (&[], &spec.head_sha)] {
            if fetch(options, what)?.success {
                return Ok(Ok(()));
            }
        }
        let by_ref = fetch(&[], &spec.ref_name)?;
        Ok(if by_ref.success {
            Ok(())
        } else {
            Err(by_ref.stderr.trim().to_owned())
        })
    })?
    .map_err(|stderr| {
        anyhow::anyhow!(
            "failed to fetch head_sha {} from {}: {stderr}",
            spec.head_sha,
            spec.clone_url,
        )
    })?;

    // Verify exact head_sha object exists and check it out detached.
    let head_commit_ref = format!("{}^{{commit}}", spec.head_sha);
    run_git_checked(
        git_bin,
        work_dir,
        &git_env,
        &["cat-file", "-e", &head_commit_ref],
        timeout,
        child_drop_target,
    )
    .with_context(|| format!("head_sha {} was not found after fetch", spec.head_sha))?;

    run_git_checked(
        git_bin,
        work_dir,
        &git_env,
        &["checkout", "--detach", "--force", &spec.head_sha],
        timeout,
        child_drop_target,
    )?;

    let actual_head = run_git_stdout(
        git_bin,
        work_dir,
        &git_env,
        &["rev-parse", "HEAD"],
        timeout,
        child_drop_target,
    )?;
    if actual_head.trim() != spec.head_sha {
        bail!(
            "HEAD SHA mismatch after checkout: expected {}, got {}",
            spec.head_sha,
            actual_head.trim()
        );
    }

    verify_git_clean(git_bin, work_dir, home_dir, opts, child_drop_target)?;

    // Fetch optional base_sha so affected-task diffing can resolve it locally.
    let mut base_sha_resolved = false;
    if let Some(base_sha) = &spec.base_sha {
        let base_commit_ref = format!("{base_sha}^{{commit}}");
        let present = || -> Result<bool> {
            Ok(run_git_status(
                git_bin,
                work_dir,
                &git_env,
                &["cat-file", "-e", &base_commit_ref],
                timeout,
                child_drop_target,
            )?
            .success)
        };
        base_sha_resolved = present()?
            || with_retries(&spec.clone_url, || {
                let shallow_enough = spec.base_mode == BaseCompareMode::Revision;
                let mut fetched = fetch(if shallow_enough { shallow } else { &[] }, base_sha)?;
                if !fetched.success && shallow_enough {
                    fetched = fetch(&[], base_sha)?;
                }
                Ok(if present()? {
                    Ok(())
                } else {
                    Err(fetched.stderr.trim().to_owned())
                })
            })?
            .is_ok();
    }

    Ok(CheckoutResult {
        head_sha_verified: true,
        base_sha_resolved,
    })
}

fn verify_git_clean(
    git_bin: &Path,
    work_dir: &Path,
    home_dir: &Path,
    opts: &BootstrapOptions,
    child_drop_target: Option<(u32, u32)>,
) -> Result<()> {
    let git_env = build_git_env(opts, home_dir);
    let status = run_git_stdout(
        git_bin,
        work_dir,
        &git_env,
        &["status", "--porcelain"],
        opts.git_timeout,
        child_drop_target,
    )?;
    if !status.trim().is_empty() {
        bail!("checkout is not clean:\n{}", status.trim());
    }
    Ok(())
}

fn git_check_ignored_paths(
    git_bin: &Path,
    work_dir: &Path,
    home_dir: &Path,
    opts: &BootstrapOptions,
    rel_paths: &[String],
    child_drop_target: Option<(u32, u32)>,
) -> Result<HashSet<String>> {
    if rel_paths.is_empty() {
        return Ok(HashSet::new());
    }
    let git_env = build_git_env(opts, home_dir);
    let mut cmd = Command::new(git_bin);
    cmd.current_dir(work_dir)
        .args(["check-ignore", "-z", "--stdin"])
        .env_clear()
        .envs(&git_env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    apply_child_drop_target(&mut cmd, child_drop_target);
    let mut child = cmd.spawn().context("spawn git check-ignore -z --stdin")?;

    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| anyhow!("missing stdin on git check-ignore"))?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let mut input = Vec::new();
    for rel in rel_paths {
        input.extend_from_slice(rel.as_bytes());
        input.push(0);
    }

    let (write_tx, write_rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let res = stdin.write_all(&input);
        drop(stdin);
        let _ = write_tx.send(res);
    });
    let out_rx = spawn_bounded_pipe_reader(stdout, MAX_GIT_OUTPUT_BYTES * 4);
    let err_rx = spawn_bounded_pipe_reader(stderr, MAX_GIT_OUTPUT_BYTES);

    let deadline = Instant::now() + opts.git_timeout;
    let status = match wait_child_with_deadline(&mut child, deadline)? {
        Some(status) => status,
        None => bail!(
            "git check-ignore timed out after {}s",
            opts.git_timeout.as_secs()
        ),
    };
    if let Ok(Err(err)) = write_rx.recv_timeout(PIPE_DRAIN_GRACE) {
        return Err(err).context("write paths to git check-ignore");
    }
    let stdout_bytes = out_rx.recv_timeout(PIPE_DRAIN_GRACE).unwrap_or_default();
    let stderr_bytes = err_rx.recv_timeout(PIPE_DRAIN_GRACE).unwrap_or_default();

    // git check-ignore exits 0 when one or more paths are ignored, 1 when none are ignored,
    // and 128 on fatal error.
    let code = status.code().unwrap_or(128);
    if code != 0 && code != 1 {
        bail!(
            "git check-ignore failed (exit {code}): {}",
            String::from_utf8_lossy(&stderr_bytes).trim()
        );
    }

    let mut ignored = HashSet::new();
    for entry in stdout_bytes.split(|b| *b == 0) {
        if !entry.is_empty()
            && let Ok(text) = std::str::from_utf8(entry)
        {
            ignored.insert(text.to_owned());
        }
    }
    Ok(ignored)
}

struct GitOutput {
    success: bool,
    stdout: String,
    stderr: String,
}

fn run_git_status(
    git_bin: &Path,
    work_dir: &Path,
    env: &BTreeMap<String, String>,
    args: &[&str],
    timeout: Duration,
    child_drop_target: Option<(u32, u32)>,
) -> Result<GitOutput> {
    let mut cmd = Command::new(git_bin);
    cmd.current_dir(work_dir)
        .args(args)
        .env_clear()
        .envs(env)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    apply_child_drop_target(&mut cmd, child_drop_target);
    let mut child = cmd
        .spawn()
        .with_context(|| format!("spawn git {}", args.join(" ")))?;

    let out_rx = spawn_bounded_pipe_reader(child.stdout.take(), MAX_GIT_OUTPUT_BYTES);
    let err_rx = spawn_bounded_pipe_reader(child.stderr.take(), MAX_GIT_OUTPUT_BYTES);

    let deadline = Instant::now() + timeout;
    let status = match wait_child_with_deadline(&mut child, deadline)? {
        Some(status) => status,
        None => bail!(
            "git {} timed out after {}s",
            args.join(" "),
            timeout.as_secs()
        ),
    };

    let stdout = out_rx.recv_timeout(PIPE_DRAIN_GRACE).unwrap_or_default();
    let stderr = err_rx.recv_timeout(PIPE_DRAIN_GRACE).unwrap_or_default();

    Ok(GitOutput {
        success: status.success(),
        stdout: String::from_utf8_lossy(&stdout).into_owned(),
        stderr: String::from_utf8_lossy(&stderr).into_owned(),
    })
}

fn run_git_checked(
    git_bin: &Path,
    work_dir: &Path,
    env: &BTreeMap<String, String>,
    args: &[&str],
    timeout: Duration,
    child_drop_target: Option<(u32, u32)>,
) -> Result<()> {
    let out = run_git_status(git_bin, work_dir, env, args, timeout, child_drop_target)?;
    if !out.success {
        bail!("git {} failed: {}", args.join(" "), out.stderr.trim());
    }
    Ok(())
}

fn run_git_stdout(
    git_bin: &Path,
    work_dir: &Path,
    env: &BTreeMap<String, String>,
    args: &[&str],
    timeout: Duration,
    child_drop_target: Option<(u32, u32)>,
) -> Result<String> {
    let out = run_git_status(git_bin, work_dir, env, args, timeout, child_drop_target)?;
    if !out.success {
        bail!("git {} failed: {}", args.join(" "), out.stderr.trim());
    }
    Ok(out.stdout)
}

fn wait_child_with_deadline(
    child: &mut Child,
    deadline: Instant,
) -> Result<Option<std::process::ExitStatus>> {
    loop {
        if let Some(status) = child.try_wait().context("poll child process status")? {
            return Ok(Some(status));
        }
        let now = Instant::now();
        if now >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(None);
        }
        let remaining = deadline.saturating_duration_since(now);
        std::thread::sleep(remaining.min(CHILD_WAIT_POLL_INTERVAL));
    }
}

fn spawn_bounded_pipe_reader<R: Read + Send + 'static>(
    reader: Option<R>,
    max_bytes: usize,
) -> mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let mut data = Vec::new();
        if let Some(mut r) = reader {
            let mut buf = [0_u8; 4096];
            while data.len() < max_bytes {
                match r.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let keep = n.min(max_bytes - data.len());
                        data.extend_from_slice(&buf[..keep]);
                        if keep < n {
                            // Stop reading and drop the pipe reader immediately to avoid CPU DoS.
                            break;
                        }
                    }
                }
            }
        }
        let _ = tx.send(data);
    });
    rx
}

#[cfg(unix)]
fn apply_child_drop_target(cmd: &mut Command, target: Option<(u32, u32)>) {
    use std::os::unix::process::CommandExt as _;
    if let Some((uid, gid)) = target {
        cmd.uid(uid).gid(gid);
    }
}

#[cfg(not(unix))]
fn apply_child_drop_target(_cmd: &mut Command, _target: Option<(u32, u32)>) {}

fn build_git_env(opts: &BootstrapOptions, home_dir: &Path) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    env.insert("PATH".to_owned(), effective_runner_path(opts));
    env.insert("HOME".to_owned(), home_dir.display().to_string());
    env.insert("GIT_TERMINAL_PROMPT".to_owned(), "0".to_owned());
    env.insert("GIT_CONFIG_NOSYSTEM".to_owned(), "1".to_owned());
    env.insert("GIT_CONFIG_GLOBAL".to_owned(), "/dev/null".to_owned());
    for key in SAFE_PASSTHROUGH_ENV_VARS {
        if let Ok(val) = std::env::var(key)
            && !val.is_empty()
        {
            env.insert((*key).to_owned(), val);
        }
    }
    env
}

/// What an image task needs to push: where Docker's login is, the quarantine image prefix and
/// the commit to tag and annotate the image with.
#[must_use]
pub fn registry_env(
    registry: &RegistryLogin,
    head_sha: &str,
    docker_config_dir: &Path,
) -> BTreeMap<String, String> {
    BTreeMap::from([
        (
            "DOCKER_CONFIG".to_owned(),
            docker_config_dir.display().to_string(),
        ),
        (
            "TARTAN_CI_IMAGE_PREFIX".to_owned(),
            registry.image_prefix.clone(),
        ),
        ("TARTAN_CI_REVISION".to_owned(), head_sha.to_owned()),
    ])
}

/// Constructs a strictly allowlisted environment for `cuenv ci`.
///
/// Uses allowlisting rather than blacklisting so ambient `GITHUB_*`, `TARTAN_*`, `NAMESPACE_*`,
/// `FLY_*`, `AWS_*`, `INFISICAL_*`, `OP_*`, and `RIVET_*` variables can never leak into user tasks.
pub fn build_sanitized_env(
    opts: &BootstrapOptions,
    home_dir: &Path,
    tmp_dir: &Path,
    state_dir: &Path,
    cache_dir: &Path,
    config_dir: &Path,
) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    env.insert("PATH".to_owned(), effective_runner_path(opts));
    env.insert("HOME".to_owned(), home_dir.display().to_string());
    env.insert("TMPDIR".to_owned(), tmp_dir.display().to_string());
    env.insert(
        "CUENV_STATE_DIR".to_owned(),
        state_dir.display().to_string(),
    );
    env.insert("XDG_CACHE_HOME".to_owned(), cache_dir.display().to_string());
    env.insert(
        "XDG_CONFIG_HOME".to_owned(),
        config_dir.display().to_string(),
    );

    for key in SAFE_PASSTHROUGH_ENV_VARS {
        if let Ok(val) = std::env::var(key)
            && !val.is_empty()
        {
            env.insert((*key).to_owned(), val);
        }
    }

    // Forward standard `OTEL_*` observability variables (e.g., `OTEL_EXPORTER_OTLP_ENDPOINT`,
    // `OTEL_SERVICE_NAME`, `OTEL_RESOURCE_ATTRIBUTES`) so `cuenv ci` joins the distributed trace.
    for (key, val) in std::env::vars() {
        if key.starts_with("OTEL_")
            && !val.is_empty()
            && key
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
        {
            env.insert(key, val);
        }
    }

    if let Some(npm_cache) = &opts.npm_cache_dir {
        env.insert(
            "npm_config_cache".to_owned(),
            npm_cache.display().to_string(),
        );
        env.insert("npm_config_offline".to_owned(), "true".to_owned());
    }

    env
}

fn effective_runner_path(opts: &BootstrapOptions) -> String {
    if let Some(path) = &opts.runner_path
        && !path.trim().is_empty()
    {
        return path.clone();
    }
    std::env::var("PATH")
        .ok()
        .filter(|p| !p.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_RUNNER_PATH.to_owned())
}

#[cfg(unix)]
fn resolve_drop_privs(opts: &BootstrapOptions) -> Result<Option<(u32, u32)>> {
    if !opts.drop_privs {
        return Ok(None);
    }
    let (Some(uid), Some(gid)) = (opts.runner_uid, opts.runner_gid) else {
        bail!("runner_uid and runner_gid must both be configured when drop_privs is enabled");
    };
    if uid == 0 || gid == 0 {
        bail!("refusing to drop privileges to root (runner_uid={uid}, runner_gid={gid})");
    }

    let euid = rustix::process::geteuid().as_raw();
    let egid = rustix::process::getegid().as_raw();
    if euid == 0 {
        return Ok(Some((uid, gid)));
    }

    // Running unprivileged when drop_privs was requested: fail closed if control_dir (or its
    // nearest existing ancestor) is root-owned or if we cannot match the configured runner uid/gid.
    if let Some(owner_uid) = nearest_existing_owner_uid(&opts.control_dir)
        && owner_uid == 0
    {
        bail!(
            "cannot run unprivileged (uid {euid}) with drop_privs enabled against root-owned control_dir {}",
            opts.control_dir.display()
        );
    }
    if euid != uid || egid != gid {
        bail!("cannot drop privileges to {uid}:{gid} while running as unprivileged {euid}:{egid}");
    }
    Ok(None)
}

#[cfg(unix)]
fn nearest_existing_owner_uid(path: &Path) -> Option<u32> {
    use std::os::unix::fs::MetadataExt as _;
    let mut current = Some(path);
    while let Some(candidate) = current {
        if let Ok(meta) = fs::symlink_metadata(candidate) {
            return Some(meta.uid());
        }
        current = candidate.parent();
    }
    None
}

#[cfg(not(unix))]
fn resolve_drop_privs(opts: &BootstrapOptions) -> Result<Option<(u32, u32)>> {
    if opts.drop_privs {
        if matches!(opts.runner_uid, Some(0)) || matches!(opts.runner_gid, Some(0)) {
            bail!("refusing to drop privileges to root");
        }
    }
    Ok(None)
}

/// Transfers ownership of `work_dir` and `runtime_dir` to the unprivileged runner and permanently
/// drops process privileges (groups, GID and UID) BEFORE running `git`, restoring `cue.mod/gen`,
/// or spawning `cuenv ci`.
///
/// After a drop to the runner UID, `PR_SET_NO_NEW_PRIVS` is left off: rootless BuildKit maps its
/// user namespace with the setuid `newuidmap`/`newgidmap`, which no-new-privs disarms ("write to
/// uid_map failed: Operation not permitted"). The runner image strips the setuid bit from every
/// other binary, so those two, confined to the runner's `/etc/subuid` range, are all it gains.
///
/// Returns `Some((uid, gid))` only on non-Linux Unix targets where per-child `Command::uid/gid`
/// fallback is needed; on Linux privileges are already dropped in-process so returns `None`.
#[cfg(unix)]
fn drop_privileges_before_untrusted_work(
    opts: &BootstrapOptions,
    drop_target: Option<(u32, u32)>,
) -> Result<Option<(u32, u32)>> {
    if let Some((uid, gid)) = drop_target {
        chown_recursive(&opts.work_dir, uid, gid).context("chown work_dir to runner")?;
        chown_recursive(&opts.runtime_dir, uid, gid).context("chown runtime_dir to runner")?;

        #[cfg(target_os = "linux")]
        {
            let target_uid = rustix::process::Uid::from_raw(uid);
            let target_gid = rustix::process::Gid::from_raw(gid);
            rustix::thread::set_thread_groups(&[]).map_err(|err| {
                anyhow!("clear supplementary groups before privilege drop: {err}")
            })?;
            rustix::thread::set_thread_res_gid(target_gid, target_gid, target_gid)
                .map_err(|err| anyhow!("drop GID to {gid}: {err}"))?;
            rustix::thread::set_thread_res_uid(target_uid, target_uid, target_uid)
                .map_err(|err| anyhow!("drop UID to {uid}: {err}"))?;

            if rustix::process::getuid().as_raw() != uid
                || rustix::process::geteuid().as_raw() != uid
                || rustix::process::getgid().as_raw() != gid
                || rustix::process::getegid().as_raw() != gid
            {
                bail!("privilege drop verification failed after setresuid/setresgid");
            }
            return Ok(None);
        }

        #[cfg(not(target_os = "linux"))]
        {
            return Ok(Some((uid, gid)));
        }
    }

    #[cfg(target_os = "linux")]
    if opts.drop_privs {
        rustix::thread::set_no_new_privs(true)
            .map_err(|err| anyhow!("enable PR_SET_NO_NEW_PRIVS: {err}"))?;
    }

    Ok(None)
}

#[cfg(not(unix))]
fn drop_privileges_before_untrusted_work(
    _opts: &BootstrapOptions,
    _drop_target: Option<(u32, u32)>,
) -> Result<Option<(u32, u32)>> {
    Ok(None)
}

#[cfg(unix)]
#[allow(clippy::too_many_arguments)]
struct CuenvLaunch<'a> {
    spec: &'a BootstrapLaunchSpec,
    opts: &'a BootstrapOptions,
    context_path: &'a Path,
    child_env: &'a BTreeMap<String, String>,
    drop_target: Option<(u32, u32)>,
    head_sha_verified: bool,
    base_sha_resolved: bool,
    started: Instant,
    steps: &'a Steps,
}

fn spawn_cuenv_with_report_fd(launch: CuenvLaunch<'_>) -> Result<BootstrapEnvelope> {
    let CuenvLaunch {
        spec,
        opts,
        context_path,
        child_env,
        drop_target,
        head_sha_verified,
        base_sha_resolved,
        started,
        steps,
    } = launch;
    use std::os::fd::AsRawFd as _;
    use std::os::unix::process::ExitStatusExt as _;

    // std::io::pipe() sets O_CLOEXEC on both ends. `fcntl_dupfd_cloexec(..., 3)` safely ensures
    // fd >= 3, then `fcntl_setfd(..., empty())` clears FD_CLOEXEC right before spawning (zero
    // `unsafe`!). `cuenv ci --report-fd <FD>` immediately sets FD_CLOEXEC and PR_SET_DUMPABLE=0
    // before running CUE evaluation, hooks, or user tasks.
    let (report_reader, report_writer) = io::pipe().context("create report pipe")?;
    let inheritable_writer = rustix::io::fcntl_dupfd_cloexec(&report_writer, 3)
        .map_err(|err| anyhow!("dup report pipe writer to fd >= 3: {err}"))?;
    rustix::io::fcntl_setfd(&inheritable_writer, rustix::io::FdFlags::empty())
        .map_err(|err| anyhow!("clear FD_CLOEXEC on report pipe writer: {err}"))?;
    let report_fd = inheritable_writer.as_raw_fd();
    drop(report_writer);

    // cuenv's event stream, when the forge takes it and this cuenv can write it: a pipe set up
    // like the report's.
    let events_pipe = match &opts.events {
        Some(_) if steps.emitter.is_some() && cuenv_writes_events(&opts.cuenv_bin) => {
            let (reader, writer) = io::pipe().context("create events pipe")?;
            let inheritable = rustix::io::fcntl_dupfd_cloexec(&writer, 3)
                .map_err(|err| anyhow!("dup events pipe writer to fd >= 3: {err}"))?;
            rustix::io::fcntl_setfd(&inheritable, rustix::io::FdFlags::empty())
                .map_err(|err| anyhow!("clear FD_CLOEXEC on events pipe writer: {err}"))?;
            drop(writer);
            Some((reader, inheritable))
        }
        _ => None,
    };

    let mut cmd = Command::new(&opts.cuenv_bin);
    cmd.current_dir(&opts.work_dir)
        .arg("ci")
        .arg("--pipeline")
        .arg(&spec.pipeline_name)
        .arg("--path")
        .arg(&spec.project_root)
        .arg("--context-file")
        .arg(context_path)
        .arg("--report-fd")
        .arg(report_fd.to_string());
    if let Some((_, writer)) = &events_pipe {
        cmd.arg("--events-fd").arg(writer.as_raw_fd().to_string());
    }
    cmd.env_clear()
        .envs(child_env)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    apply_child_drop_target(&mut cmd, drop_target);

    let mut child = cmd
        .spawn()
        .with_context(|| format!("spawn {}", opts.cuenv_bin.display()))?;

    // Close the parent's copy of the write FD immediately so report_reader sees EOF when cuenv closes it.
    drop(inheritable_writer);
    let cuenv_events = events_pipe.map(|(reader, writer)| {
        drop(writer);
        let (done_tx, done_rx) = mpsc::sync_channel::<()>(1);
        let emitter = steps.emitter.clone();
        std::thread::spawn(move || {
            if let Some(emitter) = emitter {
                emitter.forward(reader);
            }
            let _ = done_tx.send(());
        });
        done_rx
    });

    // cuenv's own output reaches the build line by line, as the `tartan:cuenv` step's.
    let tee = |stream: &'static str| {
        let emitter = steps.emitter.clone();
        move |line: &str| {
            if let Some(emitter) = &emitter {
                emitter.output("tartan:cuenv", stream, line);
            }
        }
    };
    let child_stdout = child
        .stdout
        .take()
        .map(|out| events::LineTee::new(out, tee("stdout")));
    let child_stderr = child
        .stderr
        .take()
        .map(|err| events::LineTee::new(err, tee("stderr")));

    let (report_tx, report_rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let _ = report_tx.send(read_bounded_report(report_reader));
    });
    let (out_tx, out_rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let data = match child_stdout {
            Some(stream) => read_tail(stream, MAX_LOG_TAIL_BYTES / 2, MAX_LOG_DRAIN_BYTES),
            None => Vec::new(),
        };
        let _ = out_tx.send(data);
    });
    let (err_tx, err_rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let data = match child_stderr {
            Some(stream) => read_tail(stream, MAX_LOG_TAIL_BYTES / 2, MAX_LOG_DRAIN_BYTES),
            None => Vec::new(),
        };
        let _ = err_tx.send(data);
    });

    let deadline = cuenv_deadline(spec, opts, started);
    let effective_timeout = deadline.saturating_duration_since(Instant::now());

    let (exit_code, signal, timed_out) = match wait_child_with_deadline(&mut child, deadline)? {
        Some(status) => {
            let signal = status.signal();
            let exit_code = match (status.code(), signal) {
                (Some(code), _) => code,
                (None, Some(sig)) => 128 + sig,
                (None, None) => 1,
            };
            (exit_code, signal, false)
        }
        None => (124, None, true),
    };

    let drain_wait = if timed_out {
        Duration::from_millis(500)
    } else {
        PIPE_DRAIN_GRACE
    };
    let report_outcome = report_rx
        .recv_timeout(drain_wait)
        .unwrap_or_else(|_| Err(anyhow!("report reader timed out after child exit")));
    let stdout_tail = out_rx.recv_timeout(drain_wait).unwrap_or_default();
    let stderr_tail = err_rx.recv_timeout(drain_wait).unwrap_or_default();

    let (report_bytes_b64, report_error, report_oversized) = if timed_out {
        (
            None,
            Some(format!(
                "cuenv ci exceeded {}s execution timeout",
                effective_timeout.as_secs()
            )),
            false,
        )
    } else {
        match report_outcome {
            Ok(ReportRead::Bytes(bytes)) if !bytes.is_empty() => {
                (Some(STANDARD.encode(bytes)), None, false)
            }
            Ok(ReportRead::Bytes(_)) => (None, Some("empty report channel".to_owned()), false),
            Ok(ReportRead::Oversized) => (
                None,
                Some(format!("report exceeded {MAX_REPORT_BYTES} byte limit")),
                true,
            ),
            Err(error) => (None, Some(format!("read report pipe: {error:#}")), false),
        }
    };

    let log_tail = combine_log_tail(&stdout_tail, &stderr_tail);
    if let Some(done) = cuenv_events {
        let _ = done.recv_timeout(PIPE_DRAIN_GRACE);
    }

    Ok(BootstrapEnvelope {
        exit_code,
        signal,
        report_bytes_b64,
        report_error,
        report_oversized,
        head_sha_verified,
        base_sha_resolved,
        elapsed_ms: elapsed_u64(started),
        log_tail,
        timed_out,
    })
}

/// Whether `cuenv` can stream its events (`cuenv ci --events-fd`, cuenv 0.93 onwards).
fn cuenv_writes_events(cuenv: &Path) -> bool {
    Command::new(cuenv)
        .args(["ci", "--help"])
        .env_clear()
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .is_ok_and(|output| String::from_utf8_lossy(&output.stdout).contains("--events-fd"))
}

enum ReportRead {
    Bytes(Vec<u8>),
    Oversized,
}

fn read_bounded_report<R: Read>(mut reader: R) -> Result<ReportRead> {
    let mut captured = Vec::new();
    let mut buf = [0_u8; 8192];

    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        let remaining = MAX_REPORT_BYTES.saturating_sub(captured.len());
        if n <= remaining {
            captured.extend_from_slice(&buf[..n]);
        } else {
            // Immediately stop draining and close the read end to prevent infinite-pipe CPU DoS.
            drop(reader);
            return Ok(ReportRead::Oversized);
        }
    }

    Ok(ReportRead::Bytes(captured))
}

fn read_tail<R: Read>(mut reader: R, limit: usize, max_drain_bytes: usize) -> Vec<u8> {
    let mut ring = Vec::new();
    let mut buf = [0_u8; 4096];
    let mut total_read = 0_usize;
    while let Ok(n) = reader.read(&mut buf) {
        if n == 0 {
            break;
        }
        total_read = total_read.saturating_add(n);
        if limit > 0 {
            if n >= limit {
                ring.clear();
                ring.extend_from_slice(&buf[n - limit..n]);
            } else {
                let total = ring.len() + n;
                if total > limit {
                    ring.drain(..total - limit);
                }
                ring.extend_from_slice(&buf[..n]);
            }
        }
        if total_read >= max_drain_bytes {
            // Stop draining infinite output and drop the pipe reader to prevent CPU DoS.
            let marker = b"\n[output truncated]\n";
            if limit >= marker.len() {
                let keep = limit - marker.len();
                if ring.len() > keep {
                    let excess = ring.len() - keep;
                    ring.drain(..excess);
                }
                ring.extend_from_slice(marker);
            }
            drop(reader);
            break;
        }
    }
    ring
}

fn combine_log_tail(stdout: &[u8], stderr: &[u8]) -> Option<String> {
    let mut combined = String::new();
    let out_str = String::from_utf8_lossy(stdout);
    let err_str = String::from_utf8_lossy(stderr);
    if !out_str.trim().is_empty() {
        combined.push_str(out_str.trim());
    }
    if !err_str.trim().is_empty() {
        if !combined.is_empty() {
            combined.push('\n');
        }
        combined.push_str(err_str.trim());
    }
    if combined.is_empty() {
        None
    } else {
        Some(combined)
    }
}

fn prepare_clean_dir(dir: &Path) -> Result<()> {
    if fs::symlink_metadata(dir).is_ok() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o755));
        }
        fs::remove_dir_all(dir).with_context(|| format!("remove existing {}", dir.display()))?;
    }
    fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    Ok(())
}

fn restore_gitignored_cue_gen(
    src_root: &Path,
    _dst_root: &Path,
    git_bin: &Path,
    work_dir: &Path,
    home_dir: &Path,
    opts: &BootstrapOptions,
    child_drop_target: Option<(u32, u32)>,
) -> Result<usize> {
    let mut files = Vec::new();
    collect_files_no_symlinks(src_root, src_root, &mut files)?;
    if files.is_empty() {
        return Ok(0);
    }

    let repo_rel_paths: Vec<String> = files
        .iter()
        .map(|(_, rel)| format!("cue.mod/gen/{}", rel.to_string_lossy().replace('\\', "/")))
        .collect();
    let ignored = git_check_ignored_paths(
        git_bin,
        work_dir,
        home_dir,
        opts,
        &repo_rel_paths,
        child_drop_target,
    )?;
    if ignored.is_empty() {
        return Ok(0);
    }

    #[cfg(unix)]
    {
        use rustix::fs::{CWD, Mode, OFlags, openat};

        let dir_flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let dir_mode = Mode::from_raw_mode(0o755);
        let file_mode = Mode::from_raw_mode(0o644);

        let work_fd = openat(
            CWD,
            work_dir,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(|err| anyhow!("open work_dir {}: {err}", work_dir.display()))?;

        // Open `cue.mod` with O_NOFOLLOW | O_DIRECTORY so a symlink `cue.mod` is rejected atomically.
        let cue_mod_fd = openat(&work_fd, "cue.mod", dir_flags, Mode::empty()).map_err(|err| {
            anyhow!(
                "refusing to traverse cue.mod inside {} (symlink or non-directory): {err}",
                work_dir.display()
            )
        })?;

        // Ensure and open `cue.mod/gen` with O_NOFOLLOW | O_DIRECTORY.
        ensure_mkdirat_no_symlink(&cue_mod_fd, "gen", dir_mode)?;
        let gen_fd = openat(&cue_mod_fd, "gen", dir_flags, Mode::empty()).map_err(|err| {
            anyhow!(
                "refusing to traverse cue.mod/gen inside {} (symlink or non-directory): {err}",
                work_dir.display()
            )
        })?;

        let mut copied = 0_usize;
        for ((src_path, rel), repo_rel) in files.iter().zip(&repo_rel_paths) {
            if !ignored.contains(repo_rel) {
                continue;
            }
            let components: Vec<&std::ffi::OsStr> = rel
                .components()
                .map(|c| match c {
                    Component::Normal(part) => Ok(part),
                    _ => bail!("unsafe relative path component in {}", rel.display()),
                })
                .collect::<Result<_>>()?;
            let Some((file_name, parent_parts)) = components.split_last() else {
                continue;
            };

            let mut current_dir = rustix::io::fcntl_dupfd_cloexec(&gen_fd, 0)
                .map_err(|err| anyhow!("dup gen fd: {err}"))?;
            for part in parent_parts {
                ensure_mkdirat_no_symlink(&current_dir, *part, dir_mode)?;
                current_dir = openat(&current_dir, *part, dir_flags, Mode::empty()).map_err(|err| {
                    anyhow!(
                        "refusing to traverse symlink or non-directory component {:?} under cue.mod/gen: {err}",
                        part
                    )
                })?;
            }

            let src_fd = openat(
                CWD,
                src_path,
                OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .map_err(|err| anyhow!("open pre-baked source {}: {err}", src_path.display()))?;

            let dst_fd = openat(
                &current_dir,
                *file_name,
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                file_mode,
            )
            .map_err(|err| {
                anyhow!(
                    "refusing to create/overwrite cue.mod/gen/{} (existing file or symlink): {err}",
                    rel.display()
                )
            })?;

            let mut src_file = fs::File::from(src_fd);
            let mut dst_file = fs::File::from(dst_fd);
            io::copy(&mut src_file, &mut dst_file).with_context(|| {
                format!(
                    "copy {} -> cue.mod/gen/{}",
                    src_path.display(),
                    rel.display()
                )
            })?;
            copied += 1;
        }
        Ok(copied)
    }

    #[cfg(not(unix))]
    {
        let _ = _dst_root;
        bail!("restore_gitignored_cue_gen requires Unix O_NOFOLLOW support");
    }
}

#[cfg(unix)]
fn ensure_mkdirat_no_symlink<P: rustix::path::Arg>(
    dir_fd: &rustix::fd::OwnedFd,
    name: P,
    mode: rustix::fs::Mode,
) -> Result<()> {
    match rustix::fs::mkdirat(dir_fd, name, mode) {
        Ok(()) | Err(rustix::io::Errno::EXIST) => Ok(()),
        Err(err) => Err(anyhow!("mkdirat under cue.mod/gen failed: {err}")),
    }
}

fn collect_files_no_symlinks(
    root: &Path,
    dir: &Path,
    out: &mut Vec<(PathBuf, PathBuf)>,
) -> Result<()> {
    let meta = fs::symlink_metadata(dir).with_context(|| format!("stat {}", dir.display()))?;
    if meta.file_type().is_symlink() {
        bail!("refusing to copy symlink {}", dir.display());
    }
    if !meta.is_dir() {
        bail!("{} is not a directory", dir.display());
    }
    for entry in fs::read_dir(dir).with_context(|| format!("read_dir {}", dir.display()))? {
        let entry = entry?;
        let path = entry.path();
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            bail!("refusing to copy symlink {}", path.display());
        } else if file_type.is_dir() {
            collect_files_no_symlinks(root, &path, out)?;
        } else if file_type.is_file() {
            let rel = path
                .strip_prefix(root)
                .with_context(|| {
                    format!("strip prefix {} from {}", root.display(), path.display())
                })?
                .to_path_buf();
            out.push((path, rel));
        }
    }
    Ok(())
}

#[cfg(unix)]
fn chown_recursive(path: &Path, uid: u32, gid: u32) -> Result<()> {
    use std::os::unix::fs::chown;
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() {
        return Ok(());
    }
    chown(path, Some(uid), Some(gid)).with_context(|| format!("chown {}", path.display()))?;
    if meta.is_dir() {
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            chown_recursive(&entry.path(), uid, gid)?;
        }
    }
    Ok(())
}

fn elapsed_u64(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

fn validate_non_empty(field: &str, value: &str) -> Result<()> {
    if value.trim().is_empty() || value.chars().any(|c| c.is_control()) {
        bail!("{field} must be a non-empty string without control characters");
    }
    Ok(())
}

fn validate_no_control(field: &str, value: &str) -> Result<()> {
    if value.chars().any(|c| c.is_control()) {
        bail!("{field} must not contain control characters");
    }
    Ok(())
}

fn validate_commit_sha(field: &str, value: &str) -> Result<()> {
    let valid_len = value.len() == 40 || value.len() == 64;
    let valid_hex = value
        .bytes()
        .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'));
    let non_zero = !value.bytes().all(|b| b == b'0');
    if !(valid_len && valid_hex && non_zero) {
        bail!(
            "{field} must be a full non-zero lowercase hex commit SHA (40 or 64 chars), got {value:?}"
        );
    }
    Ok(())
}

fn validate_clone_url(url: &str, allow_local_path: bool) -> Result<()> {
    if url.trim().is_empty() || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        bail!("clone_url must be non-empty without whitespace or control characters");
    }
    if let Some((scheme, rest)) = url.split_once("://") {
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        if authority.is_empty() {
            bail!("clone_url must specify a non-empty host");
        }
        if authority.contains('@') {
            bail!("clone_url must not contain embedded credentials");
        }
        let host = extract_authority_host(authority)?;
        match scheme {
            "https" => Ok(()),
            "http" => {
                if is_loopback_host(host) {
                    Ok(())
                } else {
                    bail!(
                        "clone_url must use https:// (plain http:// is only permitted for loopback hosts)"
                    );
                }
            }
            other => {
                bail!("clone_url scheme {other:?} is not permitted; only https:// is allowed");
            }
        }
    } else if allow_local_path {
        // Explicit offline test escape hatch: only permit bare local filesystem paths (never
        // SCP-style `user@host:path` or `ext::...` Git remote helpers).
        if url.contains(':') || url.starts_with('-') {
            bail!("local clone_url must be a plain filesystem path without transport prefixes");
        }
        Ok(())
    } else {
        bail!(
            "clone_url must be an https:// URL (bare paths and non-HTTPS transports are rejected)"
        );
    }
}

fn extract_authority_host(authority: &str) -> Result<&str> {
    if let Some(rest) = authority.strip_prefix('[') {
        let Some((ipv6, tail)) = rest.split_once(']') else {
            bail!("clone_url has unclosed IPv6 host bracket");
        };
        if ipv6.is_empty() {
            bail!("clone_url IPv6 host is empty");
        }
        if !tail.is_empty() {
            let Some(port) = tail.strip_prefix(':') else {
                bail!("clone_url has invalid IPv6 authority suffix");
            };
            validate_port(port)?;
        }
        Ok(ipv6)
    } else if let Some((host, port)) = authority.rsplit_once(':') {
        if host.is_empty() {
            bail!("clone_url host is empty");
        }
        validate_port(port)?;
        Ok(host)
    } else {
        Ok(authority)
    }
}

fn validate_port(port: &str) -> Result<()> {
    let parsed = port
        .parse::<u16>()
        .map_err(|_| anyhow!("clone_url port {port:?} is not a valid TCP port"))?;
    if parsed == 0 {
        bail!("clone_url port must be >= 1");
    }
    Ok(())
}

fn is_loopback_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host == "::1"
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

fn validate_project_root(root: &str) -> Result<()> {
    if root.trim().is_empty() || root.chars().any(|c| c.is_control()) {
        bail!("project_root must be a non-empty relative path");
    }
    let path = Path::new(root);
    if path.is_absolute() {
        bail!("project_root {root:?} must be relative");
    }
    for comp in path.components() {
        if matches!(
            comp,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        ) {
            bail!("project_root {root:?} must not escape the repository root");
        }
    }
    Ok(())
}

#[cfg(test)]
mod registry_login_tests {
    use super::*;

    fn login() -> RegistryLogin {
        RegistryLogin {
            host: "code.example.com".to_owned(),
            image_prefix: "code.example.com/acme/api/ci/att_01".to_owned(),
            grant: format!("tartan_ci_att_01_{}", "a".repeat(64)),
        }
    }

    #[test]
    fn the_grant_never_shows_in_debug_output() {
        let text = format!("{:?}", login());
        assert!(text.contains("<redacted>"));
        assert!(!text.contains("tartan_ci_"));
    }

    #[test]
    fn docker_config_logs_in_to_the_forge_host() {
        let config = login().docker_config();
        let auth = config["auths"]["code.example.com"]["auth"]
            .as_str()
            .expect("auth");
        let decoded = String::from_utf8(STANDARD.decode(auth).expect("base64")).expect("utf8");
        assert_eq!(decoded, format!("tartan:{}", login().grant));
    }

    #[test]
    fn logins_are_validated() {
        assert!(login().validate().is_ok());
        let mut scheme = login();
        scheme.host = "https://code.example.com".to_owned();
        assert!(scheme.validate().is_err());
        let mut elsewhere = login();
        elsewhere.image_prefix = "other.example.com/acme/api/ci/att_01".to_owned();
        assert!(elsewhere.validate().is_err());
        let mut not_quarantine = login();
        not_quarantine.image_prefix = "code.example.com/acme/api".to_owned();
        assert!(not_quarantine.validate().is_err());
        let mut token = login();
        token.grant = "tartan_pat_x".to_owned();
        assert!(token.validate().is_err());
    }

    #[test]
    fn registry_env_points_docker_at_the_login() {
        let env = registry_env(&login(), "abc", Path::new("/run/x/docker"));
        assert_eq!(env["DOCKER_CONFIG"], "/run/x/docker");
        assert_eq!(env["TARTAN_CI_IMAGE_PREFIX"], login().image_prefix);
        assert_eq!(env["TARTAN_CI_REVISION"], "abc");
    }
}

/// Serializes `envelope` for a result push, dropping the report when the whole envelope would
/// exceed [`MAX_PUSHED_RESULT_BYTES`] so the forge still learns the exit and log tail.
///
/// # Errors
///
/// Fails only when the envelope cannot be serialized.
pub fn pushable_result(envelope: &BootstrapEnvelope) -> serde_json::Result<String> {
    let body = serde_json::to_string(envelope)?;
    if body.len() <= MAX_PUSHED_RESULT_BYTES {
        return Ok(body);
    }
    let mut smaller = envelope.clone();
    smaller.report_bytes_b64 = None;
    smaller.report_oversized = true;
    smaller.report_error = Some(format!(
        "report too large to deliver: the result exceeded {MAX_PUSHED_RESULT_BYTES} bytes"
    ));
    serde_json::to_string(&smaller)
}

/// Outcome of [`push_result`].
#[derive(Debug, PartialEq, Eq)]
pub enum PushOutcome {
    /// The forge recorded the result.
    Recorded,
    /// The forge refused it for good (wrong secret, attempt ended, bad body): retrying is futile.
    Refused(u16),
    /// The forge could not be reached or kept failing until `window` ran out.
    GaveUp(String),
}

/// Pushes `body` (see [`pushable_result`]) to `url` with `Authorization: Bearer <token>`,
/// retrying connection errors and 5xx/429 answers with backoff for up to `window`.
#[must_use]
pub fn push_result(url: &str, token: &str, body: String, window: Duration) -> PushOutcome {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => return PushOutcome::GaveUp(format!("start runtime: {error}")),
    };
    runtime.block_on(async move {
        let client = match reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
        {
            Ok(client) => client,
            Err(error) => return PushOutcome::GaveUp(format!("build HTTP client: {error}")),
        };
        let give_up_at = tokio::time::Instant::now() + window;
        let mut backoff = Duration::from_secs(1);
        loop {
            let last = match client
                .post(url)
                .bearer_auth(token)
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(body.clone())
                .send()
                .await
            {
                Ok(response) => {
                    let status = response.status();
                    if status.is_success() {
                        return PushOutcome::Recorded;
                    }
                    if status.is_client_error() && status != reqwest::StatusCode::TOO_MANY_REQUESTS
                    {
                        return PushOutcome::Refused(status.as_u16());
                    }
                    format!("forge answered {status}")
                }
                Err(error) => format!("{error}"),
            };
            if tokio::time::Instant::now() + backoff >= give_up_at {
                return PushOutcome::GaveUp(last);
            }
            tokio::time::sleep(backoff).await;
            backoff = (backoff * 2).min(Duration::from_secs(30));
        }
    })
}

#[cfg(test)]
mod result_push_tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    fn envelope(report: Option<String>) -> BootstrapEnvelope {
        BootstrapEnvelope {
            exit_code: 0,
            signal: None,
            report_bytes_b64: report,
            report_error: None,
            report_oversized: false,
            head_sha_verified: true,
            base_sha_resolved: true,
            elapsed_ms: 10,
            log_tail: Some("tail".to_owned()),
            timed_out: false,
        }
    }

    /// Answers each connection with the next status in `statuses` and records the requests.
    fn serve(statuses: Vec<u16>) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let url = format!(
            "http://{}/-/ci/attempts/att_1/result",
            listener.local_addr().expect("addr")
        );
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen_srv = seen.clone();
        std::thread::spawn(move || {
            for status in statuses {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
                let mut raw = Vec::new();
                let mut buf = [0_u8; 4096];
                loop {
                    let n = stream.read(&mut buf).unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    raw.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&raw);
                    if let Some(end) = text.find("\r\n\r\n") {
                        let length = text[..end]
                            .lines()
                            .find_map(|l| {
                                l.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                            })
                            .unwrap_or(0);
                        if raw.len() >= end + 4 + length {
                            break;
                        }
                    }
                }
                seen_srv
                    .lock()
                    .expect("lock")
                    .push(String::from_utf8_lossy(&raw).into_owned());
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} X\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
                );
            }
        });
        (url, seen)
    }

    #[test]
    fn small_results_keep_their_report() {
        let body = pushable_result(&envelope(Some("cmVwb3J0".to_owned()))).expect("json");
        let parsed: BootstrapEnvelope = serde_json::from_str(&body).expect("parse");
        assert_eq!(parsed.report_bytes_b64.as_deref(), Some("cmVwb3J0"));
        assert!(!parsed.report_oversized);
    }

    #[test]
    fn oversized_results_drop_the_report_but_keep_the_exit() {
        let body =
            pushable_result(&envelope(Some("A".repeat(MAX_PUSHED_RESULT_BYTES)))).expect("json");
        assert!(body.len() <= MAX_PUSHED_RESULT_BYTES);
        let parsed: BootstrapEnvelope = serde_json::from_str(&body).expect("parse");
        assert!(parsed.report_bytes_b64.is_none());
        assert!(parsed.report_oversized);
        assert!(parsed.report_error.is_some());
        assert_eq!(parsed.exit_code, 0);
        assert_eq!(parsed.log_tail.as_deref(), Some("tail"));
    }

    #[test]
    fn push_retries_server_errors_then_records() {
        let (url, seen) = serve(vec![503, 204]);
        let outcome = push_result(
            &url,
            "secret-token",
            "{}".to_owned(),
            Duration::from_secs(10),
        );
        assert_eq!(outcome, PushOutcome::Recorded);
        let seen = seen.lock().expect("lock");
        assert_eq!(seen.len(), 2);
        assert!(seen[0].starts_with("POST /-/ci/attempts/att_1/result "));
        assert!(
            seen[0]
                .to_ascii_lowercase()
                .contains("authorization: bearer secret-token")
        );
        assert!(seen[0].ends_with("{}"));
    }

    #[test]
    fn push_stops_when_the_forge_refuses() {
        let (url, seen) = serve(vec![401, 204]);
        let outcome = push_result(&url, "wrong", "{}".to_owned(), Duration::from_secs(10));
        assert_eq!(outcome, PushOutcome::Refused(401));
        assert_eq!(seen.lock().expect("lock").len(), 1);
    }

    #[test]
    fn push_gives_up_when_the_window_closes() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let url = format!("http://{}/r", listener.local_addr().expect("addr"));
        drop(listener);
        let outcome = push_result(&url, "t", "{}".to_owned(), Duration::from_millis(500));
        assert!(matches!(outcome, PushOutcome::GaveUp(_)), "{outcome:?}");
    }
}
