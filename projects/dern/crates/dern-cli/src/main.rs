//! `dern`: the command-line client.

mod commands;
mod completions;
mod context;
mod masking;
mod secret_ref;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, CommandFactory as _, Parser, Subcommand};
use zeroize::{Zeroize, ZeroizeOnDrop};

/// Dern: a post-quantum, end-to-end encrypted password and secrets manager
/// that syncs and shares through atproto spaces.
#[derive(Parser)]
#[command(name = "dern", version, about)]
struct Cli {
    /// State directory.
    #[arg(long, env = "DERN_HOME", global = true)]
    home: Option<PathBuf>,
    /// Emit structured JSON output instead of human-readable text.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

/// How to sign in to the account's PDS.
///
/// Without `--password`, Dern signs in with OAuth: it prints a link (and
/// tries to open it) where you approve Dern on your PDS. atproto spaces
/// refuse app passwords, so `--password` takes the account password and is
/// meant for test networks.
#[derive(Args, Clone, Zeroize, ZeroizeOnDrop)]
pub struct LoginArgs {
    /// Handle or DID.
    #[arg(long, env = "DERN_HANDLE")]
    pub handle: String,
    /// PDS base URL. Optional: used to resolve the handle, which otherwise
    /// resolves over HTTPS or through the public Bluesky resolver.
    #[arg(long, env = "DERN_PDS")]
    pub pds: Option<String>,
    /// Account password, for test networks only. Without it Dern uses OAuth.
    #[arg(long, env = "DERN_PASSWORD", hide_env_values = true)]
    pub password: Option<String>,
    /// PLC directory URL.
    #[arg(long, env = "DERN_PLC", default_value = "https://plc.directory")]
    pub plc: String,
}

/// Optional PDS sign-in parameters for commands that can use either an
/// enrolled keyring session or a fresh sign-in (`--handle`).
#[derive(Args, Clone, Default, Zeroize, ZeroizeOnDrop)]
pub struct OptionalLoginArgs {
    /// Handle or DID (optional when an enrolled local keyring exists).
    #[arg(long, env = "DERN_HANDLE")]
    pub handle: Option<String>,
    /// PDS base URL. Optional: used to resolve the handle, which otherwise
    /// resolves over HTTPS or through the public Bluesky resolver.
    #[arg(long, env = "DERN_PDS")]
    pub pds: Option<String>,
    /// Account password, for test networks only. Without it Dern uses OAuth.
    #[arg(long, env = "DERN_PASSWORD", hide_env_values = true)]
    pub password: Option<String>,
    /// PLC directory URL (defaults to `https://plc.directory` on fresh sign-in).
    #[arg(long, env = "DERN_PLC")]
    pub plc: Option<String>,
}

impl OptionalLoginArgs {
    /// Builds [`LoginArgs`] using `fallback_handle` and `fallback_plc` when
    /// omitted on the command line.
    #[must_use]
    pub fn to_login_args(&self, fallback_handle: &str, fallback_plc: Option<&str>) -> LoginArgs {
        LoginArgs {
            handle: self
                .handle
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(fallback_handle)
                .to_owned(),
            pds: self.pds.clone(),
            password: self.password.clone(),
            plc: self
                .plc
                .clone()
                .or_else(|| fallback_plc.map(str::to_owned))
                .unwrap_or_else(|| "https://plc.directory".to_owned()),
        }
    }
}

#[derive(Subcommand)]
enum Command {
    /// Create Dern keys for a new account, set up this device and a working
    /// copy of the vault config. Refuses an account that already uses Dern,
    /// and asks for the last group of the new recovery kit before finishing.
    Init {
        #[command(flatten)]
        login: LoginArgs,
        /// Name of this device.
        #[arg(long, default_value = "cli")]
        device_name: String,
        /// Working copy directory for vault config.
        #[arg(long, default_value = "dern")]
        dir: PathBuf,
        /// Core types to start with: `all`, `none`, or a comma-separated list
        /// such as `Login,ApiKey,Passport`.
        #[arg(long, default_value = "all")]
        core_types: String,
        /// Use Two-Secret Key Derivation (2SKD: Master Password + Secret Key
        /// `DERN-A1-...`) instead of a printed legacy recovery kit.
        #[arg(long = "2skd")]
        two_skd: bool,
    },
    /// Set up this device from the recovery kit (`DERN_RECOVERY_KIT`, or
    /// asked for), or from 2SKD (`--2skd`).
    Recover {
        #[command(flatten)]
        login: LoginArgs,
        /// Name of this device.
        #[arg(long, default_value = "cli")]
        device_name: String,
        /// Working copy directory for vault config.
        #[arg(long, default_value = "dern")]
        dir: PathBuf,
        /// Recover using 2SKD (`DERN_MASTER_PASSWORD` + `DERN_SECRET_KEY`).
        #[arg(long = "2skd")]
        two_skd: bool,
    },
    /// Sign this device in to its PDS again, for example when the OAuth
    /// session has ended (they last two weeks).
    Login {
        #[command(flatten)]
        login: LoginArgs,
    },
    /// Change the passphrase protecting this device's keyring.
    Passwd,
    /// Rotate the 2SKD Master Password without changing the Secret Key or vault keys.
    PasswdMaster,
    /// Fetch vault config into the working copy.
    Pull {
        /// Working copy (default: the one from `dern init`).
        #[arg(long)]
        dir: Option<PathBuf>,
        /// Overwrite local edits.
        #[arg(long)]
        force: bool,
    },
    /// Publish edited vault config from the working copy.
    Push {
        /// Working copy (default: the one from `dern init`).
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// List the built-in core types.
    Types,
    /// Recovery kit and Emergency Kit PDF commands.
    #[command(subcommand)]
    Kit(KitCommand),
    /// Manage synced confirmed contacts stored in your Personal vault.
    #[command(subcommand)]
    Contacts(ContactsCommand),
    /// Manage multi-account profiles stored in this device's keyring.
    #[command(subcommand)]
    Account(commands::account::AccountCommand),
    /// Show this account's trust anchor, for machines and for others to
    /// check before sharing with you.
    Anchor,
    /// Manage devices.
    #[command(subcommand)]
    Device(commands::device::DeviceCommand),
    /// Manage vaults and their members.
    #[command(subcommand)]
    Vault(commands::vault::VaultCommand),
    /// Manage items in a vault.
    #[command(subcommand)]
    Item(commands::item::ItemCommand),
    /// Resolve a single `dern://<vault>/<item>/<field>` secret reference.
    Read {
        /// Secret reference (`dern://<vault>/<item>/<field>[#section][?attribute=...]`).
        reference: String,
        /// Write resolved secret atomically to this file (mode 0600) instead of stdout.
        #[arg(long = "out-file", short = 'o')]
        out_file: Option<PathBuf>,
        /// Omit trailing newline on stdout.
        #[arg(long = "no-newline", short = 'n')]
        no_newline: bool,
    },
    /// Render a template file or stdin replacing `{{ dern://... }}` references.
    Inject {
        /// Optional input template path (reads stdin if omitted or `-`).
        #[arg(conflicts_with = "in_file")]
        template: Option<PathBuf>,
        /// Input template file (reads stdin if omitted or `-`).
        #[arg(long = "in-file", short = 'i')]
        in_file: Option<PathBuf>,
        /// Output file path (written atomically with mode 0600). Writes stdout if omitted.
        #[arg(long = "out-file", short = 'o')]
        out_file: Option<PathBuf>,
        /// Template format (`auto`, `raw`, `env`, `yaml`, `json`, `toml`).
        #[arg(long, value_enum, default_value = "auto")]
        format: commands::secret::InjectFormat,
        /// Replace unresolved secret references with an empty string instead of failing.
        #[arg(long)]
        allow_empty: bool,
    },
    /// Manage queued offline item mutations.
    #[command(subcommand)]
    Outbox(commands::vault::OutboxCommand),
    /// Sync the account index, flush the offline outbox, and refresh vaults.
    Sync,
    /// Run a command with secrets injected via `--vault` overlays, `--env-file`, and `--env`.
    Run {
        /// Vault name or reference (repeatable; later vaults override earlier ones).
        #[arg(long = "vault")]
        vaults: Vec<String>,
        /// `.env` file whose `KEY=dern://...` or `{{ dern://... }}` values are resolved (repeatable).
        #[arg(long = "env-file")]
        env_files: Vec<PathBuf>,
        /// Explicit environment override (`KEY=VAL` or `KEY=dern://...`, repeatable).
        #[arg(long = "env")]
        env_overrides: Vec<String>,
        /// Start the command with only the resolved variables and `PATH`, not
        /// the rest of this shell's environment.
        #[arg(long)]
        clean: bool,
        /// Disable `<concealed by dern>` masking on child `stdout` and `stderr`.
        #[arg(long = "no-masking")]
        no_masking: bool,
        /// Command and arguments.
        #[arg(trailing_var_arg = true, required = true)]
        command: Vec<String>,
    },
    /// Run a Watchtower security audit across unlocked vaults.
    Audit(commands::audit::AuditArgs),
    /// Import items from 1Password, Bitwarden, `KeePass`, browsers, `.env`, JSON, CXF, or `.dern-backup`.
    Import(commands::migrate::ImportArgs),
    /// Export vaults to `.dern-backup`, FIDO CXF passkeys, or re-authenticated plaintext.
    Export(commands::migrate::ExportArgs),
    /// Generate shell completion scripts (`bash`, `zsh`, `fish`, `powershell`).
    Completions {
        /// Target shell.
        #[arg(value_enum)]
        shell: completions::CompletionShell,
    },
    /// Configure and execute scoped shell plugins (`aws`, `gh`, `stripe`).
    #[command(subcommand)]
    Plugin(commands::plugin::PluginCommand),
    /// Manage Dern's `OpenSSH` `SSH_AUTH_SOCK` agent and Git SSH commit signing.
    #[command(name = "ssh-agent", subcommand)]
    SshAgent(commands::ssh::SshAgentCommand),
    /// Manage Travel Mode vault scoping and local cache purging.
    #[command(subcommand)]
    Travel(commands::travel::TravelCommand),
    /// Inspect, verify, append, and export signed tamper-evident team audit logs.
    #[command(name = "audit-log", subcommand)]
    AuditLog(commands::audit_log::AuditLogCommand),
    /// Split, seal, open, and reconstruct M-of-N Shamir recovery shares.
    #[command(name = "recovery-share", subcommand)]
    RecoveryShare(commands::recovery_share::RecoveryShareCommand),
    /// OIDC workload identity federation and Kubernetes External Secrets helpers.
    #[command(subcommand)]
    Workload(commands::workload::WorkloadCommand),
    /// Deliver secrets to machines.
    #[command(subcommand)]
    Machine(commands::machine::MachineCommand),
    /// Manage the local unlock daemon (`dern-agent`).
    #[command(subcommand)]
    Agent(commands::agent::AgentCommand),
    /// Unlock the keyring in `dern-agent` (starting the daemon if needed) so
    /// subsequent commands reuse the unlocked session without re-prompting.
    Unlock {
        /// Idle auto-lock timeout (for example `15m` or `300s`).
        #[arg(long)]
        ttl: Option<String>,
        /// Optional account DID to activate on unlock.
        #[arg(long)]
        did: Option<String>,
        /// Fail instead of starting `dern-agent` in the background if not running.
        #[arg(long)]
        no_start: bool,
    },
    /// Lock `dern-agent` immediately and zeroize unlocked secrets in memory.
    Lock,
    /// Manage `WebAuthn` passkeys and FIDO Alliance CXF import/export.
    #[command(subcommand)]
    Passkey(commands::passkey::PasskeyCommand),
}

/// Recovery kit subcommands.
#[derive(Subcommand)]
enum KitCommand {
    /// Check that a recovery kit (`DERN_RECOVERY_KIT`, or asked for) belongs
    /// to this account.
    Verify,
    /// Export a printable Emergency Kit PDF containing your 2SKD Secret Key QR code.
    Pdf {
        /// Output PDF path.
        #[arg(long)]
        out: PathBuf,
        /// Account handle to display on the Emergency Kit.
        #[arg(long)]
        handle: Option<String>,
    },
}

/// Synced contacts subcommands.
#[derive(Subcommand)]
enum ContactsCommand {
    /// List confirmed contacts synced in your Personal vault.
    List,
    /// Sync your Personal vault and auto-import verified contacts into this device's trust store.
    Sync,
}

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

fn main() -> ExitCode {
    disable_core_dumps();
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    };
    rt.block_on(async_main())
}

async fn async_main() -> ExitCode {
    let cli = Cli::parse();
    let ctx = context::Ctx::new(cli.home).with_json(cli.json);
    match dispatch_command(ctx, cli.command).await {
        Ok(code) => u8::try_from(code).map_or(ExitCode::FAILURE, ExitCode::from),
        Err(e) => {
            eprintln!("error: {}", context::sanitize_terminal(&format!("{e:#}")));
            ExitCode::FAILURE
        }
    }
}

async fn dispatch_command(ctx: context::Ctx, command: Command) -> anyhow::Result<i32> {
    match command {
        Command::Init {
            login,
            device_name,
            dir,
            core_types,
            two_skd,
        } => commands::account::init(&ctx, &login, &device_name, &dir, &core_types, two_skd).await,
        Command::Recover {
            login,
            device_name,
            dir,
            two_skd,
        } => commands::account::recover(&ctx, &login, &device_name, &dir, two_skd).await,
        Command::Login { login } => commands::account::login(&ctx, &login).await,
        Command::Passwd => commands::account::passwd(&ctx),
        Command::PasswdMaster => commands::account::passwd_master(&ctx).await,
        Command::Pull { dir, force } => commands::config::pull(&ctx, dir.as_deref(), force).await,
        Command::Push { dir } => commands::config::push(&ctx, dir.as_deref()).await,
        Command::Types => commands::config::types(&ctx),
        Command::Kit(KitCommand::Verify) => commands::account::kit_verify(&ctx).await,
        Command::Kit(KitCommand::Pdf { out, handle }) => {
            commands::account::kit_pdf(&ctx, &out, handle.as_deref()).await
        }
        Command::Contacts(ContactsCommand::List) => commands::account::contacts_list(&ctx).await,
        Command::Contacts(ContactsCommand::Sync) => commands::account::contacts_sync(&ctx).await,
        Command::Account(cmd) => commands::account::run_account(&ctx, cmd).await,
        Command::Anchor => commands::account::anchor(&ctx).await,
        Command::Device(cmd) => commands::device::run(&ctx, cmd).await,
        Command::Vault(cmd) => commands::vault::run(&ctx, cmd).await,
        Command::Item(cmd) => commands::item::run(&ctx, cmd).await,
        Command::Read {
            reference,
            out_file,
            no_newline,
        } => commands::secret::read(&ctx, &reference, out_file.as_deref(), no_newline).await,
        Command::Inject {
            template,
            in_file,
            out_file,
            format,
            allow_empty,
        } => {
            let effective_in = in_file.or(template);
            commands::secret::inject(
                &ctx,
                effective_in.as_deref(),
                out_file.as_deref(),
                format,
                allow_empty,
            )
            .await
        }
        Command::Outbox(cmd) => commands::vault::run_outbox(&ctx, cmd).await,
        Command::Sync => commands::vault::run_sync(&ctx).await,
        Command::Run {
            vaults,
            env_files,
            env_overrides,
            clean,
            no_masking,
            command,
        } => {
            commands::secret::run_command(
                ctx,
                &vaults,
                &env_files,
                &env_overrides,
                clean,
                no_masking,
                &command,
            )
            .await
        }
        Command::Audit(args) => commands::audit::run(&ctx, &args).await,
        Command::Import(args) => commands::migrate::run_import(&ctx, &args).await,
        Command::Export(args) => commands::migrate::run_export(&ctx, &args).await,
        Command::Completions { shell } => {
            print!("{}", completions::render(&Cli::command(), shell));
            Ok(0)
        }
        Command::Plugin(cmd) => commands::plugin::run(&ctx, cmd).await,
        Command::SshAgent(cmd) => commands::ssh::run(&ctx, cmd).await,
        Command::Travel(cmd) => commands::travel::run(&ctx, cmd).await,
        Command::AuditLog(cmd) => commands::audit_log::run(&ctx, cmd).await,
        Command::RecoveryShare(cmd) => commands::recovery_share::run(&ctx, cmd).await,
        Command::Workload(cmd) => commands::workload::run(&ctx, cmd).await,
        Command::Machine(cmd) => commands::machine::run(ctx, cmd).await,
        Command::Agent(cmd) => commands::agent::run(&ctx, cmd).await,
        Command::Unlock { ttl, did, no_start } => {
            commands::agent::unlock(&ctx, ttl.as_deref(), did.as_deref(), no_start).await
        }
        Command::Lock => commands::agent::lock(&ctx, false).await,
        Command::Passkey(cmd) => commands::passkey::run(&ctx, cmd).await,
    }
}

#[cfg(test)]
mod tests {
    use clap::Parser as _;

    use super::{Cli, Command, ContactsCommand, KitCommand, disable_core_dumps};
    use crate::commands::device::DeviceCommand;
    use crate::commands::item::{BlobCommand, ItemCommand};
    use crate::commands::machine::MachineCommand;
    use crate::commands::vault::{OutboxCommand, VaultCommand};

    #[cfg(unix)]
    #[test]
    fn core_dumps_are_disabled() {
        disable_core_dumps();
        let limit = rustix::process::getrlimit(rustix::process::Resource::Core);
        assert_eq!(limit.current, Some(0));
        assert_eq!(limit.maximum, Some(0));
        #[cfg(any(target_os = "linux", target_os = "android"))]
        assert_eq!(
            rustix::process::dumpable_behavior().unwrap(),
            rustix::process::DumpableBehavior::NotDumpable
        );
    }

    #[test]
    #[allow(clippy::too_many_lines)] // comprehensive CLI parser regression suite across all subcommands
    fn cli_flags_match_security_hardening() {
        assert!(matches!(
            Cli::try_parse_from(["dern", "passwd"]).unwrap().command,
            Command::Passwd
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "passwd-master"])
                .unwrap()
                .command,
            Command::PasswdMaster
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "init", "--handle", "a.test", "--2skd"])
                .unwrap()
                .command,
            Command::Init { two_skd: true, .. }
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "recover", "--handle", "a.test", "--2skd"])
                .unwrap()
                .command,
            Command::Recover { two_skd: true, .. }
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "kit", "pdf", "--out", "kit.pdf"])
                .unwrap()
                .command,
            Command::Kit(KitCommand::Pdf { .. })
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "contacts", "sync"])
                .unwrap()
                .command,
            Command::Contacts(ContactsCommand::Sync)
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "account", "list"])
                .unwrap()
                .command,
            Command::Account(crate::commands::account::AccountCommand::List)
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "account", "current"])
                .unwrap()
                .command,
            Command::Account(crate::commands::account::AccountCommand::Current)
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "account", "switch", "did:plc:bob"])
                .unwrap()
                .command,
            Command::Account(crate::commands::account::AccountCommand::Switch { .. })
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "account", "remove", "did:plc:bob"])
                .unwrap()
                .command,
            Command::Account(crate::commands::account::AccountCommand::Remove { .. })
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "agent", "start", "--foreground"])
                .unwrap()
                .command,
            Command::Agent(crate::commands::agent::AgentCommand::Start {
                foreground: true,
                ..
            })
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "agent", "status"])
                .unwrap()
                .command,
            Command::Agent(crate::commands::agent::AgentCommand::Status)
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "agent", "lock"])
                .unwrap()
                .command,
            Command::Agent(crate::commands::agent::AgentCommand::Lock)
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "unlock", "--ttl", "15m"])
                .unwrap()
                .command,
            Command::Unlock { .. }
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "lock"]).unwrap().command,
            Command::Lock
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "passkey", "list", "--rp-id", "github.com"])
                .unwrap()
                .command,
            Command::Passkey(crate::commands::passkey::PasskeyCommand::List { .. })
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "passkey", "get", "Personal", "github"])
                .unwrap()
                .command,
            Command::Passkey(crate::commands::passkey::PasskeyCommand::Get { .. })
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "passkey", "delete", "Personal", "github"])
                .unwrap()
                .command,
            Command::Passkey(crate::commands::passkey::PasskeyCommand::Delete { .. })
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "passkey", "export-cxf", "--out", "p.cxf.json"])
                .unwrap()
                .command,
            Command::Passkey(crate::commands::passkey::PasskeyCommand::ExportCxf { .. })
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "passkey", "import-cxf", "Personal", "p.cxf.json"])
                .unwrap()
                .command,
            Command::Passkey(crate::commands::passkey::PasskeyCommand::ImportCxf { .. })
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "item", "history", "Personal", "github"])
                .unwrap()
                .command,
            Command::Item(ItemCommand::History { .. })
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "item", "restore", "Personal", "github", "2"])
                .unwrap()
                .command,
            Command::Item(ItemCommand::Restore { version: 2, .. })
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "item", "trash", "Personal", "github"])
                .unwrap()
                .command,
            Command::Item(ItemCommand::Trash { .. })
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "item", "undelete", "Personal", "github"])
                .unwrap()
                .command,
            Command::Item(ItemCommand::Untrash { .. })
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "item", "attach", "Personal", "github", "secret.pdf"])
                .unwrap()
                .command,
            Command::Item(ItemCommand::Attach { .. })
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "item", "detach", "Personal", "github", "blob-1"])
                .unwrap()
                .command,
            Command::Item(ItemCommand::Detach { .. })
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "dern",
                "item",
                "download",
                "Personal",
                "github",
                "blob-1",
                "--out",
                "secret.pdf"
            ])
            .unwrap()
            .command,
            Command::Item(ItemCommand::Download { .. })
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "dern",
                "item",
                "blob",
                "upload",
                "Personal",
                "github",
                "secret.pdf"
            ])
            .unwrap()
            .command,
            Command::Item(ItemCommand::Blob(BlobCommand::Upload { .. }))
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "vault", "compact", "Personal", "--retention", "7d"])
                .unwrap()
                .command,
            Command::Vault(VaultCommand::Compact { .. })
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "vault", "invite", "Team", "bob.test"])
                .unwrap()
                .command,
            Command::Vault(VaultCommand::Invite { .. })
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "dern",
                "vault",
                "accept",
                "dern://join/at:space/did:plc:alice/academy.rawkode.dern.vault/team#00"
            ])
            .unwrap()
            .command,
            Command::Vault(VaultCommand::JoinLink { .. })
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "outbox", "flush"])
                .unwrap()
                .command,
            Command::Outbox(OutboxCommand::Flush { .. })
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "sync"]).unwrap().command,
            Command::Sync
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "dern",
                "device",
                "rotate-root",
                "--2skd",
                "--rotate-secret-key"
            ])
            .unwrap()
            .command,
            Command::Device(DeviceCommand::RotateRoot {
                two_skd: true,
                rotate_secret_key: true
            })
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "vault", "sweep", "--auto"])
                .unwrap()
                .command,
            Command::Vault(VaultCommand::Sweep { auto: true, .. })
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "dern",
                "vault",
                "join",
                "at:space/did:plc:aaaaaaaaaaaaaaaaaaaaaaaa/academy.rawkode.dern.vault/team",
                "--dns-trust"
            ])
            .unwrap()
            .command,
            Command::Vault(VaultCommand::Join {
                dns_trust: true,
                ..
            })
        ));
        assert!(
            Cli::try_parse_from(["dern", "device", "add", "--yes"]).is_err(),
            "--yes auto-approval must not exist on device add"
        );
        let parsed = Cli::try_parse_from([
            "dern",
            "machine",
            "run",
            "--key",
            "machine.key",
            "--bundle",
            "bundle.json",
            "--trust",
            "did:plc:alice#0000",
            "--crl",
            "crl.json",
            "--allow-issuer",
            "dev1",
            "--vault",
            "at:space/did:plc:alice/academy.rawkode.dern.vault/prod",
            "--",
            "true",
        ])
        .unwrap();
        assert!(matches!(
            parsed.command,
            Command::Machine(MachineCommand::Run {
                vault: Some(_),
                crl: Some(_),
                ..
            })
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "machine", "crl", "--out", "crl.json"])
                .unwrap()
                .command,
            Command::Machine(MachineCommand::Crl { .. })
        ));

        let r = Cli::try_parse_from(["dern", "--json", "read", "dern://Personal/GitHub/password"])
            .unwrap();
        assert!(r.json);
        assert!(matches!(r.command, Command::Read { .. }));

        let inj = Cli::try_parse_from([
            "dern",
            "inject",
            "--in-file",
            "tpl.yaml",
            "--out-file",
            "out.yaml",
            "--format",
            "yaml",
            "--allow-empty",
        ])
        .unwrap();
        assert!(matches!(
            inj.command,
            Command::Inject {
                allow_empty: true,
                ..
            }
        ));

        let run_cmd = Cli::try_parse_from([
            "dern",
            "run",
            "--vault",
            "Base",
            "--vault",
            "Prod",
            "--env-file",
            ".env",
            "--env",
            "API_KEY=dern://Prod/Stripe/key",
            "--no-masking",
            "--",
            "env",
        ])
        .unwrap();
        assert!(matches!(
            run_cmd.command,
            Command::Run {
                no_masking: true,
                ..
            }
        ));

        let audit_cmd = Cli::try_parse_from([
            "dern",
            "audit",
            "--online-breach",
            "--vault",
            "Personal",
            "--fail-on",
            "high",
            "--json",
        ])
        .unwrap();
        assert!(audit_cmd.json);
        assert!(matches!(audit_cmd.command, Command::Audit(_)));

        assert!(matches!(
            Cli::try_parse_from([
                "dern",
                "import",
                "vault.kdbx",
                "--keyfile",
                "db.key",
                "--on-conflict",
                "rename",
                "--dry-run"
            ])
            .unwrap()
            .command,
            Command::Import(_)
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "dern",
                "export",
                "--out-file",
                "backup.dern-backup",
                "--format",
                "dern-backup"
            ])
            .unwrap()
            .command,
            Command::Export(_)
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "dern", "plugin", "init", "aws", "--vault", "Personal", "--item", "AWS"
            ])
            .unwrap()
            .command,
            Command::Plugin(crate::commands::plugin::PluginCommand::Init { .. })
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "plugin", "run", "gh", "--", "pr", "list"])
                .unwrap()
                .command,
            Command::Plugin(crate::commands::plugin::PluginCommand::Run { .. })
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "item", "totp", "Personal", "GitHub", "--watch"])
                .unwrap()
                .command,
            Command::Item(ItemCommand::Totp { watch: true, .. })
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "dern",
                "item",
                "generate",
                "passphrase",
                "--words",
                "7",
                "--save",
                "MyPass"
            ])
            .unwrap()
            .command,
            Command::Item(ItemCommand::Generate(_))
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "dern",
                "item",
                "edit",
                "Personal",
                "GitHub",
                "--field",
                "username=alice",
                "--tag",
                "prod",
                "--favorite",
                "--editor"
            ])
            .unwrap()
            .command,
            Command::Item(ItemCommand::Edit(_))
        ));

        assert!(matches!(
            Cli::try_parse_from(["dern", "agent", "start", "--ssh-sock", "/tmp/ssh.sock"])
                .unwrap()
                .command,
            Command::Agent(crate::commands::agent::AgentCommand::Start {
                ssh_sock: Some(_),
                ..
            })
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "ssh-agent", "status"])
                .unwrap()
                .command,
            Command::SshAgent(crate::commands::ssh::SshAgentCommand::Status)
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "dern",
                "ssh-agent",
                "start",
                "--foreground",
                "--ssh-sock",
                "/tmp/ssh.sock",
                "--idle-ttl",
                "10m"
            ])
            .unwrap()
            .command,
            Command::SshAgent(crate::commands::ssh::SshAgentCommand::Start {
                foreground: true,
                ssh_sock: Some(_),
                ..
            })
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "ssh-agent", "list", "-L"])
                .unwrap()
                .command,
            Command::SshAgent(crate::commands::ssh::SshAgentCommand::List { public: true })
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "dern",
                "ssh-agent",
                "git-config",
                "Git Signing",
                "--principal",
                "alice@example.com",
                "--apply"
            ])
            .unwrap()
            .command,
            Command::SshAgent(crate::commands::ssh::SshAgentCommand::GitConfig { apply: true, .. })
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "ssh-agent", "sign-commit", "--hash", "sha256"])
                .unwrap()
                .command,
            Command::SshAgent(crate::commands::ssh::SshAgentCommand::SignCommit { .. })
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "travel", "mark-safe", "TravelSafe"])
                .unwrap()
                .command,
            Command::Travel(crate::commands::travel::TravelCommand::MarkSafe { .. })
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "travel", "set-safe", "TravelSafe", "--unsafe"])
                .unwrap()
                .command,
            Command::Travel(crate::commands::travel::TravelCommand::SetSafe {
                unsafe_flag: true,
                ..
            })
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "travel", "set-safe", "TravelSafe", "--safe=false"])
                .unwrap()
                .command,
            Command::Travel(crate::commands::travel::TravelCommand::SetSafe {
                safe: Some(false),
                ..
            })
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "travel", "enable"])
                .unwrap()
                .command,
            Command::Travel(crate::commands::travel::TravelCommand::Enable)
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "travel", "disable"])
                .unwrap()
                .command,
            Command::Travel(crate::commands::travel::TravelCommand::Disable)
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "travel", "status"])
                .unwrap()
                .command,
            Command::Travel(crate::commands::travel::TravelCommand::Status)
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "audit-log", "list", "Team", "--limit", "10"])
                .unwrap()
                .command,
            Command::AuditLog(crate::commands::audit_log::AuditLogCommand::List {
                limit: Some(10),
                ..
            })
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "audit-log", "verify", "Team"])
                .unwrap()
                .command,
            Command::AuditLog(crate::commands::audit_log::AuditLogCommand::Verify { .. })
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "dern",
                "audit-log",
                "export",
                "Team",
                "--out-file",
                "audit.jsonl"
            ])
            .unwrap()
            .command,
            Command::AuditLog(crate::commands::audit_log::AuditLogCommand::Export { .. })
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "dern",
                "recovery-share",
                "split",
                "--threshold",
                "2",
                "--total",
                "3"
            ])
            .unwrap()
            .command,
            Command::RecoveryShare(
                crate::commands::recovery_share::RecoveryShareCommand::Split {
                    threshold: 2,
                    total: 3,
                    ..
                }
            )
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "dern",
                "recovery-share",
                "reconstruct",
                "--share",
                "s1",
                "--share",
                "s2"
            ])
            .unwrap()
            .command,
            Command::RecoveryShare(
                crate::commands::recovery_share::RecoveryShareCommand::Reconstruct { .. }
            )
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "recovery-share", "combine", "s1", "s2"])
                .unwrap()
                .command,
            Command::RecoveryShare(
                crate::commands::recovery_share::RecoveryShareCommand::Reconstruct { .. }
            )
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "recovery-share", "verify", "dern-share:abc"])
                .unwrap()
                .command,
            Command::RecoveryShare(
                crate::commands::recovery_share::RecoveryShareCommand::Verify { .. }
            )
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "dern",
                "workload",
                "verify-jwt",
                "--jwks",
                "jwks.json",
                "--issuer",
                "https://iss.example",
                "--audience",
                "dern"
            ])
            .unwrap()
            .command,
            Command::Workload(crate::commands::workload::WorkloadCommand::VerifyJwt { .. })
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "dern",
                "workload",
                "verify-oidc",
                "--jwks",
                "jwks.json",
                "--issuer",
                "https://iss.example",
                "--audience",
                "dern"
            ])
            .unwrap()
            .command,
            Command::Workload(crate::commands::workload::WorkloadCommand::VerifyJwt { .. })
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "dern",
                "workload",
                "k8s-manifest",
                "--namespace",
                "prod",
                "--target-secret-name",
                "app-secret",
                "--vault",
                "Prod",
                "--provider-url",
                "https://dern.internal/secrets",
                "--service-account",
                "app-sa"
            ])
            .unwrap()
            .command,
            Command::Workload(crate::commands::workload::WorkloadCommand::K8sManifest { .. })
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "account", "purge-pds", "--dry-run"])
                .unwrap()
                .command,
            Command::Account(crate::commands::account::AccountCommand::PurgePds {
                dry_run: true,
                ..
            })
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "dern",
                "account",
                "purge-pds",
                "--handle",
                "alice.test",
                "--pds",
                "http://127.0.0.1:2583",
                "--password",
                "pw",
                "--plc",
                "http://127.0.0.1:2582",
                "--keep-local",
                "--confirm",
                "did:plc:aliceaaaaaaaaaaaaaaaaaaa",
            ])
            .unwrap()
            .command,
            Command::Account(crate::commands::account::AccountCommand::PurgePds {
                dry_run: false,
                keep_local: true,
                confirm: Some(_),
                ..
            })
        ));
        assert!(matches!(
            Cli::try_parse_from(["dern", "agent", "start", "--web-bridge"])
                .unwrap()
                .command,
            Command::Agent(crate::commands::agent::AgentCommand::Start {
                web_bridge: Some(0),
                ..
            })
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "dern",
                "agent",
                "start",
                "--web-bridge",
                "8787",
                "--web-origin",
                "http://localhost:8080",
            ])
            .unwrap()
            .command,
            Command::Agent(crate::commands::agent::AgentCommand::Start {
                web_bridge: Some(8787),
                ..
            })
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "dern",
                "agent",
                "start",
                "--web-bridge",
                "--foreground",
                "--web-bridge-port",
                "8788",
            ])
            .unwrap()
            .command,
            Command::Agent(crate::commands::agent::AgentCommand::Start {
                foreground: true,
                web_bridge: Some(0),
                web_bridge_port: Some(8788),
                ..
            })
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "dern",
                "passkey",
                "export-cxf",
                "--out",
                "p.cxf.json",
                "--acknowledge-risk",
            ])
            .unwrap()
            .command,
            Command::Passkey(crate::commands::passkey::PasskeyCommand::ExportCxf {
                acknowledge_risk: true,
                ..
            })
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "dern",
                "export",
                "--out-file",
                "p.cxf.json",
                "--format",
                "cxf",
                "--acknowledge-risk",
            ])
            .unwrap()
            .command,
            Command::Export(_)
        ));
        assert!(matches!(
            Cli::try_parse_from([
                "dern",
                "item",
                "generate",
                "ssh",
                "--ssh-algorithm",
                "ssh-mldsa44-ed25519",
            ])
            .unwrap()
            .command,
            Command::Item(ItemCommand::Generate(_))
        ));
    }

    #[test]
    fn shell_completions_cover_all_top_level_commands() {
        use clap::CommandFactory as _;
        let cmd = Cli::command();
        for shell in [
            crate::completions::CompletionShell::Bash,
            crate::completions::CompletionShell::Zsh,
            crate::completions::CompletionShell::Fish,
            crate::completions::CompletionShell::Powershell,
        ] {
            let script = crate::completions::render(&cmd, shell);
            for kw in [
                "read",
                "inject",
                "audit",
                "import",
                "export",
                "plugin",
                "completions",
                "ssh-agent",
                "travel",
                "audit-log",
                "recovery-share",
                "workload",
                "set-safe",
                "combine",
                "verify-oidc",
                "purge-pds",
                "web-bridge",
            ] {
                assert!(script.contains(kw), "{shell:?} script missing {kw}");
            }
        }
    }
}
