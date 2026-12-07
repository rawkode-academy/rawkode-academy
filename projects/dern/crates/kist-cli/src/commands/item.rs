//! `kist item ...` and `kist run`.

use std::collections::BTreeMap;

use anyhow::{Context as _, Result, bail};
use clap::{Subcommand, ValueEnum};
use kist_core::engine::ItemInput;
use kist_core::item::ItemKind;

use crate::context::{Ctx, resolve_vault};

/// Item kinds on the command line.
#[derive(Clone, Copy, ValueEnum)]
pub enum Kind {
    /// Website login.
    Login,
    /// Single secret.
    Secret,
    /// Free text.
    Note,
    /// Environment variables for `kist run` and machine bundles.
    Env,
}

impl From<Kind> for ItemKind {
    fn from(k: Kind) -> Self {
        match k {
            Kind::Login => Self::Login,
            Kind::Secret => Self::Secret,
            Kind::Note => Self::Note,
            Kind::Env => Self::Env,
        }
    }
}

/// Item subcommands.
#[derive(Subcommand)]
pub enum ItemCommand {
    /// Create or update an item.
    Set {
        /// Vault name or reference.
        vault: String,
        /// Item name.
        name: String,
        /// Item kind.
        #[arg(long, value_enum, default_value = "secret")]
        kind: Kind,
        /// Field as `key=value`; repeatable. `key=-` reads the value from stdin.
        #[arg(long = "field", short = 'f')]
        fields: Vec<String>,
        /// Notes.
        #[arg(long)]
        notes: Option<String>,
    },
    /// Print an item, or one of its fields.
    Get {
        /// Vault name or reference.
        vault: String,
        /// Item name.
        name: String,
        /// Print only this field's value.
        #[arg(long)]
        field: Option<String>,
    },
    /// List items in a vault.
    List {
        /// Vault name or reference.
        vault: String,
    },
    /// Delete an item.
    Rm {
        /// Vault name or reference.
        vault: String,
        /// Item name.
        name: String,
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
                        kind: kind.into(),
                        fields: parse_fields(&fields)?,
                        notes,
                    },
                )
                .await?;
            println!("Saved {name} (version {}).", rec.version);
        }
        ItemCommand::Get { vault, name, field } => {
            let view = engine
                .open_vault(&resolve_vault(&engine, &vault).await?)
                .await?;
            let item = view.item(&name)?;
            if let Some(field) = field {
                let value = item
                    .plaintext
                    .fields
                    .get(&field)
                    .with_context(|| format!("{name} has no field {field:?}"))?;
                println!("{value}");
            } else {
                println!("{}", serde_json::to_string_pretty(&item.plaintext)?);
            }
        }
        ItemCommand::List { vault } => {
            let view = engine
                .open_vault(&resolve_vault(&engine, &vault).await?)
                .await?;
            for (name, item) in view.items() {
                let flag = if item.plaintext.needs_rotation {
                    "  [rotate]"
                } else {
                    ""
                };
                println!(
                    "{name:<24} {:?} v{}{flag}",
                    item.plaintext.kind, item.record.version
                );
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
    }
    Ok(0)
}

/// Runs a command with a vault's `env` items injected.
pub async fn exec(ctx: &Ctx, vault: &str, command: &[String]) -> Result<i32> {
    let (engine, _) = ctx.engine().await?;
    let env = engine.env(&resolve_vault(&engine, vault).await?).await?;
    spawn(&env, command)
}

/// Spawns `command` with `env` added to the environment.
pub fn spawn(env: &BTreeMap<String, String>, command: &[String]) -> Result<i32> {
    let Some((program, args)) = command.split_first() else {
        bail!("no command given");
    };
    let status = std::process::Command::new(program)
        .args(args)
        .envs(env)
        .status()
        .with_context(|| format!("running {program}"))?;
    Ok(status.code().unwrap_or(1))
}
