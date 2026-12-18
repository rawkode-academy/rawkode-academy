//! CLI entrypoint for `tartan-attempt-bootstrap`.

use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use clap::Parser;
use tartan_attempt_bootstrap::{
    BaseCompareMode, BootstrapEnvelope, BootstrapLaunchSpec, BootstrapOptions,
    UnresolvableBasePolicy, run_attempt,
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
}

impl Cli {
    fn resolve_spec(&self) -> Result<BootstrapLaunchSpec> {
        if let Some(json) = &self.spec_json {
            return serde_json::from_str(json).context("parse --spec-json");
        }
        if let Some(b64) = &self.spec_b64 {
            let raw = STANDARD.decode(b64.trim()).context("decode --spec-b64")?;
            return serde_json::from_slice(&raw).context("parse decoded --spec-b64 JSON");
        }
        if let Some(path) = &self.spec_file {
            let raw = fs::read(path).with_context(|| format!("read {}", path.display()))?;
            return serde_json::from_slice(&raw).context("parse --spec-file JSON");
        }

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

        Ok(BootstrapLaunchSpec {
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
        })
    }

    fn options(&self) -> BootstrapOptions {
        BootstrapOptions {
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
        }
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    if cli.standby {
        std::thread::sleep(Duration::from_secs(cli.standby_max_secs.clamp(1, 7200)));
        return ExitCode::SUCCESS;
    }
    let envelope = match cli.resolve_spec() {
        Ok(spec) => run_attempt(&spec, &cli.options()),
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
        },
    };

    if let Ok(line) = serde_json::to_string(&envelope) {
        println!("{line}");
    }

    if envelope.exit_code == 0 {
        ExitCode::SUCCESS
    } else {
        let code = u8::try_from(envelope.exit_code).unwrap_or(1).max(1);
        ExitCode::from(code)
    }
}
