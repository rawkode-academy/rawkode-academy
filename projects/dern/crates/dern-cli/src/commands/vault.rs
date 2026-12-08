//! `dern vault ...`: creating, listing and sharing vaults.

use anyhow::Result;
use clap::Subcommand;
use dern_core::engine::PERSONAL_SKEY;
use dern_core::membership::Role;
use dern_core::ports::{Clock as _, SpacePolicy, SystemClock};
use dern_core::vault::VaultRef;

use crate::context::{
    Ctx, DernEngine, authority_anchor, confirm_account, parse_duration, print_join, print_warnings,
    resolve_account, resolve_vault, sanitize_terminal,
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
    /// Open a vault someone shared with you, by its reference. The first
    /// time, its owner's fingerprint must be confirmed.
    Join {
        /// `at:space/...` reference from the owner.
        vault: String,
        /// The owner's `<did>#<fingerprint>` from `dern anchor`, checked out
        /// of band. Without it, the fingerprint is shown and you are asked.
        #[arg(long)]
        trust: Option<String>,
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
            println!("Run `dern pull` to edit its config.");
        }
        VaultCommand::List => list_vaults(&engine).await?,
        VaultCommand::Join { vault, trust } => {
            let vault = VaultRef::parse(&vault)?;
            let anchor = authority_anchor(&engine, &vault, trust.as_deref()).await?;
            let view = engine.join_vault(&vault, anchor.as_ref()).await?;
            println!(
                "Joined \"{}\" ({} item(s)).",
                sanitize_terminal(&view.name),
                view.items().len()
            );
            print_warnings(&view.warnings);
        }
        VaultCommand::Members { vault } => members(&engine, &vault).await?,
        VaultCommand::Share {
            vault,
            account,
            role,
            ttl,
            yes,
        } => share(&engine, &vault, &account, &role, ttl.as_deref(), yes).await?,
        VaultCommand::Sweep { vault } => return sweep(&engine, vault).await,
        VaultCommand::Unshare { vault, account } => {
            let vault = resolve_vault(&engine, &vault).await?;
            let did = resolve_account(&engine, &account).await?;
            let epoch = engine.unshare(&vault, &did).await?;
            println!(
                "Removed {}; key rotated to epoch {epoch}.",
                sanitize_terminal(&did)
            );
            println!("Items they could read are flagged: rotate those secrets at their source.");
        }
        VaultCommand::Rotate { vault } => {
            let vault = resolve_vault(&engine, &vault).await?;
            println!("Rotated to epoch {}.", engine.rotate(&vault).await?);
        }
    }
    Ok(0)
}

async fn list_vaults(engine: &DernEngine) -> Result<()> {
    let mut fatal = None;
    for vault in engine.list_vaults().await? {
        match engine.open_vault(&vault).await {
            Ok(view) => {
                println!(
                    "{:<20} epoch {:<3} {} item(s)  {}",
                    sanitize_terminal(&view.name),
                    view.epoch(),
                    view.items().len(),
                    sanitize_terminal(vault.as_str())
                );
                print_warnings(&view.warnings);
            }
            Err(e @ (dern_core::Error::Rollback(_) | dern_core::Error::RootKeyChanged { .. })) => {
                eprintln!(
                    "{:<20} {}  {}",
                    "(unreadable)",
                    sanitize_terminal(&e.to_string()),
                    sanitize_terminal(vault.as_str())
                );
                if fatal.is_none() {
                    fatal = Some(e);
                }
            }
            Err(e) => println!(
                "{:<20} {}  {}",
                "(unreadable)",
                sanitize_terminal(&e.to_string()),
                sanitize_terminal(vault.as_str())
            ),
        }
    }
    if let Some(e) = fatal {
        return Err(e.into());
    }
    Ok(())
}

async fn members(engine: &DernEngine, vault: &str) -> Result<()> {
    let view = engine
        .open_vault(&resolve_vault(engine, vault).await?)
        .await?;
    let expiries = view.log.expiries();
    let now = SystemClock.now();
    for (did, role) in view.log.members() {
        let until = expiries.get(&did).map_or_else(String::new, |at| {
            if *at <= now {
                "  (expired; `dern vault sweep`)".to_owned()
            } else {
                format!("  (for {}s more)", at - now)
            }
        });
        let unconfirmed = if engine.is_confirmed(&did).await? || did == engine.identity().did {
            ""
        } else {
            "  (fingerprint not confirmed)"
        };
        println!(
            "{}  {}{until}{unconfirmed}",
            sanitize_terminal(&did),
            role.as_str()
        );
    }
    print_warnings(&view.warnings);
    Ok(())
}

async fn share(
    engine: &DernEngine,
    vault: &str,
    account: &str,
    role: &str,
    ttl: Option<&str>,
    yes: bool,
) -> Result<()> {
    let vault = resolve_vault(engine, vault).await?;
    let did = resolve_account(engine, account).await?;
    confirm_account(engine, &did, yes).await?;
    let expires = ttl
        .map(parse_duration)
        .transpose()?
        .map(|secs| SystemClock.now().saturating_add(secs));
    engine
        .share(&vault, &did, Role::parse(role)?, expires)
        .await?;
    print_join(
        engine,
        &format!("Shared with {}.", sanitize_terminal(&did)),
        &vault,
    )
    .await?;
    if expires.is_some() {
        println!("Access ends at the first `dern vault sweep` after it expires.");
    }
    Ok(())
}

/// New vaults start with the personal vault's types, so items can move
/// between them.
async fn copy_personal_config(engine: &DernEngine, vault: &VaultRef) -> Result<()> {
    let personal = VaultRef::parse(&format!(
        "at:space/{}/{}/{PERSONAL_SKEY}",
        engine.identity().did,
        dern_core::nsid::VAULT_SPACE
    ))?;
    if let Some(cfg) = DernEngine::config_of(&engine.open_vault(&personal).await?) {
        engine.put_config(vault, cfg.module, None).await?;
    }
    Ok(())
}

async fn sweep(engine: &DernEngine, vault: Option<String>) -> Result<i32> {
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
            Ok(removed) => {
                let clean: Vec<String> = removed.iter().map(|s| sanitize_terminal(s)).collect();
                println!(
                    "{}: removed {}",
                    sanitize_terminal(v.as_str()),
                    clean.join(", ")
                );
            }
            Err(e) => {
                failed = true;
                eprintln!(
                    "{}: {}",
                    sanitize_terminal(v.as_str()),
                    sanitize_terminal(&e.to_string())
                );
            }
        }
    }
    Ok(i32::from(failed))
}
