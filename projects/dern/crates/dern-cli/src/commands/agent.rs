//! `dern agent ...`, `dern unlock`, and `dern lock`: local unlock daemon control.

use std::io::Write as _;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use clap::Subcommand;
use dern_agent::{
    AgentClient, AgentConfig, AgentErrorCode, AgentServer, CompanionBridgeConfig,
    CompanionBridgeServer, socket_path_for_home,
};
use dern_core::env_policy::is_dern_var;
use dern_store::sealed_scheme;
use tokio::io::AsyncBufReadExt as _;
use zeroize::Zeroizing;

use crate::context::{Ctx, parse_duration, print_json, sanitize_terminal};

const DAEMON_START_TIMEOUT: Duration = Duration::from_secs(5);
const DAEMON_POLL_INTERVAL: Duration = Duration::from_millis(50);

/// Local unlock daemon subcommands (`dern agent ...`).
#[derive(Subcommand)]
pub enum AgentCommand {
    /// Start the local unlock daemon (`dern-agent`).
    Start {
        /// Run in the foreground instead of spawning a background daemon.
        #[arg(long)]
        foreground: bool,
        /// Idle auto-lock timeout (for example `15m` or `300s`).
        #[arg(long)]
        idle_ttl: Option<String>,
        /// Override the IPC socket or Named Pipe path.
        #[arg(long)]
        socket: Option<PathBuf>,
        /// Override the `OpenSSH` `SSH_AUTH_SOCK` socket path.
        #[arg(long = "ssh-sock", conflicts_with = "no_ssh")]
        ssh_sock: Option<PathBuf>,
        /// Disable the `OpenSSH` `SSH_AUTH_SOCK` listener on the daemon.
        #[arg(long = "no-ssh")]
        no_ssh: bool,
        /// Start the authenticated loopback HTTP/1.1 companion bridge (`127.0.0.1`)
        /// for Flutter Web, optionally specifying a TCP port (defaults to ephemeral `0`).
        #[arg(
            long = "web-bridge",
            value_name = "PORT",
            num_args = 0..=1,
            default_missing_value = "0"
        )]
        web_bridge: Option<u16>,
        /// Explicit loopback TCP port for `--web-bridge` (defaults to ephemeral `0`).
        #[arg(long = "web-bridge-port", value_name = "PORT")]
        web_bridge_port: Option<u16>,
        /// Allowed CORS origin(s) for `--web-bridge` (repeatable; wildcards rejected).
        #[arg(long = "web-origin", value_name = "ORIGIN")]
        web_origin: Vec<String>,
    },
    /// Show the running daemon's lock and session status.
    Status,
    /// Immediately lock the running daemon and zeroize unlocked memory.
    Lock,
}

pub(crate) fn build_config_with_ssh(
    ctx: &Ctx,
    idle_ttl: Option<&str>,
    socket: Option<PathBuf>,
    ssh_sock: Option<PathBuf>,
    no_ssh: bool,
) -> Result<AgentConfig> {
    let mut config = AgentConfig::for_home(ctx.home());
    if let Some(raw) = idle_ttl {
        let secs = parse_duration(raw)?;
        config.idle_ttl = Duration::from_secs(secs);
    }
    if let Some(sock) = socket {
        config.socket_path = sock;
    }
    if no_ssh {
        config.ssh_socket_path = None;
    } else if let Some(s) = ssh_sock {
        config.ssh_socket_path = Some(s);
    }
    Ok(config)
}

pub(crate) fn build_web_bridge_config(
    web_bridge: Option<u16>,
    web_bridge_port: Option<u16>,
    web_origins: &[String],
) -> Result<Option<CompanionBridgeConfig>> {
    if web_bridge.is_none() && web_bridge_port.is_none() {
        if !web_origins.is_empty() {
            bail!("`--web-origin` requires `--web-bridge`");
        }
        return Ok(None);
    }
    let port = match (web_bridge, web_bridge_port) {
        (Some(0) | None, Some(p)) | (Some(p), None) => p,
        (Some(a), Some(b)) if a == b => a,
        (Some(a), Some(b)) => {
            bail!("conflicting ports passed to `--web-bridge` ({a}) and `--web-bridge-port` ({b})")
        }
        (None, None) => unreachable!("checked above"),
    };
    let cfg = CompanionBridgeConfig::new()
        .with_bind_addr(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port))
        .with_allowed_origins(web_origins.iter().cloned());
    cfg.validate().map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(Some(cfg))
}

async fn wait_for_shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut sigterm) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = sigterm.recv() => {}
            }
        } else {
            let _ = tokio::signal::ctrl_c().await;
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

fn print_web_bridge_ready(
    sock: &Path,
    url: &str,
    token: &str,
    json: bool,
    attached: bool,
) -> Result<()> {
    if json {
        let payload = serde_json::json!({
            "running": true,
            "attached": attached,
            "socketPath": sock.display().to_string(),
            "webBridgeUrl": url,
            "webBridgeToken": token,
        });
        println!("{}", serde_json::to_string(&payload)?);
    } else {
        println!("Web bridge: {}", sanitize_terminal(url));
        println!("Web token:  {token}");
    }
    std::io::stdout().flush()?;
    Ok(())
}

pub(crate) async fn run_foreground(config: AgentConfig) -> Result<i32> {
    run_foreground_with_bridge(config, None, false).await
}

pub(crate) async fn run_foreground_with_bridge(
    config: AgentConfig,
    web_bridge: Option<CompanionBridgeConfig>,
    json: bool,
) -> Result<i32> {
    if let Some(ref cfg) = web_bridge {
        cfg.validate().map_err(|e| anyhow::anyhow!("{e}"))?;
        if let Ok(mut client) = AgentClient::connect(&config.socket_path).await
            && client.status().await.is_ok()
        {
            let bridge = CompanionBridgeServer::connect_to_agent(cfg.clone(), &config.socket_path)
                .await
                .map_err(|e| anyhow::anyhow!("{e}"))?;
            let url = bridge.base_url();
            let token = Zeroizing::new(bridge.bearer_token().to_owned());
            let handle = bridge.spawn();
            print_web_bridge_ready(&config.socket_path, &url, &token, json, true)?;
            drop(token);
            eprintln!(
                "dern-agent web bridge attached to {} on {}",
                sanitize_terminal(&config.socket_path.display().to_string()),
                sanitize_terminal(&url),
            );
            wait_for_shutdown_signal().await;
            handle.wait().await.map_err(|e| anyhow::anyhow!("{e}"))?;
            return Ok(0);
        }
    }

    let server = Arc::new(AgentServer::new(config, None));
    let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();

    let sig_server = Arc::clone(&server);
    let sig_task = tokio::spawn(async move {
        wait_for_shutdown_signal().await;
        sig_server.shutdown();
    });

    let serve_server = Arc::clone(&server);
    let mut serve_handle =
        tokio::spawn(async move { serve_server.serve_with_ready(Some(ready_tx)).await });

    let Ok(bound_path) = ready_rx.await else {
        sig_task.abort();
        let res = serve_handle.await.context("dern-agent task panicked")?;
        res.map_err(|e| anyhow::anyhow!("{e}"))?;
        return Ok(0);
    };

    let bridge_handle = if let Some(bridge_cfg) = web_bridge {
        match CompanionBridgeServer::bind(bridge_cfg, Arc::clone(&server)).await {
            Ok(bridge) => {
                let url = bridge.base_url();
                let token = Zeroizing::new(bridge.bearer_token().to_owned());
                let handle = bridge.spawn();
                print_web_bridge_ready(&bound_path, &url, &token, json, false)?;
                drop(token);
                Some(handle)
            }
            Err(err) => {
                server.shutdown();
                sig_task.abort();
                let _ = (&mut serve_handle).await;
                return Err(anyhow::anyhow!("{err}"));
            }
        }
    } else {
        None
    };

    eprintln!(
        "dern-agent listening on {}",
        sanitize_terminal(&bound_path.display().to_string())
    );

    let res = serve_handle.await.context("dern-agent task panicked")?;
    sig_task.abort();
    if let Some(handle) = bridge_handle {
        let _ = handle.wait().await;
    }
    res.map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(0)
}

fn scrubbed_child_command(ctx: &Ctx) -> Result<std::process::Command> {
    let exe = std::env::current_exe().context("locating dern binary")?;
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--home").arg(ctx.home());
    for (k, _) in std::env::vars_os() {
        if is_dern_var(&k.to_string_lossy()) {
            cmd.env_remove(&k);
        }
    }
    Ok(cmd)
}

fn append_agent_start_args(
    cmd: &mut std::process::Command,
    idle_ttl: Option<&str>,
    socket: Option<&PathBuf>,
    ssh_sock: Option<&PathBuf>,
    no_ssh: bool,
    web_bridge: Option<&CompanionBridgeConfig>,
) {
    cmd.arg("agent").arg("start").arg("--foreground");
    if let Some(ttl) = idle_ttl {
        cmd.arg("--idle-ttl").arg(ttl);
    }
    if let Some(s) = socket {
        cmd.arg("--socket").arg(s);
    }
    if no_ssh {
        cmd.arg("--no-ssh");
    } else if let Some(s) = ssh_sock {
        cmd.arg("--ssh-sock").arg(s);
    }
    if let Some(bridge) = web_bridge {
        cmd.arg("--web-bridge")
            .arg(bridge.bind_addr.port().to_string());
        for origin in &bridge.allowed_origins {
            cmd.arg("--web-origin").arg(origin);
        }
    }
}

pub(crate) async fn start_background(
    ctx: &Ctx,
    idle_ttl: Option<&str>,
    socket: Option<&PathBuf>,
    ssh_sock: Option<&PathBuf>,
    no_ssh: bool,
) -> Result<PathBuf> {
    let config = build_config_with_ssh(ctx, idle_ttl, socket.cloned(), ssh_sock.cloned(), no_ssh)?;
    let sock = config.socket_path.clone();
    if let Ok(mut client) = AgentClient::connect(&sock).await
        && client.status().await.is_ok()
    {
        return Ok(sock);
    }

    let mut cmd = scrubbed_child_command(ctx)?;
    append_agent_start_args(&mut cmd, idle_ttl, socket, ssh_sock, no_ssh, None);
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        cmd.process_group(0);
    }

    let mut child = cmd.spawn().context("spawning background dern-agent")?;
    let deadline = tokio::time::Instant::now() + DAEMON_START_TIMEOUT;
    loop {
        if let Ok(mut client) = AgentClient::connect(&sock).await
            && client.status().await.is_ok()
        {
            return Ok(sock);
        }
        if let Some(status) = child.try_wait().context("checking spawned dern-agent")? {
            bail!("dern-agent exited early with status {status}");
        }
        if tokio::time::Instant::now() >= deadline {
            let _ = child.kill();
            bail!(
                "timed out waiting for dern-agent socket at {}",
                sock.display()
            );
        }
        tokio::time::sleep(DAEMON_POLL_INTERVAL).await;
    }
}

struct BackgroundWebBridgeInfo {
    attached: bool,
    socket_path: String,
    web_bridge_url: String,
    web_bridge_token: Zeroizing<String>,
}

async fn start_background_with_web_bridge(
    ctx: &Ctx,
    idle_ttl: Option<&str>,
    socket: Option<&PathBuf>,
    ssh_sock: Option<&PathBuf>,
    no_ssh: bool,
    bridge_cfg: &CompanionBridgeConfig,
) -> Result<BackgroundWebBridgeInfo> {
    let mut cmd = scrubbed_child_command(ctx)?;
    cmd.arg("--json");
    append_agent_start_args(
        &mut cmd,
        idle_ttl,
        socket,
        ssh_sock,
        no_ssh,
        Some(bridge_cfg),
    );
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        cmd.process_group(0);
    }

    let mut tcmd = tokio::process::Command::from(cmd);
    let mut child = tcmd
        .spawn()
        .context("spawning background dern-agent with web bridge")?;
    let stdout = child
        .stdout
        .take()
        .context("capturing background web bridge startup pipe")?;
    let mut reader = tokio::io::BufReader::new(stdout);
    let mut line = Zeroizing::new(String::new());
    let read_res = tokio::time::timeout(DAEMON_START_TIMEOUT, reader.read_line(&mut line)).await;
    match read_res {
        Ok(Ok(0)) => {
            let status = child
                .try_wait()
                .ok()
                .flatten()
                .map_or_else(|| "unknown status".to_owned(), |s| s.to_string());
            bail!("dern-agent with web bridge exited early ({status})");
        }
        Ok(Ok(_)) => {}
        Ok(Err(e)) => {
            let _ = child.start_kill();
            return Err(anyhow::Error::new(e).context("reading web bridge startup handshake"));
        }
        Err(_) => {
            let _ = child.start_kill();
            bail!("timed out waiting for dern-agent web bridge startup");
        }
    }
    drop(reader);

    let parsed: serde_json::Value =
        serde_json::from_str(line.trim()).context("parsing web bridge startup handshake")?;
    let socket_path = parsed["socketPath"]
        .as_str()
        .context("missing socketPath in web bridge startup output")?
        .to_owned();
    let web_bridge_url = parsed["webBridgeUrl"]
        .as_str()
        .context("missing webBridgeUrl in web bridge startup output")?
        .to_owned();
    let web_bridge_token = Zeroizing::new(
        parsed["webBridgeToken"]
            .as_str()
            .context("missing webBridgeToken in web bridge startup output")?
            .to_owned(),
    );
    let attached = parsed["attached"].as_bool().unwrap_or(false);
    Ok(BackgroundWebBridgeInfo {
        attached,
        socket_path,
        web_bridge_url,
        web_bridge_token,
    })
}

/// Runs `dern agent ...`.
pub async fn run(ctx: &Ctx, cmd: AgentCommand) -> Result<i32> {
    match cmd {
        AgentCommand::Start {
            foreground,
            idle_ttl,
            socket,
            ssh_sock,
            no_ssh,
            web_bridge,
            web_bridge_port,
            web_origin,
        } => {
            let bridge_cfg = build_web_bridge_config(web_bridge, web_bridge_port, &web_origin)?;
            if foreground {
                let config =
                    build_config_with_ssh(ctx, idle_ttl.as_deref(), socket, ssh_sock, no_ssh)?;
                run_foreground_with_bridge(config, bridge_cfg, ctx.is_json()).await
            } else if let Some(ref cfg) = bridge_cfg {
                let info = start_background_with_web_bridge(
                    ctx,
                    idle_ttl.as_deref(),
                    socket.as_ref(),
                    ssh_sock.as_ref(),
                    no_ssh,
                    cfg,
                )
                .await?;
                if ctx.is_json() {
                    print_json(&serde_json::json!({
                        "running": true,
                        "attached": info.attached,
                        "socketPath": info.socket_path,
                        "webBridgeUrl": info.web_bridge_url,
                        "webBridgeToken": info.web_bridge_token.as_str(),
                    }))?;
                } else {
                    if info.attached {
                        println!(
                            "dern-agent web bridge started (attached to {}).",
                            sanitize_terminal(&info.socket_path)
                        );
                    } else {
                        println!(
                            "dern-agent started ({}).",
                            sanitize_terminal(&info.socket_path)
                        );
                    }
                    println!("Web bridge: {}", sanitize_terminal(&info.web_bridge_url));
                    println!("Web token:  {}", info.web_bridge_token.as_str());
                }
                Ok(0)
            } else {
                let sock = socket_path_for_home(ctx.home());
                let target_sock = socket.as_ref().unwrap_or(&sock).clone();
                if let Ok(mut client) = AgentClient::connect(&target_sock).await
                    && client.status().await.is_ok()
                {
                    if ctx.is_json() {
                        print_json(&serde_json::json!({
                            "running": true,
                            "alreadyRunning": true,
                            "socketPath": target_sock.display().to_string(),
                        }))?;
                    } else {
                        println!(
                            "dern-agent is already running ({}).",
                            sanitize_terminal(&target_sock.display().to_string())
                        );
                    }
                    return Ok(0);
                }
                let bound = start_background(
                    ctx,
                    idle_ttl.as_deref(),
                    socket.as_ref(),
                    ssh_sock.as_ref(),
                    no_ssh,
                )
                .await?;
                if ctx.is_json() {
                    print_json(&serde_json::json!({
                        "running": true,
                        "alreadyRunning": false,
                        "socketPath": bound.display().to_string(),
                    }))?;
                } else {
                    println!(
                        "dern-agent started ({}).",
                        sanitize_terminal(&bound.display().to_string())
                    );
                }
                Ok(0)
            }
        }
        AgentCommand::Status => status(ctx).await,
        AgentCommand::Lock => lock(ctx, true).await,
    }
}

/// Prints the running daemon's status via IPC.
pub async fn status(ctx: &Ctx) -> Result<i32> {
    let sock = socket_path_for_home(ctx.home());
    let mut client = AgentClient::connect(&sock)
        .await
        .with_context(|| format!("connecting to dern-agent at {}", sock.display()))?;
    print_status(&mut client, ctx.is_json()).await?;
    Ok(0)
}

async fn print_status(client: &mut AgentClient, json: bool) -> Result<()> {
    let status = client.status().await?;
    if json {
        print_json(&serde_json::to_value(&status)?)?;
        return Ok(());
    }
    println!(
        "State:   {}",
        if status.unlocked {
            "unlocked"
        } else {
            "locked"
        }
    );
    if let Some(did) = &status.active_did {
        let label = status.active_label.as_deref().unwrap_or("-");
        println!(
            "Account: {} ({})",
            sanitize_terminal(did),
            sanitize_terminal(label)
        );
    }
    println!("Profiles: {}", status.profile_count);
    println!("Idle TTL: {}s", status.idle_ttl_secs);
    if let Some(rem) = status.idle_remaining_secs {
        println!("Remaining: {rem}s");
    }
    if let Some(reason) = status.last_lock_reason {
        println!("Last lock: {reason:?}");
    }
    println!("NMH sessions: {}", status.paired_nmh_sessions);
    println!("Socket:  {}", sanitize_terminal(&status.socket_path));
    if let Some(ssh_sock) = &status.ssh_socket_path {
        println!("SSH sock: {}", sanitize_terminal(ssh_sock));
    }
    Ok(())
}

/// Unlocks the keyring in `dern-agent` (starting the daemon in the background
/// if it is not yet running unless `--no-start` is passed).
pub async fn unlock(
    ctx: &Ctx,
    ttl: Option<&str>,
    did: Option<&str>,
    no_start: bool,
) -> Result<i32> {
    if sealed_scheme(&ctx.keyring_path())?.is_none() {
        bail!("this device is not set up; run `dern init`, `dern recover` or `dern device join`");
    }
    let idle_ttl_secs = ttl.map(parse_duration).transpose()?;
    let sock = socket_path_for_home(ctx.home());
    let mut client = match AgentClient::connect(&sock).await {
        Ok(c) => c,
        Err(err) => {
            if no_start {
                return Err(anyhow::Error::new(err).context(format!(
                    "connecting to dern-agent at {} (run `dern agent start` first)",
                    sock.display()
                )));
            }
            let started = start_background(ctx, ttl, None, None, false).await?;
            AgentClient::connect(&started).await?
        }
    };
    unlock_with_client(ctx, &mut client, idle_ttl_secs, did).await
}

async fn unlock_with_client(
    ctx: &Ctx,
    client: &mut AgentClient,
    idle_ttl_secs: Option<u64>,
    did: Option<&str>,
) -> Result<i32> {
    let status = client.status().await?;
    if status.unlocked
        && idle_ttl_secs.is_none()
        && did.is_none_or(|d| status.active_did.as_deref() == Some(d))
    {
        println!(
            "Already unlocked as {}.",
            sanitize_terminal(status.active_did.as_deref().unwrap_or("-"))
        );
        return Ok(0);
    }

    let scheme = sealed_scheme(&ctx.keyring_path())?.ok_or_else(|| {
        anyhow::anyhow!(
            "this device is not set up; run `dern init`, `dern recover` or `dern device join`"
        )
    })?;
    let next_status = if crate::context::is_passphrase_scheme(&scheme) {
        let pass = ctx.passphrase()?;
        client
            .unlock_passphrase(&*pass, did.map(str::to_owned), idle_ttl_secs)
            .await?
    } else {
        match client
            .unlock_with_protector(did.map(str::to_owned), idle_ttl_secs)
            .await
        {
            Ok(s) => s,
            Err(e) if matches!(e.code(), AgentErrorCode::Unsupported) => {
                let pass = ctx.passphrase()?;
                client
                    .unlock_passphrase(&*pass, did.map(str::to_owned), idle_ttl_secs)
                    .await?
            }
            Err(e) => return Err(e.into()),
        }
    };
    println!(
        "Unlocked {} (idle TTL: {}s).",
        sanitize_terminal(next_status.active_did.as_deref().unwrap_or("-")),
        next_status.idle_ttl_secs,
    );
    Ok(0)
}

/// Immediately locks `dern-agent` and zeroizes unlocked secrets.
pub async fn lock(ctx: &Ctx, require_running: bool) -> Result<i32> {
    let sock = socket_path_for_home(ctx.home());
    match AgentClient::connect(&sock).await {
        Ok(mut client) => {
            client.lock().await?;
            println!("Locked dern-agent.");
            Ok(0)
        }
        Err(err) if !require_running => {
            let _ = err;
            println!("dern-agent is not running (already locked).");
            Ok(0)
        }
        Err(err) => Err(anyhow::Error::new(err)
            .context(format!("connecting to dern-agent at {}", sock.display()))),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use dern_agent::{
        AgentBackend, AgentBackendFactory, AgentClient, AgentServer, ConcealedClipboard,
        DefaultApprovalHandler, LockTrigger, ManualClockSource, MockClipboardBackend,
        NoopLockWatcher, UnlockMethod,
    };
    use dern_core::device::{DeviceEvent, DeviceState};
    use dern_core::fsm::StateMachine as _;
    use dern_core::keys::{DeviceKeys, DeviceKind, LocalIdentity};
    use dern_store::{AccountProfile, Keyring, OAuthSession, PassphraseProtector, SessionConfig};

    use super::{build_config_with_ssh, lock, unlock_with_client};
    use crate::context::Ctx;

    struct DummyFactory {
        did: String,
    }

    #[async_trait::async_trait]
    impl AgentBackendFactory for DummyFactory {
        async fn unlock(
            &self,
            method: &UnlockMethod,
            _profile_did: Option<&str>,
        ) -> dern_agent::Result<Box<dyn AgentBackend>> {
            match method {
                UnlockMethod::Passphrase { passphrase } if passphrase == "test-agent-pw" => {
                    Ok(Box::new(DummyBackend {
                        did: self.did.clone(),
                    }))
                }
                UnlockMethod::SystemProtector => Err(dern_agent::AgentError::Protector(
                    "system protector should not be attempted for passphrase keyring".into(),
                )),
                _ => Err(dern_agent::AgentError::Unauthorized(
                    "wrong passphrase".into(),
                )),
            }
        }
    }

    struct DummyBackend {
        did: String,
    }

    #[async_trait::async_trait]
    impl AgentBackend for DummyBackend {
        fn active_did(&self) -> Option<String> {
            Some(self.did.clone())
        }

        fn active_label(&self) -> Option<String> {
            Some("Personal".into())
        }

        fn profile_count(&self) -> usize {
            1
        }

        async fn list_profiles(
            &self,
        ) -> dern_agent::Result<(Vec<dern_agent::ProfileInfo>, Option<String>)> {
            Ok((Vec::new(), Some(self.did.clone())))
        }

        async fn switch_profile(&mut self, _did: &str) -> dern_agent::Result<()> {
            Ok(())
        }

        async fn list_vaults(&self) -> dern_agent::Result<Vec<dern_agent::VaultSummary>> {
            Ok(Vec::new())
        }

        async fn search_items(
            &self,
            _vault: Option<&str>,
            _query: &str,
            _include_archived: bool,
            _include_trashed: bool,
        ) -> dern_agent::Result<Vec<dern_agent::ItemSearchResult>> {
            Ok(Vec::new())
        }

        async fn get_item(
            &self,
            _vault: &str,
            _name_or_id: &str,
        ) -> dern_agent::Result<dern_agent::ItemDetail> {
            Err(dern_agent::AgentError::NotFound("none".into()))
        }

        async fn put_item(
            &self,
            _vault: &str,
            _item: dern_agent::PutItemPayload,
        ) -> dern_agent::Result<(String, String, u64)> {
            Err(dern_agent::AgentError::NotFound("none".into()))
        }

        async fn get_totp(
            &self,
            _vault: &str,
            _name_or_id: &str,
        ) -> dern_agent::Result<dern_agent::TotpResult> {
            Err(dern_agent::AgentError::NotFound("none".into()))
        }

        async fn env_for_vault(&self, _vault: &str) -> dern_agent::Result<dern_agent::EnvResult> {
            Err(dern_agent::AgentError::NotFound("none".into()))
        }

        async fn create_passkey(
            &self,
            _vault: &str,
            _req: dern_agent::PasskeyCreatePayload,
        ) -> dern_agent::Result<dern_agent::PasskeyCreatedResult> {
            Err(dern_agent::AgentError::Unsupported("none".into()))
        }

        async fn get_passkey_assertion(
            &self,
            _vault: Option<&str>,
            _req: dern_agent::PasskeyAssertionPayload,
        ) -> dern_agent::Result<dern_agent::PasskeyAssertionResult> {
            Err(dern_agent::AgentError::NotFound("none".into()))
        }

        fn zeroize_and_clear(&mut self) {
            self.did.clear();
        }
    }

    #[tokio::test]
    async fn agent_unlock_status_reuse_and_lock_work_over_ipc() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().to_path_buf();
        let ctx = Ctx::with_test_passphrase(home.clone(), "test-agent-pw");

        // Write a minimal keyring so `unlock` sees the device is set up.
        let did = "did:plc:aliceagentaaaaaaaaaaaaaa";
        let dev = DeviceKeys::generate();
        let state = DeviceState::Fresh
            .handle(DeviceEvent::InitAccount {
                did: did.into(),
                device: dev.id(),
            })
            .unwrap()
            .0;
        let ring = Keyring::new(
            ctx.keyring_path(),
            PassphraseProtector::new("test-agent-pw".to_owned()).unwrap(),
        );
        let mut contents = ring.load().unwrap();
        contents
            .add_profile(AccountProfile::new(
                "Personal",
                did,
                Some(LocalIdentity {
                    did: did.into(),
                    device: dev,
                    kind: DeviceKind::Full,
                    name: "cli".into(),
                    account: None,
                }),
                state,
                Some(SessionConfig {
                    pds: "https://pds.example".into(),
                    identifier: "alice.test".into(),
                    password: String::new(),
                    plc: "https://plc.directory".into(),
                    oauth: Some(OAuthSession {
                        did: did.into(),
                        pds: "https://pds.example".into(),
                        issuer: "https://pds.example".into(),
                        token_endpoint: "https://pds.example/oauth/token".into(),
                        revocation_endpoint: None,
                        client_id: "http://localhost".into(),
                        dpop_key: "dpop".into(),
                        refresh_token: "rt".into(),
                        access_token: None,
                        expires_at: None,
                    }),
                }),
            ))
            .unwrap();
        ring.save(&contents).unwrap();

        let cfg = build_config_with_ssh(&ctx, Some("10m"), None, None, false).unwrap();
        assert_eq!(cfg.idle_ttl, Duration::from_secs(600));
        let sock = cfg.socket_path.clone();

        let server = Arc::new(AgentServer::with_components(
            cfg,
            Arc::new(ManualClockSource::new(100)),
            ConcealedClipboard::new(
                Arc::new(MockClipboardBackend::default()),
                Duration::from_secs(30),
            ),
            Arc::new(DummyFactory {
                did: did.to_owned(),
            }),
            Arc::new(DefaultApprovalHandler::default()),
            Arc::new(NoopLockWatcher),
            LockTrigger::new(),
        ));
        let (tx, rx) = tokio::sync::oneshot::channel();
        let srv_clone = Arc::clone(&server);
        let handle = tokio::spawn(async move { srv_clone.serve_with_ready(Some(tx)).await });
        rx.await.unwrap();

        let mut client = AgentClient::connect(&sock).await.unwrap();
        assert!(!client.status().await.unwrap().unlocked);

        assert_eq!(
            unlock_with_client(&ctx, &mut client, Some(600), None)
                .await
                .unwrap(),
            0
        );
        let status = client.status().await.unwrap();
        assert!(status.unlocked);
        assert_eq!(status.active_did.as_deref(), Some(did));

        // Second `unlock_with_client` reuses existing unlocked session without re-auth.
        assert_eq!(
            unlock_with_client(&ctx, &mut client, None, None)
                .await
                .unwrap(),
            0
        );

        // `agent_session` reuses unlocked session cleanly via IPC.
        let mut reused = ctx.agent_session().await.unwrap().unwrap();
        assert!(reused.status().await.unwrap().unlocked);
        assert_eq!(super::status(&ctx).await.unwrap(), 0);

        // `lock` locks the agent over IPC.
        assert_eq!(lock(&ctx, true).await.unwrap(), 0);
        assert!(!client.status().await.unwrap().unlocked);

        // When locked, `agent_session` unlocks once via passphrase so subsequent calls skip Argon2id.
        let mut unlocked_again = ctx.agent_session().await.unwrap().unwrap();
        assert!(unlocked_again.status().await.unwrap().unlocked);

        server.shutdown();
        handle.await.unwrap().unwrap();

        // When not running, `lock(require_running=false)` succeeds idempotently.
        assert_eq!(lock(&ctx, false).await.unwrap(), 0);
        assert!(ctx.agent_session().await.unwrap().is_none());
    }

    #[test]
    fn web_bridge_config_validates_ports_and_origins() {
        assert!(
            super::build_web_bridge_config(None, None, &[])
                .unwrap()
                .is_none()
        );
        assert!(
            super::build_web_bridge_config(None, None, &["http://localhost:8080".into()]).is_err()
        );
        assert!(super::build_web_bridge_config(Some(8787), Some(8788), &[]).is_err());
        assert!(super::build_web_bridge_config(Some(0), None, &["*".into()]).is_err());

        let eph = super::build_web_bridge_config(Some(0), None, &[])
            .unwrap()
            .unwrap();
        assert_eq!(eph.bind_addr.port(), 0);
        assert!(eph.bind_addr.ip().is_loopback());

        let explicit =
            super::build_web_bridge_config(Some(0), Some(9444), &["http://localhost:8080".into()])
                .unwrap()
                .unwrap();
        assert_eq!(explicit.bind_addr.port(), 9444);
        assert_eq!(explicit.allowed_origins, vec!["http://localhost:8080"]);
    }

    #[tokio::test]
    async fn web_bridge_binds_loopback_enforces_bearer_and_never_writes_token_to_disk() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        let dir = tempfile::tempdir().unwrap();
        let ctx = Ctx::new(Some(dir.path().to_path_buf()));
        let mut cfg = build_config_with_ssh(&ctx, None, None, None, true).unwrap();
        cfg.ssh_socket_path = None;
        let sock = cfg.socket_path.clone();

        let server = Arc::new(AgentServer::with_components(
            cfg,
            Arc::new(ManualClockSource::new(100)),
            ConcealedClipboard::new(
                Arc::new(MockClipboardBackend::default()),
                Duration::from_secs(30),
            ),
            Arc::new(DummyFactory {
                did: "did:plc:aliceagentaaaaaaaaaaaaaa".into(),
            }),
            Arc::new(DefaultApprovalHandler::default()),
            Arc::new(NoopLockWatcher),
            LockTrigger::new(),
        ));
        let (tx, rx) = tokio::sync::oneshot::channel();
        let srv_clone = Arc::clone(&server);
        let srv_handle = tokio::spawn(async move { srv_clone.serve_with_ready(Some(tx)).await });
        rx.await.unwrap();

        let bridge_cfg =
            super::build_web_bridge_config(Some(0), None, &["http://localhost:8080".to_owned()])
                .unwrap()
                .unwrap();
        let bridge = dern_agent::CompanionBridgeServer::bind(bridge_cfg, Arc::clone(&server))
            .await
            .unwrap()
            .spawn();

        let url = bridge.base_url();
        let addr = bridge.addr();
        let token = bridge.bearer_token().to_owned();
        assert!(url.starts_with("http://127.0.0.1:"));
        assert_eq!(token.len(), 43);

        // Authorized, sealed RPC succeeds and its sealed reply opens.
        let body = serde_json::to_vec(&dern_agent::AgentRequest::Status).unwrap();
        let (request_nonce, sealed_body) = dern_agent::companion_seal_request(&token, addr, &body);
        let rpc_req = format!(
            "POST /v1/rpc HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nOrigin: http://localhost:8080\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{sealed_body}",
            addr.port(),
            sealed_body.len(),
        );
        let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        stream.write_all(rpc_req.as_bytes()).await.unwrap();
        let mut raw_resp = Vec::new();
        stream.read_to_end(&mut raw_resp).await.unwrap();
        let resp_str = String::from_utf8(raw_resp).unwrap();
        assert!(resp_str.starts_with("HTTP/1.1 200 OK"));
        let (_, resp_body) = resp_str.split_once("\r\n\r\n").unwrap();
        let reply =
            dern_agent::companion_open_response(&token, addr, &request_nonce, resp_body.as_bytes())
                .unwrap();
        assert!(String::from_utf8_lossy(&reply).contains(&sock.display().to_string()));

        // Wrong bearer token is rejected (401).
        let bad_req = format!(
            "POST /v1/rpc HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nOrigin: http://localhost:8080\r\nAuthorization: Bearer wrong\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
            addr.port(),
            body.len(),
            std::str::from_utf8(&body).unwrap()
        );
        let mut s2 = tokio::net::TcpStream::connect(addr).await.unwrap();
        s2.write_all(bad_req.as_bytes()).await.unwrap();
        let mut bad_resp = Vec::new();
        s2.read_to_end(&mut bad_resp).await.unwrap();
        assert!(
            String::from_utf8(bad_resp)
                .unwrap()
                .starts_with("HTTP/1.1 401")
        );

        // Verify the bearer token was never persisted anywhere under Dern home.
        for entry in std::fs::read_dir(dir.path()).unwrap() {
            let path = entry.unwrap().path();
            if path.is_file()
                && let Ok(bytes) = std::fs::read(&path)
            {
                assert!(
                    !String::from_utf8_lossy(&bytes).contains(&token),
                    "bearer token must never be written to disk ({})",
                    path.display()
                );
            }
        }

        bridge.wait().await.unwrap();
        server.shutdown();
        srv_handle.await.unwrap().unwrap();
    }
}
