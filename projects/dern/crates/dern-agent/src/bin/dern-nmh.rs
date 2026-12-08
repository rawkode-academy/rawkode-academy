//! `dern-nmh`: Chrome/Firefox Native Messaging Host binary.
//!
//! Validates the browser extension origin/ID from `argv`, reads 4-byte
//! little-endian length-prefixed JSON frames (bounded to 1 MiB) from stdin,
//! and relays E2E-encrypted [`NmhWireMessage`] frames to `dern-agent` over
//! OS-authenticated local IPC without ever decrypting secrets inside `dern-nmh`.

use std::io::{Read, Write};
use std::process::ExitCode;

use dern_agent::nmh::{
    ExtensionAllowlist, read_nmh_frame_sync, resolve_caller_origin_from_args, write_nmh_frame_sync,
};
use dern_agent::protocol::NmhWireMessage;
use dern_agent::{AgentClient, AgentError, Result};

fn disable_core_dumps() {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        let _ =
            rustix::process::set_dumpable_behavior(rustix::process::DumpableBehavior::NotDumpable);
    }
    #[cfg(unix)]
    {
        let _ = rustix::process::setrlimit(
            rustix::process::Resource::Core,
            rustix::process::Rlimit {
                current: Some(0),
                maximum: Some(0),
            },
        );
    }
}

async fn run_bridge<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
    origin: &str,
    client: &mut AgentClient,
) -> Result<()> {
    while let Some(msg) = read_nmh_frame_sync::<R, NmhWireMessage>(reader)? {
        let reply = match client.nmh_exchange(origin, msg).await {
            Ok(wire) => wire,
            Err(err) => NmhWireMessage::Error {
                code: err.code(),
                message: err.to_string(),
            },
        };
        write_nmh_frame_sync(writer, &reply)?;
    }
    Ok(())
}

async fn async_main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let allowlist = ExtensionAllowlist::from_env_and_defaults();
    let origin = resolve_caller_origin_from_args(&args, &allowlist)?;
    let mut client = if let Some(home) = std::env::var_os("DERN_HOME").filter(|v| !v.is_empty()) {
        AgentClient::connect_for_home(std::path::Path::new(&home)).await?
    } else {
        AgentClient::connect_default().await?
    };
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut reader = stdin.lock();
    let mut writer = stdout.lock();
    run_bridge(&mut reader, &mut writer, &origin, &mut client).await
}

fn main() -> ExitCode {
    disable_core_dumps();
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("dern-nmh error: {e}");
            return ExitCode::FAILURE;
        }
    };
    match rt.block_on(async_main()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err @ AgentError::Unauthorized(_)) => {
            let mut stdout = std::io::stdout().lock();
            let _ = write_nmh_frame_sync(
                &mut stdout,
                &NmhWireMessage::Error {
                    code: err.code(),
                    message: err.to_string(),
                },
            );
            ExitCode::FAILURE
        }
        Err(e) => {
            eprintln!("dern-nmh error: {e}");
            ExitCode::FAILURE
        }
    }
}
