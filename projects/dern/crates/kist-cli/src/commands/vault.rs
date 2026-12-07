//! `kist vault ...`: creating, listing and sharing vaults.

use anyhow::Result;
use clap::Subcommand;
use kist_core::engine::PERSONAL_SKEY;
use kist_core::membership::Role;
use kist_core::ports::{Clock as _, SpacePolicy, SystemClock};
use kist_core::vault::VaultRef;

use crate::context::{
    Ctx, KistEngine, confirm_account, parse_duration, resolve_account, resolve_vault,
};

/// Vault subcommands.
#[derive(Subcommand)]
pub enum VaultCommand {
    /// Create a vault.
    Create {
        /// Vault name.
        name: String,
        /// Make it personal (never shareable).
        #[arg(long)]
        personal: bool,
    },
    /// List vaults this device can open.
    List,
    /// Open a vault someone shared with you, by its reference.
    Join {
        /// `at:space/...` reference from the owner.
        vault: String,
    },
    /// Show a vault's members.
    Members {
        /// Vault name or reference.
        vault: String,
    },
    /// Share a vault with another account.
    Share {
        /// Vault name or reference.
        vault: String,
        /// Handle or DID.
        account: String,
        /// Role to grant. Lowering an existing role rotates the key.
        #[arg(long, default_value = "writer", value_parser = ["reader", "writer", "owner"])]
        role: String,
        /// Remove them after this long (`30m`, `12h`, `7d`), at the next sweep.
        #[arg(long)]
        ttl: Option<String>,
        /// Skip the fingerprint check for an account not seen before.
        #[arg(long)]
        yes: bool,
    },
    /// Remove members whose time is up, rotating keys. Run it from cron.
    Sweep {
        /// Vault name or reference; every vault this account owns if absent.
        vault: Option<String>,
    },
    /// Remove an account from a vault and rotate its key.
    Unshare {
        /// Vault name or reference.
        vault: String,
        /// Handle or DID.
        account: String,
    },
    /// Rotate a vault's key without changing members.
    Rotate {
        /// Vault name or reference.
        vault: String,
    },
}

/// Runs a vault subcommand.
pub async fn run(ctx: &Ctx, cmd: VaultCommand) -> Result<i32> {
    let (engine, _) = ctx.engine().await?;
    match cmd {
        VaultCommand::Create { name, personal } => {
            let policy = if personal {
                SpacePolicy::Personal
            } else {
                SpacePolicy::Members
            };
            let vault = engine.create_vault(&name, policy, None).await?;
            copy_personal_config(&engine, &vault).await?;
            println!("{vault}");
            println!("Run `kist pull` to edit its config.");
        }
        VaultCommand::List => {
            for vault in engine.list_vaults().await? {
                match engine.open_vault(&vault).await {
                    Ok(view) => println!(
                        "{:<20} epoch {:<3} {} item(s)  {vault}",
                        view.name,
                        view.epoch(),
                        view.items().len()
                    ),
                    Err(e) => println!("{:<20} {e}  {vault}", "(unreadable)"),
                }
            }
        }
        VaultCommand::Join { vault } => {
            let view = engine.open_vault(&VaultRef::parse(&vault)?).await?;
            println!("Joined {:?} ({} item(s)).", view.name, view.items().len());
        }
        VaultCommand::Members { vault } => {
            let view = engine
                .open_vault(&resolve_vault(&engine, &vault).await?)
                .await?;
            let expiries = view.log.expiries();
            let now = SystemClock.now();
            for (did, role) in view.log.members() {
                let until = expiries.get(&did).map_or_else(String::new, |at| {
                    if *at <= now {
                        "  (expired; `kist vault sweep`)".to_owned()
                    } else {
                        format!("  (for {}s more)", at - now)
                    }
                });
                println!("{did}  {}{until}", role.as_str());
            }
        }
        VaultCommand::Share {
            vault,
            account,
            role,
            ttl,
            yes,
        } => {
            let vault = resolve_vault(&engine, &vault).await?;
            let did = resolve_account(&engine, &account).await?;
            confirm_account(&engine, &did, yes).await?;
            let expires = ttl
                .map(|t| parse_duration(&t))
                .transpose()?
                .map(|secs| SystemClock.now().saturating_add(secs));
            engine
                .share(&vault, &did, Role::parse(&role)?, expires)
                .await?;
            println!("Shared with {did}. Send them this reference to join:\n  {vault}");
            if expires.is_some() {
                println!("Access ends at the first `kist vault sweep` after it expires.");
            }
        }
        VaultCommand::Sweep { vault } => return sweep(&engine, vault).await,
        VaultCommand::Unshare { vault, account } => {
            let vault = resolve_vault(&engine, &vault).await?;
            let did = resolve_account(&engine, &account).await?;
            let epoch = engine.unshare(&vault, &did).await?;
            println!("Removed {did}; key rotated to epoch {epoch}.");
            println!("Items they could read are flagged: rotate those secrets at their source.");
        }
        VaultCommand::Rotate { vault } => {
            let vault = resolve_vault(&engine, &vault).await?;
            println!("Rotated to epoch {}.", engine.rotate(&vault).await?);
        }
    }
    Ok(0)
}

/// New vaults start with the personal vault's types, so items can move
/// between them.
async fn copy_personal_config(engine: &KistEngine, vault: &VaultRef) -> Result<()> {
    let personal = VaultRef::parse(&format!(
        "at:space/{}/{}/{PERSONAL_SKEY}",
        engine.identity().did,
        kist_core::nsid::VAULT_SPACE
    ))?;
    if let Some(cfg) = KistEngine::config_of(&engine.open_vault(&personal).await?) {
        engine.put_config(vault, cfg.module, None).await?;
    }
    Ok(())
}

async fn sweep(engine: &KistEngine, vault: Option<String>) -> Result<i32> {
    let vaults = match vault {
        Some(v) => vec![resolve_vault(engine, &v).await?],
        None => engine
            .list_vaults()
            .await?
            .into_iter()
            .filter(|v| v.authority() == engine.identity().did)
            .collect(),
    };
    let mut failed = false;
    for v in vaults {
        match engine.sweep(&v).await {
            Ok(removed) if removed.is_empty() => {}
            Ok(removed) => println!("{v}: removed {}", removed.join(", ")),
            Err(e) => {
                failed = true;
                eprintln!("{v}: {e}");
            }
        }
    }
    Ok(i32::from(failed))
}
