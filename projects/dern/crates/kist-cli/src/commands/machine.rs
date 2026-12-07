//! `kist machine ...`: keys and sealed bundles for workloads.

use std::path::PathBuf;

use anyhow::{Context as _, Result};
use clap::Subcommand;
use kist_core::bundle::{self, Bundle, MachinePublic, TrustAnchor};
use kist_core::encoding::{b64, unb64};
use kist_core::keys::DeviceKeys;
use kist_core::ports::{Clock as _, SystemClock};

use crate::commands::item::spawn;
use crate::context::{Ctx, resolve_vault};

/// Machine subcommands.
#[derive(Subcommand)]
pub enum MachineCommand {
    /// Generate a machine key file and print its public key.
    Keygen {
        /// Where to write the private key (mode 0600).
        #[arg(long)]
        out: PathBuf,
    },
    /// Seal a vault's `env` items for one machine.
    Bundle {
        /// Vault name or reference.
        vault: String,
        /// The machine's `kist-machine:` public key.
        #[arg(long)]
        to: String,
        /// Lifetime in seconds.
        #[arg(long, default_value_t = 86_400)]
        ttl: u64,
        /// Output file.
        #[arg(long)]
        out: PathBuf,
    },
    /// On the machine: open a bundle and run a command with its variables.
    Run {
        /// Machine private key file.
        #[arg(long, env = "KIST_MACHINE_KEY")]
        key: PathBuf,
        /// Bundle file.
        #[arg(long, env = "KIST_BUNDLE")]
        bundle: PathBuf,
        /// Accepted issuer, `<did>#<fingerprint>` from `kist anchor`.
        #[arg(long, env = "KIST_TRUST_ANCHOR")]
        trust: String,
        /// Command and arguments.
        #[arg(trailing_var_arg = true, required = true)]
        command: Vec<String>,
    },
}

fn read_key(path: &PathBuf) -> Result<DeviceKeys> {
    let raw =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    Ok(DeviceKeys::import(&unb64(raw.trim())?)?)
}

/// Runs a machine subcommand.
pub async fn run(ctx: &Ctx, cmd: MachineCommand) -> Result<i32> {
    match cmd {
        MachineCommand::Keygen { out } => {
            let keys = DeviceKeys::generate();
            std::fs::write(&out, b64(&keys.export()))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                std::fs::set_permissions(&out, std::fs::Permissions::from_mode(0o600))?;
            }
            println!("{}", MachinePublic::of(&keys).encode());
        }
        MachineCommand::Bundle {
            vault,
            to,
            ttl,
            out,
        } => {
            let (engine, _) = ctx.engine().await?;
            let vault = resolve_vault(&engine, &vault).await?;
            let b = engine
                .seal_bundle(&vault, &MachinePublic::decode(&to)?, ttl)
                .await?;
            std::fs::write(&out, serde_json::to_vec_pretty(&b)?)?;
            println!("Wrote {} (expires in {ttl}s).", out.display());
        }
        MachineCommand::Run {
            key,
            bundle: path,
            trust,
            command,
        } => {
            let keys = read_key(&key)?;
            let b: Bundle = serde_json::from_slice(&std::fs::read(&path)?)?;
            let env = bundle::open(&b, &keys, &TrustAnchor::parse(&trust)?, SystemClock.now())?;
            return spawn(&env, &command);
        }
    }
    Ok(0)
}
