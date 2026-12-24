//! CLI entrypoint for `tartan-attempt-bootstrap`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use clap::Parser;
use serde::{Deserialize, Serialize};
use tartan_attempt_bootstrap::{
    BaseCompareMode, BootstrapEnvelope, BootstrapLaunchSpec, BootstrapOptions,
    DEFAULT_EXECUTION_TIMEOUT_SECS, DEFAULT_GIT_TIMEOUT_SECS, IDENTITY_SECRET_ENV_VAR,
    INPUTS_ENV_VAR, IdentitySource, PushOutcome, REGISTRY_GRANT_ENV_VAR, RESULT_PUSH_WINDOW,
    RESULT_TOKEN_ENV_VAR, UnresolvableBasePolicy, input_variables, push_result, pushable_result,
    run_attempt,
};

#[derive(Debug, Parser)]
#[command(
    name = "tartan-attempt-bootstrap",
    about = "Tamper-resistant ephemeral CI attempt bootstrapper for Tartan runner instances"
)]
struct Cli {
    /// Idle standby mode for container PID 1: waits without touching workspace or running user
    /// code while the runner backend invokes the actual attempt via `CommandService/RunCommandSync`.
    #[arg(long)]
    standby: bool,

    /// Maximum seconds to stay alive in `--standby` mode before exiting cleanly.
    #[arg(long, default_value_t = 3660)]
    standby_max_secs: u64,

    /// Start the attempt in its own session and return at once (printing `started`), so the
    /// command that launched it does not stay open for the length of the build. Use with
    /// `--result-url`: the attempt then pushes its result to the forge itself.
    #[arg(long)]
    detach: bool,

    /// Set on the process `--detach` starts; not for direct use.
    #[arg(long, hide = true)]
    detached_child: bool,

    /// Print the end of the detached attempt's log and exit. The forge reads it this way from
    /// an attempt that never reported back.
    #[arg(long)]
    print_log: bool,

    /// Forge URL the attempt pushes its `BootstrapEnvelope` to when it ends, authenticated by
    /// the secret in `TARTAN_BOOTSTRAP_RESULT_TOKEN`.
    #[arg(long)]
    result_url: Option<String>,

    /// Launch spec encoded as raw JSON.
    #[arg(long, conflicts_with_all = ["spec_b64", "spec_file"])]
    spec_json: Option<String>,

    /// Launch spec encoded as standard base64 JSON.
    #[arg(long, conflicts_with_all = ["spec_json", "spec_file"])]
    spec_b64: Option<String>,

    /// Path to a JSON file containing the launch spec.
    #[arg(long, conflicts_with_all = ["spec_json", "spec_b64"])]
    spec_file: Option<PathBuf>,

    /// Public read-only Git clone URL (when not using --spec-*).
    #[arg(long)]
    clone_url: Option<String>,
    /// Full lowercase head commit SHA (when not using --spec-*).
    #[arg(long)]
    head_sha: Option<String>,
    /// Optional base commit SHA (when not using --spec-*).
    #[arg(long)]
    base_sha: Option<String>,
    /// Optional explicit no-base reason (when not using --spec-*).
    #[arg(long)]
    no_base_reason: Option<String>,
    /// Relative project root inside the repository.
    #[arg(long, default_value = ".")]
    project_root: String,
    /// Pipeline name to execute.
    #[arg(long, default_value = "default")]
    pipeline: String,
    /// Ledger run id.
    #[arg(long)]
    run_id: Option<String>,
    /// Ledger attempt id.
    #[arg(long)]
    attempt_id: Option<String>,
    /// Git ref name.
    #[arg(long)]
    ref_name: Option<String>,
    /// Trigger event name.
    #[arg(long, default_value = "push")]
    event: String,

    /// Pristine checkout directory.
    #[arg(long, default_value = "/workspace/src")]
    work_dir: PathBuf,
    /// Root-owned read-only control directory for `context.json`.
    #[arg(long, default_value = "/run/tartan-control")]
    control_dir: PathBuf,
    /// Ephemeral writable runtime directory (`HOME`, `TMPDIR`, `CUENV_STATE_DIR`).
    #[arg(long, default_value = "/workspace/runtime")]
    runtime_dir: PathBuf,
    /// Path to the pinned `cuenv` binary.
    #[arg(long, default_value = "/usr/local/bin/cuenv")]
    cuenv_bin: PathBuf,
    /// Path to the `git` binary.
    #[arg(long, default_value = "git")]
    git_bin: PathBuf,
    /// Optional pre-baked read-only `cue.mod/gen` directory.
    #[arg(long)]
    prebaked_cue_gen: Option<PathBuf>,
    /// Optional read-only offline npm cache directory.
    #[arg(long)]
    npm_cache_dir: Option<PathBuf>,
    /// Unprivileged UID to drop to when running as root.
    #[arg(long, default_value_t = 1000)]
    runner_uid: u32,
    /// Unprivileged GID to drop to when running as root.
    #[arg(long, default_value_t = 1000)]
    runner_gid: u32,
    /// Disable dropping privileges even when running as UID 0 (for local tests).
    #[arg(long)]
    no_drop_privs: bool,
    /// Explicit PATH passed to the sanitized `cuenv` child environment.
    #[arg(long)]
    runner_path: Option<String>,
    /// Execution timeout in seconds for `cuenv ci` (overridden by `spec.deadline_secs` if set).
    #[arg(long, default_value_t = DEFAULT_EXECUTION_TIMEOUT_SECS)]
    timeout_secs: u64,
    /// Timeout in seconds for each `git` subprocess.
    #[arg(long, default_value_t = DEFAULT_GIT_TIMEOUT_SECS)]
    git_timeout_secs: u64,
    /// Allow bare local filesystem repository paths as `clone_url` (offline tests only).
    #[arg(long, hide = true)]
    allow_local_clone_url: bool,
}

impl Cli {
    fn resolve_spec(&self) -> Result<BootstrapLaunchSpec> {
        let mut spec = if let Some(json) = &self.spec_json {
            serde_json::from_str(json).context("parse --spec-json")?
        } else if let Some(b64) = &self.spec_b64 {
            let raw = STANDARD.decode(b64.trim()).context("decode --spec-b64")?;
            serde_json::from_slice(&raw).context("parse decoded --spec-b64 JSON")?
        } else if let Some(path) = &self.spec_file {
            let raw = fs::read(path).with_context(|| format!("read {}", path.display()))?;
            serde_json::from_slice(&raw).context("parse --spec-file JSON")?
        } else {
            let clone_url = self
                .clone_url
                .clone()
                .ok_or_else(|| anyhow::anyhow!("--clone-url is required without --spec-*"))?;
            let head_sha = self
                .head_sha
                .clone()
                .ok_or_else(|| anyhow::anyhow!("--head-sha is required without --spec-*"))?;
            let run_id = self
                .run_id
                .clone()
                .ok_or_else(|| anyhow::anyhow!("--run-id is required without --spec-*"))?;
            let attempt_id = self
                .attempt_id
                .clone()
                .ok_or_else(|| anyhow::anyhow!("--attempt-id is required without --spec-*"))?;
            let ref_name = self
                .ref_name
                .clone()
                .ok_or_else(|| anyhow::anyhow!("--ref-name is required without --spec-*"))?;

            if self.base_sha.is_none() && self.no_base_reason.is_none() {
                bail!("either --base-sha or --no-base-reason is required");
            }

            BootstrapLaunchSpec {
                clone_url,
                head_sha,
                base_sha: self.base_sha.clone(),
                no_base_reason: self.no_base_reason.clone(),
                base_mode: BaseCompareMode::Revision,
                on_unresolvable: UnresolvableBasePolicy::Fail,
                project_root: self.project_root.clone(),
                pipeline_name: self.pipeline.clone(),
                run_id,
                attempt_id,
                ref_name,
                event: self.event.clone(),
                registry: None,
                deadline_secs: None,
                traceparent: std::env::var("TRACEPARENT")
                    .ok()
                    .filter(|v| !v.trim().is_empty()),
                tracestate: std::env::var("TRACESTATE")
                    .ok()
                    .filter(|v| !v.trim().is_empty()),
            }
        };

        // Hydrate the registry grant from the process environment so it never needs to appear
        // in CLI argv (`--spec-b64`).
        if let Some(registry) = spec.registry.as_mut()
            && registry.grant.is_empty()
            && let Ok(env_grant) = std::env::var(REGISTRY_GRANT_ENV_VAR)
        {
            registry.grant = env_grant;
        }

        Ok(spec)
    }

    fn options(&self) -> anyhow::Result<BootstrapOptions> {
        Ok(BootstrapOptions {
            work_dir: self.work_dir.clone(),
            control_dir: self.control_dir.clone(),
            runtime_dir: self.runtime_dir.clone(),
            cuenv_bin: self.cuenv_bin.clone(),
            git_bin: self.git_bin.clone(),
            prebaked_cue_gen: self.prebaked_cue_gen.clone(),
            npm_cache_dir: self.npm_cache_dir.clone(),
            runner_uid: Some(self.runner_uid),
            runner_gid: Some(self.runner_gid),
            drop_privs: !self.no_drop_privs,
            runner_path: self.runner_path.clone(),
            git_timeout: Duration::from_secs(self.git_timeout_secs.max(1)),
            execution_timeout: Duration::from_secs(self.timeout_secs.max(1)),
            allow_local_clone_url: self.allow_local_clone_url,
            events: self.result_url.as_deref().and_then(|url| {
                tartan_attempt_bootstrap::events::EventsSink::beside_result(
                    url,
                    std::env::var(RESULT_TOKEN_ENV_VAR).unwrap_or_default(),
                )
            }),
            identity: self.result_url.as_deref().and_then(|url| {
                IdentitySource::beside_result(
                    url,
                    std::env::var(IDENTITY_SECRET_ENV_VAR).unwrap_or_default(),
                )
            }),
            inputs: input_variables(&std::env::var(INPUTS_ENV_VAR).unwrap_or_default())
                .map_err(anyhow::Error::msg)?,
        })
    }
}

fn run_standby(max_secs: u64) -> ExitCode {
    let max_duration = Duration::from_secs(max_secs.clamp(1, 7200));
    let Ok(rt) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        eprintln!("tartan-attempt-bootstrap: failed to initialize standby runtime");
        return ExitCode::from(2);
    };

    rt.block_on(async move {
        #[cfg(unix)]
        {
            use tokio::signal::unix::{SignalKind, signal};
            let mut sigterm = match signal(SignalKind::terminate()) {
                Ok(s) => s,
                Err(error) => {
                    eprintln!(
                        "tartan-attempt-bootstrap: failed to install SIGTERM handler: {error}"
                    );
                    return ExitCode::from(2);
                }
            };
            let mut sigint = match signal(SignalKind::interrupt()) {
                Ok(s) => s,
                Err(error) => {
                    eprintln!(
                        "tartan-attempt-bootstrap: failed to install SIGINT handler: {error}"
                    );
                    return ExitCode::from(2);
                }
            };
            let give_up = tokio::time::sleep(max_duration);
            tokio::pin!(give_up);
            let mut poll = tokio::time::interval(HANDOFF_POLL);
            let mut attempt: Option<std::process::Child> = None;
            loop {
                tokio::select! {
                    _ = sigterm.recv() => return ExitCode::SUCCESS,
                    _ = sigint.recv() => return ExitCode::SUCCESS,
                    () = &mut give_up => return ExitCode::SUCCESS,
                    _ = poll.tick() => {
                        // As PID 1, reap the attempt (and anything orphaned onto us).
                        if let Some(child) = attempt.as_mut()
                            && !matches!(child.try_wait(), Ok(None))
                        {
                            attempt = None;
                        }
                        reap_orphans();
                        if attempt.is_none()
                            && let Some(handoff) = Handoff::take(Path::new(HANDOFF))
                        {
                            match handoff.spawn() {
                                Ok(child) => attempt = Some(child),
                                Err(error) => eprintln!(
                                    "tartan-attempt-bootstrap: could not start the attempt: {error}"
                                ),
                            }
                        }
                    }
                }
            }
        }
        #[cfg(not(unix))]
        {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => ExitCode::SUCCESS,
                () = tokio::time::sleep(max_duration) => ExitCode::SUCCESS,
            }
        }
    })
}

/// Marks that this runner container has started its attempt, so a retried or replayed start
/// (a lost `RunCommandSync` answer, a forge restart) never runs the build twice.
const STARTED_MARKER: &str = "/tmp/tartan-attempt.started";

/// Where the detached attempt writes its own log (its stderr and stdout).
const ATTEMPT_LOG: &str = "/tmp/tartan-attempt.log";

/// How much of the end of [`ATTEMPT_LOG`] `--print-log` prints.
const PRINTED_LOG_BYTES: u64 = 48 * 1024;

/// Prints the end of [`ATTEMPT_LOG`].
fn print_log() -> ExitCode {
    use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
    let mut file = match fs::File::open(ATTEMPT_LOG) {
        Ok(file) => file,
        Err(error) => {
            println!("no attempt log at {ATTEMPT_LOG}: {error}");
            return ExitCode::SUCCESS;
        }
    };
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    let _ = file.seek(SeekFrom::Start(len.saturating_sub(PRINTED_LOG_BYTES)));
    let mut tail = Vec::new();
    let _ = file.read_to_end(&mut tail);
    let _ = std::io::stdout().write_all(&tail);
    ExitCode::SUCCESS
}

/// Starts this program again without `--detach` and returns without waiting for it.
fn detach() -> ExitCode {
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(STARTED_MARKER)
    {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            println!("already-started");
            return ExitCode::SUCCESS;
        }
        Err(error) => {
            eprintln!("tartan-attempt-bootstrap: could not mark the attempt started: {error}");
            return ExitCode::from(2);
        }
    }
    let mut args: Vec<String> = std::env::args()
        .skip(1)
        .filter(|arg| arg != "--detach")
        .collect();
    args.push("--detached-child".to_owned());
    let env: Vec<(String, String)> = [
        RESULT_TOKEN_ENV_VAR,
        REGISTRY_GRANT_ENV_VAR,
        IDENTITY_SECRET_ENV_VAR,
        INPUTS_ENV_VAR,
        "RUST_LOG",
    ]
    .into_iter()
    .filter_map(|name| Some((name.to_owned(), std::env::var(name).ok()?)))
    .collect();
    let handoff = Handoff { args, env };
    // The container's PID 1 (`--standby`) starts the attempt, so it outlives this command:
    // the command service may end every process the command started once it returns.
    if handoff.offer(Path::new(HANDOFF)) {
        println!("started");
        return ExitCode::SUCCESS;
    }
    match handoff.spawn() {
        Ok(_) => {
            println!("started");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("tartan-attempt-bootstrap: could not start the attempt: {error}");
            ExitCode::from(2)
        }
    }
}

/// Reaps exited processes orphaned onto this process when it is the container's PID 1.
fn reap_orphans() {
    use rustix::process::{WaitOptions, getpid, wait};
    if !getpid().is_init() {
        return;
    }
    while let Ok(Some(_)) = wait(WaitOptions::NOHANG) {}
}

/// Where `--detach` leaves an attempt for the standby PID 1 to start.
const HANDOFF: &str = "/tmp/tartan-attempt.handoff";

/// How long `--detach` waits for the standby PID 1 to take the attempt before starting it
/// itself.
const HANDOFF_WAIT: Duration = Duration::from_secs(10);

/// How often the standby PID 1 looks for an attempt to start.
const HANDOFF_POLL: Duration = Duration::from_millis(250);

/// An attempt `--detach` hands to the standby PID 1: the arguments and environment of the
/// process that runs it.
#[derive(Debug, Serialize, Deserialize, PartialEq)]
struct Handoff {
    args: Vec<String>,
    env: Vec<(String, String)>,
}

impl Handoff {
    /// Leaves the attempt at `path` (readable by its owner only) and waits for a standby
    /// process to take it. `false`, with the file removed, when none took it in time.
    fn offer(&self, path: &Path) -> bool {
        self.offer_within(path, HANDOFF_WAIT)
    }

    fn offer_within(&self, path: &Path, wait: Duration) -> bool {
        use std::io::Write as _;
        use std::os::unix::fs::OpenOptionsExt as _;
        let Ok(json) = serde_json::to_vec(self) else {
            return false;
        };
        let staging = path.with_extension("staging");
        let _ = fs::remove_file(&staging);
        let written = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&staging)
            .and_then(|mut file| file.write_all(&json))
            .and_then(|()| fs::rename(&staging, path));
        if written.is_err() {
            let _ = fs::remove_file(&staging);
            return false;
        }
        let give_up_at = std::time::Instant::now() + wait;
        while std::time::Instant::now() < give_up_at {
            if !path.exists() {
                return true;
            }
            std::thread::sleep(HANDOFF_POLL);
        }
        // Nobody took it; take it back, unless a standby took it just now.
        fs::remove_file(path).is_err()
    }

    /// Takes the attempt left at `path`, if there is one.
    fn take(path: &Path) -> Option<Self> {
        let bytes = fs::read(path).ok()?;
        fs::remove_file(path).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    /// Starts the attempt's process, writing its output to the attempt log.
    fn spawn(&self) -> std::io::Result<std::process::Child> {
        let log = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(ATTEMPT_LOG)
            .and_then(|file| Ok((file.try_clone()?, file)));
        let (stdout, stderr) = match log {
            Ok((out, err)) => (
                std::process::Stdio::from(out),
                std::process::Stdio::from(err),
            ),
            Err(_) => (std::process::Stdio::null(), std::process::Stdio::null()),
        };
        let mut command = std::process::Command::new(std::env::current_exe()?);
        command
            .args(&self.args)
            .env("RUST_LOG", "info")
            .envs(self.env.iter().map(|(name, value)| (name, value)))
            .stdin(std::process::Stdio::null())
            .stdout(stdout)
            .stderr(stderr);
        command.spawn()
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    if cli.standby {
        return run_standby(cli.standby_max_secs);
    }
    if cli.print_log {
        return print_log();
    }
    if cli.detach {
        if cli.result_url.is_none() {
            eprintln!("tartan-attempt-bootstrap: --detach needs --result-url");
            return ExitCode::from(2);
        }
        // Without its token the attempt could never report: fail the start, so the forge ends
        // the attempt now instead of at its deadline.
        if !std::env::var(RESULT_TOKEN_ENV_VAR).is_ok_and(|token| !token.trim().is_empty()) {
            eprintln!(
                "tartan-attempt-bootstrap: --detach needs {RESULT_TOKEN_ENV_VAR} in the environment"
            );
            return ExitCode::from(2);
        }
        return detach();
    }
    if cli.detached_child {
        // Leave the launching command's session so its end does not end the attempt.
        let _ = rustix::process::setsid();
    }
    // Emit OTLP traces when configured and stderr logs only when RUST_LOG is set; stdout stays
    // strictly reserved for the single JSON `BootstrapEnvelope` line.
    let mut telemetry = {
        let mut config = tartan_telemetry::TelemetryConfig::from_env("tartan-attempt-bootstrap")
            .with_service_version(env!("CARGO_PKG_VERSION"))
            .with_stderr_logs(std::env::var_os("RUST_LOG").is_some());
        if config.otlp_endpoint.is_some() || config.emit_stderr_logs {
            tartan_telemetry::init(config).ok()
        } else {
            config.emit_stderr_logs = false;
            tartan_telemetry::init_propagator();
            None
        }
    };
    let resolved = cli
        .resolve_spec()
        .and_then(|spec| Ok((spec, cli.options()?)));
    let envelope = match resolved {
        Ok((spec, options)) => run_attempt(&spec, &options),
        Err(error) => BootstrapEnvelope {
            exit_code: 2,
            signal: None,
            report_bytes_b64: None,
            report_error: Some(format!("{error:#}")),
            report_oversized: false,
            head_sha_verified: false,
            base_sha_resolved: false,
            elapsed_ms: 0,
            log_tail: Some(format!("invalid bootstrap arguments: {error:#}")),
            timed_out: false,
        },
    };

    if let Some(guard) = telemetry.as_mut() {
        guard.shutdown();
    }

    if let Some(url) = cli.result_url.as_deref() {
        let token = std::env::var(RESULT_TOKEN_ENV_VAR).unwrap_or_default();
        match pushable_result(&envelope) {
            Ok(body) => match push_result(url, &token, body, RESULT_PUSH_WINDOW) {
                PushOutcome::Recorded => {}
                PushOutcome::Refused(status) => {
                    eprintln!("tartan-attempt-bootstrap: the forge refused the result ({status})");
                }
                PushOutcome::GaveUp(error) => {
                    eprintln!("tartan-attempt-bootstrap: could not push the result: {error}");
                }
            },
            Err(error) => {
                eprintln!("tartan-attempt-bootstrap: failed to serialize the result: {error}");
            }
        }
    }

    match serde_json::to_string(&envelope) {
        Ok(line) => println!("{line}"),
        Err(error) => {
            eprintln!("tartan-attempt-bootstrap: failed to serialize BootstrapEnvelope: {error}");
            return ExitCode::from(2);
        }
    }

    if envelope.exit_code == 0 {
        ExitCode::SUCCESS
    } else {
        let code = u8::try_from(envelope.exit_code).unwrap_or(1).max(1);
        ExitCode::from(code)
    }
}

#[cfg(test)]
mod handoff_tests {
    use super::*;

    fn handoff() -> Handoff {
        Handoff {
            args: vec!["--spec-b64".to_owned(), "e30=".to_owned()],
            env: vec![(RESULT_TOKEN_ENV_VAR.to_owned(), "secret".to_owned())],
        }
    }

    #[test]
    fn a_standby_takes_the_attempt_it_is_offered() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("handoff");
        let taker = {
            let path = path.clone();
            std::thread::spawn(move || {
                loop {
                    if let Some(taken) = Handoff::take(&path) {
                        return taken;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
            })
        };
        assert!(handoff().offer_within(&path, Duration::from_secs(5)));
        assert_eq!(taker.join().expect("taker"), handoff());
        assert!(!path.exists());
    }

    #[test]
    fn an_offer_nobody_takes_is_withdrawn() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("handoff");
        assert!(!handoff().offer_within(&path, Duration::from_millis(300)));
        assert!(!path.exists());
    }

    #[test]
    fn the_offer_is_readable_by_its_owner_only() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("handoff");
        let offer = {
            let path = path.clone();
            std::thread::spawn(move || handoff().offer_within(&path, Duration::from_secs(2)))
        };
        while !path.exists() {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            fs::metadata(&path).expect("metadata").permissions().mode() & 0o777,
            0o600
        );
        assert!(Handoff::take(&path).is_some());
        assert!(offer.join().expect("offer"));
    }
}
