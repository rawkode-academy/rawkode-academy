//! `dern`: the command-line client.

mod commands;
mod context;

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};

/// Dern: a post-quantum, end-to-end encrypted password and secrets manager
/// that syncs and shares through atproto spaces.
#[derive(Parser)]
#[command(name = "dern", version, about)]
struct Cli {
    /// State directory.
    #[arg(long, env = "DERN_HOME", global = true)]
    home: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

/// How to sign in to the account's PDS.
///
/// Without `--password`, Dern signs in with OAuth: it prints a link (and
/// tries to open it) where you approve Dern on your PDS. atproto spaces
/// refuse app passwords, so `--password` takes the account password and is
/// meant for test networks.
#[derive(Args, Clone)]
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
    },
    /// Set up this device from the recovery kit (`DERN_RECOVERY_KIT`, or
    /// asked for).
    Recover {
        #[command(flatten)]
        login: LoginArgs,
        /// Name of this device.
        #[arg(long, default_value = "cli")]
        device_name: String,
        /// Working copy directory for vault config.
        #[arg(long, default_value = "dern")]
        dir: PathBuf,
    },
    /// Sign this device in to its PDS again, for example when the OAuth
    /// session has ended (they last two weeks).
    Login {
        #[command(flatten)]
        login: LoginArgs,
    },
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
    /// Recovery kit checks.
    #[command(subcommand)]
    Kit(KitCommand),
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
    /// Run a command with a vault's environment.
    Run {
        /// Vault name or reference.
        #[arg(long)]
        vault: String,
        /// Start the command with only the vault's variables and `PATH`, not
        /// the rest of this shell's environment.
        #[arg(long)]
        clean: bool,
        /// Command and arguments.
        #[arg(trailing_var_arg = true, required = true)]
        command: Vec<String>,
    },
    /// Deliver secrets to machines.
    #[command(subcommand)]
    Machine(commands::machine::MachineCommand),
}

/// Recovery kit subcommands.
#[derive(Subcommand)]
enum KitCommand {
    /// Check that a recovery kit (`DERN_RECOVERY_KIT`, or asked for) belongs
    /// to this account.
    Verify,
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();
    let ctx = context::Ctx::new(cli.home);
    let result = match cli.command {
        Command::Init {
            login,
            device_name,
            dir,
            core_types,
        } => commands::account::init(&ctx, &login, &device_name, &dir, &core_types).await,
        Command::Recover {
            login,
            device_name,
            dir,
        } => commands::account::recover(&ctx, &login, &device_name, &dir).await,
        Command::Login { login } => commands::account::login(&ctx, &login).await,
        Command::Pull { dir, force } => commands::config::pull(&ctx, dir.as_deref(), force).await,
        Command::Push { dir } => commands::config::push(&ctx, dir.as_deref()).await,
        Command::Types => commands::config::types(),
        Command::Kit(KitCommand::Verify) => commands::account::kit_verify(&ctx).await,
        Command::Anchor => commands::account::anchor(&ctx).await,
        Command::Device(cmd) => commands::device::run(&ctx, cmd).await,
        Command::Vault(cmd) => commands::vault::run(&ctx, cmd).await,
        Command::Item(cmd) => commands::item::run(&ctx, cmd).await,
        Command::Run {
            vault,
            clean,
            command,
        } => commands::item::exec(&ctx, &vault, clean, &command).await,
        Command::Machine(cmd) => commands::machine::run(&ctx, cmd).await,
    };
    match result {
        Ok(code) => std::process::exit(code),
        Err(e) => {
            eprintln!("error: {e:#}");
            std::process::exit(1);
        }
    }
}
