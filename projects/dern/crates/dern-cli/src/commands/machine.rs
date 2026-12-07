//! `dern machine ...`: keys and sealed bundles for workloads.

use std::path::PathBuf;

use anyhow::{Context as _, Result};
use clap::Subcommand;
use dern_core::bundle::{self, Bundle, DEFAULT_TTL, MachinePublic, ReplayGuard, TrustAnchor};
use dern_core::encoding::{b64, unb64};
use dern_core::keys::DeviceKeys;
use dern_core::ports::{Clock as _, SystemClock};

use crate::commands::item::spawn;
use crate::context::{Ctx, parse_duration, resolve_vault};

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
        /// The machine's `dern-machine:` public key.
        #[arg(long)]
        to: String,
        /// Lifetime (`90s`, `30m`, `12h`, up to `7d`). Machines cannot see
        /// revocations, so keep it short.
        #[arg(long)]
        ttl: Option<String>,
        /// Output file.
        #[arg(long)]
        out: PathBuf,
    },
    /// On the machine: open a bundle and run a command with its variables.
    Run {
        /// Machine private key file.
        #[arg(long, env = "DERN_MACHINE_KEY")]
        key: PathBuf,
        /// Bundle file.
        #[arg(long, env = "DERN_BUNDLE")]
        bundle: PathBuf,
        /// Accepted issuer, `<did>#<fingerprint>` from `dern anchor`.
        #[arg(long, env = "DERN_TRUST_ANCHOR")]
        trust: String,
        /// Replay state: the vault this machine is bound to and the newest
        /// bundle applied. Defaults to the key file with `.state` appended.
        #[arg(long, env = "DERN_MACHINE_STATE")]
        state: Option<PathBuf>,
        /// Start the command with only the bundle's variables and `PATH`,
        /// not the rest of this process's environment.
        #[arg(long)]
        clean: bool,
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
            write_private(&out, b64(&keys.export()).as_bytes())
                .with_context(|| format!("creating {}", out.display()))?;
            println!("{}", MachinePublic::of(&keys).encode());
        }
        MachineCommand::Bundle {
            vault,
            to,
            ttl,
            out,
        } => {
            let (engine, _) = ctx.engine().await?;
            let ttl = ttl.map_or(Ok(DEFAULT_TTL), |t| parse_duration(&t))?;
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
            state,
            clean,
            command,
        } => {
            let keys = read_key(&key)?;
            let state = state.unwrap_or_else(|| {
                let mut p = key.clone().into_os_string();
                p.push(".state");
                PathBuf::from(p)
            });
            let guard: ReplayGuard = match std::fs::read(&state) {
                Ok(raw) => serde_json::from_slice(&raw)
                    .with_context(|| format!("reading {}", state.display()))?,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => ReplayGuard::default(),
                Err(e) => return Err(e).with_context(|| format!("reading {}", state.display())),
            };
            let b: Bundle = serde_json::from_slice(&std::fs::read(&path)?)?;
            let (env, next) = bundle::open(
                &b,
                &keys,
                &TrustAnchor::parse(&trust)?,
                &guard,
                SystemClock.now(),
            )?;
            if next != guard {
                let tmp = state.with_extension("state.tmp");
                std::fs::write(&tmp, serde_json::to_vec(&next)?)?;
                std::fs::rename(&tmp, &state)?;
            }
            return spawn(&env, clean, &command);
        }
    }
    Ok(0)
}

/// Creates `path` for a secret: refuses to overwrite, and on Unix is
/// readable by the owner only from the moment it exists.
fn write_private(path: &PathBuf, contents: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        opts.mode(0o600);
    }
    let mut f = opts.open(path)?;
    f.write_all(contents)?;
    f.sync_all()
}

#[cfg(test)]
mod tests {
    use super::write_private;

    #[test]
    fn private_files_are_new_and_owner_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("key");
        write_private(&path, b"x").unwrap();
        assert!(write_private(&path, b"y").is_err(), "never overwrites");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }
}
