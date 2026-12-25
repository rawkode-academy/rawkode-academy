//! `tt`, the Tartan command-line interface (design D16).
//!
//! `tt` signs in to forges, manages access tokens, resolves identities, signs and verifies Git
//! and Jujutsu objects as a `gpgsm` / `gpg.x509.program` helper, and holds the operator commands.
//! When Git or Jujutsu runs it to sign or verify (`tt --status-fd=…`), its argument list is
//! recognised and parsed by hand before clap, because `gpgsm` argv is not a `tt` CLI subcommand.

mod account;
mod admin;
mod agent;
mod cli;
mod config;
mod credentials;
mod ctx;
mod forge;
mod git;
mod git_sign_in;
mod gpg;
mod loopback;
mod oauth;
mod paths;
mod pds;
mod queue;
mod release;
mod setup;
mod sign;
mod signcmd;
mod state;
mod verify;

use clap::Parser as _;

use crate::cli::{Cli, Command, IdentityCommand};
use crate::ctx::Ctx;
use crate::gpg::GpgCall;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("tt: cannot start: {error}");
            std::process::exit(1);
        }
    };
    let code = runtime.block_on(async move {
        let mut telemetry = init_telemetry();
        let code = run(args).await;
        if let Some(guard) = telemetry.as_mut() {
            guard.shutdown();
        }
        code
    });
    // Leave without waiting for background tasks (an idle connection pool, for example).
    runtime.shutdown_timeout(std::time::Duration::from_millis(100));
    std::process::exit(code);
}

/// Initializes optional OpenTelemetry / stderr tracing when `OTEL_EXPORTER_OTLP_ENDPOINT` (or
/// `OTEL_EXPORTER_OTLP_TRACES_ENDPOINT`) or `TT_LOG` is set.
///
/// Logs are strictly directed to `stderr` (never `stdout` or Git's `--status-fd`) so Git signing
/// and verification protocols remain completely unpolluted.
fn init_telemetry() -> Option<tartan_telemetry::TelemetryGuard> {
    let tt_log = std::env::var("TT_LOG")
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty());
    let otlp_endpoint = std::env::var("OTEL_EXPORTER_OTLP_ENDPOINT")
        .ok()
        .or_else(|| std::env::var("OTEL_EXPORTER_OTLP_TRACES_ENDPOINT").ok())
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty());

    let Some(config) = telemetry_config_for(tt_log.as_deref(), otlp_endpoint.as_deref()) else {
        tartan_telemetry::init_propagator();
        return None;
    };
    tartan_telemetry::init(config).ok()
}

fn telemetry_config_for(
    tt_log: Option<&str>,
    otlp_endpoint: Option<&str>,
) -> Option<tartan_telemetry::TelemetryConfig> {
    let tt_log = tt_log.map(str::trim).filter(|v| !v.is_empty());
    let otlp_endpoint = otlp_endpoint.map(str::trim).filter(|v| !v.is_empty());
    if tt_log.is_none() && otlp_endpoint.is_none() {
        return None;
    }
    let mut config = tartan_telemetry::TelemetryConfig::from_env("tt")
        .with_service_version(env!("CARGO_PKG_VERSION"))
        .with_stderr_logs(tt_log.is_some());
    config.otlp_endpoint = otlp_endpoint.map(str::to_owned);
    if let Some(directive) = tt_log {
        config = config.with_env_filter(directive);
    }
    Some(config)
}

async fn run(args: Vec<String>) -> i32 {
    // Git/Jujutsu gpgsm signing program interface.
    if gpg::is_gpg_argv(&args) {
        return git_program(&args).await;
    }
    let cli = Cli::parse_from(std::iter::once("tt".to_owned()).chain(args));
    if let Command::Admin(admin) = cli.command {
        return report(admin::run(admin.command).await);
    }
    let ctx = match Ctx::from_env() {
        Ok(ctx) => ctx,
        Err(error) => {
            eprintln!("tt: {error:#}");
            return 1;
        }
    };
    let result = match cli.command {
        Command::Login(login) => account::login(&ctx, login).await,
        Command::Logout(logout) => account::logout(&ctx, logout).await,
        Command::Status(status) => account::status(&ctx, status).await,
        Command::Token(token) => account::token(&ctx, token).await,
        Command::Repo(repo) => account::repo(&ctx, repo).await,
        Command::Events(args) => agent::events(&ctx, args).await,
        Command::Identity(identity) => match identity.command {
            IdentityCommand::Resolve { who } => account::resolve(&ctx, &who).await,
        },
        Command::AllowMain(args) => git_sign_in::allow_main(&ctx, args).await,
        Command::Git(git) => signcmd::run_git(&ctx, git).await,
        Command::Release(args) => release::run(&ctx, args).await,
        Command::Signature(signature) => signcmd::run_signature(&ctx, signature).await,
        Command::Admin(_) => Ok(0),
    };
    report(result)
}

fn report(result: anyhow::Result<i32>) -> i32 {
    match result {
        Ok(code) => code,
        Err(error) => {
            eprintln!("tt: {error:#}");
            1
        }
    }
}

/// Git running `tt` as its signing program. Standard input is always read to its end, even
/// when `tt` is about to fail, so Git never meets a closed pipe.
async fn git_program(args: &[String]) -> i32 {
    let call = match gpg::parse(args) {
        Ok(call) => call,
        Err(message) => {
            let _ = sign::read_payload();
            eprintln!("tt: {message} (tt understands only Git's x509 signing and verify calls)");
            return 2;
        }
    };
    if let GpgCall::OpenPgpVerify { status_fd } = call {
        return verify::openpgp_verify(status_fd);
    }
    let ctx = match Ctx::from_env() {
        Ok(ctx) => ctx,
        Err(error) => {
            let _ = sign::read_payload();
            eprintln!("tt: {error:#}");
            return 1;
        }
    };
    match call {
        GpgCall::Sign { status_fd, key } => sign::git_sign(&ctx, status_fd, &key).await,
        GpgCall::Verify { status_fd, file } => verify::git_verify(&ctx, status_fd, &file).await,
        GpgCall::OpenPgpVerify { .. } => 1,
    }
}

#[cfg(test)]
mod telemetry_tests {
    use super::telemetry_config_for;

    #[test]
    fn telemetry_is_disabled_by_default_for_cli() {
        assert!(telemetry_config_for(None, None).is_none());
        assert!(telemetry_config_for(Some("   "), Some("")).is_none());
    }

    #[test]
    fn otlp_without_tt_log_keeps_stderr_quiet() {
        let cfg = telemetry_config_for(None, Some("http://127.0.0.1:4318"))
            .expect("otlp enables telemetry");
        assert!(!cfg.emit_stderr_logs);
        assert_eq!(cfg.otlp_endpoint.as_deref(), Some("http://127.0.0.1:4318"));
    }

    #[test]
    fn tt_log_enables_stderr_only_tracing_without_stdout_output() {
        let cfg = telemetry_config_for(Some("debug"), None).expect("TT_LOG enables telemetry");
        assert!(cfg.emit_stderr_logs);
        assert_eq!(cfg.env_filter.as_deref(), Some("debug"));
        // Initializing telemetry and emitting events inside a signing span never panics or writes
        // to stdout (fmt layer is bound strictly to std::io::stderr).
        let mut guard = tartan_telemetry::init(cfg).expect("init telemetry");
        let span = tracing::info_span!("tt.git_sign", key = "did:plc:test");
        let _enter = span.enter();
        tracing::info!("signing payload");
        guard.shutdown();
    }
}
