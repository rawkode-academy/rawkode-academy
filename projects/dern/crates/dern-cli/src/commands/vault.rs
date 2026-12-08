//! `dern vault ...`: creating, listing and sharing vaults.

use anyhow::Result;
use clap::Subcommand;
use dern_core::engine::PERSONAL_SKEY;
use dern_core::membership::Role;
use dern_core::ports::{Clock as _, SpacePolicy, SystemClock};
use dern_core::vault::VaultRef;

use crate::context::{
    Ctx, DernEngine, authority_anchor_with_dns, confirm_account_with_dns, parse_duration,
    print_join, print_warnings, resolve_account, resolve_vault, sanitize_terminal,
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
        /// Verify the owner's root anchor against `_dern.<handle>` DNS TXT
        /// records before prompting.
        #[arg(long)]
        dns_trust: bool,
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
        /// Verify the recipient's root anchor against `_dern.<handle>` DNS TXT
        /// records before prompting.
        #[arg(long)]
        dns_trust: bool,
    },
    /// Remove members whose time is up, rotating keys. Run it from cron.
    Sweep {
        /// Vault name or reference; every vault this account owns if absent.
        vault: Option<String>,
        /// Also rotate owned vaults that have revoked-device alerts, and print
        /// owner alerts across shared vaults.
        #[arg(long)]
        auto: bool,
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
        VaultCommand::Join {
            vault,
            trust,
            dns_trust,
        } => {
            let vault = VaultRef::parse(&vault)?;
            let anchor =
                authority_anchor_with_dns(&engine, &vault, trust.as_deref(), dns_trust).await?;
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
            dns_trust,
        } => {
            share(
                &engine,
                &vault,
                &account,
                &role,
                ttl.as_deref(),
                yes,
                dns_trust,
            )
            .await?;
        }
        VaultCommand::Sweep { vault, auto } => return sweep(&engine, vault, auto).await,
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
    dns_trust: bool,
) -> Result<()> {
    let vault = resolve_vault(engine, vault).await?;
    let did = resolve_account(engine, account).await?;
    confirm_account_with_dns(engine, &did, Some(account), yes, dns_trust).await?;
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

async fn sweep(engine: &DernEngine, vault: Option<String>, auto: bool) -> Result<i32> {
    let target_vaults = match vault {
        Some(v) => vec![resolve_vault(engine, &v).await?],
        None => engine.list_vaults().await?,
    };
    let me = &engine.identity().did;
    let mut failed = false;
    for v in target_vaults {
        if v.authority() != me {
            if auto
                && let Ok(view) = engine.open_vault(&v).await
                && (!view.expired_grants.is_empty() || !view.revocation_alerts.is_empty())
            {
                eprintln!(
                    "alert: shared vault {} (owner {}) has {} expired grant(s) and {} revocation alert(s); ask the owner to run `dern vault sweep --auto`",
                    sanitize_terminal(v.as_str()),
                    sanitize_terminal(v.authority()),
                    view.expired_grants.len(),
                    view.revocation_alerts.len()
                );
            }
            continue;
        }
        if auto {
            match engine.sweep_auto(&v).await {
                Ok(out) => {
                    if !out.removed.is_empty() {
                        let clean: Vec<String> =
                            out.removed.iter().map(|s| sanitize_terminal(s)).collect();
                        println!(
                            "{}: removed {}",
                            sanitize_terminal(v.as_str()),
                            clean.join(", ")
                        );
                    }
                    if out.rotated_for_revocations {
                        println!(
                            "{}: rotated to epoch {} due to revoked member device alert(s)",
                            sanitize_terminal(v.as_str()),
                            out.new_epoch.unwrap_or_default()
                        );
                    }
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
        } else {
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
    }
    Ok(i32::from(failed))
}
