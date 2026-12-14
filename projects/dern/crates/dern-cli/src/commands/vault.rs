//! `dern vault ...`: creating, listing and sharing vaults.

use anyhow::Result;
use clap::Subcommand;
use dern_core::engine::PERSONAL_SKEY;
use dern_core::membership::Role;
use dern_core::ports::{Clock as _, SpacePolicy, SystemClock};
use dern_core::vault::VaultRef;

use crate::context::{
    Ctx, DernEngine, authority_anchor_with_dns, confirm_account_with_dns, parse_duration,
    print_join, print_json, print_warnings, resolve_account, resolve_vault, sanitize_terminal,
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
        /// Verify the owner's root anchor against the `_dern.<handle>` DNS
        /// TXT record of `--handle` before prompting.
        #[arg(long)]
        dns_trust: bool,
        /// The owner's handle, as you know it, for `--dns-trust`. Handles
        /// from their DID document are not used: whoever could swap the
        /// root could also list a domain of theirs there.
        #[arg(long, requires = "dns_trust")]
        handle: Option<String>,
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
    /// Prune superseded old-epoch records and expired tombstones past retention.
    Compact {
        /// Vault name or reference.
        vault: String,
        /// Minimum retention window for tombstones/blobs (e.g. `30d`, `7d`).
        #[arg(long, default_value = "30d")]
        retention: String,
    },
    /// Share a vault with an account and create an in-app invitation + deep link.
    Invite {
        /// Vault name or reference.
        vault: String,
        /// Recipient handle or DID.
        account: String,
        /// Role to grant.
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
    /// Print a `dern://join/<vault>#<fingerprint>` invite deep link for a vault.
    InviteLink {
        /// Vault name or reference.
        vault: String,
    },
    /// Join a vault from a `dern://join/<vault>#<fingerprint>` deep link.
    #[command(alias = "accept")]
    JoinLink {
        /// Invite deep link.
        link: String,
    },
    /// Discover pending shared vault invitations on the network.
    Invites,
}

/// Offline write outbox subcommands (`dern outbox ...`).
#[derive(Subcommand)]
pub enum OutboxCommand {
    /// List queued offline mutations waiting to sync.
    List {
        /// Restrict to one vault name or reference.
        #[arg(long)]
        vault: Option<String>,
    },
    /// Flush queued offline mutations using optimistic concurrency (`swapRecord`).
    Flush {
        /// Restrict flush to one vault name or reference.
        #[arg(long)]
        vault: Option<String>,
    },
}

/// Runs `dern outbox ...`.
pub async fn run_outbox(ctx: &Ctx, cmd: OutboxCommand) -> Result<i32> {
    let (engine, _) = ctx.engine().await?;
    match cmd {
        OutboxCommand::List { vault } => {
            let vault_ref = match vault {
                Some(v) => Some(resolve_vault(&engine, &v).await?),
                None => None,
            };
            let writes = engine.pending_writes(vault_ref.as_ref()).await?;
            if ctx.is_json() {
                let arr: Vec<serde_json::Value> = writes
                    .iter()
                    .map(|w| {
                        serde_json::json!({
                            "id": w.id,
                            "vault": w.vault.as_str(),
                            "itemId": w.item_id,
                            "createdAt": w.created_at,
                            "conflict": w.conflict,
                        })
                    })
                    .collect();
                print_json(&serde_json::Value::Array(arr))?;
            } else {
                for w in writes {
                    let conflict = w
                        .conflict
                        .as_deref()
                        .map_or_default(|c| format!("  [CONFLICT: {}]", sanitize_terminal(c)));
                    println!(
                        "{}  {}  item={}  created={}{conflict}",
                        sanitize_terminal(&w.id),
                        sanitize_terminal(w.vault.as_str()),
                        sanitize_terminal(&w.item_id),
                        w.created_at,
                    );
                }
            }
            Ok(0)
        }
        OutboxCommand::Flush { vault } => {
            let vault_ref = match vault {
                Some(v) => Some(resolve_vault(&engine, &v).await?),
                None => None,
            };
            let report = engine.flush_outbox(vault_ref.as_ref()).await?;
            if ctx.is_json() {
                let conflicts: Vec<serde_json::Value> = report
                    .conflicts
                    .iter()
                    .map(|c| {
                        serde_json::json!({
                            "writeId": c.write_id,
                            "itemId": c.item_id,
                            "reason": c.reason,
                        })
                    })
                    .collect();
                let deferred: Vec<serde_json::Value> = report
                    .deferred
                    .iter()
                    .map(|(id, why)| serde_json::json!({ "writeId": id, "reason": why }))
                    .collect();
                print_json(&serde_json::json!({
                    "synced": report.synced,
                    "conflicts": conflicts,
                    "deferred": deferred,
                }))?;
            } else {
                println!(
                    "Outbox flush: {} synced, {} conflict(s), {} deferred.",
                    report.synced.len(),
                    report.conflicts.len(),
                    report.deferred.len(),
                );
                for c in &report.conflicts {
                    eprintln!(
                        "conflict: {} ({}) -> {}",
                        sanitize_terminal(&c.write_id),
                        sanitize_terminal(&c.item_id),
                        sanitize_terminal(&c.reason),
                    );
                }
                for (id, why) in &report.deferred {
                    eprintln!(
                        "deferred: {} -> {}",
                        sanitize_terminal(id),
                        sanitize_terminal(why),
                    );
                }
            }
            Ok(i32::from(!report.conflicts.is_empty()))
        }
    }
}

/// Runs `dern sync`: syncs the encrypted personal account index, flushes any
/// queued offline outbox mutations, and refreshes all known vaults.
pub async fn run_sync(ctx: &Ctx) -> Result<i32> {
    let (engine, _) = ctx.engine().await?;
    let index = engine.sync_account_index().await?;
    let outbox = engine.flush_outbox(None).await?;
    let mut synced_vaults = 0usize;
    let mut failed = !outbox.conflicts.is_empty();
    let mut errors = Vec::new();
    for vault in engine.list_vaults().await? {
        match engine.open_vault(&vault).await {
            Ok(_) => synced_vaults += 1,
            Err(e) => {
                failed = true;
                errors.push((vault.as_str().to_owned(), e.to_string()));
                if !ctx.is_json() {
                    eprintln!(
                        "{}: {}",
                        sanitize_terminal(vault.as_str()),
                        sanitize_terminal(&e.to_string()),
                    );
                }
            }
        }
    }
    if ctx.is_json() {
        let errs: Vec<serde_json::Value> = errors
            .into_iter()
            .map(|(v, e)| serde_json::json!({ "vault": v, "error": e }))
            .collect();
        print_json(&serde_json::json!({
            "syncedVaults": synced_vaults,
            "indexedContacts": index.verified_contacts.len(),
            "outboxSynced": outbox.synced.len(),
            "outboxConflicts": outbox.conflicts.len(),
            "outboxDeferred": outbox.deferred.len(),
            "errors": errs,
        }))?;
    } else {
        println!(
            "Synced {synced_vaults} vault(s) ({} indexed contact(s)); outbox: {} synced, {} conflict(s), {} deferred.",
            index.verified_contacts.len(),
            outbox.synced.len(),
            outbox.conflicts.len(),
            outbox.deferred.len(),
        );
    }
    Ok(i32::from(failed))
}

/// Runs a vault subcommand.
#[allow(clippy::too_many_lines)] // flat subcommand dispatcher across vault lifecycle and sharing commands
pub async fn run(ctx: &Ctx, cmd: VaultCommand) -> Result<i32> {
    if matches!(cmd, VaultCommand::List)
        && let Some(mut client) = ctx.agent_session().await?
    {
        let vaults = client.list_vaults().await?;
        if ctx.is_json() {
            let arr: Vec<serde_json::Value> = vaults
                .iter()
                .map(serde_json::to_value)
                .collect::<std::result::Result<_, _>>()?;
            print_json(&serde_json::Value::Array(arr))?;
        } else {
            for v in vaults {
                println!(
                    "{:<20} epoch {:<3} {} item(s)  {}",
                    sanitize_terminal(&v.name),
                    v.epoch,
                    v.item_count,
                    sanitize_terminal(&v.vault)
                );
            }
        }
        return Ok(0);
    }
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
            if ctx.is_json() {
                print_json(&serde_json::json!({
                    "vault": vault.as_str(),
                    "name": name,
                    "personal": personal,
                }))?;
            } else {
                println!("{vault}");
                println!("Run `dern pull` to edit its config.");
            }
        }
        VaultCommand::List => list_vaults(&engine, ctx.is_json()).await?,
        VaultCommand::Join {
            vault,
            trust,
            dns_trust,
            handle,
        } => {
            let vault = VaultRef::parse(&vault)?;
            let anchor = authority_anchor_with_dns(
                &engine,
                &vault,
                trust.as_deref(),
                dns_trust,
                handle.as_deref(),
            )
            .await?;
            let view = engine.join_vault(&vault, anchor.as_ref()).await?;
            println!(
                "Joined \"{}\" ({} item(s)).",
                sanitize_terminal(&view.name),
                view.items().len()
            );
            print_warnings(&view.warnings);
        }
        VaultCommand::Members { vault } => members(&engine, &vault, ctx.is_json()).await?,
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
        VaultCommand::Compact { vault, retention } => {
            let vault = resolve_vault(&engine, &vault).await?;
            let retention_secs = parse_duration(&retention)?;
            let report = engine.compact_vault(&vault, retention_secs).await?;
            println!(
                "Compacted {}: {} envelope(s), {} old item version(s), {} expired tombstone(s), {} blob(s) pruned; {} writer tombstone(s) adopted.",
                sanitize_terminal(vault.as_str()),
                report.deleted_envelopes,
                report.deleted_item_versions,
                report.purged_tombstones,
                report.deleted_blobs,
                report.adopted_tombstones,
            );
        }
        VaultCommand::Invite {
            vault,
            account,
            role,
            ttl,
            yes,
            dns_trust,
        } => {
            let vault = resolve_vault(&engine, &vault).await?;
            let did = resolve_account(&engine, &account).await?;
            confirm_account_with_dns(&engine, &did, Some(&account), yes, dns_trust).await?;
            let expires = ttl
                .as_deref()
                .map(parse_duration)
                .transpose()?
                .map(|secs| SystemClock.now().saturating_add(secs));
            let inv = engine
                .create_invite(&vault, &did, Role::parse(&role)?, expires)
                .await?;
            println!(
                "Invited {} to \"{}\" ({}).",
                sanitize_terminal(&inv.recipient_did),
                sanitize_terminal(&inv.vault_name),
                inv.role.as_str(),
            );
            println!("{}", inv.link);
        }
        VaultCommand::InviteLink { vault } => {
            let vault = resolve_vault(&engine, &vault).await?;
            println!("{}", engine.create_invite_link(&vault).await?);
        }
        VaultCommand::JoinLink { link } => {
            let view = engine.accept_invite_link(&link).await?;
            println!(
                "Joined \"{}\" ({} item(s)).",
                sanitize_terminal(&view.name),
                view.items().len()
            );
            print_warnings(&view.warnings);
        }
        VaultCommand::Invites => {
            let invites = engine.discover_invites().await?;
            if ctx.is_json() {
                let arr: Vec<serde_json::Value> = invites
                    .iter()
                    .map(|inv| {
                        serde_json::json!({
                            "vault": inv.vault.as_str(),
                            "vaultName": inv.vault_name,
                            "authority": inv.authority,
                            "fingerprint": inv.fingerprint,
                            "confirmed": inv.confirmed,
                            "role": inv.role.map(Role::as_str),
                            "expiresAt": inv.expires_at,
                        })
                    })
                    .collect();
                print_json(&serde_json::Value::Array(arr))?;
            } else {
                for inv in invites {
                    let status = if inv.confirmed {
                        "confirmed"
                    } else {
                        "verify-fingerprint"
                    };
                    let name = inv.vault_name.as_deref().unwrap_or("(encrypted)");
                    println!(
                        "{}  {:<20}  authority={}  fp={}  [{status}]",
                        sanitize_terminal(inv.vault.as_str()),
                        sanitize_terminal(name),
                        sanitize_terminal(&inv.authority),
                        sanitize_terminal(&inv.fingerprint),
                    );
                }
            }
        }
    }
    Ok(0)
}

async fn list_vaults(engine: &DernEngine, json: bool) -> Result<()> {
    let mut fatal = None;
    let mut entries = Vec::new();
    for vault in engine.list_vaults().await? {
        match engine.open_vault(&vault).await {
            Ok(view) => {
                if json {
                    entries.push(serde_json::json!({
                        "vault": vault.as_str(),
                        "name": view.name,
                        "epoch": view.epoch(),
                        "itemCount": view.items().len(),
                        "warnings": view.warnings,
                    }));
                } else {
                    println!(
                        "{:<20} epoch {:<3} {} item(s)  {}",
                        sanitize_terminal(&view.name),
                        view.epoch(),
                        view.items().len(),
                        sanitize_terminal(vault.as_str())
                    );
                    print_warnings(&view.warnings);
                }
            }
            Err(e @ (dern_core::Error::Rollback(_) | dern_core::Error::RootKeyChanged { .. })) => {
                if json {
                    entries.push(serde_json::json!({
                        "vault": vault.as_str(),
                        "error": e.to_string(),
                    }));
                } else {
                    eprintln!(
                        "{:<20} {}  {}",
                        "(unreadable)",
                        sanitize_terminal(&e.to_string()),
                        sanitize_terminal(vault.as_str())
                    );
                }
                if fatal.is_none() {
                    fatal = Some(e);
                }
            }
            Err(e) => {
                if json {
                    entries.push(serde_json::json!({
                        "vault": vault.as_str(),
                        "error": e.to_string(),
                    }));
                } else {
                    println!(
                        "{:<20} {}  {}",
                        "(unreadable)",
                        sanitize_terminal(&e.to_string()),
                        sanitize_terminal(vault.as_str())
                    );
                }
            }
        }
    }
    if json {
        print_json(&serde_json::Value::Array(entries))?;
    }
    if let Some(e) = fatal {
        return Err(e.into());
    }
    Ok(())
}

async fn members(engine: &DernEngine, vault: &str, json: bool) -> Result<()> {
    let view = engine
        .open_vault(&resolve_vault(engine, vault).await?)
        .await?;
    let expiries = view.log.expiries();
    let now = SystemClock.now();
    if json {
        let mut arr = Vec::new();
        for (did, role) in view.log.members() {
            let expires_at = expiries.get(&did).copied();
            let confirmed = engine.is_confirmed(&did).await? || did == engine.identity().did;
            arr.push(serde_json::json!({
                "did": did,
                "role": role.as_str(),
                "expiresAt": expires_at,
                "expired": expires_at.is_some_and(|at| at <= now),
                "confirmed": confirmed,
            }));
        }
        print_json(&serde_json::Value::Array(arr))?;
    } else {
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
