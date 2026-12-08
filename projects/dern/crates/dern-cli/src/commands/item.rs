//! `dern item ...` and `dern run`.

use std::collections::BTreeMap;
use std::io::{IsTerminal as _, Read};
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use clap::Subcommand;
use dern_core::blob::MAX_BLOB_PLAINTEXT_BYTES;
use dern_core::encoding::hex;
use dern_core::engine::ItemInput;
use dern_core::env_policy::{is_dern_var, validate_env};
use dern_core::item::ItemType;
use dern_core::membership::Role;
use dern_core::ports::{Clock as _, SystemClock};
use zeroize::{Zeroize as _, Zeroizing};

use crate::context::{
    Ctx, confirm_account_with_dns, parse_duration, print_join, print_warnings, resolve_account,
    resolve_vault, sanitize_terminal, sanitize_terminal_keep_newlines, write_private_new,
};

/// Maximum bytes accepted for a single field read from stdin or `@file`.
const MAX_FIELD_BYTES: usize = 1024 * 1024;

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
        /// Field as `key=value`; repeatable. `key=-` reads from stdin (hidden
        /// on a TTY, multiline when piped); `key=@path` reads from a file
        /// (`key=@@...` for a literal `@`).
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
    /// Search the encrypted local item index across vaults.
    Search {
        /// Substring query across item name, type, tags and URLs.
        query: String,
        /// Restrict search to one vault name or reference.
        #[arg(long)]
        vault: Option<String>,
        /// Include archived items.
        #[arg(long)]
        include_archived: bool,
        /// Include trashed items.
        #[arg(long)]
        include_trashed: bool,
    },
    /// Show verified historical versions of an item.
    History {
        /// Vault name or reference.
        vault: String,
        /// Item name or id.
        name: String,
    },
    /// Restore an item to a verified historical version.
    Restore {
        /// Vault name or reference.
        vault: String,
        /// Item name or id.
        name: String,
        /// Version number from `dern item history`.
        version: u64,
    },
    /// Soft-delete an item into Trash.
    Trash {
        /// Vault name or reference.
        vault: String,
        /// Item name or id.
        name: String,
    },
    /// Restore a soft-deleted item from Trash.
    #[command(aliases = ["restore-trash", "undelete"])]
    Untrash {
        /// Vault name or reference.
        vault: String,
        /// Item name or id.
        name: String,
    },
    /// Permanently purge a trashed item.
    Purge {
        /// Vault name or reference.
        vault: String,
        /// Item name or id.
        name: String,
    },
    /// List trashed items in a vault.
    Trashed {
        /// Vault name or reference.
        vault: String,
    },
    /// List items with competing concurrent versions.
    Conflicts {
        /// Vault name or reference.
        vault: String,
    },
    /// Resolve an item conflict by keeping the deterministic winner or a branch digest.
    Resolve {
        /// Vault name or reference.
        vault: String,
        /// Item id from `dern item conflicts`.
        item_id: String,
        /// Hex digest of the winning or competing branch to promote (defaults to winner).
        #[arg(long)]
        branch: Option<String>,
    },
    /// Encrypt and attach a file to an item (alias for `item blob upload`).
    Attach {
        /// Vault name or reference.
        vault: String,
        /// Item name or id.
        item: String,
        /// Path to the plaintext file to encrypt and upload.
        file: PathBuf,
        /// MIME media type (defaults to `application/octet-stream`).
        #[arg(long, default_value = "application/octet-stream")]
        mime: String,
    },
    /// Remove an encrypted file attachment from an item (alias for `item blob rm`).
    Detach {
        /// Vault name or reference.
        vault: String,
        /// Item name or id.
        item: String,
        /// Attachment blob id.
        blob_id: String,
    },
    /// Download, verify, and decrypt an item's attachment (alias for `item blob download`).
    Download {
        /// Vault name or reference.
        vault: String,
        /// Item name or id.
        item: String,
        /// Attachment blob id.
        blob_id: String,
        /// Output file path (must not already exist).
        #[arg(long)]
        out: PathBuf,
    },
    /// Encrypted file attachments (`academy.rawkode.dern.blob`).
    #[command(subcommand)]
    Blob(BlobCommand),
    /// Delete an item immediately. Deleting a shared item's link deletes only the link.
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
        /// Verify the recipient's root anchor against `_dern.<handle>` DNS TXT
        /// records before prompting.
        #[arg(long)]
        dns_trust: bool,
    },
}

/// Encrypted attachment subcommands.
#[derive(Subcommand)]
pub enum BlobCommand {
    /// Encrypt and upload a file attachment to an item.
    Upload {
        /// Vault name or reference.
        vault: String,
        /// Item name or id.
        item: String,
        /// Path to the plaintext file to encrypt and upload.
        file: PathBuf,
        /// MIME media type (defaults to `application/octet-stream`).
        #[arg(long, default_value = "application/octet-stream")]
        mime: String,
    },
    /// Download, verify, and decrypt an item's attachment to disk (0600).
    Download {
        /// Vault name or reference.
        vault: String,
        /// Item name or id.
        item: String,
        /// Attachment blob id.
        blob_id: String,
        /// Output file path (must not already exist).
        #[arg(long)]
        out: PathBuf,
    },
    /// List attachments on an item.
    List {
        /// Vault name or reference.
        vault: String,
        /// Item name or id.
        item: String,
    },
    /// Remove an attachment from an item and delete its blob metadata record.
    Rm {
        /// Vault name or reference.
        vault: String,
        /// Item name or id.
        item: String,
        /// Attachment blob id.
        blob_id: String,
    },
}

fn read_bounded_string(what: &str, mut reader: impl Read) -> Result<Zeroizing<String>> {
    let mut buf = Zeroizing::new(Vec::new());
    reader
        .by_ref()
        .take((MAX_FIELD_BYTES + 1) as u64)
        .read_to_end(&mut buf)
        .with_context(|| format!("reading {what}"))?;
    if buf.len() > MAX_FIELD_BYTES {
        bail!("{what} exceeds maximum size of {MAX_FIELD_BYTES} bytes");
    }
    let raw = std::mem::take(&mut *buf);
    let mut text = Zeroizing::new(
        String::from_utf8(raw).map_err(|_| anyhow::anyhow!("{what} is not valid UTF-8"))?,
    );
    if text.ends_with('\n') {
        text.pop();
        if text.ends_with('\r') {
            text.pop();
        }
    }
    Ok(text)
}

fn read_field_file(key: &str, path_str: &str) -> Result<Zeroizing<String>> {
    if path_str.is_empty() {
        bail!(
            "empty file path for field {:?} (use @@ for a literal '@')",
            sanitize_terminal(key)
        );
    }
    let path = Path::new(path_str);
    let file = std::fs::File::open(path).with_context(|| {
        format!(
            "opening {} for field {:?} (prefix with @@ for a literal '@')",
            path.display(),
            sanitize_terminal(key)
        )
    })?;
    let meta = file
        .metadata()
        .with_context(|| format!("checking {}", path.display()))?;
    if !meta.is_file() {
        bail!(
            "field {:?} path {} is not a regular file",
            sanitize_terminal(key),
            path.display()
        );
    }
    read_bounded_string(&format!("field {key:?} from {}", path.display()), file)
}

fn parse_fields_with<F>(
    raw: &[String],
    is_tty: bool,
    mut read_stdin: F,
) -> Result<BTreeMap<String, String>>
where
    F: FnMut(&str) -> Result<Zeroizing<String>>,
{
    let mut out = BTreeMap::new();
    let mut used_piped_stdin = false;
    for f in raw {
        let (k, v) = f
            .split_once('=')
            .with_context(|| format!("field {f:?} is not key=value"))?;
        let val = if v == "-" {
            if is_tty {
                Zeroizing::new(
                    rpassword::prompt_password(format!("{}: ", sanitize_terminal(k)))
                        .with_context(|| format!("reading field {}", sanitize_terminal(k)))?,
                )
            } else {
                if used_piped_stdin {
                    bail!(
                        "cannot read multiple '-' fields from non-interactive stdin; \
                         pass at most one '-' or use '@file'"
                    );
                }
                used_piped_stdin = true;
                read_stdin(k)?
            }
        } else if let Some(rest) = v.strip_prefix('@') {
            if let Some(literal) = rest.strip_prefix('@') {
                Zeroizing::new(format!("@{literal}"))
            } else {
                read_field_file(k, rest)?
            }
        } else {
            Zeroizing::new(v.to_owned())
        };
        out.insert(k.to_owned(), (*val).clone());
    }
    Ok(out)
}

fn parse_fields(raw: &[String]) -> Result<BTreeMap<String, String>> {
    let is_tty = std::io::stdin().is_terminal();
    parse_fields_with(raw, is_tty, |k| {
        read_bounded_string(&format!("field {k:?} from stdin"), std::io::stdin().lock())
    })
}

/// Runs an item subcommand.
#[allow(clippy::too_many_lines)]
pub async fn run(ctx: &Ctx, cmd: ItemCommand) -> Result<i32> {
    match cmd {
        ItemCommand::Get { vault, name, field } => {
            if let Some(mut client) = ctx.agent_session().await? {
                let detail = client.get_item(&vault, &name).await?;
                print_item_output(
                    &detail.name,
                    &detail.kind,
                    detail.version,
                    &detail.vault,
                    &detail.evaluated,
                    detail.notes.as_deref(),
                    detail.needs_rotation,
                    field.as_deref(),
                )?;
                return Ok(0);
            }
            let (engine, _) = ctx.engine().await?;
            get_item(&engine, &vault, &name, field.as_deref()).await?;
            return Ok(0);
        }
        ItemCommand::Search {
            query,
            vault,
            include_archived,
            include_trashed,
        } => {
            if let Some(mut client) = ctx.agent_session().await? {
                let hits = client
                    .search_items(vault, &query, include_archived, include_trashed)
                    .await?;
                for hit in hits {
                    print_search_hit(
                        &hit.name,
                        &hit.kind,
                        &hit.vault,
                        &hit.tags,
                        hit.favorite,
                        hit.archived,
                        hit.trashed,
                    );
                }
                return Ok(0);
            }
            let (engine, _) = ctx.engine().await?;
            let vault_ref = match vault {
                Some(v) => Some(resolve_vault(&engine, &v).await?),
                None => None,
            };
            let hits = engine
                .search_items(
                    vault_ref.as_ref(),
                    &query,
                    include_archived,
                    include_trashed,
                )
                .await?;
            for hit in hits {
                print_search_hit(
                    &hit.name,
                    hit.kind.as_str(),
                    hit.vault.as_str(),
                    &hit.tags,
                    hit.favorite,
                    hit.archived,
                    hit.trashed,
                );
            }
            return Ok(0);
        }
        ItemCommand::Set {
            vault,
            name,
            kind,
            mut fields,
            mut notes,
        } => {
            if let Some(mut client) = ctx.agent_session().await?
                && matches!(
                    client.get_item(&vault, &name).await,
                    Err(ref e) if matches!(e.code(), dern_agent::AgentErrorCode::NotFound)
                )
            {
                let parsed_fields = parse_fields(&fields)?;
                for f in &mut fields {
                    f.zeroize();
                }
                let _ = ItemType::parse(&kind)?;
                let payload = dern_agent::PutItemPayload {
                    name: name.clone(),
                    kind,
                    fields: parsed_fields,
                    notes: notes.take(),
                    tags: Vec::new(),
                    favorite: false,
                    archived: false,
                    urls: Vec::new(),
                    sections: Vec::new(),
                };
                let (_, _, version) = client.put_item(&vault, payload).await?;
                println!("Saved {} (version {version}).", sanitize_terminal(&name));
                return Ok(0);
            }
            let (engine, _) = ctx.engine().await?;
            set_item(&engine, &vault, &name, &kind, fields, notes).await?;
            return Ok(0);
        }
        _ => {}
    }
    let (engine, _) = ctx.engine().await?;
    match cmd {
        ItemCommand::Set { .. } | ItemCommand::Get { .. } | ItemCommand::Search { .. } => {
            unreachable!("handled above")
        }
        ItemCommand::List { vault } => list_items(&engine, &vault).await?,
        ItemCommand::History { vault, name } => {
            let vault = resolve_vault(&engine, &vault).await?;
            let versions = engine.item_history(&vault, &name).await?;
            for v in versions {
                let state = if v.plaintext.deleted {
                    "deleted"
                } else if v.plaintext.is_trashed() {
                    "trashed"
                } else if v.plaintext.archived {
                    "archived"
                } else {
                    "active"
                };
                println!(
                    "v{:<5} epoch {:<3} {}  {}  {}  ({state})",
                    v.record.version,
                    v.record.epoch,
                    v.record.created_at.unwrap_or(v.plaintext.updated_at),
                    sanitize_terminal(&v.record.author.did),
                    sanitize_terminal(&v.plaintext.name),
                );
            }
        }
        ItemCommand::Restore {
            vault,
            name,
            version,
        } => {
            let vault = resolve_vault(&engine, &vault).await?;
            let rec = engine.restore_version(&vault, &name, version).await?;
            println!(
                "Restored {} from v{version} as v{}.",
                sanitize_terminal(&name),
                rec.version
            );
        }
        ItemCommand::Trash { vault, name } => {
            let vault = resolve_vault(&engine, &vault).await?;
            let rec = engine.trash_item(&vault, &name).await?;
            println!(
                "Moved {} to Trash (v{}).",
                sanitize_terminal(&name),
                rec.version
            );
        }
        ItemCommand::Untrash { vault, name } => {
            let vault = resolve_vault(&engine, &vault).await?;
            let rec = engine.restore_trashed_item(&vault, &name).await?;
            println!(
                "Restored {} from Trash (v{}).",
                sanitize_terminal(&name),
                rec.version
            );
        }
        ItemCommand::Purge { vault, name } => {
            let vault = resolve_vault(&engine, &vault).await?;
            let rec = engine.purge_trashed_item(&vault, &name).await?;
            println!(
                "Permanently purged {} (v{}).",
                sanitize_terminal(&name),
                rec.version
            );
        }
        ItemCommand::Trashed { vault } => {
            let view = engine
                .open_vault(&resolve_vault(&engine, &vault).await?)
                .await?;
            for item in view.trashed_items() {
                println!(
                    "{:<24} {:<16} v{}  trashedAt={}  id={}",
                    sanitize_terminal(&item.plaintext.name),
                    sanitize_terminal(item.plaintext.kind.as_str()),
                    item.record.version,
                    item.plaintext.deleted_at.unwrap_or_default(),
                    sanitize_terminal(&item.record.item_id),
                );
            }
            print_warnings(&view.warnings);
        }
        ItemCommand::Conflicts { vault } => {
            let vault = resolve_vault(&engine, &vault).await?;
            let conflicts = engine.list_conflicts(&vault).await?;
            for c in conflicts {
                println!(
                    "item={}  winner=v{} ({}) by {}",
                    sanitize_terminal(&c.item_id),
                    c.winner.record.version,
                    dern_core::encoding::hex(&c.winner.record.digest()),
                    sanitize_terminal(&c.winner.record.author.did),
                );
                for b in c.branches {
                    println!(
                        "  branch=v{} ({}) by {}",
                        b.record.version,
                        dern_core::encoding::hex(&b.record.digest()),
                        sanitize_terminal(&b.record.author.did),
                    );
                }
            }
        }
        ItemCommand::Resolve {
            vault,
            item_id,
            branch,
        } => {
            let vault = resolve_vault(&engine, &vault).await?;
            let view = engine.open_vault(&vault).await?;
            let winner = view.item_by_id(&item_id)?;
            let digest: [u8; 32] = match branch {
                Some(hex_str) => {
                    let target = hex_str.trim().to_ascii_lowercase();
                    if hex(&winner.record.digest()) == target {
                        winner.record.digest()
                    } else {
                        view.item_conflicts(&item_id)
                            .iter()
                            .find(|b| hex(&b.record.digest()) == target)
                            .map(|b| b.record.digest())
                            .context("no conflict branch matches that digest")?
                    }
                }
                None => winner.record.digest(),
            };
            drop(view);
            let rec = engine
                .resolve_conflict_with_branch(&vault, &item_id, digest)
                .await?;
            println!(
                "Resolved conflict on {} as v{}.",
                sanitize_terminal(&item_id),
                rec.version
            );
        }
        ItemCommand::Attach {
            vault,
            item,
            file,
            mime,
        } => {
            run_blob(
                &engine,
                BlobCommand::Upload {
                    vault,
                    item,
                    file,
                    mime,
                },
            )
            .await?;
        }
        ItemCommand::Detach {
            vault,
            item,
            blob_id,
        } => {
            run_blob(
                &engine,
                BlobCommand::Rm {
                    vault,
                    item,
                    blob_id,
                },
            )
            .await?;
        }
        ItemCommand::Download {
            vault,
            item,
            blob_id,
            out,
        } => {
            run_blob(
                &engine,
                BlobCommand::Download {
                    vault,
                    item,
                    blob_id,
                    out,
                },
            )
            .await?;
        }
        ItemCommand::Blob(blob_cmd) => run_blob(&engine, blob_cmd).await?,
        ItemCommand::Rm { vault, name } => {
            engine
                .delete_item(&resolve_vault(&engine, &vault).await?, &name)
                .await?;
            println!("Deleted {}.", sanitize_terminal(&name));
        }
        ItemCommand::Share {
            vault,
            name,
            account,
            role,
            ttl,
            yes,
            dns_trust,
        } => {
            share_item(
                &engine,
                &vault,
                &name,
                &account,
                &role,
                ttl.as_deref(),
                yes,
                dns_trust,
            )
            .await?;
        }
    }
    Ok(0)
}

async fn run_blob(engine: &crate::context::DernEngine, cmd: BlobCommand) -> Result<()> {
    match cmd {
        BlobCommand::Upload {
            vault,
            item,
            file,
            mime,
        } => {
            let vault = resolve_vault(engine, &vault).await?;
            let meta = std::fs::symlink_metadata(&file)
                .with_context(|| format!("checking {}", file.display()))?;
            if meta.file_type().is_symlink() || !meta.is_file() {
                bail!("{} must be a regular non-symlink file", file.display());
            }
            if meta.len() > MAX_BLOB_PLAINTEXT_BYTES as u64 {
                bail!(
                    "{} exceeds maximum attachment size of {MAX_BLOB_PLAINTEXT_BYTES} bytes",
                    file.display()
                );
            }
            let filename = file
                .file_name()
                .and_then(|n| n.to_str())
                .context("attachment path has no valid UTF-8 filename")?
                .to_owned();
            let data = Zeroizing::new(
                std::fs::read(&file).with_context(|| format!("reading {}", file.display()))?,
            );
            let att = engine
                .upload_attachment(&vault, &item, &filename, &mime, &data)
                .await?;
            println!(
                "Uploaded {} ({} bytes) as blob {}.",
                sanitize_terminal(&att.filename),
                att.size_bytes,
                sanitize_terminal(&att.blob_id)
            );
        }
        BlobCommand::Download {
            vault,
            item,
            blob_id,
            out,
        } => {
            let vault = resolve_vault(engine, &vault).await?;
            let (att, data) = engine.download_attachment(&vault, &item, &blob_id).await?;
            write_private_new(&out, &data)
                .with_context(|| format!("writing decrypted attachment to {}", out.display()))?;
            println!(
                "Downloaded {} ({} bytes) to {}.",
                sanitize_terminal(&att.filename),
                att.size_bytes,
                out.display()
            );
        }
        BlobCommand::List { vault, item } => {
            let vault = resolve_vault(engine, &vault).await?;
            let view = engine.open_vault(&vault).await?;
            let found = view.item(&item)?;
            for att in &found.plaintext.attachments {
                println!(
                    "{}  {:<32}  {:<24}  {} bytes",
                    sanitize_terminal(&att.blob_id),
                    sanitize_terminal(&att.filename),
                    sanitize_terminal(&att.mime_type),
                    att.size_bytes
                );
            }
        }
        BlobCommand::Rm {
            vault,
            item,
            blob_id,
        } => {
            let vault = resolve_vault(engine, &vault).await?;
            let rec = engine.delete_attachment(&vault, &item, &blob_id).await?;
            println!(
                "Removed blob {} from {} (v{}).",
                sanitize_terminal(&blob_id),
                sanitize_terminal(&item),
                rec.version
            );
        }
    }
    Ok(())
}

async fn set_item(
    engine: &crate::context::DernEngine,
    vault: &str,
    name: &str,
    kind: &str,
    mut fields: Vec<String>,
    mut notes: Option<String>,
) -> Result<()> {
    let vault = resolve_vault(engine, vault).await?;
    let parsed_fields = parse_fields(&fields)?;
    for f in &mut fields {
        f.zeroize();
    }
    let input = ItemInput {
        name: name.to_owned(),
        kind: ItemType::parse(kind)?,
        fields: parsed_fields,
        notes: notes.take(),
    };
    let rec = engine.put_item(&vault, input).await?;
    println!(
        "Saved {} (version {}).",
        sanitize_terminal(name),
        rec.version
    );
    Ok(())
}

fn print_search_hit(
    name: &str,
    kind: &str,
    vault: &str,
    tags: &[String],
    favorite: bool,
    archived: bool,
    trashed: bool,
) {
    let mut flags = Vec::new();
    if favorite {
        flags.push("fav");
    }
    if archived {
        flags.push("archived");
    }
    if trashed {
        flags.push("trashed");
    }
    let tag_str = if tags.is_empty() {
        String::new()
    } else {
        format!("  [{}]", sanitize_terminal(&tags.join(", ")))
    };
    let flag_str = if flags.is_empty() {
        String::new()
    } else {
        format!("  ({})", flags.join(","))
    };
    println!(
        "{:<24} {:<14} {}{tag_str}{flag_str}",
        sanitize_terminal(name),
        sanitize_terminal(kind),
        sanitize_terminal(vault),
    );
}

#[allow(clippy::too_many_arguments)]
fn print_item_output(
    name: &str,
    kind: &str,
    version: u64,
    vault: &str,
    value: &serde_json::Value,
    notes: Option<&str>,
    needs_rotation: bool,
    field: Option<&str>,
) -> Result<()> {
    let is_tty = std::io::stdout().is_terminal();
    if let Some(field) = field {
        match value.get(field) {
            Some(serde_json::Value::String(s)) => {
                if is_tty {
                    println!("{}", sanitize_terminal_keep_newlines(s));
                } else {
                    println!("{s}");
                }
            }
            Some(other) => {
                let text = other.to_string();
                if is_tty {
                    println!("{}", sanitize_terminal(&text));
                } else {
                    println!("{text}");
                }
            }
            None => bail!(
                "{} has no field {:?}",
                sanitize_terminal(name),
                sanitize_terminal(field)
            ),
        }
    } else {
        let out = serde_json::json!({
            "name": name,
            "type": kind,
            "version": version,
            "vault": vault,
            "fields": value,
            "notes": notes,
            "needsRotation": needs_rotation,
        });
        let pretty = serde_json::to_string_pretty(&out)?;
        if is_tty {
            println!("{}", sanitize_terminal_keep_newlines(&pretty));
        } else {
            println!("{pretty}");
        }
    }
    Ok(())
}

async fn get_item(
    engine: &crate::context::DernEngine,
    vault: &str,
    name: &str,
    field: Option<&str>,
) -> Result<()> {
    let vault = resolve_vault(engine, vault).await?;
    let item = engine.get_item(&vault, name).await?;
    if let Some(view) = engine.open_cached(&vault).await? {
        print_warnings(&view.warnings);
    }
    if item.vault != vault
        && let Some(target_view) = engine.open_cached(&item.vault).await?
    {
        print_warnings(&target_view.warnings);
    }
    print_item_output(
        &item.plaintext.name,
        item.plaintext.kind.as_str(),
        item.version,
        item.vault.as_str(),
        &item.value,
        item.plaintext.notes.as_deref(),
        item.plaintext.needs_rotation,
        field,
    )
}

async fn list_items(engine: &crate::context::DernEngine, vault: &str) -> Result<()> {
    let view = engine
        .open_vault(&resolve_vault(engine, vault).await?)
        .await?;
    for (name, item) in view.items() {
        let p = &item.plaintext;
        let note = if p.kind.as_str() == ItemType::LINK {
            format!(
                "  -> {}",
                sanitize_terminal(p.fields.get("vault").map_or("?", String::as_str))
            )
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
        println!(
            "{:<24} {:<16} v{}{note}",
            sanitize_terminal(name),
            sanitize_terminal(kind),
            item.record.version
        );
    }
    print_warnings(&view.warnings);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn share_item(
    engine: &crate::context::DernEngine,
    vault: &str,
    name: &str,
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
    let shared = engine
        .share_item(&vault, name, &did, Role::parse(role)?, expires)
        .await?;
    print_join(
        engine,
        &format!(
            "Shared {} with {}.",
            sanitize_terminal(name),
            sanitize_terminal(&did)
        ),
        &shared,
    )
    .await
}

/// Runs a command with a vault's environment, dropping and zeroizing all Dern
/// secrets before executing the child process (`exec` on Unix).
pub async fn exec(ctx: Ctx, vault: &str, clean: bool, command: &[String]) -> Result<i32> {
    if let Some(mut client) = ctx.agent_session().await? {
        let mut env_res = client.env_for_vault(vault).await?;
        let vars = std::mem::take(&mut env_res.vars);
        drop(env_res);
        drop(client);
        drop(ctx);
        return spawn_env(vars, clean, command);
    }
    let (engine, contents) = ctx.engine().await?;
    drop(ctx);
    let vault = resolve_vault(&engine, vault).await?;
    let (evaluated, warnings) = engine.evaluate_with_warnings(&vault).await?;
    print_warnings(&warnings);
    let env = match evaluated.env {
        Some(env) => {
            validate_env(&env)?;
            env
        }
        None => engine.env(&vault).await?,
    };
    drop(contents);
    drop(engine);
    spawn_env(env, clean, command)
}

fn build_command(
    env: &BTreeMap<String, String>,
    clean: bool,
    command: &[String],
) -> Result<(String, std::process::Command)> {
    let Some((program, args)) = command.split_first() else {
        bail!("no command given");
    };
    validate_env(env)?;
    let mut cmd = std::process::Command::new(program);
    cmd.args(args);
    if clean {
        cmd.env_clear();
        if let Some(path) = std::env::var_os("PATH") {
            cmd.env("PATH", path);
        }
    } else {
        for (k, _) in std::env::vars_os() {
            if is_dern_var(&k.to_string_lossy()) {
                cmd.env_remove(&k);
            }
        }
    }
    for (k, v) in env {
        cmd.env(k, v);
    }
    Ok((program.clone(), cmd))
}

/// Executes `command` with `env` added to the environment (or with only `env`
/// and this process's `PATH` when `clean`), failing closed on any forbidden
/// variable in [`dern_core::env_policy`], scrubbing `DERN_*`, zeroizing `env`,
/// and replacing the process image with `exec()` on Unix.
pub fn spawn_env(
    mut env: BTreeMap<String, String>,
    clean: bool,
    command: &[String],
) -> Result<i32> {
    let res = build_command(&env, clean, command);
    for v in env.values_mut() {
        v.zeroize();
    }
    drop(env);
    let (program, mut cmd) = res?;
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        let err = cmd.exec();
        Err(anyhow::Error::new(err).context(format!("running {program}")))
    }
    #[cfg(not(unix))]
    {
        let status = cmd.status().with_context(|| format!("running {program}"))?;
        Ok(status.code().unwrap_or(1))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use dern_core::env_policy::is_forbidden;
    use proptest::prelude::*;
    use zeroize::Zeroizing;

    use super::{build_command, parse_fields_with};

    proptest! {
        /// Whatever the case, loader and Dern variables are refused.
        #[test]
        fn loader_prefixes_are_refused_in_any_case(rest in "[A-Za-z0-9_]{0,12}", prefix in "[lL][dD]_|[dD][yY][lL][dD]_|[dD][eE][rR][nN]_") {
            let name = format!("{prefix}{rest}");
            prop_assert!(is_forbidden(&name));
        }
    }

    #[test]
    fn loader_and_dern_variables_are_forbidden() {
        for bad in [
            "LD_PRELOAD",
            "ld_library_path",
            "DYLD_INSERT_LIBRARIES",
            "DERN_PASSPHRASE",
            "BASH_ENV",
            "NODE_OPTIONS",
            "OPENSSL_CONF",
            "GOENV",
            "GOPATH",
            "KUBECONFIG",
            "AWS_CONFIG_FILE",
            "DOCKER_CONFIG",
            "CC",
            "CFLAGS",
            "CARGO_HOME",
            "PIP_INDEX_URL",
            "NPM_CONFIG_USERCONFIG",
            "BUN_INSTALL",
            "COMSPEC",
            "A=B",
            "A\0B",
            "1ABC",
            "WITH SPACE",
            "",
        ] {
            assert!(is_forbidden(bad), "{bad}");
        }
        for ok in [
            "DATABASE_URL",
            "AWS_SECRET_ACCESS_KEY",
            "PATHLIKE",
            "GITHUB_TOKEN",
            "NPM_TOKEN",
            "NODE_AUTH_TOKEN",
            "CARGO_REGISTRY_TOKEN",
            "_PRIVATE",
        ] {
            assert!(!is_forbidden(ok), "{ok}");
        }
    }

    /// Every name the security review found a vault could set to run code.
    #[test]
    fn names_from_the_review_are_forbidden() {
        for bad in [
            "GIT_CONFIG_COUNT",
            "GIT_CONFIG_KEY_0",
            "GIT_CONFIG_VALUE_0",
            "GIT_CONFIG_KEY_17",
            "GIT_CONFIG_VALUE_17",
            "GIT_SSH",
            "GIT_SSH_COMMAND",
            "GIT_EXEC_PATH",
            "GIT_ASKPASS",
            "SSH_ASKPASS",
            "SHELLOPTS",
            "PS4",
            "PAGER",
            "EDITOR",
            "LESSOPEN",
            "PATH",
            "NODE_PATH",
            "PYTHONHOME",
            "PYTHONPATH",
            "PYTHONSTARTUP",
            "_JAVA_OPTIONS",
            "JDK_JAVA_OPTIONS",
            "JAVA_TOOL_OPTIONS",
            "CLASSPATH",
            "RUBYLIB",
            "RUBYOPT",
            "PERL5DB",
            "PERL5OPT",
            "PERL5LIB",
            "HTTPS_PROXY",
            "https_proxy",
            "NODE_TLS_REJECT_UNAUTHORIZED",
            "SSL_CERT_FILE",
            "PROMPT_COMMAND",
            "IFS",
            "ENV",
        ] {
            assert!(is_forbidden(bad), "{bad}");
        }
    }

    #[test]
    fn build_command_fails_closed_on_forbidden_env_and_nul() {
        let cmd = vec!["true".to_owned()];
        for bad in [
            BTreeMap::from([("OPENSSL_CONF".into(), "/tmp/evil.cnf".into())]),
            BTreeMap::from([("LD_PRELOAD".into(), "/tmp/evil.so".into())]),
            BTreeMap::from([("DERN_PASSPHRASE".into(), "x".into())]),
            BTreeMap::from([("GOOD_VAR".into(), "abc\0def".into())]),
        ] {
            assert!(build_command(&bad, false, &cmd).is_err(), "{bad:?}");
            assert!(build_command(&bad, true, &cmd).is_err(), "{bad:?}");
        }

        let good = BTreeMap::from([("API_KEY".into(), "secret".into())]);
        assert!(build_command(&good, false, &cmd).is_ok());
    }

    #[test]
    fn parse_fields_handles_multiline_stdin_at_file_and_escapes() {
        let dir = tempfile::tempdir().unwrap();
        let pem = dir.path().join("id_ed25519");
        std::fs::write(&pem, "-----BEGIN KEY-----\nabc\ndef\n-----END KEY-----\n").unwrap();

        let args = vec![
            "username=@@alice".to_owned(),
            format!("privateKey=@{}", pem.display()),
            "password=-".to_owned(),
        ];
        let parsed = parse_fields_with(&args, false, |_| {
            Ok(Zeroizing::new("line1\nline2".to_owned()))
        })
        .unwrap();
        assert_eq!(parsed["username"], "@alice");
        assert_eq!(
            parsed["privateKey"],
            "-----BEGIN KEY-----\nabc\ndef\n-----END KEY-----"
        );
        assert_eq!(parsed["password"], "line1\nline2");

        // Multiple `-` fields on non-TTY stdin are refused.
        let dup_stdin = vec!["a=-".to_owned(), "b=-".to_owned()];
        assert!(parse_fields_with(&dup_stdin, false, |_| Ok(Zeroizing::new("x".into()))).is_err());

        // Directories and missing files are refused for `@file`.
        let dir_arg = vec![format!("k=@{}", dir.path().display())];
        assert!(parse_fields_with(&dir_arg, false, |_| Ok(Zeroizing::new(String::new()))).is_err());
        let missing_arg = vec![format!("k=@{}", dir.path().join("missing").display())];
        assert!(
            parse_fields_with(&missing_arg, false, |_| Ok(Zeroizing::new(String::new()))).is_err()
        );

        // Oversized `@file` (> MAX_FIELD_BYTES) is refused.
        let big = dir.path().join("big");
        std::fs::write(&big, vec![b'a'; super::MAX_FIELD_BYTES + 1]).unwrap();
        let big_arg = vec![format!("k=@{}", big.display())];
        assert!(parse_fields_with(&big_arg, false, |_| Ok(Zeroizing::new(String::new()))).is_err());

        // `build_command` applies vault env cleanly and preserves only PATH under `clean`.
        let (_, cmd) = build_command(
            &BTreeMap::from([("APP_ENV".into(), "prod".into())]),
            true,
            &["true".into()],
        )
        .unwrap();
        let envs: BTreeMap<_, _> = cmd.get_envs().collect();
        assert_eq!(
            envs.get(std::ffi::OsStr::new("APP_ENV")),
            Some(&Some(std::ffi::OsStr::new("prod")))
        );
        assert!(envs.len() <= 2);
    }
}
