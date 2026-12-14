//! `dern audit-log ...`: signed, tamper-evident hash-chained team audit logs.

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::{Context as _, Result};
use clap::Subcommand;
use dern_core::audit_log::AuditAction;
use dern_core::encoding::hex;

use crate::context::{
    Ctx, print_json, print_warnings, resolve_vault, sanitize_terminal, write_private_atomic,
};

/// Signed team audit log subcommands (`dern audit-log ...`).
#[derive(Subcommand)]
pub enum AuditLogCommand {
    /// Fetch, verify, and list audit events for a vault.
    List {
        /// Vault name or reference.
        vault: String,
        /// Optional action filter (for example `itemAccessed`, `memberAdded`, `keyRotated`).
        #[arg(long)]
        action: Option<String>,
        /// Show at most the last `N` events.
        #[arg(long)]
        limit: Option<usize>,
    },
    /// Verify sequence continuity, SHA-256 hash chain, and ML-DSA-65 signatures,
    /// reporting entries left off the chain as warnings.
    Verify {
        /// Vault name or reference.
        vault: String,
    },
    /// Verify and export the vault's audit log as SIEM-compatible JSONL.
    Export {
        /// Vault name or reference.
        vault: String,
        /// Optional output file path (written atomically with mode 0600). Writes stdout if omitted.
        #[arg(long = "out-file", short = 'o')]
        out_file: Option<PathBuf>,
    },
    /// Accept the vault's audit log as it now stands after a reported
    /// rollback (an entry this device verified before was deleted) has been
    /// looked into, so list, verify and export work again.
    ResetHead {
        /// Vault name or reference.
        vault: String,
    },
    /// Append a signed, hash-chained audit event to a vault's audit log.
    Append {
        /// Vault name or reference.
        vault: String,
        /// Action kind (`itemAccessed`, `itemExported`, `memberAdded`, `memberRevoked`, `keyRotated`, `travelModeChanged`, `recoveryShareIssued`, `workloadIssued`).
        action: String,
        /// Optional non-secret target identifier (item ID, member DID, etc.).
        #[arg(long)]
        target: Option<String>,
        /// Optional non-secret metadata key/value (`KEY=VALUE`, repeatable).
        #[arg(long = "meta")]
        metadata: Vec<String>,
    },
}

/// Runs `dern audit-log ...`.
pub async fn run(ctx: &Ctx, cmd: AuditLogCommand) -> Result<i32> {
    let (engine, _) = ctx.engine().await?;
    match cmd {
        AuditLogCommand::List {
            vault,
            action,
            limit,
        } => list_events(ctx, &engine, &vault, action.as_deref(), limit).await,
        AuditLogCommand::Verify { vault } => verify_chain(ctx, &engine, &vault).await,
        AuditLogCommand::Export { vault, out_file } => {
            export_chain(ctx, &engine, &vault, out_file.as_deref()).await
        }
        AuditLogCommand::ResetHead { vault } => reset_head(ctx, &engine, &vault).await,
        AuditLogCommand::Append {
            vault,
            action,
            target,
            metadata,
        } => append_event(ctx, &engine, &vault, &action, target.as_deref(), &metadata).await,
    }
}

async fn list_events(
    ctx: &Ctx,
    engine: &crate::context::DernEngine,
    vault: &str,
    action: Option<&str>,
    limit: Option<usize>,
) -> Result<i32> {
    let filter_action = action.map(AuditAction::parse).transpose()?;
    let vref = resolve_vault(engine, vault).await?;
    let chain = engine.audit_log(&vref).await?;
    print_warnings(chain.warnings());
    let mut entries: Vec<_> = chain
        .entries()
        .iter()
        .filter(|e| filter_action.is_none_or(|a| e.action == a))
        .collect();
    if let Some(n) = limit
        && entries.len() > n
    {
        entries = entries.split_off(entries.len() - n);
    }

    if ctx.is_json() {
        let records: Vec<serde_json::Value> = entries
            .iter()
            .map(|e| serde_json::to_value(e.to_siem_record()))
            .collect::<std::result::Result<_, _>>()?;
        print_json(&serde_json::Value::Array(records))?;
        return Ok(0);
    }

    if entries.is_empty() {
        println!(
            "No verified audit entries in {}.",
            sanitize_terminal(vref.as_str())
        );
        return Ok(0);
    }
    for e in entries {
        let target_str = e
            .target
            .as_deref()
            .map_or_default(|t| format!("  target={}", sanitize_terminal(t)));
        let hash_hex = hex(&e.entry_hash());
        let short_hash = &hash_hex[..16.min(hash_hex.len())];
        println!(
            "#{:<4} {}  {:<20}  by={} ({})  hash={short_hash}{target_str}",
            e.seq,
            e.timestamp,
            e.action.as_str(),
            sanitize_terminal(&e.actor.did),
            sanitize_terminal(&e.actor.device.0),
        );
    }
    Ok(0)
}

async fn verify_chain(ctx: &Ctx, engine: &crate::context::DernEngine, vault: &str) -> Result<i32> {
    let vref = resolve_vault(engine, vault).await?;
    let chain = engine.audit_log(&vref).await?;
    print_warnings(chain.warnings());
    let head_hash = chain.head_hash().map(|h| hex(&h));
    let head_seq = chain.head().map(|e| e.seq);
    if ctx.is_json() {
        print_json(&serde_json::json!({
            "verified": true,
            "vault": chain.vault(),
            "entryCount": chain.len(),
            "headSeq": head_seq,
            "headHash": head_hash,
            "warnings": chain.warnings(),
        }))?;
    } else {
        println!(
            "Verified {} audit entry(ies) for {} (head seq={:?}, hash={}).",
            chain.len(),
            sanitize_terminal(chain.vault()),
            head_seq,
            head_hash.as_deref().unwrap_or("-"),
        );
    }
    Ok(0)
}

async fn export_chain(
    ctx: &Ctx,
    engine: &crate::context::DernEngine,
    vault: &str,
    out_file: Option<&std::path::Path>,
) -> Result<i32> {
    let vref = resolve_vault(engine, vault).await?;
    let chain = engine.audit_log(&vref).await?;
    print_warnings(chain.warnings());
    let jsonl = chain.to_jsonl();
    if let Some(path) = out_file {
        write_private_atomic(path, jsonl.as_bytes())?;
        let line_count = jsonl.lines().count();
        if ctx.is_json() {
            print_json(&serde_json::json!({
                "vault": vref.as_str(),
                "outFile": path.display().to_string(),
                "entries": line_count,
                "bytes": jsonl.len(),
            }))?;
        } else {
            println!(
                "Exported {line_count} audit entry(ies) as SIEM JSONL to {} (0600).",
                path.display()
            );
        }
    } else if ctx.is_json() {
        let records: Vec<serde_json::Value> = jsonl
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(serde_json::from_str)
            .collect::<std::result::Result<_, _>>()?;
        print_json(&serde_json::Value::Array(records))?;
    } else {
        print!("{jsonl}");
    }
    Ok(0)
}

async fn reset_head(ctx: &Ctx, engine: &crate::context::DernEngine, vault: &str) -> Result<i32> {
    let vref = resolve_vault(engine, vault).await?;
    let chain = engine.reset_audit_head(&vref).await?;
    print_warnings(chain.warnings());
    let head_hash = chain.head_hash().map(|h| hex(&h));
    let head_seq = chain.head().map(|e| e.seq);
    if ctx.is_json() {
        print_json(&serde_json::json!({
            "vault": chain.vault(),
            "entryCount": chain.len(),
            "headSeq": head_seq,
            "headHash": head_hash,
            "warnings": chain.warnings(),
        }))?;
    } else {
        println!(
            "Accepted {} audit entry(ies) for {} as they now stand (head seq={:?}, hash={}).",
            chain.len(),
            sanitize_terminal(chain.vault()),
            head_seq,
            head_hash.as_deref().unwrap_or("-"),
        );
    }
    Ok(0)
}

async fn append_event(
    ctx: &Ctx,
    engine: &crate::context::DernEngine,
    vault: &str,
    action: &str,
    target: Option<&str>,
    metadata: &[String],
) -> Result<i32> {
    let parsed_action = AuditAction::parse(action)?;
    let mut meta_map = BTreeMap::new();
    for entry in metadata {
        let (k, v) = entry.split_once('=').with_context(|| {
            format!("--meta {:?} must be `KEY=VALUE`", sanitize_terminal(entry))
        })?;
        meta_map.insert(k.to_owned(), v.to_owned());
    }
    let vref = resolve_vault(engine, vault).await?;
    let entry = engine
        .append_audit_event(&vref, parsed_action, target, meta_map)
        .await?;
    if ctx.is_json() {
        print_json(&serde_json::to_value(entry.to_siem_record())?)?;
    } else {
        println!(
            "Appended audit event #{} ({}) to {} (hash={}).",
            entry.seq,
            entry.action.as_str(),
            sanitize_terminal(&entry.vault),
            hex(&entry.entry_hash()),
        );
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use dern_core::audit_log::AuditAction;
    use dern_core::engine::{Engine, PERSONAL_SKEY};
    use dern_core::nsid;
    use dern_core::ports::SystemClock;
    use dern_core::ports::memory::{MemoryNetwork, MemoryTrust};
    use dern_core::vault::VaultRef;

    #[tokio::test]
    async fn audit_log_append_verify_and_siem_jsonl_export_work() {
        let net = MemoryNetwork::new();
        let (engine, _) = Engine::test_account(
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

        let e0 = engine
            .append_audit_event(
                &personal,
                AuditAction::ItemAccessed,
                Some("item-1"),
                BTreeMap::from([("client".into(), "cli".into())]),
            )
            .await
            .unwrap();
        let e1 = engine
            .append_audit_event(&personal, AuditAction::KeyRotated, None, BTreeMap::new())
            .await
            .unwrap();
        assert_eq!(e0.seq, 0);
        assert_eq!(e1.seq, 1);

        let chain = engine.audit_log(&personal).await.unwrap();
        assert_eq!(chain.len(), 2);
        let jsonl = engine.export_audit_jsonl(&personal).await.unwrap();
        let lines: Vec<_> = jsonl.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains("academy.rawkode.dern.audit/v1"));
        assert!(lines[1].contains("keyRotated"));
    }
}
