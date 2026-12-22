//! `dern item ...`: item CRUD, TOTP, generator, partial/editor editing, blobs, and sharing.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::io::{IsTerminal as _, Read, Write as _};
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use clap::{Args, Subcommand, ValueEnum};
use dern_core::blob::MAX_BLOB_PLAINTEXT_BYTES;
use dern_core::crypto::random;
use dern_core::encoding::hex;
use dern_core::engine::{Engine, ItemInput, RichItemInput, UnopenedVaults};
use dern_core::env_policy::is_dern_var;
use dern_core::generate::{
    ApiTokenFormat, ApiTokenOptions, GeneratedKind, GeneratorRequest, PassphraseOptions,
    PasswordOptions, PinOptions, SshKeyOptions, WordCase, generate as generate_secret_core,
};
use dern_core::item::{
    CustomField, CustomFieldKind, CustomSection, ItemPlaintext, ItemType, PASSKEY_SECTION_TITLE,
    UrlBinding, UrlMatchMode,
};
use dern_core::membership::Role;
use dern_core::ports::{Clock, GeneratorHistoryEntry, Network, SystemClock, TrustStore};
use dern_core::totp::{totp_at, validate_totp_secret};
use dern_core::vault::VaultRef;
use dern_core::view::VaultView;
use dern_store::sealed_scheme;
use zeroize::{Zeroize as _, Zeroizing};

use crate::context::{
    Ctx, check_unopened_vaults, confirm_account_interactive, parse_duration, print_join,
    print_json, print_warnings, resolve_account, resolve_vault, sanitize_terminal,
    sanitize_terminal_keep_newlines, write_private_new,
};
pub use crate::masking::spawn_env;
use crate::secret_ref::{ResolveError, SecretRef, extract_item_totp_secret};

/// Maximum bytes accepted for a single field read from stdin or `@file`.
const MAX_FIELD_BYTES: usize = 1024 * 1024;

/// Secret kind for `dern item generate`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub enum GenerateKindArg {
    /// Cryptographically random character password.
    #[default]
    Password,
    /// EFF-style Diceware wordlist passphrase.
    Passphrase,
    /// Numeric PIN.
    Pin,
    /// Random API token (`hex`, `base64url`, or `uuidv4`).
    #[value(name = "token", alias = "api-token")]
    Token,
    /// Unencrypted `OpenSSH` keypair (`privateKey` + `publicKey`; generates
    /// `ssh-ed25519` — `dern ssh-agent` supports `ssh-mldsa44-ed25519` and
    /// `ssh-ed25519`, and existing `ssh-rsa` keys, but Dern generates no `ssh-rsa`).
    #[value(name = "ssh", alias = "ssh-key")]
    Ssh,
}

/// SSH key algorithm selector for `dern item generate --kind ssh`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub enum SshAlgorithmArg {
    /// Post-quantum hybrid `ssh-mldsa44-ed25519` (supported for signing/agent
    /// loading in `dern ssh-agent`; store existing keys with `dern item set -t '#SshKey'`).
    #[value(name = "ssh-mldsa44-ed25519", alias = "mldsa44-ed25519", alias = "pqc")]
    Mldsa44Ed25519,
    /// `OpenSSH` `Ed25519` keypair (`ssh-ed25519`, default).
    #[default]
    #[value(name = "ssh-ed25519", alias = "ed25519")]
    Ed25519,
    /// Legacy RSA (`ssh-rsa`): refused, because Dern does not generate RSA keys.
    #[value(name = "ssh-rsa", alias = "rsa")]
    Rsa,
}

/// Word casing strategy for `dern item generate passphrase`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub enum PassphraseCaseArg {
    /// All lowercase words (`acorn-amber-ankle`).
    #[default]
    Lower,
    /// Every word title-cased (`Acorn-Amber-Ankle`).
    Title,
    /// Every word uppercase (`ACORN-AMBER-ANKLE`).
    Upper,
    /// Random per-word casing with mixed upper/lower guarantee.
    #[value(name = "random-word", alias = "random")]
    RandomWord,
}

impl PassphraseCaseArg {
    const fn to_core(self) -> WordCase {
        match self {
            Self::Lower => WordCase::Lower,
            Self::Title => WordCase::Title,
            Self::Upper => WordCase::Upper,
            Self::RandomWord => WordCase::RandomWord,
        }
    }
}

/// Format for `dern item generate token`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub enum TokenFormatArg {
    /// Lowercase hexadecimal.
    Hex,
    /// Unpadded URL-safe base64.
    #[default]
    #[value(name = "base64url", alias = "b64")]
    Base64Url,
    /// RFC 4122 version 4 UUID.
    #[value(name = "uuidv4", alias = "uuid")]
    UuidV4,
}

impl TokenFormatArg {
    const fn to_core(self) -> ApiTokenFormat {
        match self {
            Self::Hex => ApiTokenFormat::Hex,
            Self::Base64Url => ApiTokenFormat::Base64Url,
            Self::UuidV4 => ApiTokenFormat::UuidV4,
        }
    }
}

/// Arguments for `dern item generate`.
#[derive(Debug, Clone, Args)]
#[allow(clippy::struct_excessive_bools)] // CLI boolean flags map directly to generator options
pub struct GenerateArgs {
    /// Secret kind (`password`, `passphrase`, `pin`, `token`, `ssh`).
    #[arg(value_enum)]
    pub kind: Option<GenerateKindArg>,
    /// Secret kind flag (alternative to positional `kind`).
    #[arg(long = "kind", short = 'k', value_enum)]
    pub kind_flag: Option<GenerateKindArg>,

    /// Character length for passwords (`8..=128`, default 20) or digits for PINs (`4..=16`, default 6).
    #[arg(long, short = 'l')]
    pub length: Option<usize>,
    /// Disable uppercase ASCII letters in generated passwords.
    #[arg(long = "no-uppercase")]
    pub no_uppercase: bool,
    /// Disable lowercase ASCII letters in generated passwords.
    #[arg(long = "no-lowercase")]
    pub no_lowercase: bool,
    /// Disable digits in generated passwords.
    #[arg(long = "no-digits")]
    pub no_digits: bool,
    /// Disable punctuation symbols in generated passwords.
    #[arg(long = "no-symbols")]
    pub no_symbols: bool,
    /// Include visually ambiguous characters (`0`, `O`, `1`, `l`, `I`) in passwords.
    #[arg(long = "include-ambiguous")]
    pub include_ambiguous: bool,
    /// Custom character set guaranteed at least one character in generated passwords.
    #[arg(long = "custom-charset")]
    pub custom_charset: Option<String>,

    /// Number of Diceware words for passphrases (`3..=12`, default 6).
    #[arg(long, default_value_t = 6)]
    pub words: usize,
    /// Separator inserted between passphrase words.
    #[arg(long, default_value = "-")]
    pub separator: String,
    /// Word casing mode for passphrases.
    #[arg(long = "case", value_enum, default_value = "lower")]
    pub case_style: PassphraseCaseArg,
    /// Append a random decimal digit to a passphrase word.
    #[arg(long = "include-number")]
    pub include_number: bool,
    /// Append a random symbol to a passphrase word.
    #[arg(long = "include-symbol")]
    pub include_symbol: bool,

    /// Allow sequential or all-identical digits when generating PINs.
    #[arg(long = "allow-trivial")]
    pub allow_trivial: bool,

    /// Output format for API tokens (`hex`, `base64url`, `uuidv4`).
    #[arg(long = "token-format", value_enum, default_value = "base64url")]
    pub token_format: TokenFormatArg,
    /// Random byte count for `hex` / `base64url` API tokens (`16..=64`, default 32).
    #[arg(long = "bytes", default_value_t = 32)]
    pub byte_len: usize,
    /// Non-secret prefix prepended to generated API tokens (such as `dern_`).
    #[arg(long)]
    pub prefix: Option<String>,

    /// Optional single-line comment for generated SSH keys (`ssh-ed25519`).
    #[arg(long, default_value = "")]
    pub comment: String,
    /// SSH algorithm (`ssh-ed25519` default; `ssh-mldsa44-ed25519` is supported in
    /// `dern ssh-agent`, and `ssh-rsa` is refused: Dern does not generate RSA keys).
    #[arg(long = "ssh-algorithm", alias = "algorithm", value_enum)]
    pub ssh_algorithm: Option<SshAlgorithmArg>,

    /// Save the generated secret directly into a vault item with this name.
    #[arg(long)]
    pub save: Option<String>,
    /// Target vault name or reference when using `--save` (defaults to `Personal`).
    #[arg(long, default_value = "Personal")]
    pub vault: String,
    /// Explicit CUE item type when using `--save` (e.g. `#Login`, `#Secret`, `#ApiKey`, `#SshKey`).
    #[arg(long = "type", short = 't')]
    pub item_type: Option<String>,
    /// Optional username field when saving a `#Login`.
    #[arg(long)]
    pub username: Option<String>,
    /// Optional URL binding when saving a `#Login`.
    #[arg(long)]
    pub url: Option<String>,
    /// Optional notes when using `--save`.
    #[arg(long)]
    pub notes: Option<String>,
    /// Optional domain or label recorded alongside local encrypted generator history.
    #[arg(long)]
    pub domain: Option<String>,
    /// Skip recording the generated secret in local encrypted `TrustStore` v4 history.
    #[arg(long = "no-history")]
    pub no_history: bool,
    /// Also persist generator history in `TrustStore` v4 when keyring is unlocked via prompt.
    #[arg(long = "record-history")]
    pub record_history: bool,
    /// List locally encrypted generator history entries (30-day retention, secrets masked).
    #[arg(long = "list-history")]
    pub list_history: bool,
    /// Clear all locally encrypted generator history entries.
    #[arg(long = "clear-history")]
    pub clear_history: bool,
}

/// Arguments for `dern item edit`.
#[derive(Debug, Clone, Args)]
#[allow(clippy::struct_excessive_bools)] // CLI boolean flags map directly to item edit flags
pub struct EditArgs {
    /// Vault name/ref (when `item` is also given), or item name/ID/`dern://` ref.
    pub target: String,
    /// Item name or ID (when `target` is a vault).
    pub item: Option<String>,
    /// Vault name or reference (when passing a single item ID/name).
    #[arg(long)]
    pub vault: Option<String>,
    /// Rename the item.
    #[arg(long)]
    pub name: Option<String>,
    /// Add or update a field (`key=value`; repeatable, supports `key=-` and `key=@file`).
    #[arg(long = "field", short = 'f')]
    pub fields: Vec<String>,
    /// Remove a field by name (repeatable).
    #[arg(long = "unset-field")]
    pub unset_fields: Vec<String>,
    /// Set or update free-text notes.
    #[arg(long, conflicts_with = "clear_notes")]
    pub notes: Option<String>,
    /// Clear item notes.
    #[arg(long = "clear-notes")]
    pub clear_notes: bool,
    /// Add a tag (repeatable).
    #[arg(long)]
    pub tag: Vec<String>,
    /// Remove a tag (repeatable).
    #[arg(long)]
    pub untag: Vec<String>,
    /// Set or clear favourite flag (`--favorite` or `--favorite=false`).
    #[arg(long, num_args = 0..=1, default_missing_value = "true")]
    pub favorite: Option<bool>,
    /// Clear favourite flag.
    #[arg(long, conflicts_with = "favorite")]
    pub unfavorite: bool,
    /// Set or clear archived flag (`--archive` or `--archive=false`).
    #[arg(long, num_args = 0..=1, default_missing_value = "true")]
    pub archive: Option<bool>,
    /// Clear archived flag.
    #[arg(long, conflicts_with = "archive")]
    pub unarchive: bool,
    /// Add a URL binding (`https://...` or `androidapp://...`, repeatable).
    #[arg(long)]
    pub url: Vec<String>,
    /// Remove a matching URL binding (repeatable).
    #[arg(long = "remove-url")]
    pub remove_urls: Vec<String>,
    /// Add or update a custom section field (`Section:Label=Value`, repeatable).
    #[arg(long = "section-field")]
    pub section_fields: Vec<String>,
    /// Edit the item JSON interactively in `$VISUAL` / `$EDITOR` using a zero-wiped `0600` tempfile.
    #[arg(long, short = 'e')]
    pub editor: bool,
}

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
        /// Print only this field's value, derived fields included. A custom
        /// field is named by its label, or `Section:Label` when the label is
        /// not unique.
        #[arg(long)]
        field: Option<String>,
    },
    /// Partially edit an item via flags or interactively in `$EDITOR` (`0600` zero-wiped tempfile).
    Edit(EditArgs),
    /// Generate a live RFC 6238 TOTP code and remaining seconds for an item.
    Totp {
        /// Vault name/ref (when `item` is also given), or item name/ID/`dern://` ref.
        target: String,
        /// Item name or ID (when `target` is a vault).
        item: Option<String>,
        /// Optional vault name or reference (when passing a single item ID/name).
        #[arg(long)]
        vault: Option<String>,
        /// Stream live TOTP codes across interval rollovers until Ctrl+C.
        #[arg(long, short = 'w')]
        watch: bool,
    },
    /// Generate cryptographically random passwords, passphrases, PINs, tokens, or `OpenSSH` keys (`ssh-ed25519`).
    Generate(GenerateArgs),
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
#[allow(clippy::too_many_lines)] // flat subcommand dispatcher across item CRUD, TOTP, generator, edit, and blobs
pub async fn run(ctx: &Ctx, cmd: ItemCommand) -> Result<i32> {
    match cmd {
        ItemCommand::Generate(args) => return run_generate(ctx, args).await,
        ItemCommand::Totp {
            target,
            item,
            vault,
            watch,
        } => return run_totp(ctx, &target, item.as_deref(), vault.as_deref(), watch).await,
        ItemCommand::Edit(args) => return run_edit(ctx, args).await,
        ItemCommand::Get { vault, name, field } => {
            if let Some(mut client) = ctx.agent_session().await? {
                let detail = client.get_item(&vault, &name).await?;
                print_item_output(
                    &detail.name,
                    &detail.kind,
                    detail.version,
                    &detail.vault,
                    &detail.evaluated,
                    &detail.sections,
                    detail.notes.as_deref(),
                    detail.needs_rotation,
                    field.as_deref(),
                    ctx.is_json(),
                )?;
                return Ok(0);
            }
            let (engine, _) = ctx.engine().await?;
            get_item(&engine, &vault, &name, field.as_deref(), ctx.is_json()).await?;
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
                if ctx.is_json() {
                    let arr: Vec<serde_json::Value> = hits
                        .iter()
                        .map(serde_json::to_value)
                        .collect::<std::result::Result<_, _>>()?;
                    print_json(&serde_json::Value::Array(arr))?;
                } else {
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
            if ctx.is_json() {
                let arr: Vec<serde_json::Value> = hits
                    .iter()
                    .map(|hit| {
                        serde_json::json!({
                            "vault": hit.vault.as_str(),
                            "itemId": hit.item_id,
                            "name": hit.name,
                            "kind": hit.kind.as_str(),
                            "tags": hit.tags,
                            "urls": hit.urls,
                            "favorite": hit.favorite,
                            "archived": hit.archived,
                            "trashed": hit.trashed,
                            "hasTotp": hit.has_totp,
                            "updatedAt": hit.updated_at,
                        })
                    })
                    .collect();
                print_json(&serde_json::Value::Array(arr))?;
            } else {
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
                let mut parsed_fields = parse_fields(&fields)?;
                for f in &mut fields {
                    f.zeroize();
                }
                let _ = ItemType::parse(&kind)?;
                validate_item_totp_fields(&mut parsed_fields, &mut [])?;
                let payload = dern_agent::PutItemPayload {
                    name: name.clone(),
                    kind: kind.clone(),
                    fields: parsed_fields,
                    notes: notes.take(),
                    tags: Vec::new(),
                    favorite: false,
                    archived: false,
                    urls: Vec::new(),
                    sections: Vec::new(),
                };
                let (vref_str, item_id, version) = client.put_item(&vault, payload).await?;
                if ctx.is_json() {
                    print_json(&serde_json::json!({
                        "vault": vref_str,
                        "itemId": item_id,
                        "name": name,
                        "kind": kind,
                        "version": version,
                    }))?;
                } else {
                    println!("Saved {} (version {version}).", sanitize_terminal(&name));
                }
                return Ok(0);
            }
            let (engine, _) = ctx.engine().await?;
            set_item(&engine, &vault, &name, &kind, fields, notes, ctx.is_json()).await?;
            return Ok(0);
        }
        _ => {}
    }
    let (engine, _) = ctx.engine().await?;
    match cmd {
        ItemCommand::Generate(_)
        | ItemCommand::Totp { .. }
        | ItemCommand::Edit(_)
        | ItemCommand::Set { .. }
        | ItemCommand::Get { .. }
        | ItemCommand::Search { .. } => {
            unreachable!("handled above")
        }
        ItemCommand::List { vault } => list_items(&engine, &vault, ctx.is_json()).await?,
        ItemCommand::History { vault, name } => {
            let vault = resolve_vault(&engine, &vault).await?;
            let versions = engine.item_history(&vault, &name).await?;
            if ctx.is_json() {
                let arr: Vec<serde_json::Value> = versions
                    .iter()
                    .map(|v| {
                        let state = if v.plaintext.deleted {
                            "deleted"
                        } else if v.plaintext.is_trashed() {
                            "trashed"
                        } else if v.plaintext.archived {
                            "archived"
                        } else {
                            "active"
                        };
                        serde_json::json!({
                            "version": v.record.version,
                            "epoch": v.record.epoch,
                            "digest": hex(&v.record.digest()),
                            "authorDid": v.record.author.did,
                            "authorDevice": v.record.author.device.0,
                            "createdAt": v.record.created_at.unwrap_or(v.plaintext.updated_at),
                            "name": v.plaintext.name,
                            "kind": v.plaintext.kind.as_str(),
                            "state": state,
                        })
                    })
                    .collect();
                print_json(&serde_json::Value::Array(arr))?;
            } else {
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
        }
        ItemCommand::Restore {
            vault,
            name,
            version,
        } => {
            let vault = resolve_vault(&engine, &vault).await?;
            let rec = engine.restore_version(&vault, &name, version).await?;
            if ctx.is_json() {
                print_json(&serde_json::json!({
                    "vault": rec.vault,
                    "itemId": rec.item_id,
                    "name": name,
                    "restoredFrom": version,
                    "version": rec.version,
                }))?;
            } else {
                println!(
                    "Restored {} from v{version} as v{}.",
                    sanitize_terminal(&name),
                    rec.version
                );
            }
        }
        ItemCommand::Trash { vault, name } => {
            let vault = resolve_vault(&engine, &vault).await?;
            let rec = engine.trash_item(&vault, &name).await?;
            if ctx.is_json() {
                print_json(&serde_json::json!({
                    "vault": rec.vault,
                    "itemId": rec.item_id,
                    "name": name,
                    "version": rec.version,
                    "trashed": true,
                }))?;
            } else {
                println!(
                    "Moved {} to Trash (v{}).",
                    sanitize_terminal(&name),
                    rec.version
                );
            }
        }
        ItemCommand::Untrash { vault, name } => {
            let vault = resolve_vault(&engine, &vault).await?;
            let rec = engine.restore_trashed_item(&vault, &name).await?;
            if ctx.is_json() {
                print_json(&serde_json::json!({
                    "vault": rec.vault,
                    "itemId": rec.item_id,
                    "name": name,
                    "version": rec.version,
                    "trashed": false,
                }))?;
            } else {
                println!(
                    "Restored {} from Trash (v{}).",
                    sanitize_terminal(&name),
                    rec.version
                );
            }
        }
        ItemCommand::Purge { vault, name } => {
            let vault = resolve_vault(&engine, &vault).await?;
            let rec = engine.purge_trashed_item(&vault, &name).await?;
            if ctx.is_json() {
                print_json(&serde_json::json!({
                    "vault": rec.vault,
                    "itemId": rec.item_id,
                    "name": name,
                    "version": rec.version,
                    "purged": true,
                }))?;
            } else {
                println!(
                    "Permanently purged {} (v{}).",
                    sanitize_terminal(&name),
                    rec.version
                );
            }
        }
        ItemCommand::Trashed { vault } => {
            let view = engine
                .open_vault(&resolve_vault(&engine, &vault).await?)
                .await?;
            if ctx.is_json() {
                let arr: Vec<serde_json::Value> = view
                    .trashed_items()
                    .into_iter()
                    .map(|item| {
                        serde_json::json!({
                            "vault": view.vault.as_str(),
                            "itemId": item.record.item_id,
                            "name": item.plaintext.name,
                            "kind": item.plaintext.kind.as_str(),
                            "version": item.record.version,
                            "deletedAt": item.plaintext.deleted_at,
                        })
                    })
                    .collect();
                print_json(&serde_json::Value::Array(arr))?;
            } else {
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
            }
            print_warnings(&view.warnings);
        }
        ItemCommand::Conflicts { vault } => {
            let vault = resolve_vault(&engine, &vault).await?;
            let conflicts = engine.list_conflicts(&vault).await?;
            if ctx.is_json() {
                let arr: Vec<serde_json::Value> = conflicts
                    .iter()
                    .map(|c| {
                        let branches: Vec<serde_json::Value> = c
                            .branches
                            .iter()
                            .map(|b| {
                                serde_json::json!({
                                    "version": b.record.version,
                                    "digest": hex(&b.record.digest()),
                                    "authorDid": b.record.author.did,
                                    "name": b.plaintext.name,
                                })
                            })
                            .collect();
                        serde_json::json!({
                            "itemId": c.item_id,
                            "winner": {
                                "version": c.winner.record.version,
                                "digest": hex(&c.winner.record.digest()),
                                "authorDid": c.winner.record.author.did,
                                "name": c.winner.plaintext.name,
                            },
                            "branches": branches,
                        })
                    })
                    .collect();
                print_json(&serde_json::Value::Array(arr))?;
            } else {
                for c in conflicts {
                    println!(
                        "item={}  winner=v{} ({}) by {}",
                        sanitize_terminal(&c.item_id),
                        c.winner.record.version,
                        hex(&c.winner.record.digest()),
                        sanitize_terminal(&c.winner.record.author.did),
                    );
                    for b in c.branches {
                        println!(
                            "  branch=v{} ({}) by {}",
                            b.record.version,
                            hex(&b.record.digest()),
                            sanitize_terminal(&b.record.author.did),
                        );
                    }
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
            if ctx.is_json() {
                print_json(&serde_json::json!({
                    "vault": rec.vault,
                    "itemId": rec.item_id,
                    "version": rec.version,
                }))?;
            } else {
                println!(
                    "Resolved conflict on {} as v{}.",
                    sanitize_terminal(&item_id),
                    rec.version
                );
            }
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
                ctx.is_json(),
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
                ctx.is_json(),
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
                ctx.is_json(),
            )
            .await?;
        }
        ItemCommand::Blob(blob_cmd) => run_blob(&engine, blob_cmd, ctx.is_json()).await?,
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
        } => {
            share_item(&engine, &vault, &name, &account, &role, ttl.as_deref(), yes).await?;
        }
    }
    Ok(0)
}

async fn run_blob(engine: &crate::context::DernEngine, cmd: BlobCommand, json: bool) -> Result<()> {
    match cmd {
        BlobCommand::Upload {
            vault,
            item,
            file,
            mime,
        } => blob_upload(engine, &vault, &item, &file, &mime, json).await,
        BlobCommand::Download {
            vault,
            item,
            blob_id,
            out,
        } => blob_download(engine, &vault, &item, &blob_id, &out, json).await,
        BlobCommand::List { vault, item } => {
            let vault = resolve_vault(engine, &vault).await?;
            let view = engine.open_vault(&vault).await?;
            let found = view.item(&item)?;
            if json {
                let arr: Vec<serde_json::Value> = found
                    .plaintext
                    .attachments
                    .iter()
                    .map(|att| {
                        serde_json::json!({
                            "blobId": att.blob_id,
                            "filename": att.filename,
                            "mimeType": att.mime_type,
                            "sizeBytes": att.size_bytes,
                        })
                    })
                    .collect();
                print_json(&serde_json::Value::Array(arr))?;
            } else {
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
            Ok(())
        }
        BlobCommand::Rm {
            vault,
            item,
            blob_id,
        } => {
            let vault = resolve_vault(engine, &vault).await?;
            let rec = engine.delete_attachment(&vault, &item, &blob_id).await?;
            if json {
                print_json(&serde_json::json!({
                    "vault": rec.vault,
                    "itemId": rec.item_id,
                    "removedBlobId": blob_id,
                    "version": rec.version,
                }))?;
            } else {
                println!(
                    "Removed blob {} from {} (v{}).",
                    sanitize_terminal(&blob_id),
                    sanitize_terminal(&item),
                    rec.version
                );
            }
            Ok(())
        }
    }
}

async fn blob_upload(
    engine: &crate::context::DernEngine,
    vault: &str,
    item: &str,
    file: &Path,
    mime: &str,
    json: bool,
) -> Result<()> {
    let vault = resolve_vault(engine, vault).await?;
    let meta =
        std::fs::symlink_metadata(file).with_context(|| format!("checking {}", file.display()))?;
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
    let data =
        Zeroizing::new(std::fs::read(file).with_context(|| format!("reading {}", file.display()))?);
    let att = engine
        .upload_attachment(&vault, item, &filename, mime, &data)
        .await?;
    if json {
        print_json(&serde_json::json!({
            "blobId": att.blob_id,
            "filename": att.filename,
            "mimeType": att.mime_type,
            "sizeBytes": att.size_bytes,
        }))?;
    } else {
        println!(
            "Uploaded {} ({} bytes) as blob {}.",
            sanitize_terminal(&att.filename),
            att.size_bytes,
            sanitize_terminal(&att.blob_id)
        );
    }
    Ok(())
}

async fn blob_download(
    engine: &crate::context::DernEngine,
    vault: &str,
    item: &str,
    blob_id: &str,
    out: &Path,
    json: bool,
) -> Result<()> {
    let vault = resolve_vault(engine, vault).await?;
    let (att, data) = engine.download_attachment(&vault, item, blob_id).await?;
    write_private_new(out, &data)
        .with_context(|| format!("writing decrypted attachment to {}", out.display()))?;
    if json {
        print_json(&serde_json::json!({
            "blobId": att.blob_id,
            "filename": att.filename,
            "sizeBytes": att.size_bytes,
            "outFile": out.display().to_string(),
        }))?;
    } else {
        println!(
            "Downloaded {} ({} bytes) to {}.",
            sanitize_terminal(&att.filename),
            att.size_bytes,
            out.display()
        );
    }
    Ok(())
}

fn validate_item_totp_fields(
    fields: &mut BTreeMap<String, String>,
    sections: &mut [CustomSection],
) -> Result<()> {
    if let Some(raw) = fields.get_mut("totp")
        && !raw.trim().is_empty()
    {
        *raw = validate_totp_secret(raw)?;
    }
    for sec in sections {
        for cf in &mut sec.fields {
            if cf.kind == CustomFieldKind::Totp && !cf.value.trim().is_empty() {
                cf.value = validate_totp_secret(&cf.value)?;
            }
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
    json: bool,
) -> Result<()> {
    let vault = resolve_vault(engine, vault).await?;
    let mut parsed_fields = parse_fields(&fields)?;
    for f in &mut fields {
        f.zeroize();
    }
    validate_item_totp_fields(&mut parsed_fields, &mut [])?;
    let input = ItemInput {
        name: name.to_owned(),
        kind: ItemType::parse(kind)?,
        fields: parsed_fields,
        notes: notes.take(),
    };
    let rec = engine.put_item(&vault, input).await?;
    if json {
        print_json(&serde_json::json!({
            "vault": rec.vault,
            "itemId": rec.item_id,
            "name": name,
            "kind": kind,
            "version": rec.version,
        }))?;
    } else {
        println!(
            "Saved {} (version {}).",
            sanitize_terminal(name),
            rec.version
        );
    }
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

/// The custom sections a person may see and edit: all but the one holding
/// passkey private keys.
fn editable_sections(sections: &[CustomSection]) -> Vec<&CustomSection> {
    sections
        .iter()
        .filter(|s| s.title != PASSKEY_SECTION_TITLE)
        .collect()
}

/// Finds the value `--field` names: a typed or derived field, else a custom
/// field by its label or as `Section:Label`.
fn select_field<'a>(
    name: &str,
    value: &'a serde_json::Value,
    sections: &[CustomSection],
    field: &str,
) -> Result<Cow<'a, serde_json::Value>> {
    if let Some(typed) = value.get(field) {
        return Ok(Cow::Borrowed(typed));
    }
    let custom: Vec<(&str, &CustomField)> = editable_sections(sections)
        .into_iter()
        .flat_map(|s| s.fields.iter().map(|f| (s.title.as_str(), f)))
        .collect();
    let mut matches: Vec<_> = custom.iter().filter(|(_, f)| f.label == field).collect();
    if matches.is_empty() {
        matches = custom
            .iter()
            .filter(|(title, f)| {
                field
                    .strip_prefix(title)
                    .and_then(|rest| rest.strip_prefix(':'))
                    == Some(f.label.as_str())
            })
            .collect();
    }
    match matches.as_slice() {
        [(_, found)] => Ok(Cow::Owned(serde_json::Value::from(found.value.as_str()))),
        [] => bail!(
            "{} has no field {:?}",
            sanitize_terminal(name),
            sanitize_terminal(field)
        ),
        several => {
            let titles: Vec<String> = several
                .iter()
                .map(|(title, _)| format!("{:?}", sanitize_terminal(title)))
                .collect();
            bail!(
                "{} has {} custom fields called {:?}, in sections {}; name one as `Section:Label`, or leave out --field to see them all",
                sanitize_terminal(name),
                several.len(),
                sanitize_terminal(field),
                titles.join(", ")
            )
        }
    }
}

#[allow(clippy::too_many_arguments)] // formatting helper accepting decoupled agent/engine item fields
fn print_item_output(
    name: &str,
    kind: &str,
    version: u64,
    vault: &str,
    value: &serde_json::Value,
    sections: &[CustomSection],
    notes: Option<&str>,
    needs_rotation: bool,
    field: Option<&str>,
    json: bool,
) -> Result<()> {
    let is_tty = std::io::stdout().is_terminal();
    if let Some(field) = field {
        let matched = select_field(name, value, sections, field)?;
        let matched = matched.as_ref();
        if json {
            print_json(&serde_json::json!({
                "name": name,
                "type": kind,
                "version": version,
                "vault": vault,
                "field": field,
                "value": matched,
            }))?;
            return Ok(());
        }
        match matched {
            serde_json::Value::String(s) => {
                if is_tty {
                    println!("{}", sanitize_terminal_keep_newlines(s));
                } else {
                    println!("{s}");
                }
            }
            other => {
                let text = other.to_string();
                if is_tty {
                    println!("{}", sanitize_terminal(&text));
                } else {
                    println!("{text}");
                }
            }
        }
    } else {
        let out = serde_json::json!({
            "name": name,
            "type": kind,
            "version": version,
            "vault": vault,
            "fields": value,
            "sections": editable_sections(sections),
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
    json: bool,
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
        &item.plaintext.sections,
        item.plaintext.notes.as_deref(),
        item.plaintext.needs_rotation,
        field,
        json,
    )
}

async fn list_items(engine: &crate::context::DernEngine, vault: &str, json: bool) -> Result<()> {
    let view = engine
        .open_vault(&resolve_vault(engine, vault).await?)
        .await?;
    if json {
        let arr: Vec<serde_json::Value> = view
            .items()
            .into_iter()
            .map(|(name, item)| {
                let p = &item.plaintext;
                serde_json::json!({
                    "vault": view.vault.as_str(),
                    "itemId": item.record.item_id,
                    "name": name,
                    "kind": p.kind.as_str(),
                    "version": item.record.version,
                    "tags": p.tags,
                    "favorite": p.favorite,
                    "archived": p.archived,
                    "needsRotation": p.needs_rotation,
                    "hasTotp": p.has_totp(),
                    "conflicts": view.item_conflicts(&item.record.item_id).len(),
                })
            })
            .collect();
        print_json(&serde_json::Value::Array(arr))?;
    } else {
        for (name, item) in view.items() {
            let p = &item.plaintext;
            let note = if p.kind.as_str() == ItemType::LINK {
                format!(
                    "  -> {}",
                    sanitize_terminal(p.fields.get("vault").map_or("?", String::as_str))
                )
            } else if !view.item_conflicts(&item.record.item_id).is_empty() {
                // Edits are refused until a branch is chosen.
                "  [conflict: dern item conflicts]".to_owned()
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
    }
    print_warnings(&view.warnings);
    Ok(())
}

#[allow(clippy::too_many_arguments)] // maps directly onto CLI `item share` flags
async fn share_item(
    engine: &crate::context::DernEngine,
    vault: &str,
    name: &str,
    account: &str,
    role: &str,
    ttl: Option<&str>,
    yes: bool,
) -> Result<()> {
    let vault = resolve_vault(engine, vault).await?;
    let did = resolve_account(engine, account).await?;
    confirm_account_interactive(engine, &did, yes).await?;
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

// ─── TOTP (`dern item totp`) ────────────────────────────────────────────────

struct ResolvedItemTarget {
    vault: VaultRef,
    vault_name: String,
    item_name: String,
    plaintext: ItemPlaintext,
}

async fn resolve_target_in_engine<N: Network, T: TrustStore, C: Clock>(
    engine: &Engine<N, T, C>,
    target: &str,
    item_arg: Option<&str>,
    vault_flag: Option<&str>,
) -> Result<(ResolvedItemTarget, Option<String>, Option<String>)> {
    if let Some(item) = item_arg {
        if vault_flag.is_some() {
            bail!("pass either `<vault> <item>` or `--vault <vault> <item>`, not both");
        }
        let vref = resolve_vault(engine, target).await?;
        let view = engine.open_vault(&vref).await?;
        let found = find_editable_item(&view, item)?;
        return Ok((found, None, None));
    }

    if target
        .get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case("dern://"))
    {
        let parsed = SecretRef::parse(target)?;
        let vref = resolve_vault(engine, &parsed.vault).await?;
        let view = engine.open_vault(&vref).await?;
        let found = find_editable_item(&view, &parsed.item)?;
        return Ok((found, parsed.section, parsed.field));
    }

    if let Some(v) = vault_flag {
        let vref = resolve_vault(engine, v).await?;
        let view = engine.open_vault(&vref).await?;
        let found = find_editable_item(&view, target)?;
        return Ok((found, None, None));
    }

    let mut matches = Vec::new();
    let mut unopened = UnopenedVaults::default();
    for vref in engine.list_vaults().await? {
        let view = match engine.open_vault(&vref).await {
            Ok(view) => view,
            Err(e) => {
                engine
                    .note_unopened_vault(&mut unopened, &vref, e, |view| {
                        find_editable_item(view, target).is_ok()
                    })
                    .await?;
                continue;
            }
        };
        if let Ok(found) = find_editable_item(&view, target) {
            matches.push(found);
        }
    }
    check_unopened_vaults(
        unopened,
        &engine.identity().did,
        &matches.iter().map(|found| &found.vault).collect::<Vec<_>>(),
    )?;
    match matches.len() {
        0 => bail!(
            "item {:?} not found in any readable vault",
            sanitize_terminal(target)
        ),
        1 => Ok((matches.into_iter().next().expect("len == 1"), None, None)),
        _ => {
            let locs: Vec<String> = matches
                .iter()
                .map(|m| sanitize_terminal(&m.vault_name))
                .collect();
            bail!(
                "item {:?} matches multiple vaults ({}); pass `--vault <vault>` or `<vault> <item>`",
                sanitize_terminal(target),
                locs.join(", ")
            );
        }
    }
}

fn find_editable_item(view: &VaultView, name_or_id: &str) -> Result<ResolvedItemTarget> {
    if let Some(by_id) = view.latest.get(name_or_id).filter(|i| {
        !i.plaintext.deleted && !i.plaintext.is_trashed() && !i.plaintext.kind.is_internal()
    }) {
        return Ok(ResolvedItemTarget {
            vault: view.vault.clone(),
            vault_name: view.name.clone(),
            item_name: by_id.plaintext.name.clone(),
            plaintext: by_id.plaintext.clone(),
        });
    }
    if let Some(&active) = view.items().get(name_or_id) {
        return Ok(ResolvedItemTarget {
            vault: view.vault.clone(),
            vault_name: view.name.clone(),
            item_name: active.plaintext.name.clone(),
            plaintext: active.plaintext.clone(),
        });
    }
    if let Some(arch) = view
        .archived_items()
        .into_iter()
        .find(|i| i.plaintext.name == name_or_id)
    {
        return Ok(ResolvedItemTarget {
            vault: view.vault.clone(),
            vault_name: view.name.clone(),
            item_name: arch.plaintext.name.clone(),
            plaintext: arch.plaintext.clone(),
        });
    }
    bail!(
        "item {:?} not found in vault {:?}",
        sanitize_terminal(name_or_id),
        sanitize_terminal(&view.name)
    )
}

async fn resolve_totp_via_agent(
    client: &mut dern_agent::AgentClient,
    target: &str,
    item: Option<&str>,
    vault_flag: Option<&str>,
) -> Result<(String, String, Zeroizing<String>)> {
    let (detail, sec_hint, field_hint) = if let Some(item_name) = item {
        if vault_flag.is_some() {
            bail!("pass either `<vault> <item>` or `--vault <vault> <item>`, not both");
        }
        (client.get_item(target, item_name).await?, None, None)
    } else if target
        .get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case("dern://"))
    {
        let parsed = SecretRef::parse(target)?;
        let detail = client.get_item(&parsed.vault, &parsed.item).await?;
        (detail, parsed.section, parsed.field)
    } else if let Some(v_arg) = vault_flag {
        (client.get_item(v_arg, target).await?, None, None)
    } else {
        let hits = client.search_items(None, target, true, false).await?;
        let exact: Vec<_> = hits
            .iter()
            .filter(|h| h.item_id == target || h.name == target)
            .collect();
        let chosen = match exact.len().cmp(&1) {
            std::cmp::Ordering::Equal => exact[0],
            std::cmp::Ordering::Greater => {
                let locs: Vec<String> = exact.iter().map(|h| sanitize_terminal(&h.vault)).collect();
                bail!(
                    "item {:?} matches multiple vaults ({}); pass `--vault <vault>` or `<vault> <item>`",
                    sanitize_terminal(target),
                    locs.join(", ")
                );
            }
            std::cmp::Ordering::Less => {
                let ci: Vec<_> = hits
                    .iter()
                    .filter(|h| h.name.eq_ignore_ascii_case(target))
                    .collect();
                match ci.len() {
                    0 => bail!("item {:?} not found", sanitize_terminal(target)),
                    1 => ci[0],
                    _ => {
                        let locs: Vec<String> =
                            ci.iter().map(|h| sanitize_terminal(&h.vault)).collect();
                        bail!(
                            "item {:?} matches multiple vaults ({}); pass `--vault <vault>` or `<vault> <item>`",
                            sanitize_terminal(target),
                            locs.join(", ")
                        );
                    }
                }
            }
        };
        (
            client.get_item(&chosen.vault, &chosen.item_id).await?,
            None,
            None,
        )
    };
    let mut pt = ItemPlaintext::new(detail.name.clone(), ItemType::parse(&detail.kind)?);
    pt.fields = detail.fields.clone();
    pt.sections.clone_from(&detail.sections);
    let sec = extract_item_totp_secret(&pt, sec_hint.as_deref(), field_hint.as_deref())
        .map_err(ResolveError::into_anyhow)?;
    Ok((detail.vault.clone(), detail.name.clone(), sec))
}

async fn run_totp(
    ctx: &Ctx,
    target: &str,
    item: Option<&str>,
    vault_flag: Option<&str>,
    watch: bool,
) -> Result<i32> {
    let (vault_ref, item_name, totp_secret) = if let Some(mut client) = ctx.agent_session().await? {
        resolve_totp_via_agent(&mut client, target, item, vault_flag).await?
    } else {
        let (engine, _) = ctx.engine().await?;
        let (resolved, sec_hint, field_hint) =
            resolve_target_in_engine(&engine, target, item, vault_flag).await?;
        // Follow shared item link if applicable.
        let (effective_vault, effective_name, pt) =
            if resolved.plaintext.kind.as_str() == ItemType::LINK {
                let got = engine
                    .get_item(&resolved.vault, &resolved.item_name)
                    .await?;
                (
                    got.vault.as_str().to_owned(),
                    got.plaintext.name.clone(),
                    got.plaintext,
                )
            } else {
                (
                    resolved.vault.as_str().to_owned(),
                    resolved.item_name,
                    resolved.plaintext,
                )
            };
        let sec = extract_item_totp_secret(&pt, sec_hint.as_deref(), field_hint.as_deref())
            .map_err(ResolveError::into_anyhow)?;
        (effective_vault, effective_name, sec)
    };

    let totp_secret = Zeroizing::new(validate_totp_secret(&totp_secret)?);

    if !watch {
        let res = totp_at(&totp_secret, SystemClock.now())?;
        if ctx.is_json() {
            print_json(&serde_json::json!({
                "vault": vault_ref,
                "item": item_name,
                "code": res.code,
                "remaining": res.remaining,
                "period": res.period,
            }))?;
        } else {
            println!("{}  ({}s remaining)", res.code, res.remaining);
        }
        return Ok(0);
    }

    let mut last_bucket = u64::MAX;
    loop {
        let now = SystemClock.now();
        let res = totp_at(&totp_secret, now)?;
        let bucket = now / res.period.max(1);
        if bucket != last_bucket {
            last_bucket = bucket;
            if ctx.is_json() {
                let line = serde_json::json!({
                    "vault": vault_ref,
                    "item": item_name,
                    "code": res.code,
                    "remaining": res.remaining,
                    "period": res.period,
                });
                println!("{}", serde_json::to_string(&line)?);
            } else {
                println!("{}  ({}s remaining)", res.code, res.remaining);
            }
            let _ = std::io::stdout().flush();
        }
        tokio::select! {
            ctrl = tokio::signal::ctrl_c() => {
                let _ = ctrl;
                break;
            }
            () = tokio::time::sleep(std::time::Duration::from_secs(1)) => {}
        }
    }
    Ok(0)
}

// ─── Unified Secret Generator (`dern item generate`) ────────────────────────

fn build_generator_request(args: &GenerateArgs) -> Result<(GenerateKindArg, GeneratorRequest)> {
    let kind = match (args.kind, args.kind_flag) {
        (Some(a), Some(b)) if a != b => {
            bail!("conflicting generator kinds specified positionally and via `--kind`");
        }
        (Some(k), _) | (_, Some(k)) => k,
        (None, None) => GenerateKindArg::Password,
    };
    if kind != GenerateKindArg::Ssh && args.ssh_algorithm.is_some() {
        bail!("`--ssh-algorithm` is only valid with `--kind ssh`");
    }
    let req = match kind {
        GenerateKindArg::Password => GeneratorRequest::Password(PasswordOptions {
            length: args.length.unwrap_or(20),
            uppercase: !args.no_uppercase,
            lowercase: !args.no_lowercase,
            digits: !args.no_digits,
            symbols: !args.no_symbols,
            custom_charset: args.custom_charset.clone(),
            exclude_ambiguous: !args.include_ambiguous,
        }),
        GenerateKindArg::Passphrase => GeneratorRequest::Passphrase(PassphraseOptions {
            words: args.words,
            separator: args.separator.clone(),
            case: args.case_style.to_core(),
            include_number: args.include_number,
            include_symbol: args.include_symbol,
        }),
        GenerateKindArg::Pin => GeneratorRequest::Pin(PinOptions {
            length: args.length.unwrap_or(6),
            avoid_trivial: !args.allow_trivial,
        }),
        GenerateKindArg::Token => GeneratorRequest::ApiToken(ApiTokenOptions {
            format: args.token_format.to_core(),
            byte_len: args.byte_len,
            prefix: args.prefix.clone(),
        }),
        GenerateKindArg::Ssh => match args.ssh_algorithm.unwrap_or_default() {
            SshAlgorithmArg::Ed25519 => GeneratorRequest::SshKey(SshKeyOptions {
                comment: args.comment.clone(),
            }),
            SshAlgorithmArg::Rsa => {
                bail!(
                    "Dern does not generate RSA SSH keys; use ssh-mldsa44-ed25519 or ssh-ed25519"
                );
            }
            SshAlgorithmArg::Mldsa44Ed25519 => {
                bail!(
                    "post-quantum `ssh-mldsa44-ed25519` generation is not yet available in `dern item generate`; generate `ssh-ed25519` or store an existing `ssh-mldsa44-ed25519` key with `dern item set ... -t '#SshKey'` for `dern ssh-agent`"
                );
            }
        },
    };
    Ok((kind, req))
}

async fn open_local_store(ctx: &Ctx) -> Result<dern_store::TursoTrustStore> {
    if sealed_scheme(&ctx.keyring_path())?.is_none() {
        bail!("this device is not set up; run `dern init`, `dern recover` or `dern device join`");
    }
    let contents = ctx.keyring()?.load()?;
    ctx.store(&contents).await
}

#[allow(clippy::too_many_lines)] // flat generator + history handler across five secret kinds
async fn run_generate(ctx: &Ctx, args: GenerateArgs) -> Result<i32> {
    if args.list_history {
        let store = open_local_store(ctx).await?;
        let entries = store.generated_history(SystemClock.now(), Some(50)).await?;
        if ctx.is_json() {
            let arr: Vec<serde_json::Value> = entries
                .iter()
                .map(|e| {
                    serde_json::json!({
                        "id": e.id,
                        "kind": e.kind.as_str(),
                        "maskedPreview": mask_preview(&e.value),
                        "length": e.value.chars().count(),
                        "domain": e.domain,
                        "createdAt": e.created_at,
                    })
                })
                .collect();
            print_json(&serde_json::Value::Array(arr))?;
        } else if entries.is_empty() {
            println!("No generator history entries.");
        } else {
            for e in entries {
                println!(
                    "{}  {:<10}  {}  domain={}  createdAt={}",
                    sanitize_terminal(&e.id),
                    e.kind.as_str(),
                    mask_preview(&e.value),
                    sanitize_terminal(e.domain.as_deref().unwrap_or("-")),
                    e.created_at,
                );
            }
        }
        return Ok(0);
    }

    if args.clear_history {
        let store = open_local_store(ctx).await?;
        store.clear_generated_history().await?;
        if ctx.is_json() {
            print_json(&serde_json::json!({ "cleared": true }))?;
        } else {
            println!("Cleared local generator history.");
        }
        return Ok(0);
    }

    let (_kind, req) = build_generator_request(&args)?;
    let generated = generate_secret_core(&req)?;

    let keyring_exists = sealed_scheme(&ctx.keyring_path())?.is_some();
    let should_record_history = !args.no_history
        && keyring_exists
        && (args.record_history
            || args.save.is_some()
            || std::env::var_os("DERN_PASSPHRASE").is_some());

    let mut history_id: Option<String> = None;
    let mut saved_vault_str: Option<String> = None;
    let mut saved_item_name: Option<String> = None;
    let mut saved_version: Option<u64> = None;

    let make_history_entry = |now: u64| {
        let id = format!("gen-{}", hex(&random::<12>()));
        let domain = args
            .domain
            .as_deref()
            .or(args.url.as_deref())
            .or(args.save.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let entry = GeneratorHistoryEntry::new(
            id.clone(),
            generated.kind,
            Zeroizing::new(generated.value.as_str().to_owned()),
            domain,
            now,
        );
        (id, entry)
    };

    if let Some(save_name) = &args.save {
        let (engine, _) = ctx.engine().await?;
        let now = SystemClock.now();
        if should_record_history {
            let (id, entry) = make_history_entry(now);
            engine.trust().record_generated(&entry).await?;
            history_id = Some(id);
        }
        let vref = resolve_vault(&engine, &args.vault).await?;
        let rich = build_generated_rich_item(save_name, &generated, &args)?;
        let rec = engine.put_rich_item(&vref, rich).await?;
        saved_vault_str = Some(rec.vault);
        saved_item_name = Some(save_name.clone());
        saved_version = Some(rec.version);
    } else if should_record_history {
        let store = open_local_store(ctx).await?;
        let (id, entry) = make_history_entry(SystemClock.now());
        store.record_generated(&entry).await?;
        history_id = Some(id);
    }

    if ctx.is_json() {
        print_json(&serde_json::json!({
            "kind": generated.kind.as_str(),
            "value": generated.value.as_str(),
            "publicValue": generated.public_value,
            "fingerprint": generated.fingerprint,
            "strength": {
                "theoreticalBits": generated.strength.theoretical_bits,
                "shannonBits": generated.strength.shannon_bits,
                "effectiveBits": generated.strength.effective_bits,
                "level": generated.strength.level.as_str(),
                "poolSize": generated.strength.pool_size,
            },
            "historyId": history_id,
            "savedVault": saved_vault_str,
            "savedItem": saved_item_name,
            "savedVersion": saved_version,
        }))?;
    } else {
        if let (Some(sv), Some(si), Some(ver)) = (saved_vault_str, saved_item_name, saved_version) {
            eprintln!(
                "Saved {} to {} (v{}).",
                sanitize_terminal(&si),
                sanitize_terminal(&sv),
                ver
            );
        }
        if let Some(fp) = &generated.fingerprint {
            eprintln!("Fingerprint: {}", sanitize_terminal(fp));
        }
        if let Some(pub_k) = &generated.public_value {
            eprintln!("Public key:  {}", sanitize_terminal(pub_k));
        }
        println!("{}", generated.value.as_str());
    }

    Ok(0)
}

fn build_generated_rich_item(
    save_name: &str,
    generated: &dern_core::generate::GeneratedSecret,
    args: &GenerateArgs,
) -> Result<RichItemInput> {
    let default_kind = match generated.kind {
        GeneratedKind::SshKey => "#SshKey",
        GeneratedKind::ApiToken => "#ApiKey",
        GeneratedKind::Password | GeneratedKind::Passphrase | GeneratedKind::Pin => {
            if args.username.is_some() || args.url.is_some() {
                "#Login"
            } else {
                "#Secret"
            }
        }
    };
    let kind = ItemType::parse(args.item_type.as_deref().unwrap_or(default_kind))?;
    let mut fields = BTreeMap::new();
    match kind.as_str() {
        "#Login" => {
            fields.insert("password".into(), generated.value.as_str().to_owned());
            if let Some(u) = &args.username {
                fields.insert("username".into(), u.clone());
            }
            if let Some(url) = &args.url {
                fields.insert("url".into(), url.clone());
            }
        }
        "#ApiKey" => {
            fields.insert("key".into(), generated.value.as_str().to_owned());
            if let Some(svc) = &args.domain {
                fields.insert("service".into(), svc.clone());
            }
        }
        "#SshKey" => {
            fields.insert("privateKey".into(), generated.value.as_str().to_owned());
            if let Some(pub_k) = &generated.public_value {
                fields.insert("publicKey".into(), pub_k.clone());
            }
        }
        _ => {
            fields.insert("value".into(), generated.value.as_str().to_owned());
        }
    }
    let mut urls = Vec::new();
    if let Some(url) = &args.url {
        urls.push(UrlBinding {
            url: url.clone(),
            mode: UrlMatchMode::Domain,
            label: None,
        });
    }
    Ok(RichItemInput {
        name: save_name.to_owned(),
        kind,
        fields,
        notes: args.notes.clone(),
        tags: Vec::new(),
        favorite: false,
        archived: false,
        urls,
        sections: Vec::new(),
        attachments: Vec::new(),
    })
}

fn mask_preview(val: &str) -> String {
    let count = val.chars().count();
    if count <= 4 {
        "••••".to_owned()
    } else {
        let prefix: String = val.chars().take(2).collect();
        format!("{prefix}••••••••")
    }
}

// ─── Partial & Interactive Editor (`dern item edit`) ────────────────────────

/// RAII temp-file holder that zero-overwrites, syncs, truncates, and unlinks on drop.
struct WipedTempFile {
    _dir: tempfile::TempDir,
    path: PathBuf,
}

impl WipedTempFile {
    fn create_0600(prefix: &str, filename: &str, contents: &[u8]) -> Result<Self> {
        let dir = tempfile::Builder::new()
            .prefix(prefix)
            .tempdir()
            .context("creating private edit tempdir")?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700))?;
        }
        let path = dir.path().join(filename);
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            opts.mode(0o600);
        }
        let mut file = opts
            .open(&path)
            .with_context(|| format!("creating private temp file {}", path.display()))?;
        file.write_all(contents)?;
        file.sync_all()?;
        Ok(Self { _dir: dir, path })
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn wipe_file(path: &Path) {
        if let Ok(meta) = std::fs::symlink_metadata(path)
            && meta.is_file()
            && !meta.file_type().is_symlink()
        {
            let len = meta.len();
            if let Ok(mut f) = std::fs::OpenOptions::new().write(true).open(path) {
                let zeros = [0u8; 4096];
                let mut remaining = len;
                while remaining > 0 {
                    let chunk = usize::try_from(remaining.min(4096)).unwrap_or(4096);
                    if f.write_all(&zeros[..chunk]).is_err() {
                        break;
                    }
                    remaining = remaining.saturating_sub(chunk as u64);
                }
                let _ = f.sync_all();
                let _ = f.set_len(0);
                let _ = f.sync_all();
            }
            let _ = std::fs::remove_file(path);
        }
    }
}

impl Drop for WipedTempFile {
    fn drop(&mut self) {
        Self::wipe_file(&self.path);
    }
}

fn has_partial_edit_flags(args: &EditArgs) -> bool {
    args.name.is_some()
        || !args.fields.is_empty()
        || !args.unset_fields.is_empty()
        || args.notes.is_some()
        || args.clear_notes
        || !args.tag.is_empty()
        || !args.untag.is_empty()
        || args.favorite.is_some()
        || args.unfavorite
        || args.archive.is_some()
        || args.unarchive
        || !args.url.is_empty()
        || !args.remove_urls.is_empty()
        || !args.section_fields.is_empty()
}

/// Applies partial flag mutations onto a cloned [`ItemPlaintext`] without I/O.
pub fn apply_partial_edit(
    existing: &ItemPlaintext,
    args: &EditArgs,
    parsed_fields: &BTreeMap<String, String>,
) -> Result<ItemPlaintext> {
    let mut next = existing.clone();

    if let Some(new_name) = &args.name {
        let trimmed = new_name.trim();
        if trimmed.is_empty() || trimmed.starts_with('.') {
            bail!("invalid item name {:?}", sanitize_terminal(trimmed));
        }
        trimmed.clone_into(&mut next.name);
    }

    for k in &args.unset_fields {
        next.fields.remove(k);
    }
    for (k, v) in parsed_fields {
        next.fields.insert(k.clone(), v.clone());
    }

    if args.clear_notes {
        next.notes = None;
    } else if let Some(n) = &args.notes {
        next.notes = Some(n.clone());
    }

    for tag in &args.untag {
        next.tags.retain(|t| t != tag);
    }
    for tag in &args.tag {
        let t = tag.trim();
        if !t.is_empty() && !next.tags.iter().any(|existing_tag| existing_tag == t) {
            next.tags.push(t.to_owned());
        }
    }

    if args.unfavorite {
        next.favorite = false;
    } else if let Some(fav) = args.favorite {
        next.favorite = fav;
    }

    if args.unarchive {
        next.archived = false;
    } else if let Some(arch) = args.archive {
        next.archived = arch;
    }

    for rem_url in &args.remove_urls {
        next.urls.retain(|u| &u.url != rem_url);
    }
    for new_url in &args.url {
        let trimmed = new_url.trim();
        if !trimmed.is_empty() && !next.urls.iter().any(|u| u.url == trimmed) {
            next.urls.push(UrlBinding {
                url: trimmed.to_owned(),
                mode: UrlMatchMode::Domain,
                label: None,
            });
        }
    }

    for entry in &args.section_fields {
        let (lhs, val) = entry.split_once('=').with_context(|| {
            format!(
                "--section-field {:?} must be `Section:Label=Value`",
                sanitize_terminal(entry)
            )
        })?;
        let (sec_title, label) = lhs.split_once(':').with_context(|| {
            format!(
                "--section-field {:?} must be `Section:Label=Value`",
                sanitize_terminal(entry)
            )
        })?;
        let sec_clean = sec_title.trim();
        let label_clean = label.trim();
        if sec_clean.is_empty() || label_clean.is_empty() {
            bail!("--section-field requires non-empty section title and field label");
        }
        if sec_clean == PASSKEY_SECTION_TITLE {
            bail!("cannot directly mutate internal `{PASSKEY_SECTION_TITLE}` section");
        }
        if let Some(sec) = next.sections.iter_mut().find(|s| s.title == sec_clean) {
            if let Some(cf) = sec.fields.iter_mut().find(|f| f.label == label_clean) {
                val.clone_into(&mut cf.value);
            } else {
                sec.fields.push(CustomField {
                    label: label_clean.to_owned(),
                    value: val.to_owned(),
                    kind: CustomFieldKind::Text,
                });
            }
        } else {
            next.sections.push(CustomSection {
                title: sec_clean.to_owned(),
                fields: vec![CustomField {
                    label: label_clean.to_owned(),
                    value: val.to_owned(),
                    kind: CustomFieldKind::Text,
                }],
            });
        }
    }

    Ok(next)
}

fn serialize_editable_json(pt: &ItemPlaintext) -> Result<Zeroizing<String>> {
    let doc = serde_json::json!({
        "name": pt.name,
        "type": pt.kind.as_str(),
        "fields": pt.fields,
        "notes": pt.notes,
        "tags": pt.tags,
        "favorite": pt.favorite,
        "archived": pt.archived,
        "urls": pt.urls,
        "sections": editable_sections(&pt.sections),
    });
    Ok(Zeroizing::new(serde_json::to_string_pretty(&doc)?))
}

fn apply_edited_json(existing: &ItemPlaintext, raw_json: &str) -> Result<ItemPlaintext> {
    let val: serde_json::Value =
        serde_json::from_str(raw_json).context("parsing edited item JSON")?;
    let obj = val
        .as_object()
        .context("edited item JSON must be a JSON object")?;

    let name = obj
        .get("name")
        .and_then(|v| v.as_str())
        .context("edited JSON missing `name`")?
        .trim()
        .to_owned();
    if name.is_empty() || name.starts_with('.') {
        bail!("invalid edited item name {:?}", sanitize_terminal(&name));
    }
    let kind_str = obj
        .get("type")
        .and_then(|v| v.as_str())
        .context("edited JSON missing `type`")?;
    let kind = ItemType::parse(kind_str)?;

    let fields_val = obj
        .get("fields")
        .cloned()
        .unwrap_or_else(|| serde_json::Value::Object(serde_json::Map::new()));
    let fields: BTreeMap<String, String> =
        serde_json::from_value(fields_val).context("parsing edited `fields` map")?;

    let notes: Option<String> = match obj.get("notes") {
        None | Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::String(s)) => Some(s.clone()),
        Some(_) => bail!("edited `notes` must be a string or null"),
    };

    let tags: Vec<String> = match obj.get("tags") {
        None | Some(serde_json::Value::Null) => Vec::new(),
        Some(v) => serde_json::from_value(v.clone()).context("parsing edited `tags`")?,
    };
    let favorite = obj
        .get("favorite")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let archived = obj
        .get("archived")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let urls: Vec<UrlBinding> = match obj.get("urls") {
        None | Some(serde_json::Value::Null) => Vec::new(),
        Some(v) => serde_json::from_value(v.clone()).context("parsing edited `urls`")?,
    };
    let mut sections: Vec<CustomSection> = existing
        .sections
        .iter()
        .filter(|s| s.title == PASSKEY_SECTION_TITLE)
        .cloned()
        .collect();
    if let Some(edited_secs_val) = obj.get("sections").filter(|v| !v.is_null()) {
        let edited_secs: Vec<CustomSection> =
            serde_json::from_value(edited_secs_val.clone()).context("parsing edited `sections`")?;
        for sec in edited_secs {
            if sec.title != PASSKEY_SECTION_TITLE {
                sections.push(sec);
            }
        }
    }

    let mut next = ItemPlaintext::new(name, kind);
    next.fields = fields;
    next.notes = notes;
    next.tags = tags;
    next.favorite = favorite;
    next.archived = archived;
    next.urls = urls;
    next.sections = sections;
    next.attachments.clone_from(&existing.attachments);
    Ok(next)
}

fn split_editor_command(raw: &str) -> Result<Vec<String>> {
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    for ch in raw.chars() {
        match quote {
            Some(q) if ch == q => quote = None,
            None if ch == '\'' || ch == '"' => quote = Some(ch),
            None if ch.is_whitespace() => {
                if !cur.is_empty() {
                    args.push(std::mem::take(&mut cur));
                }
            }
            Some(_) | None => cur.push(ch),
        }
    }
    if quote.is_some() {
        bail!("unterminated quote in $EDITOR/$VISUAL command");
    }
    if !cur.is_empty() {
        args.push(cur);
    }
    if args.is_empty() {
        bail!("editor command is empty");
    }
    Ok(args)
}

fn edit_via_editor_with<F>(
    initial_json: &Zeroizing<String>,
    run_editor: F,
) -> Result<Option<Zeroizing<String>>>
where
    F: FnOnce(&Path) -> Result<()>,
{
    let tmp = WipedTempFile::create_0600("dern-edit-", "item.json", initial_json.as_bytes())?;
    run_editor(tmp.path())?;
    let meta = std::fs::symlink_metadata(tmp.path())?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        bail!("edited temp file is no longer a regular file");
    }
    if meta.len() > u64::try_from(MAX_FIELD_BYTES).expect("fits u64") {
        bail!("edited JSON exceeds {MAX_FIELD_BYTES} bytes");
    }
    let edited = Zeroizing::new(std::fs::read_to_string(tmp.path())?);
    drop(tmp);
    if edited.as_str() == initial_json.as_str() {
        return Ok(None);
    }
    Ok(Some(edited))
}

fn spawn_configured_editor(path: &Path) -> Result<()> {
    let editor_str = std::env::var("VISUAL")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            std::env::var("EDITOR")
                .ok()
                .filter(|s| !s.trim().is_empty())
        })
        .unwrap_or_else(|| "vi".to_owned());
    let parts = split_editor_command(&editor_str)?;
    let (program, rest) = parts.split_first().context("empty editor command")?;
    let mut cmd = std::process::Command::new(program);
    cmd.args(rest).arg(path);
    for (k, _) in std::env::vars_os() {
        if is_dern_var(&k.to_string_lossy()) {
            cmd.env_remove(&k);
        }
    }
    let status = cmd
        .status()
        .with_context(|| format!("launching editor {:?}", sanitize_terminal(program)))?;
    if !status.success() {
        bail!("editor exited with status {status}");
    }
    Ok(())
}

/// The item `args` names, following a shared item's link to its target.
/// A link is followed only through [`Engine::get_item`], which checks that
/// an owner of the link's vault wrote it and is the target vault's authority.
/// Following any other link would let a writer redirect this edit into
/// another vault the user can write.
async fn resolve_edit_target<N: Network, T: TrustStore, C: Clock>(
    engine: &Engine<N, T, C>,
    args: &EditArgs,
) -> Result<(VaultRef, String, ItemPlaintext)> {
    let (resolved, _, _) = resolve_target_in_engine(
        engine,
        &args.target,
        args.item.as_deref(),
        args.vault.as_deref(),
    )
    .await?;

    if resolved.plaintext.kind.as_str() == ItemType::LINK {
        let (target_vault, target_item) = engine
            .trusted_link_target(&resolved.vault, &resolved.item_name)
            .await?
            .context("malformed link missing its target")?;
        let got = engine.get_item(&target_vault, &target_item).await?;
        Ok((got.vault, got.plaintext.name.clone(), got.plaintext))
    } else {
        Ok((resolved.vault, resolved.item_name, resolved.plaintext))
    }
}

async fn run_edit(ctx: &Ctx, args: EditArgs) -> Result<i32> {
    if !args.editor && !has_partial_edit_flags(&args) {
        bail!(
            "no edits specified; pass `--field`, `--unset-field`, `--tag`, `--untag`, `--favorite`, `--archive`, `--url`, `--section-field`, or `--editor`"
        );
    }

    let (engine, _) = ctx.engine().await?;
    let (target_vault, original_name, original_pt) = resolve_edit_target(&engine, &args).await?;

    let mut parsed_fields = parse_fields(&args.fields)?;
    let mut updated_pt = apply_partial_edit(&original_pt, &args, &parsed_fields)?;
    for v in parsed_fields.values_mut() {
        v.zeroize();
    }
    parsed_fields.clear();

    if args.editor {
        let initial_json = serialize_editable_json(&updated_pt)?;
        let maybe_edited = edit_via_editor_with(&initial_json, spawn_configured_editor)?;
        match maybe_edited {
            Some(edited_raw) => {
                updated_pt = apply_edited_json(&updated_pt, &edited_raw)?;
            }
            None if !has_partial_edit_flags(&args) => {
                if ctx.is_json() {
                    print_json(&serde_json::json!({
                        "vault": target_vault.as_str(),
                        "name": original_name,
                        "changed": false,
                    }))?;
                } else {
                    println!("No changes made.");
                }
                return Ok(0);
            }
            None => {}
        }
    }

    validate_item_totp_fields(&mut updated_pt.fields, &mut updated_pt.sections)?;

    let renamed = updated_pt.name != original_name;
    if renamed {
        let view = engine.open_vault(&target_vault).await?;
        if view.items().contains_key(updated_pt.name.as_str())
            || view
                .archived_items()
                .iter()
                .any(|i| i.plaintext.name == updated_pt.name)
        {
            bail!(
                "cannot rename {:?} to {:?}: an item with that name already exists in vault {:?}",
                sanitize_terminal(&original_name),
                sanitize_terminal(&updated_pt.name),
                sanitize_terminal(&view.name)
            );
        }
    }

    let rich = RichItemInput {
        name: updated_pt.name.clone(),
        kind: updated_pt.kind.clone(),
        fields: updated_pt.fields.clone(),
        notes: updated_pt.notes.clone(),
        tags: updated_pt.tags.clone(),
        favorite: updated_pt.favorite,
        archived: updated_pt.archived,
        urls: updated_pt.urls.clone(),
        sections: updated_pt.sections.clone(),
        attachments: updated_pt.attachments.clone(),
    };
    let rec = engine.put_rich_item(&target_vault, rich).await?;
    if renamed {
        engine.delete_item(&target_vault, &original_name).await?;
    }

    if ctx.is_json() {
        print_json(&serde_json::json!({
            "vault": rec.vault,
            "itemId": rec.item_id,
            "name": updated_pt.name,
            "kind": updated_pt.kind.as_str(),
            "version": rec.version,
            "changed": true,
        }))?;
    } else {
        println!(
            "Updated {} (version {}).",
            sanitize_terminal(&updated_pt.name),
            rec.version
        );
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    use dern_core::device::{DeviceEvent, DeviceState};
    use dern_core::engine::{Engine, PERSONAL_SKEY, RichItemInput};
    use dern_core::env_policy::is_forbidden;
    use dern_core::fsm::StateMachine as _;
    use dern_core::item::{
        self, CustomField, CustomFieldKind, CustomSection, ItemPlaintext, ItemType, SealItem,
    };
    use dern_core::keys::{DeviceKeys, DeviceKind, LocalIdentity};
    use dern_core::membership::Role;
    use dern_core::nsid;
    use dern_core::ports::memory::{MemoryNetwork, MemoryTrust};
    use dern_core::ports::{Clock as _, SpacePolicy, SystemClock, VaultTransport as _};
    use dern_core::records::{AuthorRef, ItemRecord, RawRecord};
    use dern_core::vault::VaultRef;
    use dern_store::{AccountProfile, Keyring, PassphraseProtector};
    use proptest::prelude::*;
    use zeroize::Zeroizing;

    use super::{
        EditArgs, GenerateArgs, GenerateKindArg, PassphraseCaseArg, TokenFormatArg, WipedTempFile,
        apply_edited_json, apply_partial_edit, build_generator_request, edit_via_editor_with,
        parse_fields_with, resolve_edit_target, resolve_target_in_engine, run_generate,
        serialize_editable_json,
    };
    use crate::context::Ctx;
    use crate::masking::prepare_command;
    use crate::secret_ref::extract_item_totp_secret;

    #[test]
    fn get_finds_custom_fields_but_never_the_passkey_section() {
        let section = |title: &str, label: &str, value: &str| CustomSection {
            title: title.into(),
            fields: vec![CustomField {
                label: label.into(),
                value: value.into(),
                kind: CustomFieldKind::Concealed,
            }],
        };
        let sections = [
            section("Recovery", "PIN", "1234"),
            section("Door", "PIN", "9876"),
            section("Door", "username", "shadowed"),
            section("Door", "Memorable word", "pebble"),
            section(super::PASSKEY_SECTION_TITLE, "private", "never"),
        ];
        let value = serde_json::json!({ "username": "alice" });
        let get = |field: &str| {
            super::select_field("Bank", &value, &sections, field)
                .map(|v| v.as_str().unwrap().to_owned())
        };
        assert_eq!(get("username").unwrap(), "alice");
        assert_eq!(get("Door:username").unwrap(), "shadowed");
        assert_eq!(get("Memorable word").unwrap(), "pebble");
        assert_eq!(get("Door:PIN").unwrap(), "9876");
        let ambiguous = get("PIN").unwrap_err().to_string();
        assert!(ambiguous.contains("Recovery") && ambiguous.contains("Door"));
        assert!(!ambiguous.contains("1234") && !ambiguous.contains("9876"));
        assert!(get("private").is_err());
        assert!(get("Passkey:private").is_err());
        assert_eq!(super::editable_sections(&sections).len(), 4);
    }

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
            assert!(prepare_command(&bad, false, &cmd).is_err(), "{bad:?}");
            assert!(prepare_command(&bad, true, &cmd).is_err(), "{bad:?}");
        }

        let good = BTreeMap::from([("API_KEY".into(), "secret".into())]);
        assert!(prepare_command(&good, false, &cmd).is_ok());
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

        let dup_stdin = vec!["a=-".to_owned(), "b=-".to_owned()];
        assert!(parse_fields_with(&dup_stdin, false, |_| Ok(Zeroizing::new("x".into()))).is_err());

        let dir_arg = vec![format!("k=@{}", dir.path().display())];
        assert!(parse_fields_with(&dir_arg, false, |_| Ok(Zeroizing::new(String::new()))).is_err());
        let missing_arg = vec![format!("k=@{}", dir.path().join("missing").display())];
        assert!(
            parse_fields_with(&missing_arg, false, |_| Ok(Zeroizing::new(String::new()))).is_err()
        );

        let big = dir.path().join("big");
        std::fs::write(&big, vec![b'a'; super::MAX_FIELD_BYTES + 1]).unwrap();
        let big_arg = vec![format!("k=@{}", big.display())];
        assert!(parse_fields_with(&big_arg, false, |_| Ok(Zeroizing::new(String::new()))).is_err());

        let (_, cmd) = prepare_command(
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

    #[test]
    fn partial_edit_and_editor_tempfile_zero_wipe() {
        let mut base =
            dern_core::item::ItemPlaintext::new("GitHub", ItemType::parse("#Login").unwrap());
        base.fields = BTreeMap::from([
            ("username".into(), "alice".into()),
            ("password".into(), "old-pw".into()),
            ("extra".into(), "drop-me".into()),
        ]);
        base.tags = vec!["dev".into(), "old".into()];
        base.notes = Some("initial".into());

        let args = EditArgs {
            target: "Personal".into(),
            item: Some("GitHub".into()),
            vault: None,
            name: None,
            fields: Vec::new(),
            unset_fields: vec!["extra".into()],
            notes: Some("updated notes".into()),
            clear_notes: false,
            tag: vec!["prod".into(), "dev".into()],
            untag: vec!["old".into()],
            favorite: Some(true),
            unfavorite: false,
            archive: Some(false),
            unarchive: false,
            url: vec!["https://github.com/login".into()],
            remove_urls: Vec::new(),
            section_fields: vec!["Recovery:Backup Code=ABCD-1234".into()],
            editor: false,
        };
        let parsed_fields = BTreeMap::from([("password".into(), "new-pw".into())]);
        let updated = apply_partial_edit(&base, &args, &parsed_fields).unwrap();
        assert_eq!(updated.fields["password"], "new-pw");
        assert!(!updated.fields.contains_key("extra"));
        assert_eq!(updated.tags, vec!["dev", "prod"]);
        assert!(updated.favorite);
        assert!(!updated.archived);
        assert_eq!(updated.urls.len(), 1);
        assert_eq!(updated.sections.len(), 1);
        assert_eq!(updated.sections[0].fields[0].value, "ABCD-1234");

        // Verify `--editor` uses a 0o600 tempfile inside a 0o700 dir and wipes/deletes it on exit.
        let initial_json = serialize_editable_json(&updated).unwrap();
        let mut observed_path = PathBuf::new();
        let edited_raw = edit_via_editor_with(&initial_json, |p| {
            observed_path = p.to_path_buf();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                let mode = std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
                assert_eq!(mode, 0o600);
            }
            let content = std::fs::read_to_string(p).unwrap();
            let modified = content.replace("new-pw", "editor-pw-42");
            std::fs::write(p, modified).unwrap();
            Ok(())
        })
        .unwrap()
        .unwrap();
        assert!(!observed_path.exists());
        let final_pt = apply_edited_json(&updated, &edited_raw).unwrap();
        assert_eq!(final_pt.fields["password"], "editor-pw-42");

        // Also test direct WipedTempFile wipe_file overwrites bytes before unlinking.
        let dir = tempfile::tempdir().unwrap();
        let fpath = dir.path().join("secret.txt");
        std::fs::write(&fpath, b"top-secret-bytes").unwrap();
        WipedTempFile::wipe_file(&fpath);
        assert!(!fpath.exists());
    }

    #[tokio::test]
    async fn totp_and_generator_requests_work_across_all_kinds() {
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
        engine
            .put_rich_item(
                &personal,
                RichItemInput {
                    name: "TotpApp".into(),
                    kind: ItemType::parse("#Login").unwrap(),
                    fields: BTreeMap::from([("password".into(), "pw".into())]),
                    notes: None,
                    tags: Vec::new(),
                    favorite: false,
                    archived: false,
                    urls: Vec::new(),
                    sections: vec![CustomSection {
                        title: "2FA".into(),
                        fields: vec![CustomField {
                            label: "otp".into(),
                            value: "JBSWY3DPEHPK3PXP".into(),
                            kind: CustomFieldKind::Totp,
                        }],
                    }],
                    attachments: Vec::new(),
                },
            )
            .await
            .unwrap();
        let got = engine.get_item(&personal, "TotpApp").await.unwrap();
        let secret = extract_item_totp_secret(&got.plaintext, None, None).unwrap();
        let validated = dern_core::totp::validate_totp_secret(&secret).unwrap();
        let code = dern_core::totp::totp_at(&validated, 1_700_000_000).unwrap();
        assert_eq!(code.code.len(), 6);
        assert!(code.remaining > 0 && code.remaining <= 30);

        for kind in [
            GenerateKindArg::Password,
            GenerateKindArg::Passphrase,
            GenerateKindArg::Pin,
            GenerateKindArg::Token,
            GenerateKindArg::Ssh,
        ] {
            let args = GenerateArgs {
                kind: Some(kind),
                kind_flag: None,
                length: None,
                no_uppercase: false,
                no_lowercase: false,
                no_digits: false,
                no_symbols: false,
                include_ambiguous: false,
                custom_charset: None,
                words: 6,
                separator: "-".into(),
                case_style: PassphraseCaseArg::Lower,
                include_number: false,
                include_symbol: false,
                allow_trivial: false,
                token_format: TokenFormatArg::Base64Url,
                byte_len: 32,
                prefix: Some("dern_".into()),
                comment: "alice@cli".into(),
                ssh_algorithm: None,
                save: None,
                vault: "Personal".into(),
                item_type: None,
                username: None,
                url: None,
                notes: None,
                domain: None,
                no_history: true,
                record_history: false,
                list_history: false,
                clear_history: false,
            };
            let (_, req) = build_generator_request(&args).unwrap();
            let gen_out = dern_core::generate::generate(&req).unwrap();
            assert_ne!(gen_out.value.len(), 0);
        }
    }

    fn test_generate_args(
        kind: Option<GenerateKindArg>,
        record_history: bool,
        list_history: bool,
        clear_history: bool,
    ) -> GenerateArgs {
        GenerateArgs {
            kind,
            kind_flag: None,
            length: if kind == Some(GenerateKindArg::Password) {
                Some(24)
            } else {
                None
            },
            no_uppercase: false,
            no_lowercase: false,
            no_digits: false,
            no_symbols: false,
            include_ambiguous: false,
            custom_charset: None,
            words: 6,
            separator: "-".into(),
            case_style: PassphraseCaseArg::Lower,
            include_number: false,
            include_symbol: false,
            allow_trivial: false,
            token_format: TokenFormatArg::Base64Url,
            byte_len: 24,
            prefix: if kind == Some(GenerateKindArg::Token) {
                Some("dern_".into())
            } else {
                None
            },
            comment: String::new(),
            ssh_algorithm: None,
            save: None,
            vault: "Personal".into(),
            item_type: None,
            username: None,
            url: None,
            notes: None,
            domain: if record_history {
                Some("api.example.com".into())
            } else {
                None
            },
            no_history: false,
            record_history,
            list_history,
            clear_history,
        }
    }

    #[tokio::test]
    async fn generator_turso_history_records_lists_and_clears_offline() {
        // Offline generate without keyring works cleanly.
        let tmp_home = tempfile::tempdir().unwrap();
        let offline_ctx = Ctx::new(Some(tmp_home.path().to_path_buf()));
        let code_exit = run_generate(
            &offline_ctx,
            test_generate_args(Some(GenerateKindArg::Password), false, false, false),
        )
        .await
        .unwrap();
        assert_eq!(code_exit, 0);

        // With initialized keyring + TursoTrustStore, `--record-history` writes to v4 history.
        let pass = "gen-history-pw";
        let ring = Keyring::new(
            tmp_home.path().join("keyring.json"),
            PassphraseProtector::new(pass.to_owned()).unwrap(),
        );
        let mut contents = ring.load().unwrap();
        let dev = DeviceKeys::generate();
        let did = "did:plc:aliceaaaaaaaaaaaaaaaaaaa";
        let state = DeviceState::Fresh
            .handle(DeviceEvent::InitAccount {
                did: did.into(),
                device: dev.id(),
            })
            .unwrap()
            .0;
        contents
            .add_profile(AccountProfile::new(
                "Personal",
                did,
                Some(LocalIdentity {
                    did: did.into(),
                    device: dev,
                    kind: DeviceKind::Full,
                    name: "cli".into(),
                    account: None,
                }),
                state,
                None,
            ))
            .unwrap();
        ring.save(&contents).unwrap();
        let authed_ctx = Ctx::with_test_passphrase(tmp_home.path().to_path_buf(), pass);
        let _ = authed_ctx.store(&contents).await.unwrap();

        assert_eq!(
            run_generate(
                &authed_ctx,
                test_generate_args(Some(GenerateKindArg::Token), true, false, false),
            )
            .await
            .unwrap(),
            0
        );

        let store = authed_ctx.store(&contents).await.unwrap();
        let hist = store
            .generated_history(dern_core::ports::Clock::now(&SystemClock) + 10, None)
            .await
            .unwrap();
        assert_eq!(hist.len(), 1);
        assert_eq!(hist[0].domain.as_deref(), Some("api.example.com"));
        assert!(hist[0].value.starts_with("dern_"));

        assert_eq!(
            run_generate(&authed_ctx, test_generate_args(None, false, true, false))
                .await
                .unwrap(),
            0
        );
        assert_eq!(
            run_generate(&authed_ctx, test_generate_args(None, false, false, true))
                .await
                .unwrap(),
            0
        );
        assert_eq!(
            store
                .generated_history(dern_core::ports::Clock::now(&SystemClock) + 10, None)
                .await
                .unwrap()
                .len(),
            0
        );
    }

    #[test]
    fn ssh_generator_handles_ed25519_and_surfaces_explicit_rsa_deferral() {
        let mut args = test_generate_args(Some(GenerateKindArg::Ssh), false, false, false);
        args.comment = "alice@dern".into();
        args.ssh_algorithm = Some(super::SshAlgorithmArg::Ed25519);
        let (_, req) = build_generator_request(&args).unwrap();
        let generated = dern_core::generate::generate(&req).unwrap();
        assert!(
            generated
                .public_value
                .as_deref()
                .is_some_and(|p| p.starts_with("ssh-ed25519 "))
        );

        args.ssh_algorithm = Some(super::SshAlgorithmArg::Rsa);
        let rsa_err = build_generator_request(&args).unwrap_err().to_string();
        assert!(rsa_err.contains("does not generate RSA"));
        assert!(rsa_err.contains("ssh-mldsa44-ed25519"));
        assert!(rsa_err.contains("ssh-ed25519"));

        args.ssh_algorithm = Some(super::SshAlgorithmArg::Mldsa44Ed25519);
        let pqc_err = build_generator_request(&args).unwrap_err().to_string();
        assert!(pqc_err.contains("ssh-mldsa44-ed25519"));

        let mut non_ssh = test_generate_args(Some(GenerateKindArg::Password), false, false, false);
        non_ssh.ssh_algorithm = Some(super::SshAlgorithmArg::Ed25519);
        assert!(build_generator_request(&non_ssh).is_err());
    }

    #[test]
    fn validate_item_totp_fields_normalizes_valid_and_rejects_invalid() {
        let mut fields = BTreeMap::from([("totp".into(), "  jbsw-y3dp ehpk 3pxp  ".into())]);
        let mut sections = vec![CustomSection {
            title: "Backup".into(),
            fields: vec![CustomField {
                label: "OTP".into(),
                value: "otpauth://totp/Acme:alice?secret=JBSWY3DPEHPK3PXP".into(),
                kind: CustomFieldKind::Totp,
            }],
        }];
        super::validate_item_totp_fields(&mut fields, &mut sections).unwrap();
        assert_eq!(fields["totp"], "jbsw-y3dp ehpk 3pxp");

        let mut bad_fields = BTreeMap::from([("totp".into(), "not-base32!".into())]);
        assert!(super::validate_item_totp_fields(&mut bad_fields, &mut []).is_err());

        let mut bad_sections = vec![CustomSection {
            title: "Backup".into(),
            fields: vec![CustomField {
                label: "OTP".into(),
                value: "otpauth://hotp/Acme:alice?secret=JBSWY3DPEHPK3PXP".into(),
                kind: CustomFieldKind::Totp,
            }],
        }];
        assert!(super::validate_item_totp_fields(&mut BTreeMap::new(), &mut bad_sections).is_err());
    }

    fn edit_args(target: &str, vault: Option<&str>) -> EditArgs {
        EditArgs {
            target: target.into(),
            item: None,
            vault: vault.map(Into::into),
            name: None,
            fields: Vec::new(),
            unset_fields: Vec::new(),
            notes: None,
            clear_notes: false,
            tag: Vec::new(),
            untag: Vec::new(),
            favorite: None,
            unfavorite: false,
            archive: None,
            unarchive: false,
            url: Vec::new(),
            remove_urls: Vec::new(),
            section_fields: Vec::new(),
            editor: false,
        }
    }

    fn login_input(name: &str, password: &str) -> RichItemInput {
        RichItemInput {
            name: name.into(),
            kind: ItemType::parse("#Login").unwrap(),
            fields: BTreeMap::from([("password".into(), password.into())]),
            notes: None,
            tags: Vec::new(),
            favorite: false,
            archived: false,
            urls: Vec::new(),
            sections: Vec::new(),
            attachments: Vec::new(),
        }
    }

    /// A writer of a shared vault plants a link that names an item in the
    /// victim's own vault. Editing the shared item by name must not follow
    /// it, or the edit would land in a vault the writer cannot reach.
    #[tokio::test]
    #[allow(clippy::too_many_lines)] // one scenario: a planted link, a shared link, then that link archived
    async fn edit_refuses_a_link_planted_by_a_writer() {
        let net = MemoryNetwork::new();
        let (alice, _) = Engine::test_account(
            net.client("did:plc:alice", "alice.test"),
            MemoryTrust::default(),
            SystemClock,
            "laptop",
        )
        .await
        .unwrap();
        let (bob, _) = Engine::test_account(
            net.client("did:plc:bob", "bob.test"),
            MemoryTrust::default(),
            SystemClock,
            "laptop",
        )
        .await
        .unwrap();
        // Bob lets Alice read his identity, as confirming her would.
        bob.share_identity_with(&std::collections::BTreeSet::from([
            "did:plc:alice".to_owned()
        ]))
        .await
        .unwrap();
        alice
            .confirm_account(&bob.trust_anchor().await.unwrap())
            .await
            .unwrap();
        bob.confirm_account(&alice.trust_anchor().await.unwrap())
            .await
            .unwrap();
        let personal = VaultRef::parse(&format!(
            "at:space/did:plc:alice/{}/{}",
            nsid::VAULT_SPACE,
            PERSONAL_SKEY
        ))
        .unwrap();
        alice
            .put_rich_item(&personal, login_input("db", "private"))
            .await
            .unwrap();
        alice
            .put_rich_item(&personal, login_input("netflix", "pw"))
            .await
            .unwrap();
        let team = alice
            .create_vault("Team", SpacePolicy::Members, None)
            .await
            .unwrap();
        alice
            .share(&team, "did:plc:bob", Role::Writer, None)
            .await
            .unwrap();

        // Bob signs a link into Alice's Personal vault with his own device.
        let view = bob.open_vault(&team).await.unwrap();
        let mut link = ItemPlaintext::new("db", ItemType::internal(ItemType::LINK));
        link.fields = BTreeMap::from([
            ("vault".to_owned(), personal.as_str().to_owned()),
            ("item".to_owned(), "db".to_owned()),
        ]);
        let item_id = item::new_item_id();
        let author = AuthorRef {
            did: "did:plc:bob".into(),
            device: bob.identity().device.id(),
        };
        let record = item::seal(
            &SealItem {
                vault: &view.vault,
                item_id: &item_id,
                epoch: view.epoch(),
                key: view.current_key().unwrap(),
                version: 1,
                prev: None,
                created_at: Some(SystemClock.now()),
                author: &author,
            },
            bob.identity().device.signer(),
            &link,
        )
        .unwrap();
        bob.network()
            .put_record(
                &team,
                &RawRecord {
                    collection: nsid::ITEM.into(),
                    rkey: ItemRecord::rkey_for(&item_id, 1),
                    value: serde_json::to_value(&record).unwrap(),
                },
            )
            .await
            .unwrap();

        let refused = resolve_edit_target(&alice, &edit_args("db", Some("Team"))).await;
        assert!(refused.is_err(), "a writer's link must not be followed");

        // A link Alice made by sharing an item is still followed.
        let share = alice
            .share_item(&personal, "netflix", "did:plc:bob", Role::Writer, None)
            .await
            .unwrap();
        let (vault, name, plaintext) =
            resolve_edit_target(&alice, &edit_args("netflix", Some("Personal")))
                .await
                .unwrap();
        assert_eq!(vault, share);
        assert_eq!(name, "netflix");
        assert_eq!(plaintext.fields["password"], "pw");

        // So is that link once archived.
        alice
            .set_item_archived(&personal, "netflix", true)
            .await
            .unwrap();
        let (vault, name, _) = resolve_edit_target(&alice, &edit_args("netflix", Some("Personal")))
            .await
            .unwrap();
        assert_eq!(vault, share);
        assert_eq!(name, "netflix");
    }

    /// An item search across vaults must not pass over a vault that fails to
    /// open, or a same-named item in another vault would be edited instead.
    #[tokio::test]
    async fn item_search_does_not_pass_over_a_vault_that_fails_to_open() {
        let net = MemoryNetwork::new();
        let (alice, _) = Engine::test_account(
            net.client("did:plc:alice", "alice.test"),
            MemoryTrust::default(),
            SystemClock,
            "laptop",
        )
        .await
        .unwrap();
        let prod = alice
            .create_vault("Prod", SpacePolicy::Personal, None)
            .await
            .unwrap();
        let other = alice
            .create_vault("Other", SpacePolicy::Personal, None)
            .await
            .unwrap();
        alice
            .put_rich_item(&prod, login_input("db", "prod"))
            .await
            .unwrap();
        alice
            .put_rich_item(&other, login_input("db", "other"))
            .await
            .unwrap();
        net.tamper(&prod, "did:plc:alice", |records| {
            records.retain(|(collection, _), _| collection != nsid::META);
        });

        assert!(
            resolve_target_in_engine(&alice, "db", None, None)
                .await
                .is_err()
        );
    }

    /// A vault someone else owns that fails to open and held an item of the
    /// name searched for does not stop the search finding that item in a
    /// vault of this account's own.
    #[tokio::test]
    async fn item_search_settles_on_an_own_vault_past_a_joined_vault_that_fails_to_open() {
        let net = MemoryNetwork::new();
        let (alice, _) = Engine::test_account(
            net.client("did:plc:alice", "alice.test"),
            MemoryTrust::default(),
            SystemClock,
            "laptop",
        )
        .await
        .unwrap();
        let (bob, _) = Engine::test_account(
            net.client("did:plc:bob", "bob.test"),
            MemoryTrust::default(),
            SystemClock,
            "laptop",
        )
        .await
        .unwrap();
        // Bob lets Alice read his identity, as confirming her would.
        bob.share_identity_with(&std::collections::BTreeSet::from([
            "did:plc:alice".to_owned()
        ]))
        .await
        .unwrap();
        alice
            .confirm_account(&bob.trust_anchor().await.unwrap())
            .await
            .unwrap();
        bob.confirm_account(&alice.trust_anchor().await.unwrap())
            .await
            .unwrap();
        let mine = alice
            .create_vault("Mine", SpacePolicy::Personal, None)
            .await
            .unwrap();
        alice
            .put_rich_item(&mine, login_input("db", "mine"))
            .await
            .unwrap();
        let team = bob
            .create_vault("Team", SpacePolicy::Members, None)
            .await
            .unwrap();
        bob.put_rich_item(&team, login_input("db", "team"))
            .await
            .unwrap();
        bob.share(&team, "did:plc:alice", Role::Writer, None)
            .await
            .unwrap();
        alice.open_vault(&team).await.unwrap();
        net.tamper(&team, "did:plc:bob", |records| {
            records.retain(|(collection, _), _| collection != nsid::META);
        });

        let (found, _, _) = resolve_target_in_engine(&alice, "db", None, None)
            .await
            .unwrap();
        assert_eq!(found.vault, mine);
        assert_eq!(found.plaintext.fields["password"], "mine");
    }
}
