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
use std::process::{Command, Stdio};
use std::time::Instant;

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};

/// Supported `cuenv ci --context-file` schema version (matches cuenv M2).
pub const CONTEXT_FILE_VERSION: &str = "1";
/// Provider name emitted into `context.json`.
pub const CONTEXT_PROVIDER_NAME: &str = "tartan";
/// Hard upper bound on report bytes drained from `--report-fd` (1 MiB).
pub const MAX_REPORT_BYTES: usize = 1024 * 1024;
/// Maximum combined stdout/stderr tail retained in [`BootstrapEnvelope::log_tail`].
pub const MAX_LOG_TAIL_BYTES: usize = 32 * 1024;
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
    /// The attempt's registry grant.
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
}

impl BootstrapLaunchSpec {
    /// Validates every field of the launch specification before executing any commands.
    pub fn validate(&self) -> Result<()> {
        validate_clone_url(&self.clone_url)?;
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
        if let Some(registry) = &self.registry {
            registry.validate()?;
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
        }
    }
}

/// Executes a single CI attempt end-to-end and always returns a structured [`BootstrapEnvelope`].
pub fn run_attempt(spec: &BootstrapLaunchSpec, opts: &BootstrapOptions) -> BootstrapEnvelope {
    let started = Instant::now();
    let mut head_sha_verified = false;
    let mut base_sha_resolved = false;

    match run_attempt_inner(
        spec,
        opts,
        &mut head_sha_verified,
        &mut base_sha_resolved,
        started,
    ) {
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
        },
    }
}

fn run_attempt_inner(
    spec: &BootstrapLaunchSpec,
    opts: &BootstrapOptions,
    head_sha_verified: &mut bool,
    base_sha_resolved: &mut bool,
    started: Instant,
) -> Result<BootstrapEnvelope> {
    spec.validate().context("validate attempt launch spec")?;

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

    // 1. Pristine Git checkout of exact head_sha (and optional base_sha) with zero stored credentials.
    let checkout_info =
        pristine_git_checkout(&opts.git_bin, &opts.work_dir, &home_dir, spec, opts)?;
    *head_sha_verified = checkout_info.head_sha_verified;
    *base_sha_resolved = checkout_info.base_sha_resolved;

    // 2. Restore optional pre-baked cue.mod/gen (gitignored Terraform provider schemas) only when
    //    the repository has a `cue.mod/` directory, copying strictly those files that `git
    //    check-ignore -z --stdin` confirms are ignored (handles both blanket `cue.mod/gen/` and
    //    monorepo per-provider `.gitignore` rules such as
    //    `/cue.mod/gen/registry.terraform.io/hashicorp/random/`).
    if let Some(gen_src) = &opts.prebaked_cue_gen
        && gen_src.exists()
        && opts.work_dir.join("cue.mod").is_dir()
    {
        let gen_dst = opts.work_dir.join("cue.mod").join("gen");
        let restored = restore_gitignored_cue_gen(
            gen_src,
            &gen_dst,
            &opts.git_bin,
            &opts.work_dir,
            &home_dir,
            opts,
        )
        .with_context(|| {
            format!(
                "restore pre-baked cue.mod/gen from {} to {}",
                gen_src.display(),
                gen_dst.display()
            )
        })?;
        if restored > 0 {
            verify_git_clean(&opts.git_bin, &opts.work_dir, &home_dir, opts)
                .context("verify git status stays clean after restoring cue.mod/gen")?;
        }
    }

    // 3. Write read-only (0444) generic M2 context.json inside control_dir.
    let context_path = opts.control_dir.join("context.json");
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
    }

    // 4. Drop privileges to unprivileged runner UID/GID when running as root.
    let drop_target = resolve_drop_privs(opts);
    #[cfg(unix)]
    if let Some((uid, gid)) = drop_target {
        chown_recursive(&opts.work_dir, uid, gid).context("chown work_dir to runner")?;
        chown_recursive(&opts.runtime_dir, uid, gid).context("chown runtime_dir to runner")?;
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(&opts.control_dir, fs::Permissions::from_mode(0o555))
            .with_context(|| format!("chmod 0555 {}", opts.control_dir.display()))?;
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
    if let Some(registry) = &spec.registry {
        child_env.extend(registry_env(registry, &spec.head_sha, &docker_config_dir));
    }

    // 6. Create zero-unsafe inherited report pipe (FD >= 3, FD_CLOEXEC cleared via POSIX F_DUPFD).
    let outcome = spawn_cuenv_with_report_fd(
        spec,
        opts,
        &context_path,
        &child_env,
        drop_target,
        *head_sha_verified,
        *base_sha_resolved,
        started,
    )?;

    Ok(outcome)
}

struct CheckoutResult {
    head_sha_verified: bool,
    base_sha_resolved: bool,
}

fn pristine_git_checkout(
    git_bin: &Path,
    work_dir: &Path,
    home_dir: &Path,
    spec: &BootstrapLaunchSpec,
    opts: &BootstrapOptions,
) -> Result<CheckoutResult> {
    let git_env = build_git_env(opts, home_dir);

    run_git_checked(git_bin, work_dir, &git_env, &["init", "-q"])?;

    // Fetch exact head_sha without adding a remote or persisting credentials.
    let shallow_head = run_git_status(
        git_bin,
        work_dir,
        &git_env,
        &[
            "-c",
            "credential.helper=",
            "-c",
            "core.askPass=",
            "fetch",
            "--no-tags",
            "--depth",
            "1",
            "--",
            &spec.clone_url,
            &spec.head_sha,
        ],
    )?;
    if !shallow_head.success {
        // Fallback when server does not advertise shallow direct-SHA want: fetch full SHA or ref.
        let full_head = run_git_status(
            git_bin,
            work_dir,
            &git_env,
            &[
                "-c",
                "credential.helper=",
                "-c",
                "core.askPass=",
                "fetch",
                "--no-tags",
                "--",
                &spec.clone_url,
                &spec.head_sha,
            ],
        )?;
        if !full_head.success {
            let ref_fetch = run_git_status(
                git_bin,
                work_dir,
                &git_env,
                &[
                    "-c",
                    "credential.helper=",
                    "-c",
                    "core.askPass=",
                    "fetch",
                    "--no-tags",
                    "--",
                    &spec.clone_url,
                    &spec.ref_name,
                ],
            )?;
            if !ref_fetch.success {
                bail!(
                    "failed to fetch head_sha {} from {}: {}",
                    spec.head_sha,
                    spec.clone_url,
                    ref_fetch.stderr.trim()
                );
            }
        }
    }

    // Verify exact head_sha object exists and check it out detached.
    let head_commit_ref = format!("{}^{{commit}}", spec.head_sha);
    run_git_checked(
        git_bin,
        work_dir,
        &git_env,
        &["cat-file", "-e", &head_commit_ref],
    )
    .with_context(|| format!("head_sha {} was not found after fetch", spec.head_sha))?;

    run_git_checked(
        git_bin,
        work_dir,
        &git_env,
        &["checkout", "--detach", "--force", &spec.head_sha],
    )?;

    let actual_head = run_git_stdout(git_bin, work_dir, &git_env, &["rev-parse", "HEAD"])?;
    if actual_head.trim() != spec.head_sha {
        bail!(
            "HEAD SHA mismatch after checkout: expected {}, got {}",
            spec.head_sha,
            actual_head.trim()
        );
    }

    verify_git_clean(git_bin, work_dir, home_dir, opts)?;

    // Fetch optional base_sha so affected-task diffing can resolve it locally.
    let mut base_sha_resolved = false;
    if let Some(base_sha) = &spec.base_sha {
        let base_commit_ref = format!("{base_sha}^{{commit}}");
        let already_present = run_git_status(
            git_bin,
            work_dir,
            &git_env,
            &["cat-file", "-e", &base_commit_ref],
        )?
        .success;
        if already_present {
            base_sha_resolved = true;
        } else {
            let mut fetch_args = vec![
                "-c",
                "credential.helper=",
                "-c",
                "core.askPass=",
                "fetch",
                "--no-tags",
            ];
            if spec.base_mode == BaseCompareMode::Revision {
                fetch_args.push("--depth");
                fetch_args.push("1");
            }
            fetch_args.push("--");
            fetch_args.push(&spec.clone_url);
            fetch_args.push(base_sha);

            let fetched = run_git_status(git_bin, work_dir, &git_env, &fetch_args)?;
            if !fetched.success && spec.base_mode == BaseCompareMode::Revision {
                let _ = run_git_status(
                    git_bin,
                    work_dir,
                    &git_env,
                    &[
                        "-c",
                        "credential.helper=",
                        "-c",
                        "core.askPass=",
                        "fetch",
                        "--no-tags",
                        "--",
                        &spec.clone_url,
                        base_sha,
                    ],
                )?;
            }
            base_sha_resolved = run_git_status(
                git_bin,
                work_dir,
                &git_env,
                &["cat-file", "-e", &base_commit_ref],
            )?
            .success;
        }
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
) -> Result<()> {
    let git_env = build_git_env(opts, home_dir);
    let status = run_git_stdout(git_bin, work_dir, &git_env, &["status", "--porcelain"])?;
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
) -> Result<HashSet<String>> {
    if rel_paths.is_empty() {
        return Ok(HashSet::new());
    }
    let git_env = build_git_env(opts, home_dir);
    let mut child = Command::new(git_bin)
        .current_dir(work_dir)
        .args(["check-ignore", "-z", "--stdin"])
        .env_clear()
        .envs(&git_env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("spawn git check-ignore -z --stdin")?;

    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| anyhow!("missing stdin on git check-ignore"))?;

    let mut input = Vec::new();
    for rel in rel_paths {
        input.extend_from_slice(rel.as_bytes());
        input.push(0);
    }

    let write_res = std::thread::scope(|scope| {
        let writer = scope.spawn(move || {
            let res = stdin.write_all(&input);
            drop(stdin);
            res
        });
        let output = child.wait_with_output();
        let write_err = writer
            .join()
            .unwrap_or_else(|_| Err(io::Error::other("git check-ignore writer thread panicked")));
        (write_err, output)
    });

    write_res.0.context("write paths to git check-ignore")?;
    let out = write_res.1.context("wait for git check-ignore")?;
    // git check-ignore exits 0 when one or more paths are ignored, 1 when none are ignored,
    // and 128 on fatal error.
    let code = out.status.code().unwrap_or(128);
    if code != 0 && code != 1 {
        bail!(
            "git check-ignore failed (exit {code}): {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }

    let mut ignored = HashSet::new();
    for entry in out.stdout.split(|b| *b == 0) {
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
) -> Result<GitOutput> {
    let out = Command::new(git_bin)
        .current_dir(work_dir)
        .args(args)
        .env_clear()
        .envs(env)
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("spawn git {}", args.join(" ")))?;
    Ok(GitOutput {
        success: out.status.success(),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    })
}

fn run_git_checked(
    git_bin: &Path,
    work_dir: &Path,
    env: &BTreeMap<String, String>,
    args: &[&str],
) -> Result<()> {
    let out = run_git_status(git_bin, work_dir, env, args)?;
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
) -> Result<String> {
    let out = run_git_status(git_bin, work_dir, env, args)?;
    if !out.success {
        bail!("git {} failed: {}", args.join(" "), out.stderr.trim());
    }
    Ok(out.stdout)
}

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
fn resolve_drop_privs(opts: &BootstrapOptions) -> Option<(u32, u32)> {
    if !opts.drop_privs {
        return None;
    }
    let euid = rustix::process::geteuid().as_raw();
    if euid != 0 {
        return None;
    }
    match (opts.runner_uid, opts.runner_gid) {
        (Some(uid), Some(gid)) => Some((uid, gid)),
        _ => None,
    }
}

#[cfg(not(unix))]
fn resolve_drop_privs(_opts: &BootstrapOptions) -> Option<(u32, u32)> {
    None
}

#[cfg(unix)]
#[allow(clippy::too_many_arguments)]
fn spawn_cuenv_with_report_fd(
    spec: &BootstrapLaunchSpec,
    opts: &BootstrapOptions,
    context_path: &Path,
    child_env: &BTreeMap<String, String>,
    drop_target: Option<(u32, u32)>,
    head_sha_verified: bool,
    base_sha_resolved: bool,
    started: Instant,
) -> Result<BootstrapEnvelope> {
    use std::os::fd::AsRawFd as _;
    use std::os::unix::process::{CommandExt as _, ExitStatusExt as _};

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
        .arg(report_fd.to_string())
        .env_clear()
        .envs(child_env)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    if let Some((uid, gid)) = drop_target {
        // Clear root's supplementary groups (e.g. GID 0) on the spawning thread before fork/exec
        // so the unprivileged child inherits an empty supplementary group list (zero `unsafe`).
        #[cfg(target_os = "linux")]
        rustix::thread::set_thread_groups(&[])
            .map_err(|err| anyhow!("clear supplementary groups before privilege drop: {err}"))?;
        cmd.uid(uid).gid(gid);
    }

    let mut child = cmd
        .spawn()
        .with_context(|| format!("spawn {}", opts.cuenv_bin.display()))?;

    // Close the parent's copy of the write FD immediately so report_reader sees EOF when cuenv closes it.
    drop(inheritable_writer);

    let child_stdout = child.stdout.take();
    let child_stderr = child.stderr.take();

    let (report_outcome, stdout_tail, stderr_tail) = std::thread::scope(|scope| {
        let report_handle = scope.spawn(move || read_bounded_report(report_reader));
        let out_handle = scope.spawn(move || match child_stdout {
            Some(stream) => read_tail(stream, MAX_LOG_TAIL_BYTES / 2),
            None => Vec::new(),
        });
        let err_handle = scope.spawn(move || match child_stderr {
            Some(stream) => read_tail(stream, MAX_LOG_TAIL_BYTES / 2),
            None => Vec::new(),
        });

        let report_outcome = report_handle
            .join()
            .unwrap_or_else(|_| Err(anyhow!("report reader thread panicked")));
        let stdout_tail = out_handle.join().unwrap_or_default();
        let stderr_tail = err_handle.join().unwrap_or_default();
        (report_outcome, stdout_tail, stderr_tail)
    });

    let status = child.wait().context("wait for cuenv ci")?;
    let signal = status.signal();
    let exit_code = match (status.code(), signal) {
        (Some(code), _) => code,
        (None, Some(sig)) => 128 + sig,
        (None, None) => 1,
    };

    let (report_bytes_b64, report_error, report_oversized) = match report_outcome {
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
    };

    let log_tail = combine_log_tail(&stdout_tail, &stderr_tail);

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
    })
}

enum ReportRead {
    Bytes(Vec<u8>),
    Oversized,
}

fn read_bounded_report<R: Read>(mut reader: R) -> Result<ReportRead> {
    let mut captured = Vec::new();
    let mut buf = [0_u8; 8192];
    let mut oversized = false;

    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        if !oversized {
            let remaining = MAX_REPORT_BYTES.saturating_sub(captured.len());
            if n <= remaining {
                captured.extend_from_slice(&buf[..n]);
            } else {
                oversized = true;
                captured.clear();
            }
        }
    }

    if oversized {
        Ok(ReportRead::Oversized)
    } else {
        Ok(ReportRead::Bytes(captured))
    }
}

fn read_tail<R: Read>(mut reader: R, limit: usize) -> Vec<u8> {
    let mut ring = Vec::new();
    let mut buf = [0_u8; 4096];
    while let Ok(n) = reader.read(&mut buf) {
        if n == 0 {
            break;
        }
        if limit == 0 {
            continue;
        }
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
    if dir.exists() {
        fs::remove_dir_all(dir).with_context(|| format!("remove existing {}", dir.display()))?;
    }
    fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    Ok(())
}

fn restore_gitignored_cue_gen(
    src_root: &Path,
    dst_root: &Path,
    git_bin: &Path,
    work_dir: &Path,
    home_dir: &Path,
    opts: &BootstrapOptions,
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
    let ignored = git_check_ignored_paths(git_bin, work_dir, home_dir, opts, &repo_rel_paths)?;
    if ignored.is_empty() {
        return Ok(0);
    }

    let mut copied = 0_usize;
    for ((src_path, rel), repo_rel) in files.iter().zip(&repo_rel_paths) {
        if !ignored.contains(repo_rel) {
            continue;
        }
        let dst_path = dst_root.join(rel);
        if let Some(parent) = dst_path.parent() {
            fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
        }
        if let Ok(dst_meta) = fs::symlink_metadata(&dst_path)
            && dst_meta.file_type().is_symlink()
        {
            bail!("refusing to overwrite symlink {}", dst_path.display());
        }
        fs::copy(src_path, &dst_path)
            .with_context(|| format!("copy {} -> {}", src_path.display(), dst_path.display()))?;
        copied += 1;
    }
    Ok(copied)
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

fn validate_clone_url(url: &str) -> Result<()> {
    if url.trim().is_empty() || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        bail!("clone_url must be non-empty without whitespace or control characters");
    }
    if let Some((scheme, rest)) = url.split_once("://") {
        let authority = rest.split(['/', '?']).next().unwrap_or_default();
        if matches!(scheme, "http" | "https") && authority.contains('@') {
            bail!("clone_url must not contain embedded credentials");
        }
    }
    Ok(())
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
