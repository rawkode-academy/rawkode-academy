//! `kist`: the command-line client.

mod commands;
mod context;

use clap::{Args, Parser, Subcommand};

/// Kist: a post-quantum, end-to-end encrypted password and secrets manager
/// that syncs and shares through atproto spaces.
#[derive(Parser)]
#[command(name = "kist", version, about)]
struct Cli {
    /// State directory.
    #[arg(long, env = "KIST_HOME", global = true)]
    home: Option<std::path::PathBuf>,
    #[command(subcommand)]
    command: Command,
}

/// How to sign in to the account's PDS.
#[derive(Args, Clone)]
pub struct LoginArgs {
    /// PDS base URL.
    #[arg(long, env = "KIST_PDS")]
    pub pds: String,
    /// Handle or DID.
    #[arg(long, env = "KIST_HANDLE")]
    pub handle: String,
    /// App password.
    #[arg(long, env = "KIST_APP_PASSWORD", hide_env_values = true)]
    pub password: String,
    /// PLC directory URL.
    #[arg(long, env = "KIST_PLC", default_value = "https://plc.directory")]
    pub plc: String,
}

#[derive(Subcommand)]
enum Command {
    /// Create Kist keys for an account and set up this device.
    Init {
        #[command(flatten)]
        login: LoginArgs,
        /// Name of this device.
        #[arg(long, default_value = "cli")]
        device_name: String,
    },
    /// Restore access on a new device from a recovery kit.
    Recover {
        #[command(flatten)]
        login: LoginArgs,
        /// The recovery kit, `KIST-xxxx-...`.
        #[arg(long, env = "KIST_RECOVERY_KIT", hide_env_values = true)]
        kit: String,
        /// Name of this device.
        #[arg(long, default_value = "cli")]
        device_name: String,
    },
    /// Show this account's trust anchor, for configuring machines.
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
    /// Run a command with a vault's `env` items as environment variables.
    Run {
        /// Vault name or reference.
        #[arg(long)]
        vault: String,
        /// Command and arguments.
        #[arg(trailing_var_arg = true, required = true)]
        command: Vec<String>,
    },
    /// Deliver secrets to machines.
    #[command(subcommand)]
    Machine(commands::machine::MachineCommand),
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();
    let ctx = context::Ctx::new(cli.home);
    let result = match cli.command {
        Command::Init { login, device_name } => {
            commands::account::init(&ctx, &login, &device_name).await
        }
        Command::Recover {
            login,
            kit,
            device_name,
        } => commands::account::recover(&ctx, &login, &kit, &device_name).await,
        Command::Anchor => commands::account::anchor(&ctx).await,
        Command::Device(cmd) => commands::device::run(&ctx, cmd).await,
        Command::Vault(cmd) => commands::vault::run(&ctx, cmd).await,
        Command::Item(cmd) => commands::item::run(&ctx, cmd).await,
        Command::Run { vault, command } => commands::item::exec(&ctx, &vault, &command).await,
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
