//! `dern ssh-agent ...`: `OpenSSH` `SSH_AUTH_SOCK` status, `#SshKey` listing,
//! Git commit signing setup (`gpg.format = ssh`), and `SSHSIG` signing.
//!
//! Supports `ssh-mldsa44-ed25519` (post-quantum hybrid), `ssh-ed25519`, and
//! `ecdsa-sha2-nistp256`. RSA SSH keys (`ssh-rsa`) are explicitly deferred
//! under Dern's `no-rsa` policy.

use std::io::{IsTerminal as _, Read as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use clap::{Subcommand, ValueEnum};
use dern_agent::{
    AgentClient, AgentErrorCode, SSH_AGENT_ENV, SshAgentServer, SshIdentity, SshPrivateKey,
    SshSigHashAlgorithm, SshSignPayload, git_ssh_sign_config, git_ssh_sign_config_snippet,
    resolve_unique_identity, sign_sshsig_with_key, socket_path_for_home,
    ssh_agent_request_identities, ssh_socket_path_for_home,
};
use dern_core::env_policy::is_dern_var;
use zeroize::Zeroizing;

use crate::commands::agent::{build_config_with_ssh, run_foreground, start_background};
use crate::context::{Ctx, print_json, sanitize_terminal, sanitize_terminal_keep_newlines};

const MAX_SIGN_PAYLOAD_BYTES: usize = 16 * 1024 * 1024;
const SSH_START_TIMEOUT: Duration = Duration::from_secs(5);
const SSH_POLL_INTERVAL: Duration = Duration::from_millis(50);

/// Hash algorithm for `dern ssh-agent sign-commit`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub enum SshHashArg {
    /// `SHA-256`.
    Sha256,
    /// `SHA-512` (`OpenSSH` default).
    #[default]
    Sha512,
}

impl SshHashArg {
    const fn to_agent(self) -> SshSigHashAlgorithm {
        match self {
            Self::Sha256 => SshSigHashAlgorithm::Sha256,
            Self::Sha512 => SshSigHashAlgorithm::Sha512,
        }
    }
}

/// SSH agent subcommands (`dern ssh-agent ...`).
///
/// Supports `ssh-mldsa44-ed25519` (post-quantum hybrid), `ssh-ed25519`, and
/// `ecdsa-sha2-nistp256`; RSA keys (`ssh-rsa`) are deferred under `no-rsa`.
#[derive(Subcommand)]
pub enum SshAgentCommand {
    /// Start Dern's `OpenSSH` `SSH_AUTH_SOCK` agent (starting `dern-agent` if needed).
    Start {
        /// Run in the foreground instead of spawning a background daemon.
        #[arg(long)]
        foreground: bool,
        /// Idle auto-lock timeout (for example `15m` or `300s`).
        #[arg(long)]
        idle_ttl: Option<String>,
        /// Override the `OpenSSH` `SSH_AUTH_SOCK` socket path.
        #[arg(long = "ssh-sock")]
        ssh_sock: Option<PathBuf>,
    },
    /// Show `dern-agent` SSH agent socket (`SSH_AUTH_SOCK`) status and loaded key count.
    Status,
    /// List active `#SshKey` identities (`ssh-mldsa44-ed25519`, `ssh-ed25519`,
    /// `ecdsa-sha2-nistp256`) available to OpenSSH / Git.
    List {
        /// Print OpenSSH `ssh-add -L` public key lines only.
        #[arg(long, short = 'L')]
        public: bool,
    },
    /// Generate Git `gpg.format = ssh` signing config (`~/.gitconfig`, shell commands,
    /// `allowed_signers`) for `ssh-mldsa44-ed25519`, `ssh-ed25519`, or `ecdsa-sha2-nistp256`.
    #[command(name = "git-config")]
    GitConfig {
        /// Key selector (item name, item ID, `SHA256:...` fingerprint, or public key line).
        key: String,
        /// Optional `allowed_signers` principal (for example `alice@example.com`).
        #[arg(long)]
        principal: Option<String>,
        /// Optional path to `allowed_signers` file (`gpg.ssh.allowedSignersFile`).
        #[arg(long = "allowed-signers")]
        allowed_signers: Option<PathBuf>,
        /// Apply the generated `git config --global` settings immediately.
        #[arg(long)]
        apply: bool,
    },
    /// Sign a commit or arbitrary payload into an `OpenSSH` `SSHSIG` armor block
    /// (`ssh-mldsa44-ed25519`, `ssh-ed25519`, `ecdsa-sha2-nistp256`).
    #[command(name = "sign-commit")]
    SignCommit {
        /// Key selector (item name, item ID, or `SHA256:...` fingerprint). Optional if only one `#SshKey` exists.
        #[arg(long)]
        key: Option<String>,
        /// Payload file to sign (reads stdin if omitted or `-`).
        #[arg(long = "in-file", short = 'i')]
        in_file: Option<PathBuf>,
        /// `SSHSIG` namespace (defaults to `"git"`).
        #[arg(long, default_value = "git")]
        namespace: String,
        /// Signature hash algorithm (`sha256` or `sha512`).
        #[arg(long, value_enum, default_value = "sha512")]
        hash: SshHashArg,
    },
}

/// Runs `dern ssh-agent ...`.
pub async fn run(ctx: &Ctx, cmd: SshAgentCommand) -> Result<i32> {
    match cmd {
        SshAgentCommand::Start {
            foreground,
            idle_ttl,
            ssh_sock,
        } => start(ctx, foreground, idle_ttl.as_deref(), ssh_sock).await,
        SshAgentCommand::Status => status(ctx).await,
        SshAgentCommand::List { public } => list(ctx, public).await,
        SshAgentCommand::GitConfig {
            key,
            principal,
            allowed_signers,
            apply,
        } => {
            git_config(
                ctx,
                &key,
                principal.as_deref(),
                allowed_signers.as_deref(),
                apply,
            )
            .await
        }
        SshAgentCommand::SignCommit {
            key,
            in_file,
            namespace,
            hash,
        } => sign_commit(ctx, key.as_deref(), in_file.as_deref(), &namespace, hash).await,
    }
}

async fn start(
    ctx: &Ctx,
    foreground: bool,
    idle_ttl: Option<&str>,
    ssh_sock: Option<PathBuf>,
) -> Result<i32> {
    let ipc_sock = socket_path_for_home(ctx.home());
    let target_ssh_sock = ssh_sock
        .clone()
        .unwrap_or_else(|| ssh_socket_path_for_home(ctx.home()));

    if let Ok(mut client) = AgentClient::connect(&ipc_sock).await
        && let Ok(st) = client.status().await
    {
        if !foreground
            && let Some(active) = st.ssh_socket_path.as_deref()
            && ssh_sock.as_ref().is_none_or(|req| req == Path::new(active))
        {
            if ctx.is_json() {
                print_json(&serde_json::json!({
                    "running": true,
                    "alreadyRunning": true,
                    "unlocked": st.unlocked,
                    "sshSocketPath": active,
                    "envExport": format!("export {SSH_AGENT_ENV}='{active}'"),
                }))?;
            } else {
                println!("SSH agent already running ({}).", sanitize_terminal(active));
                println!("export {SSH_AGENT_ENV}='{}'", sanitize_terminal(active));
            }
            return Ok(0);
        }

        if foreground {
            return run_ssh_bridge_foreground(&target_ssh_sock, &ipc_sock).await;
        }

        if ssh_agent_request_identities(&target_ssh_sock).await.is_ok() {
            let sock_str = target_ssh_sock.display().to_string();
            if ctx.is_json() {
                print_json(&serde_json::json!({
                    "running": true,
                    "alreadyRunning": true,
                    "unlocked": st.unlocked,
                    "sshSocketPath": sock_str,
                    "envExport": format!("export {SSH_AGENT_ENV}='{sock_str}'"),
                }))?;
            } else {
                println!(
                    "SSH agent already running ({}).",
                    sanitize_terminal(&sock_str)
                );
                println!("export {SSH_AGENT_ENV}='{}'", sanitize_terminal(&sock_str));
            }
            return Ok(0);
        }

        let bound = start_ssh_bridge_background(ctx, &target_ssh_sock).await?;
        let sock_str = bound.display().to_string();
        if ctx.is_json() {
            print_json(&serde_json::json!({
                "running": true,
                "alreadyRunning": false,
                "unlocked": st.unlocked,
                "sshSocketPath": sock_str,
                "envExport": format!("export {SSH_AGENT_ENV}='{sock_str}'"),
            }))?;
        } else {
            println!("SSH agent started ({}).", sanitize_terminal(&sock_str));
            println!("export {SSH_AGENT_ENV}='{}'", sanitize_terminal(&sock_str));
        }
        return Ok(0);
    }

    if foreground {
        let cfg = build_config_with_ssh(ctx, idle_ttl, None, Some(target_ssh_sock), false)?;
        return run_foreground(cfg).await;
    }

    let _ipc_bound = start_background(ctx, idle_ttl, None, ssh_sock.as_ref(), false).await?;
    let sock_str = target_ssh_sock.display().to_string();
    if ctx.is_json() {
        print_json(&serde_json::json!({
            "running": true,
            "alreadyRunning": false,
            "unlocked": false,
            "sshSocketPath": sock_str,
            "envExport": format!("export {SSH_AGENT_ENV}='{sock_str}'"),
        }))?;
    } else {
        println!("SSH agent started ({}).", sanitize_terminal(&sock_str));
        println!("export {SSH_AGENT_ENV}='{}'", sanitize_terminal(&sock_str));
    }
    Ok(0)
}

async fn run_ssh_bridge_foreground(ssh_sock: &Path, ipc_sock: &Path) -> Result<i32> {
    let srv = SshAgentServer::connect_to_agent(ssh_sock, ipc_sock)
        .map_err(|e| anyhow::anyhow!("binding SSH agent socket {}: {e}", ssh_sock.display()))?;
    eprintln!(
        "dern ssh-agent listening on {}",
        sanitize_terminal(&srv.socket_path().display().to_string())
    );
    let handle = srv.spawn();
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
    handle.wait().await.map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(0)
}

async fn start_ssh_bridge_background(ctx: &Ctx, ssh_sock: &Path) -> Result<PathBuf> {
    let exe = std::env::current_exe().context("locating dern binary")?;
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--home")
        .arg(ctx.home())
        .arg("ssh-agent")
        .arg("start")
        .arg("--foreground")
        .arg("--ssh-sock")
        .arg(ssh_sock);
    for (k, _) in std::env::vars_os() {
        if is_dern_var(&k.to_string_lossy()) {
            cmd.env_remove(&k);
        }
    }
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        cmd.process_group(0);
    }
    let mut child = cmd.spawn().context("spawning background dern ssh-agent")?;
    let deadline = tokio::time::Instant::now() + SSH_START_TIMEOUT;
    loop {
        if ssh_agent_request_identities(ssh_sock).await.is_ok() {
            return Ok(ssh_sock.to_path_buf());
        }
        if let Some(status) = child
            .try_wait()
            .context("checking spawned dern ssh-agent")?
        {
            bail!("dern ssh-agent exited early with status {status}");
        }
        if tokio::time::Instant::now() >= deadline {
            let _ = child.kill();
            bail!(
                "timed out waiting for SSH agent socket at {}",
                ssh_sock.display()
            );
        }
        tokio::time::sleep(SSH_POLL_INTERVAL).await;
    }
}

async fn status(ctx: &Ctx) -> Result<i32> {
    let ipc_sock = socket_path_for_home(ctx.home());
    let expected_ssh_sock = ssh_socket_path_for_home(ctx.home());

    let Ok(mut client) = AgentClient::connect(&ipc_sock).await else {
        if ctx.is_json() {
            print_json(&serde_json::json!({
                "running": false,
                "unlocked": false,
                "sshSocketPath": expected_ssh_sock.display().to_string(),
                "loadedIdentities": 0,
                "envExport": format!("export {SSH_AGENT_ENV}='{}'", expected_ssh_sock.display()),
            }))?;
        } else {
            println!("SSH Agent:    not running");
            println!(
                "Default Sock: {}",
                sanitize_terminal(&expected_ssh_sock.display().to_string())
            );
            println!("Start with `dern agent start` then `dern unlock`.");
        }
        return Ok(0);
    };

    let st = client.status().await?;
    let active_sock = st
        .ssh_socket_path
        .clone()
        .unwrap_or_else(|| expected_ssh_sock.display().to_string());
    let identities = if st.unlocked {
        client.list_identities().await.unwrap_or_default()
    } else {
        Vec::new()
    };

    if ctx.is_json() {
        print_json(&serde_json::json!({
            "running": true,
            "unlocked": st.unlocked,
            "activeDid": st.active_did,
            "sshSocketPath": st.ssh_socket_path,
            "loadedIdentities": identities.len(),
            "envExport": st.ssh_socket_path.as_ref().map(|s| format!("export {SSH_AGENT_ENV}='{s}'")),
        }))?;
        return Ok(0);
    }

    println!(
        "SSH Agent:    {}",
        if st.ssh_socket_path.is_some() {
            if st.unlocked {
                "active (unlocked)"
            } else {
                "active (locked — 0 keys exposed)"
            }
        } else {
            "disabled on daemon"
        }
    );
    println!("Socket:       {}", sanitize_terminal(&active_sock));
    println!("Loaded Keys:  {}", identities.len());
    if st.ssh_socket_path.is_some() {
        println!(
            "Shell Env:    export {SSH_AGENT_ENV}='{}'",
            sanitize_terminal(&active_sock)
        );
    }
    Ok(0)
}

#[derive(Debug, Clone)]
struct DeferredSshKey {
    item_id: String,
    item_name: String,
    reason: String,
}

async fn load_identities_with_deferred_from_engine<N, T, C>(
    engine: &dern_core::engine::Engine<N, T, C>,
) -> Result<(Vec<SshIdentity>, Vec<DeferredSshKey>)>
where
    N: dern_core::ports::Network,
    T: dern_core::ports::TrustStore,
    C: dern_core::ports::Clock,
{
    let mut ids = Vec::new();
    let mut deferred = Vec::new();
    for vref in engine.list_vaults().await? {
        let Ok(view) = engine.open_vault(&vref).await else {
            continue;
        };
        for (_, item) in view.items() {
            if item.plaintext.kind.as_str() != "#SshKey" {
                continue;
            }
            let Some(priv_pem) = item.plaintext.fields.get("privateKey") else {
                continue;
            };
            match SshPrivateKey::from_openssh_pem(priv_pem) {
                Ok(parsed) => {
                    if let Ok(public_key) = parsed.public_key_line(None) {
                        let comment = if parsed.comment().is_empty() {
                            item.plaintext.name.clone()
                        } else {
                            parsed.comment().to_owned()
                        };
                        ids.push(SshIdentity {
                            vault: vref.as_str().to_owned(),
                            item_id: item.record.item_id.clone(),
                            item_name: item.plaintext.name.clone(),
                            algorithm: parsed.algorithm(),
                            key_type: parsed.key_type().to_owned(),
                            comment,
                            public_blob: parsed.ssh_public_blob().to_vec(),
                            public_key,
                            fingerprint_sha256: parsed.fingerprint_sha256(),
                        });
                    }
                }
                Err(err) => {
                    deferred.push(DeferredSshKey {
                        item_id: item.record.item_id.clone(),
                        item_name: item.plaintext.name.clone(),
                        reason: err.to_string(),
                    });
                }
            }
        }
    }
    Ok((ids, deferred))
}

async fn resolve_git_config_identity_from_engine<N, T, C>(
    engine: &dern_core::engine::Engine<N, T, C>,
    selector: &str,
) -> Result<SshIdentity>
where
    N: dern_core::ports::Network,
    T: dern_core::ports::TrustStore,
    C: dern_core::ports::Clock,
{
    let (identities, deferred) = load_identities_with_deferred_from_engine(engine).await?;
    match resolve_unique_identity(&identities, selector) {
        Ok(id) => Ok(id.clone()),
        Err(orig_err) => {
            if let Some(reason) =
                find_matching_deferred_reason(&deferred, Some(selector), identities.is_empty())
            {
                bail!("{reason}");
            }
            Err(orig_err.into())
        }
    }
}

async fn find_deferred_ssh_key_via_agent(
    client: &mut AgentClient,
    selector: Option<&str>,
) -> Result<Option<String>> {
    let query = selector.unwrap_or("");
    let hits = client.search_items(None, query, false, false).await?;
    for hit in hits {
        if hit.kind != "#SshKey" {
            continue;
        }
        if let Some(sel) = selector {
            let trimmed = sel.trim();
            if hit.item_id != trimmed && hit.name != trimmed {
                continue;
            }
        }
        if let Ok(detail) = client.get_item(&hit.vault, &hit.item_id).await
            && let Some(priv_pem) = detail.fields.get("privateKey")
            && let Err(err) = SshPrivateKey::from_openssh_pem(priv_pem)
        {
            return Ok(Some(err.to_string()));
        }
    }
    Ok(None)
}

fn find_matching_deferred_reason<'a>(
    deferred: &'a [DeferredSshKey],
    selector: Option<&str>,
    identities_empty: bool,
) -> Option<&'a str> {
    if let Some(sel) = selector {
        let trimmed = sel.trim();
        deferred
            .iter()
            .find(|d| d.item_id == trimmed || d.item_name == trimmed)
            .map(|d| d.reason.as_str())
    } else if identities_empty {
        deferred.first().map(|d| d.reason.as_str())
    } else {
        None
    }
}

async fn list(ctx: &Ctx, public_only: bool) -> Result<i32> {
    let (identities, deferred) = if let Some(mut client) = ctx.agent_session().await? {
        let ids = client.list_identities().await?;
        (ids, Vec::new())
    } else {
        let (engine, _) = ctx.engine().await?;
        load_identities_with_deferred_from_engine(&engine).await?
    };

    if ctx.is_json() {
        let arr: Vec<serde_json::Value> = identities
            .iter()
            .map(serde_json::to_value)
            .collect::<std::result::Result<_, _>>()?;
        print_json(&serde_json::Value::Array(arr))?;
        return Ok(0);
    }
    if identities.is_empty() {
        if !public_only {
            println!("No active #SshKey items found.");
            for d in &deferred {
                eprintln!(
                    "warning: skipped #SshKey {:?} ({}): {}",
                    sanitize_terminal(&d.item_name),
                    sanitize_terminal(&d.item_id),
                    sanitize_terminal(&d.reason),
                );
            }
        }
        return Ok(0);
    }
    for id in identities {
        if public_only {
            println!("{}", sanitize_terminal(&id.public_key));
        } else {
            println!(
                "{:<22} {:<22} {:<48} {}  ({})",
                sanitize_terminal(&id.item_name),
                sanitize_terminal(&id.key_type),
                sanitize_terminal(&id.fingerprint_sha256),
                sanitize_terminal(&id.comment),
                sanitize_terminal(&id.vault),
            );
        }
    }
    if !public_only {
        for d in &deferred {
            eprintln!(
                "warning: skipped #SshKey {:?} ({}): {}",
                sanitize_terminal(&d.item_name),
                sanitize_terminal(&d.item_id),
                sanitize_terminal(&d.reason),
            );
        }
    }
    Ok(0)
}

async fn git_config(
    ctx: &Ctx,
    selector: &str,
    principal: Option<&str>,
    allowed_signers: Option<&Path>,
    apply: bool,
) -> Result<i32> {
    let (identity, ssh_sock) = if let Some(mut client) = ctx.agent_session().await? {
        let st = client.status().await?;
        let sock = st.ssh_socket_path.map(PathBuf::from);
        let identities = client.list_identities().await?;
        match resolve_unique_identity(&identities, selector) {
            Ok(id) => (id.clone(), sock),
            Err(orig_err) => {
                if let Some(reason) =
                    find_deferred_ssh_key_via_agent(&mut client, Some(selector)).await?
                {
                    bail!("{reason}");
                }
                return Err(orig_err.into());
            }
        }
    } else {
        let (engine, _) = ctx.engine().await?;
        let id = resolve_git_config_identity_from_engine(&engine, selector).await?;
        (id, Some(ssh_socket_path_for_home(ctx.home())))
    };

    let cfg = git_ssh_sign_config(
        &identity.public_key,
        principal,
        ssh_sock.as_deref(),
        allowed_signers,
    )?;

    if apply {
        apply_git_config(&identity, allowed_signers)?;
    }

    if ctx.is_json() {
        let mut val = serde_json::to_value(&cfg)?;
        if let Some(obj) = val.as_object_mut() {
            obj.insert("applied".into(), serde_json::Value::Bool(apply));
            obj.insert(
                "fingerprint".into(),
                serde_json::Value::String(identity.fingerprint_sha256.clone()),
            );
        }
        print_json(&val)?;
        return Ok(0);
    }

    let snippet = git_ssh_sign_config_snippet(&identity, ssh_sock.as_deref(), allowed_signers)?;
    if apply {
        eprintln!(
            "Applied Git SSH commit signing configuration for {} ({}).",
            sanitize_terminal(&identity.item_name),
            sanitize_terminal(&identity.fingerprint_sha256),
        );
    }
    print!("{}", sanitize_terminal_keep_newlines(&snippet));
    if let Some(entry) = &cfg.allowed_signers_entry {
        println!("\n# allowed_signers entry:\n{}", sanitize_terminal(entry));
    }
    Ok(0)
}

fn git_config_command(key: &str, value: &str) -> std::process::Command {
    let mut cmd = std::process::Command::new("git");
    cmd.args(["config", "--global", key, value]);
    for (env_k, _) in std::env::vars_os() {
        if is_dern_var(&env_k.to_string_lossy()) {
            cmd.env_remove(&env_k);
        }
    }
    cmd
}

fn apply_git_config(identity: &SshIdentity, allowed_signers: Option<&Path>) -> Result<()> {
    let mut pairs = vec![
        ("gpg.format", "ssh".to_owned()),
        ("user.signingkey", identity.public_key.clone()),
        ("commit.gpgsign", "true".to_owned()),
        ("tag.gpgsign", "true".to_owned()),
    ];
    if let Some(path) = allowed_signers {
        pairs.push(("gpg.ssh.allowedSignersFile", path.display().to_string()));
    }
    for (k, v) in pairs {
        let status = git_config_command(k, &v)
            .status()
            .with_context(|| format!("running `git config --global {k}`"))?;
        if !status.success() {
            bail!("`git config --global {k}` exited with status {status}");
        }
    }
    Ok(())
}

async fn sign_commit(
    ctx: &Ctx,
    key_selector: Option<&str>,
    in_file: Option<&Path>,
    namespace: &str,
    hash: SshHashArg,
) -> Result<i32> {
    let payload = read_sign_payload(in_file)?;
    sign_commit_bytes(ctx, key_selector, &payload, namespace, hash).await
}

async fn sign_commit_bytes(
    ctx: &Ctx,
    key_selector: Option<&str>,
    payload: &[u8],
    namespace: &str,
    hash: SshHashArg,
) -> Result<i32> {
    let hash_alg = hash.to_agent();

    if let Some(mut client) = ctx.agent_session().await? {
        let identities = client.list_identities().await?;
        let key_ref = match select_key_or_only(&identities, key_selector) {
            Ok(chosen) => chosen.fingerprint_sha256.clone(),
            Err(orig_err) => {
                if let Some(sel) = key_selector {
                    // Forward selector directly so AgentServer resolves deferred RSA
                    // keys via `direct_parse_err` or check agent items.
                    let sign_res = if namespace == "git" {
                        client
                            .sign_git_commit_payload(sel, payload, hash_alg)
                            .await
                            .map(|sig| (sig, String::new()))
                    } else {
                        client
                            .ssh_sign(SshSignPayload {
                                key_id: sel.to_owned(),
                                data_b64: b64_std(payload),
                                namespace: Some(namespace.to_owned()),
                            })
                            .await
                            .map(|res| (res.signature.clone(), sel.to_owned()))
                    };
                    match sign_res {
                        Ok((sig, fp)) => return emit_signature(ctx, &sig, &fp, namespace),
                        Err(err) if matches!(err.code(), AgentErrorCode::Unsupported) => {
                            return Err(err.into());
                        }
                        Err(_) => {
                            if let Some(reason) =
                                find_deferred_ssh_key_via_agent(&mut client, Some(sel)).await?
                            {
                                bail!("{reason}");
                            }
                            return Err(orig_err);
                        }
                    }
                }
                if identities.is_empty()
                    && let Some(reason) = find_deferred_ssh_key_via_agent(&mut client, None).await?
                {
                    bail!("{reason}");
                }
                return Err(orig_err);
            }
        };
        let (signature, fingerprint) = if namespace == "git" {
            let sig = client
                .sign_git_commit_payload(&key_ref, payload, hash_alg)
                .await?;
            (sig, key_ref)
        } else {
            let res = client
                .ssh_sign(SshSignPayload {
                    key_id: key_ref.clone(),
                    data_b64: b64_std(payload),
                    namespace: Some(namespace.to_owned()),
                })
                .await?;
            (res.signature.clone(), key_ref)
        };
        return emit_signature(ctx, &signature, &fingerprint, namespace);
    }

    // Fallback when daemon is not running: sign directly via unlocked Engine.
    let (engine, _) = ctx.engine().await?;
    sign_commit_with_engine(
        &engine,
        ctx.is_json(),
        key_selector,
        payload,
        namespace,
        hash,
    )
    .await
}

async fn sign_commit_with_engine<N, T, C>(
    engine: &dern_core::engine::Engine<N, T, C>,
    json: bool,
    key_selector: Option<&str>,
    payload: &[u8],
    namespace: &str,
    hash: SshHashArg,
) -> Result<i32>
where
    N: dern_core::ports::Network,
    T: dern_core::ports::TrustStore,
    C: dern_core::ports::Clock,
{
    let hash_alg = hash.to_agent();
    let (identities, deferred) = load_identities_with_deferred_from_engine(engine).await?;
    let chosen = match select_key_or_only(&identities, key_selector) {
        Ok(id) => id.clone(),
        Err(orig_err) => {
            if let Some(reason) =
                find_matching_deferred_reason(&deferred, key_selector, identities.is_empty())
            {
                bail!("{reason}");
            }
            return Err(orig_err);
        }
    };
    let vref = dern_core::vault::VaultRef::parse(&chosen.vault)?;
    let got = engine.get_item(&vref, &chosen.item_name).await?;
    let priv_pem = got
        .plaintext
        .fields
        .get("privateKey")
        .context("selected #SshKey item is missing privateKey")?;
    let parsed_key = SshPrivateKey::from_openssh_pem(priv_pem)?;
    let signature = sign_sshsig_with_key(&parsed_key, namespace, hash_alg, payload)?;
    emit_signature_json(json, &signature, &chosen.fingerprint_sha256, namespace)
}

fn emit_signature(ctx: &Ctx, signature: &str, fingerprint: &str, namespace: &str) -> Result<i32> {
    emit_signature_json(ctx.is_json(), signature, fingerprint, namespace)
}

fn emit_signature_json(
    json: bool,
    signature: &str,
    fingerprint: &str,
    namespace: &str,
) -> Result<i32> {
    if json {
        print_json(&serde_json::json!({
            "namespace": namespace,
            "fingerprint": fingerprint,
            "signature": signature,
        }))?;
    } else if std::io::stdout().is_terminal() {
        print!("{}", sanitize_terminal_keep_newlines(signature));
    } else {
        print!("{signature}");
    }
    Ok(0)
}

fn select_key_or_only<'a>(
    identities: &'a [SshIdentity],
    selector: Option<&str>,
) -> Result<&'a SshIdentity> {
    if let Some(sel) = selector {
        return Ok(resolve_unique_identity(identities, sel)?);
    }
    match identities.len() {
        0 => bail!("no unlocked #SshKey items available"),
        1 => Ok(&identities[0]),
        _ => bail!("multiple #SshKey items available; pass `--key <name|id|SHA256:...>`"),
    }
}

fn read_sign_payload(in_file: Option<&Path>) -> Result<Zeroizing<Vec<u8>>> {
    let mut buf = Zeroizing::new(Vec::new());
    let limit = u64::try_from(MAX_SIGN_PAYLOAD_BYTES + 1).expect("fits u64");
    match in_file {
        None => {
            std::io::stdin()
                .take(limit)
                .read_to_end(&mut buf)
                .context("reading payload to sign from stdin")?;
        }
        Some(p) if p == Path::new("-") => {
            std::io::stdin()
                .take(limit)
                .read_to_end(&mut buf)
                .context("reading payload to sign from stdin")?;
        }
        Some(p) => {
            let meta = std::fs::symlink_metadata(p)
                .with_context(|| format!("checking {}", p.display()))?;
            if meta.file_type().is_symlink() || !meta.is_file() {
                bail!("{} must be a regular non-symlink file", p.display());
            }
            if meta.len() > u64::try_from(MAX_SIGN_PAYLOAD_BYTES).expect("fits u64") {
                bail!(
                    "{} exceeds maximum sign payload size of {MAX_SIGN_PAYLOAD_BYTES} bytes",
                    p.display()
                );
            }
            *buf = std::fs::read(p).with_context(|| format!("reading {}", p.display()))?;
        }
    }
    if buf.len() > MAX_SIGN_PAYLOAD_BYTES {
        bail!("payload exceeds {MAX_SIGN_PAYLOAD_BYTES} bytes");
    }
    Ok(buf)
}

fn b64_std(bytes: &[u8]) -> String {
    const TBL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = chunk.get(1).copied().unwrap_or(0);
        let b2 = chunk.get(2).copied().unwrap_or(0);
        let n = (u32::from(b0) << 16) | (u32::from(b1) << 8) | u32::from(b2);
        out.push(char::from(TBL[((n >> 18) & 0x3f) as usize]));
        out.push(char::from(TBL[((n >> 12) & 0x3f) as usize]));
        out.push(if chunk.len() > 1 {
            char::from(TBL[((n >> 6) & 0x3f) as usize])
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            char::from(TBL[(n & 0x3f) as usize])
        } else {
            '='
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Arc;
    use std::time::Duration;

    use dern_agent::{
        AgentBackend, AgentBackendFactory, AgentClient, AgentConfig, AgentServer,
        ConcealedClipboard, DefaultApprovalHandler, LockTrigger, ManualClockSource,
        MockClipboardBackend, NoopLockWatcher, SshAgentServer, SshIdentity, SshKeyAlgorithm,
        SshKeyEntry, SshPrivateKey, SshSigHashAlgorithm, UnlockMethod, git_ssh_sign_config,
        sign_sshsig_with_key, ssh_agent_request_identities, ssh_agent_sign_request,
    };
    use dern_core::generate::{GeneratorRequest, SshKeyOptions, generate};
    use zeroize::Zeroizing;

    use super::{b64_std, select_key_or_only};

    #[test]
    fn ssh_git_config_and_sshsig_commit_signing_work() {
        let gen_out = generate(&GeneratorRequest::SshKey(SshKeyOptions {
            comment: "alice@dern".into(),
        }))
        .unwrap();
        let priv_key = SshPrivateKey::from_openssh_pem(&gen_out.value).unwrap();
        let pub_line = priv_key.public_key_line(None).unwrap();
        let fp = priv_key.fingerprint_sha256();

        let id = SshIdentity {
            vault: "at:space/did:plc:alice/academy.rawkode.dern.vault/personal".into(),
            item_id: "ssh-1".into(),
            item_name: "Git Signing".into(),
            algorithm: SshKeyAlgorithm::Ed25519,
            key_type: priv_key.key_type().to_owned(),
            comment: "alice@dern".into(),
            public_blob: priv_key.ssh_public_blob().to_vec(),
            public_key: pub_line.clone(),
            fingerprint_sha256: fp.clone(),
        };
        let ids = [id.clone()];
        assert_eq!(select_key_or_only(&ids, None).unwrap().item_id, "ssh-1");
        assert_eq!(
            select_key_or_only(&ids, Some(&fp)).unwrap().item_id,
            "ssh-1"
        );

        let cfg = git_ssh_sign_config(
            &pub_line,
            Some("alice@example.com"),
            Some(std::path::Path::new("/tmp/dern/ssh-agent.sock")),
            Some(std::path::Path::new("/tmp/allowed_signers")),
        )
        .unwrap();
        assert!(cfg.gitconfig.contains("format = ssh"));
        assert!(
            cfg.gitconfig
                .contains("allowedSignersFile = /tmp/allowed_signers")
        );
        assert!(
            cfg.allowed_signers_entry
                .as_deref()
                .unwrap()
                .starts_with("alice@example.com ssh-ed25519 ")
        );
        assert!(
            cfg.env_export
                .as_deref()
                .unwrap()
                .contains("SSH_AUTH_SOCK=")
        );

        let armor =
            sign_sshsig_with_key(&priv_key, "git", SshSigHashAlgorithm::Sha512, b"commit").unwrap();
        assert!(armor.contains("-----BEGIN SSH SIGNATURE-----"));
        assert_eq!(b64_std(b"hello"), "aGVsbG8=");
    }

    struct SshDummyFactory {
        pem: Zeroizing<String>,
        pub_line: String,
    }

    #[async_trait::async_trait]
    impl AgentBackendFactory for SshDummyFactory {
        async fn unlock(
            &self,
            _method: &UnlockMethod,
            _profile_did: Option<&str>,
        ) -> dern_agent::Result<Box<dyn AgentBackend>> {
            Ok(Box::new(SshDummyBackend {
                pem: self.pem.clone(),
                pub_line: self.pub_line.clone(),
            }))
        }
    }

    struct SshDummyBackend {
        pem: Zeroizing<String>,
        pub_line: String,
    }

    #[async_trait::async_trait]
    impl AgentBackend for SshDummyBackend {
        fn active_did(&self) -> Option<String> {
            Some("did:plc:alice".into())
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
            Ok((Vec::new(), Some("did:plc:alice".into())))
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
            Ok(dern_agent::ItemDetail {
                vault: "at:space/did:plc:alice/academy.rawkode.dern.vault/personal".into(),
                item_id: "ssh-1".into(),
                name: "Git Signing".into(),
                kind: "#SshKey".into(),
                version: 1,
                fields: BTreeMap::from([
                    ("privateKey".into(), self.pem.as_str().to_owned()),
                    ("publicKey".into(), self.pub_line.clone()),
                ]),
                evaluated: serde_json::Value::Null,
                notes: None,
                tags: Vec::new(),
                favorite: false,
                archived: false,
                needs_rotation: false,
                urls: Vec::new(),
                sections: Vec::new(),
            })
        }
        async fn put_item(
            &self,
            _vault: &str,
            _item: dern_agent::PutItemPayload,
        ) -> dern_agent::Result<(String, String, u64)> {
            Err(dern_agent::AgentError::Unsupported("none".into()))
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
        async fn list_ssh_key_entries(&self) -> dern_agent::Result<Vec<SshKeyEntry>> {
            Ok(vec![SshKeyEntry {
                vault: "at:space/did:plc:alice/academy.rawkode.dern.vault/personal".into(),
                item_id: "ssh-1".into(),
                item_name: "Git Signing".into(),
                private_key_pem: self.pem.clone(),
                public_key_field: Some(self.pub_line.clone()),
            }])
        }
        fn zeroize_and_clear(&mut self) {
            self.pem.clear();
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn ssh_agent_bridge_lists_and_signs_when_unlocked_and_hides_when_locked() {
        let dir = tempfile::tempdir().unwrap();
        let gen_out = generate(&GeneratorRequest::SshKey(SshKeyOptions {
            comment: "alice@dern".into(),
        }))
        .unwrap();
        let priv_key = SshPrivateKey::from_openssh_pem(&gen_out.value).unwrap();
        let pub_line = priv_key.public_key_line(None).unwrap();
        let pub_blob = priv_key.ssh_public_blob().to_vec();

        let mut cfg = AgentConfig::for_home(dir.path());
        cfg.ssh_socket_path = None;
        let ipc_sock = cfg.socket_path.clone();
        let bridge_sock = dir.path().join("bridge-ssh.sock");

        let server = Arc::new(AgentServer::with_components(
            cfg,
            Arc::new(ManualClockSource::new(100)),
            ConcealedClipboard::new(
                Arc::new(MockClipboardBackend::default()),
                Duration::from_secs(30),
            ),
            Arc::new(SshDummyFactory {
                pem: Zeroizing::new(gen_out.value.as_str().to_owned()),
                pub_line,
            }),
            Arc::new(DefaultApprovalHandler::default()),
            Arc::new(NoopLockWatcher),
            LockTrigger::new(),
        ));
        let (tx, rx) = tokio::sync::oneshot::channel();
        let srv_clone = Arc::clone(&server);
        let srv_handle = tokio::spawn(async move { srv_clone.serve_with_ready(Some(tx)).await });
        rx.await.unwrap();

        let bridge = SshAgentServer::connect_to_agent(&bridge_sock, &ipc_sock)
            .unwrap()
            .spawn();

        // While locked, SSH_AUTH_SOCK returns 0 identities and refuses signing.
        assert_eq!(
            ssh_agent_request_identities(&bridge_sock)
                .await
                .unwrap()
                .len(),
            0
        );
        assert!(
            ssh_agent_sign_request(&bridge_sock, &pub_blob, b"payload", 0)
                .await
                .is_err()
        );

        let mut client = AgentClient::connect(&ipc_sock).await.unwrap();
        client.unlock_passphrase("pw", None, None).await.unwrap();

        let ids = ssh_agent_request_identities(&bridge_sock).await.unwrap();
        assert_eq!(ids.len(), 1);
        assert_eq!(ids[0].0, pub_blob);
        let sig = ssh_agent_sign_request(&bridge_sock, &pub_blob, b"payload", 0)
            .await
            .unwrap();
        assert_ne!(sig.len(), 0);

        client.lock().await.unwrap();
        assert_eq!(
            ssh_agent_request_identities(&bridge_sock)
                .await
                .unwrap()
                .len(),
            0
        );

        bridge.wait().await.unwrap();
        server.shutdown();
        srv_handle.await.unwrap().unwrap();
    }

    // Synthetic test fixture generated from deterministic seed `[0x51u8; 64]` (`pqc@dern.test`).
    const TEST_MLDSA44_ED25519_PEM: &str = "\
-----BEGIN OPENSSH PRIVATE KEY-----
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
-----END OPENSSH PRIVATE KEY-----
";

    // Minimal structural RSA keypair fixture for verifying explicit `no-rsa` deferral.
    const TEST_RSA_PEM: &str = "\
-----BEGIN OPENSSH PRIVATE KEY-----
b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAABAAAAGQAAAAdzc2gtcn
NhAAAAAwEAAQAAAAMBAAEAAABIAAAAAAAAAAAAAAAHc3NoLXJzYQAAAAMBAAEAAAADAQAB
AAAAAQMAAAABBQAAAAEHAAAAAQsAAAANcnNhQGRlcm4udGVzdAEC
-----END OPENSSH PRIVATE KEY-----
";

    #[tokio::test]
    #[allow(clippy::too_many_lines)] // tests PQC, Ed25519, and RSA deferral across list, git-config, and sign-commit
    async fn ssh_engine_supports_mldsa44_ed25519_and_ed25519_and_surfaces_rsa_deferral() {
        use dern_core::engine::{Engine, ItemInput, PERSONAL_SKEY};
        use dern_core::item::ItemType;
        use dern_core::nsid;
        use dern_core::ports::SystemClock;
        use dern_core::ports::memory::{MemoryNetwork, MemoryTrust};
        use dern_core::vault::VaultRef;

        let net = MemoryNetwork::new();
        let (engine, _) = Engine::test_account(
            net.client("did:plc:alice", "alice.test"),
            MemoryTrust::default(),
            SystemClock,
            "cli",
        )
        .await
        .unwrap();
        let personal = VaultRef::parse(&format!(
            "at:space/did:plc:alice/{}/{}",
            nsid::VAULT_SPACE,
            PERSONAL_SKEY
        ))
        .unwrap();

        let ed_gen = generate(&GeneratorRequest::SshKey(SshKeyOptions {
            comment: "ed@dern.test".into(),
        }))
        .unwrap();

        engine
            .put_item(
                &personal,
                ItemInput {
                    name: "pqc-key".into(),
                    kind: ItemType::parse("#SshKey").unwrap(),
                    fields: BTreeMap::from([(
                        "privateKey".into(),
                        TEST_MLDSA44_ED25519_PEM.to_owned(),
                    )]),
                    notes: None,
                },
            )
            .await
            .unwrap();
        engine
            .put_item(
                &personal,
                ItemInput {
                    name: "ed-key".into(),
                    kind: ItemType::parse("#SshKey").unwrap(),
                    fields: BTreeMap::from([(
                        "privateKey".into(),
                        ed_gen.value.as_str().to_owned(),
                    )]),
                    notes: None,
                },
            )
            .await
            .unwrap();
        engine
            .put_item(
                &personal,
                ItemInput {
                    name: "rsa-key".into(),
                    kind: ItemType::parse("#SshKey").unwrap(),
                    fields: BTreeMap::from([("privateKey".into(), TEST_RSA_PEM.to_owned())]),
                    notes: None,
                },
            )
            .await
            .unwrap();

        let (ids, deferred) = super::load_identities_with_deferred_from_engine(&engine)
            .await
            .unwrap();
        assert_eq!(ids.len(), 2);
        assert!(
            ids.iter()
                .any(|i| i.algorithm == SshKeyAlgorithm::Mldsa44Ed25519)
        );
        assert!(ids.iter().any(|i| i.algorithm == SshKeyAlgorithm::Ed25519));
        assert_eq!(deferred.len(), 1);
        assert_eq!(deferred[0].item_name, "rsa-key");
        assert!(deferred[0].reason.contains("no-rsa"));
        assert!(deferred[0].reason.contains("ssh-mldsa44-ed25519"));
        assert!(deferred[0].reason.contains("ssh-ed25519"));

        let pqc_id = super::resolve_git_config_identity_from_engine(&engine, "pqc-key")
            .await
            .unwrap();
        assert_eq!(pqc_id.key_type, "ssh-mldsa44-ed25519");
        let pqc_git_cfg = git_ssh_sign_config(
            &pqc_id.public_key,
            Some("pqc@dern.test"),
            Some(std::path::Path::new("/tmp/dern/ssh-agent.sock")),
            None,
        )
        .unwrap();
        assert!(
            pqc_git_cfg
                .allowed_signers_entry
                .as_deref()
                .unwrap()
                .starts_with("pqc@dern.test ssh-mldsa44-ed25519 ")
        );

        assert_eq!(
            super::sign_commit_with_engine(
                &engine,
                false,
                Some("pqc-key"),
                b"commit-pqc",
                "git",
                super::SshHashArg::Sha512,
            )
            .await
            .unwrap(),
            0
        );
        assert_eq!(
            super::sign_commit_with_engine(
                &engine,
                false,
                Some("ed-key"),
                b"commit-ed",
                "git",
                super::SshHashArg::Sha512,
            )
            .await
            .unwrap(),
            0
        );

        // Selecting the stored RSA key explicitly surfaces Dern's no-rsa deferral.
        let rsa_sign_err = super::sign_commit_with_engine(
            &engine,
            false,
            Some("rsa-key"),
            b"commit-rsa",
            "git",
            super::SshHashArg::Sha512,
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(rsa_sign_err.contains("no-rsa"));
        assert!(rsa_sign_err.contains("ssh-mldsa44-ed25519"));

        let rsa_git_err = super::resolve_git_config_identity_from_engine(&engine, "rsa-key")
            .await
            .unwrap_err()
            .to_string();
        assert!(rsa_git_err.contains("no-rsa"));

        // When only an RSA key exists and `--key` is omitted, explicit deferral still surfaces.
        let (rsa_only_engine, _) = Engine::test_account(
            net.client("did:plc:bob", "bob.test"),
            MemoryTrust::default(),
            SystemClock,
            "cli",
        )
        .await
        .unwrap();
        let bob_personal = VaultRef::parse(&format!(
            "at:space/did:plc:bob/{}/{}",
            nsid::VAULT_SPACE,
            PERSONAL_SKEY
        ))
        .unwrap();
        rsa_only_engine
            .put_item(
                &bob_personal,
                ItemInput {
                    name: "legacy-rsa".into(),
                    kind: ItemType::parse("#SshKey").unwrap(),
                    fields: BTreeMap::from([("privateKey".into(), TEST_RSA_PEM.to_owned())]),
                    notes: None,
                },
            )
            .await
            .unwrap();
        let rsa_only_err = super::sign_commit_with_engine(
            &rsa_only_engine,
            false,
            None,
            b"commit",
            "git",
            super::SshHashArg::Sha512,
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(rsa_only_err.contains("no-rsa"));
    }

    #[tokio::test]
    #[allow(clippy::too_many_lines)] // includes inline MultiSshBackend fixture for live AgentClient PQC + RSA tests
    async fn ssh_agent_cli_signs_pqc_and_surfaces_rsa_deferral_over_ipc() {
        struct MultiSshFactory {
            entries: Vec<(SshKeyEntry, String)>,
        }

        #[async_trait::async_trait]
        impl AgentBackendFactory for MultiSshFactory {
            async fn unlock(
                &self,
                _method: &UnlockMethod,
                _profile_did: Option<&str>,
            ) -> dern_agent::Result<Box<dyn AgentBackend>> {
                Ok(Box::new(MultiSshBackend {
                    entries: self.entries.clone(),
                }))
            }
        }

        #[derive(Clone)]
        struct MultiSshBackend {
            entries: Vec<(SshKeyEntry, String)>,
        }

        #[async_trait::async_trait]
        impl AgentBackend for MultiSshBackend {
            fn active_did(&self) -> Option<String> {
                Some("did:plc:alice".into())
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
                Ok((Vec::new(), Some("did:plc:alice".into())))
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
                query: &str,
                _include_archived: bool,
                _include_trashed: bool,
            ) -> dern_agent::Result<Vec<dern_agent::ItemSearchResult>> {
                Ok(self
                    .entries
                    .iter()
                    .filter(|(e, _)| query.is_empty() || e.item_name == query || e.item_id == query)
                    .map(|(e, _)| dern_agent::ItemSearchResult {
                        vault: e.vault.clone(),
                        item_id: e.item_id.clone(),
                        name: e.item_name.clone(),
                        kind: "#SshKey".into(),
                        tags: Vec::new(),
                        urls: Vec::new(),
                        favorite: false,
                        archived: false,
                        trashed: false,
                        has_totp: false,
                        updated_at: 0,
                    })
                    .collect())
            }
            async fn get_item(
                &self,
                _vault: &str,
                name_or_id: &str,
            ) -> dern_agent::Result<dern_agent::ItemDetail> {
                let (e, pub_line) = self
                    .entries
                    .iter()
                    .find(|(e, _)| e.item_id == name_or_id || e.item_name == name_or_id)
                    .ok_or_else(|| dern_agent::AgentError::NotFound(name_or_id.to_owned()))?;
                let mut fields = BTreeMap::from([(
                    "privateKey".to_owned(),
                    e.private_key_pem.as_str().to_owned(),
                )]);
                if !pub_line.is_empty() {
                    fields.insert("publicKey".to_owned(), pub_line.clone());
                }
                Ok(dern_agent::ItemDetail {
                    vault: e.vault.clone(),
                    item_id: e.item_id.clone(),
                    name: e.item_name.clone(),
                    kind: "#SshKey".into(),
                    version: 1,
                    fields,
                    evaluated: serde_json::Value::Null,
                    notes: None,
                    tags: Vec::new(),
                    favorite: false,
                    archived: false,
                    needs_rotation: false,
                    urls: Vec::new(),
                    sections: Vec::new(),
                })
            }
            async fn put_item(
                &self,
                _vault: &str,
                _item: dern_agent::PutItemPayload,
            ) -> dern_agent::Result<(String, String, u64)> {
                Err(dern_agent::AgentError::Unsupported("none".into()))
            }
            async fn get_totp(
                &self,
                _vault: &str,
                _name_or_id: &str,
            ) -> dern_agent::Result<dern_agent::TotpResult> {
                Err(dern_agent::AgentError::NotFound("none".into()))
            }
            async fn env_for_vault(
                &self,
                _vault: &str,
            ) -> dern_agent::Result<dern_agent::EnvResult> {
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
            async fn list_ssh_key_entries(&self) -> dern_agent::Result<Vec<SshKeyEntry>> {
                Ok(self.entries.iter().map(|(e, _)| e.clone()).collect())
            }
            fn zeroize_and_clear(&mut self) {
                self.entries.clear();
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let pqc_parsed = SshPrivateKey::from_openssh_pem(TEST_MLDSA44_ED25519_PEM).unwrap();
        let pqc_pub = pqc_parsed.public_key_line(None).unwrap();
        let ed_gen = generate(&GeneratorRequest::SshKey(SshKeyOptions {
            comment: "ed@dern.test".into(),
        }))
        .unwrap();

        let entries = vec![
            (
                SshKeyEntry {
                    vault: "at:space/did:plc:alice/academy.rawkode.dern.vault/personal".into(),
                    item_id: "ssh-pqc".into(),
                    item_name: "pqc-key".into(),
                    private_key_pem: Zeroizing::new(TEST_MLDSA44_ED25519_PEM.to_owned()),
                    public_key_field: Some(pqc_pub.clone()),
                },
                pqc_pub,
            ),
            (
                SshKeyEntry {
                    vault: "at:space/did:plc:alice/academy.rawkode.dern.vault/personal".into(),
                    item_id: "ssh-ed".into(),
                    item_name: "ed-key".into(),
                    private_key_pem: Zeroizing::new(ed_gen.value.as_str().to_owned()),
                    public_key_field: ed_gen.public_value.clone(),
                },
                ed_gen.public_value.clone().unwrap_or_default(),
            ),
            (
                SshKeyEntry {
                    vault: "at:space/did:plc:alice/academy.rawkode.dern.vault/personal".into(),
                    item_id: "ssh-rsa".into(),
                    item_name: "rsa-key".into(),
                    private_key_pem: Zeroizing::new(TEST_RSA_PEM.to_owned()),
                    public_key_field: None,
                },
                String::new(),
            ),
        ];

        let mut cfg = AgentConfig::for_home(dir.path());
        cfg.ssh_socket_path = None;
        let ipc_sock = cfg.socket_path.clone();

        let server = Arc::new(AgentServer::with_components(
            cfg,
            Arc::new(ManualClockSource::new(100)),
            ConcealedClipboard::new(
                Arc::new(MockClipboardBackend::default()),
                Duration::from_secs(30),
            ),
            Arc::new(MultiSshFactory { entries }),
            Arc::new(DefaultApprovalHandler::default()),
            Arc::new(NoopLockWatcher),
            LockTrigger::new(),
        ));
        let (tx, rx) = tokio::sync::oneshot::channel();
        let srv_clone = Arc::clone(&server);
        let srv_handle = tokio::spawn(async move { srv_clone.serve_with_ready(Some(tx)).await });
        rx.await.unwrap();

        let mut client = AgentClient::connect(&ipc_sock).await.unwrap();
        client.unlock_passphrase("pw", None, None).await.unwrap();

        let ctx = crate::context::Ctx::with_test_passphrase(dir.path().to_path_buf(), "pw");
        // Verify CLI `sign_commit_bytes` via live `AgentClient` signs PQC & Ed25519 cleanly
        // and surfaces RSA deferral explicitly.
        assert_eq!(
            super::sign_commit_bytes(
                &ctx,
                Some("pqc-key"),
                b"commit-pqc",
                "git",
                super::SshHashArg::Sha512,
            )
            .await
            .unwrap(),
            0
        );
        assert_eq!(
            super::sign_commit_bytes(
                &ctx,
                Some("ed-key"),
                b"commit-ed",
                "git",
                super::SshHashArg::Sha512,
            )
            .await
            .unwrap(),
            0
        );
        let rsa_sign_err = super::sign_commit_bytes(
            &ctx,
            Some("rsa-key"),
            b"commit-rsa",
            "git",
            super::SshHashArg::Sha512,
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(rsa_sign_err.contains("no-rsa"));
        assert!(rsa_sign_err.contains("ssh-mldsa44-ed25519"));

        let rsa_git_err = super::git_config(&ctx, "rsa-key", None, None, false)
            .await
            .unwrap_err()
            .to_string();
        assert!(rsa_git_err.contains("no-rsa"));
        assert_eq!(
            super::git_config(&ctx, "pqc-key", Some("pqc@dern.test"), None, false)
                .await
                .unwrap(),
            0
        );

        server.shutdown();
        srv_handle.await.unwrap().unwrap();
    }

    #[test]
    fn git_config_command_scrubs_dern_env_vars() {
        let cmd = super::git_config_command("gpg.format", "ssh");
        // Verify all DERN_* variables are explicitly scheduled for removal.
        let removals: Vec<String> = cmd
            .get_envs()
            .filter(|(_, v)| v.is_none())
            .map(|(k, _)| k.to_string_lossy().into_owned())
            .collect();
        for (k, _) in std::env::vars_os() {
            let ks = k.to_string_lossy();
            if super::is_dern_var(&ks) {
                assert!(
                    removals.iter().any(|r| r == ks.as_ref()),
                    "missing removal for {ks}"
                );
            }
        }
    }
}
