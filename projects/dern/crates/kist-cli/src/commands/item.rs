//! `kist item ...` and `kist run`.

use std::collections::BTreeMap;

use anyhow::{Context as _, Result, bail};
use clap::Subcommand;
use kist_core::engine::ItemInput;
use kist_core::item::ItemType;
use kist_core::membership::Role;
use kist_core::ports::{Clock as _, SystemClock};

use crate::context::{Ctx, confirm_account, parse_duration, resolve_account, resolve_vault};

/// Item subcommands.
#[derive(Subcommand)]
pub enum ItemCommand {
    /// Create or update an item. It must satisfy the vault's config.
    Set {
        /// Vault name or reference.
        vault: String,
        /// Item name.
        name: String,
        /// Item type, a CUE definition such as `#Login` or `#Passport`.
        #[arg(long = "type", short = 't', default_value = "#Secret")]
        kind: String,
        /// Field as `key=value`; repeatable. `key=-` reads the value from stdin.
        #[arg(long = "field", short = 'f')]
        fields: Vec<String>,
        /// Notes.
        #[arg(long)]
        notes: Option<String>,
    },
    /// Print an item as evaluated against its type, or one field of it.
    Get {
        /// Vault name or reference.
        vault: String,
        /// Item name.
        name: String,
        /// Print only this field's value, derived fields included.
        #[arg(long)]
        field: Option<String>,
    },
    /// List items in a vault.
    List {
        /// Vault name or reference.
        vault: String,
    },
    /// Delete an item. Deleting a shared item's link deletes only the link.
    Rm {
        /// Vault name or reference.
        vault: String,
        /// Item name.
        name: String,
    },
    /// Share one item with another account. The item moves into its own
    /// vault, shared with them, and a link takes its place here.
    Share {
        /// Vault name or reference.
        vault: String,
        /// Item name.
        name: String,
        /// Handle or DID.
        account: String,
        /// Role to grant.
        #[arg(long, default_value = "reader", value_parser = ["reader", "writer"])]
        role: String,
        /// Revoke after this long (`30m`, `12h`, `7d`), at the next sweep.
        #[arg(long)]
        ttl: Option<String>,
        /// Skip the fingerprint check for an account not seen before.
        #[arg(long)]
        yes: bool,
    },
}

fn parse_fields(raw: &[String]) -> Result<BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    for f in raw {
        let (k, v) = f
            .split_once('=')
            .with_context(|| format!("field {f:?} is not key=value"))?;
        let v = if v == "-" {
            let mut s = String::new();
            std::io::stdin().read_line(&mut s)?;
            s.trim_end_matches(['\n', '\r']).to_owned()
        } else {
            v.to_owned()
        };
        out.insert(k.to_owned(), v);
    }
    Ok(out)
}

/// Runs an item subcommand.
pub async fn run(ctx: &Ctx, cmd: ItemCommand) -> Result<i32> {
    let (engine, _) = ctx.engine().await?;
    match cmd {
        ItemCommand::Set {
            vault,
            name,
            kind,
            fields,
            notes,
        } => {
            let vault = resolve_vault(&engine, &vault).await?;
            let rec = engine
                .put_item(
                    &vault,
                    ItemInput {
                        name: name.clone(),
                        kind: ItemType::parse(&kind)?,
                        fields: parse_fields(&fields)?,
                        notes,
                    },
                )
                .await?;
            println!("Saved {name} (version {}).", rec.version);
        }
        ItemCommand::Get { vault, name, field } => {
            let vault = resolve_vault(&engine, &vault).await?;
            let item = engine.get_item(&vault, &name).await?;
            if let Some(field) = field {
                match item.value.get(&field) {
                    Some(serde_json::Value::String(s)) => println!("{s}"),
                    Some(other) => println!("{other}"),
                    None => bail!("{name} has no field {field:?}"),
                }
            } else {
                let out = serde_json::json!({
                    "name": item.plaintext.name,
                    "type": item.plaintext.kind,
                    "version": item.version,
                    "vault": item.vault.as_str(),
                    "fields": item.value,
                    "notes": item.plaintext.notes,
                    "needsRotation": item.plaintext.needs_rotation,
                });
                println!("{}", serde_json::to_string_pretty(&out)?);
            }
        }
        ItemCommand::List { vault } => {
            let view = engine
                .open_vault(&resolve_vault(&engine, &vault).await?)
                .await?;
            for (name, item) in view.items() {
                let p = &item.plaintext;
                let note = if p.kind.as_str() == ItemType::LINK {
                    format!("  -> {}", p.fields.get("vault").map_or("?", String::as_str))
                } else if p.needs_rotation {
                    "  [rotate]".to_owned()
                } else {
                    String::new()
                };
                let kind = if p.kind.as_str() == ItemType::LINK {
                    "shared"
                } else {
                    p.kind.as_str()
                };
                println!("{name:<24} {kind:<16} v{}{note}", item.record.version);
            }
            for w in &view.warnings {
                eprintln!("warning: {w}");
            }
        }
        ItemCommand::Rm { vault, name } => {
            engine
                .delete_item(&resolve_vault(&engine, &vault).await?, &name)
                .await?;
            println!("Deleted {name}.");
        }
        ItemCommand::Share {
            vault,
            name,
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
            let shared = engine
                .share_item(&vault, &name, &did, Role::parse(&role)?, expires)
                .await?;
            println!("Shared {name} with {did}. Send them this reference to join:\n  {shared}");
        }
    }
    Ok(0)
}

/// Runs a command with a vault's environment.
pub async fn exec(ctx: &Ctx, vault: &str, command: &[String]) -> Result<i32> {
    let (engine, _) = ctx.engine().await?;
    let env = engine.env(&resolve_vault(&engine, vault).await?).await?;
    spawn(&env, command)
}

/// Variables a vault may not set: they change how the child process loads
/// code, so anyone who can write to the vault could run code as the user.
fn forbidden(name: &str) -> bool {
    const EXACT: [&str; 12] = [
        "BASH_ENV",
        "ENV",
        "PROMPT_COMMAND",
        "IFS",
        "NODE_OPTIONS",
        "PYTHONSTARTUP",
        "PYTHONPATH",
        "PERL5OPT",
        "PERL5LIB",
        "RUBYOPT",
        "JAVA_TOOL_OPTIONS",
        "GIT_SSH_COMMAND",
    ];
    let upper = name.to_ascii_uppercase();
    EXACT.contains(&upper.as_str())
        || upper.starts_with("LD_")
        || upper.starts_with("DYLD_")
        || upper.starts_with("KIST_")
        || name.is_empty()
        || name.contains(['=', '\0'])
}

/// Spawns `command` with `env` added to the environment. Kist's own
/// variables (passphrase, app password, recovery kit) are removed first, and
/// variables that would change how the child loads code are refused.
pub fn spawn(env: &BTreeMap<String, String>, command: &[String]) -> Result<i32> {
    let Some((program, args)) = command.split_first() else {
        bail!("no command given");
    };
    let mut cmd = std::process::Command::new(program);
    cmd.args(args);
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("KIST_")
        {
            cmd.env_remove(&k);
        }
    }
    for (k, v) in env {
        if forbidden(k) {
            eprintln!("warning: not setting {k:?}: vaults may not set it");
            continue;
        }
        if v.contains('\0') {
            eprintln!("warning: not setting {k:?}: value contains NUL");
            continue;
        }
        cmd.env(k, v);
    }
    let status = cmd.status().with_context(|| format!("running {program}"))?;
    Ok(status.code().unwrap_or(1))
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::forbidden;

    proptest! {
        /// Whatever the case, loader and Kist variables are refused.
        #[test]
        fn loader_prefixes_are_refused_in_any_case(rest in "[A-Za-z0-9_]{0,12}", prefix in "[lL][dD]_|[dD][yY][lL][dD]_|[kK][iI][sS][tT]_") {
            let name = format!("{prefix}{rest}");
            prop_assert!(forbidden(&name));
        }
    }

    #[test]
    fn loader_and_kist_variables_are_forbidden() {
        for bad in [
            "LD_PRELOAD",
            "ld_library_path",
            "DYLD_INSERT_LIBRARIES",
            "KIST_PASSPHRASE",
            "BASH_ENV",
            "NODE_OPTIONS",
            "A=B",
            "",
        ] {
            assert!(forbidden(bad), "{bad}");
        }
        for ok in ["DATABASE_URL", "AWS_SECRET_ACCESS_KEY", "PATHLIKE"] {
            assert!(!forbidden(ok), "{ok}");
        }
    }
}
