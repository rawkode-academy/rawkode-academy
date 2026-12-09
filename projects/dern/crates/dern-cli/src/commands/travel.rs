//! `dern travel ...`: Travel Mode per-device vault scoping and local cache purging.

use std::collections::BTreeSet;

use anyhow::Result;
use clap::Subcommand;
use dern_core::ports::TrustStore as _;
use dern_core::vault::VaultRef;

use crate::context::{Ctx, print_json, resolve_vault, sanitize_terminal};

/// Travel Mode subcommands (`dern travel ...`).
#[derive(Subcommand)]
pub enum TravelCommand {
    /// Show whether Travel Mode is active and which vaults are marked safe for travel.
    Status,
    /// Enable Travel Mode on this device and immediately purge all excluded vault state.
    Enable,
    /// Disable Travel Mode on this device and re-sync vaults from the network.
    Disable,
    /// Mark a vault as safe for travel (`safe_for_travel = true`).
    #[command(name = "mark-safe")]
    MarkSafe {
        /// Vault name or reference.
        vault: String,
    },
    /// Mark a vault as unsafe for travel (`safe_for_travel = false`).
    #[command(name = "mark-unsafe")]
    MarkUnsafe {
        /// Vault name or reference.
        vault: String,
    },
    /// Set whether a vault is safe for travel (`true` by default, or pass `false` / `--unsafe`).
    #[command(name = "set-safe")]
    SetSafe {
        /// Vault name or reference.
        vault: String,
        /// Optional `true`/`false` safe flag (defaults to `true`).
        #[arg(value_name = "SAFE")]
        safe_pos: Option<bool>,
        /// Explicitly set safe status (`--safe` or `--safe=false`).
        #[arg(long, num_args = 0..=1, default_missing_value = "true", conflicts_with = "safe_pos")]
        safe: Option<bool>,
        /// Mark the vault as unsafe for travel (`safe_for_travel = false`).
        #[arg(long = "unsafe", conflicts_with_all = ["safe", "safe_pos"])]
        unsafe_flag: bool,
    },
}

/// Runs `dern travel ...`.
pub async fn run(ctx: &Ctx, cmd: TravelCommand) -> Result<i32> {
    let (engine, _) = ctx.engine().await?;
    match cmd {
        TravelCommand::Status => show_status(&engine, ctx.is_json()).await,
        TravelCommand::Enable => enable_travel(&engine, ctx.is_json()).await,
        TravelCommand::Disable => disable_travel(&engine, ctx.is_json()).await,
        TravelCommand::MarkSafe { vault } => {
            set_vault_safe(&engine, ctx.is_json(), &vault, true).await
        }
        TravelCommand::MarkUnsafe { vault } => {
            set_vault_safe(&engine, ctx.is_json(), &vault, false).await
        }
        TravelCommand::SetSafe {
            vault,
            safe_pos,
            safe,
            unsafe_flag,
        } => {
            let effective = if unsafe_flag {
                false
            } else {
                safe.or(safe_pos).unwrap_or(true)
            };
            set_vault_safe(&engine, ctx.is_json(), &vault, effective).await
        }
    }
}

async fn show_status(engine: &crate::context::DernEngine, json: bool) -> Result<i32> {
    let state = engine.travel_status().await?;
    let mut known: BTreeSet<VaultRef> = engine
        .trust()
        .known_vaults()
        .await
        .unwrap_or_default()
        .into_iter()
        .collect();
    if let Ok(listed) = engine.list_vaults().await {
        known.extend(listed);
    }
    if json {
        let vaults: Vec<serde_json::Value> = known
            .iter()
            .map(|v| {
                serde_json::json!({
                    "vault": v.as_str(),
                    "safeForTravel": state.policy.is_safe(v),
                    "accessible": state.is_vault_accessible(v),
                })
            })
            .collect();
        print_json(&serde_json::json!({
            "enabled": state.enabled,
            "updatedAt": state.updated_at,
            "enabledAt": state.enabled_at,
            "safeVaults": state.policy.safe_vaults().iter().map(VaultRef::as_str).collect::<Vec<_>>(),
            "vaults": vaults,
        }))?;
        return Ok(0);
    }
    println!(
        "Travel Mode: {}",
        if state.enabled { "ENABLED" } else { "disabled" }
    );
    if let Some(ts) = state.enabled_at {
        println!("Enabled at:  {ts}");
    }
    println!("Updated at:  {}", state.updated_at);
    if known.is_empty() {
        println!("Known vaults: none");
    } else {
        println!("Vaults:");
        for v in known {
            let safe = if state.policy.is_safe(&v) {
                "safe"
            } else {
                "unsafe (purged while traveling)"
            };
            let access = if state.is_vault_accessible(&v) {
                "accessible"
            } else {
                "blocked"
            };
            println!("  {}  [{safe}, {access}]", sanitize_terminal(v.as_str()));
        }
    }
    Ok(0)
}

async fn enable_travel(engine: &crate::context::DernEngine, json: bool) -> Result<i32> {
    let report = engine.enable_travel_mode().await?;
    if json {
        print_json(&serde_json::to_value(&report)?)?;
    } else {
        println!(
            "Travel Mode ENABLED: retained {} safe vault(s), purged {} excluded vault(s) from local device cache.",
            report.retained_vaults.len(),
            report.purged_vaults.len(),
        );
        for v in &report.retained_vaults {
            println!("  retained: {}", sanitize_terminal(v.as_str()));
        }
        for v in &report.purged_vaults {
            println!("  purged:   {}", sanitize_terminal(v.as_str()));
        }
    }
    Ok(0)
}

async fn disable_travel(engine: &crate::context::DernEngine, json: bool) -> Result<i32> {
    let report = engine.disable_travel_mode().await?;
    if json {
        print_json(&serde_json::to_value(&report)?)?;
    } else {
        println!(
            "Travel Mode disabled: re-synced {} vault(s), {} failure(s).",
            report.synced_vaults.len(),
            report.failed_vaults.len(),
        );
        for v in &report.synced_vaults {
            println!("  synced: {}", sanitize_terminal(v.as_str()));
        }
        for (v, err) in &report.failed_vaults {
            eprintln!(
                "  failed: {} ({})",
                sanitize_terminal(v.as_str()),
                sanitize_terminal(err),
            );
        }
    }
    Ok(i32::from(!report.failed_vaults.is_empty()))
}

async fn set_vault_safe(
    engine: &crate::context::DernEngine,
    json: bool,
    vault: &str,
    safe: bool,
) -> Result<i32> {
    let vref = resolve_vault(engine, vault).await?;
    let state = engine.set_vault_safe_for_travel(&vref, safe).await?;
    if json {
        print_json(&serde_json::json!({
            "vault": vref.as_str(),
            "safeForTravel": safe,
            "travelModeEnabled": state.enabled,
        }))?;
    } else if safe {
        println!(
            "Marked {} as safe for travel.",
            sanitize_terminal(vref.as_str())
        );
    } else {
        println!(
            "Marked {} as unsafe for travel (excluded when Travel Mode is enabled).",
            sanitize_terminal(vref.as_str())
        );
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use dern_core::engine::{Engine, ItemInput, PERSONAL_SKEY};
    use dern_core::item::ItemType;
    use dern_core::nsid;
    use dern_core::ports::memory::{MemoryNetwork, MemoryTrust};
    use dern_core::ports::{SpacePolicy, SystemClock};
    use dern_core::vault::VaultRef;
    use std::collections::BTreeMap;

    #[tokio::test]
    async fn travel_mode_marks_purges_blocks_and_resyncs_cleanly() {
        let net = MemoryNetwork::new();
        let (engine, _) = Engine::init_account(
            net.client("did:plc:alice", "alice.test"),
            MemoryTrust::default(),
            SystemClock,
            "cli",
        )
        .await
        .unwrap();
        let personal = VaultRef::parse(&format!(
            "at:space/did:plc:alice/{}/{}",
            nsid::VAULT_SPACE,
            PERSONAL_SKEY
        ))
        .unwrap();
        let travel_safe = engine
            .create_vault("TravelSafe", SpacePolicy::Personal, None)
            .await
            .unwrap();
        engine
            .put_item(
                &personal,
                ItemInput {
                    name: "TopSecret".into(),
                    kind: ItemType::parse("#Secret").unwrap(),
                    fields: BTreeMap::from([("value".into(), "s".into())]),
                    notes: None,
                },
            )
            .await
            .unwrap();

        engine
            .set_vault_safe_for_travel(&travel_safe, true)
            .await
            .unwrap();
        let purge = engine.enable_travel_mode().await.unwrap();
        assert!(purge.state.enabled);
        assert!(purge.retained_vaults.contains(&travel_safe));
        assert!(purge.purged_vaults.contains(&personal));
        assert!(engine.open_vault(&travel_safe).await.is_ok());
        assert!(matches!(
            engine.open_vault(&personal).await.unwrap_err(),
            dern_core::Error::TravelModeActive { .. }
        ));

        let disable = engine.disable_travel_mode().await.unwrap();
        assert!(!disable.state.enabled);
        assert!(engine.open_vault(&personal).await.is_ok());
    }
}
