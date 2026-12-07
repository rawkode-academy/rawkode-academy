//! `kist vault ...`: creating, listing and sharing vaults.

use anyhow::Result;
use clap::Subcommand;
use kist_core::membership::Role;
use kist_core::ports::SpacePolicy;
use kist_core::vault::VaultRef;

use crate::context::{Ctx, resolve_account, resolve_vault};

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
        /// Role to grant.
        #[arg(long, default_value = "writer", value_parser = ["reader", "writer", "owner"])]
        role: String,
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
            println!("{vault}");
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
            for (did, role) in view.log.members() {
                println!("{did}  {}", role.as_str());
            }
        }
        VaultCommand::Share {
            vault,
            account,
            role,
        } => {
            let vault = resolve_vault(&engine, &vault).await?;
            let did = resolve_account(&engine, &account).await?;
            engine.share(&vault, &did, Role::parse(&role)?).await?;
            println!("Shared with {did}. Send them this reference to join:\n  {vault}");
        }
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
