//! `dern import` and `dern export`: migration importers, dry-run previews,
//! encrypted `.dern-backup` archives, FIDO CXF, and re-auth-gated plaintext exports.

use std::collections::BTreeMap;
use std::io::{IsTerminal as _, Read as _, Write as _};
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use clap::{Args, ValueEnum};
use dern_core::engine::Engine;
use dern_core::export_auth::{ExportAuthorization, ExportFormat};
use dern_core::ports::{Clock, Network, SpacePolicy, SystemClock, TrustStore};
use dern_core::records::Argon2Params;
use dern_core::vault::VaultRef;
use dern_core::view::VaultView;
use dern_import::{
    ApplyOptions, BackupOptions, ConflictReason, DotEnvMode, DuplicatePolicy, ExistingItemSummary,
    ImportBatch, ImportDestination, ImportLimits, ImportPreview, ImportSource, ImportWarning,
    ImportedVault, KdbxCredentials, MAX_BACKUP_BYTES, PLAINTEXT_EXPORT_WARNING, PlaintextCsvMode,
    apply_import, build_preview, can_receive_import, collect_engine_batch, export_backup,
    export_plaintext_csv_authorized, export_plaintext_json_authorized, free_vault_name,
    import_1password_csv, import_1pux_with_limits, import_apple_passwords_csv,
    import_backup_with_limits, import_bitwarden_csv, import_bitwarden_json, import_browser_csv,
    import_chrome_csv, import_cxf_batch, import_dotenv, import_edge_csv, import_firefox_csv,
    import_json_secrets, import_kdbx_with_limits, plan_import, previous_destination, route_import,
};
use dern_store::sealed_scheme;
use zeroize::{Zeroize as _, Zeroizing};

use crate::context::{
    Ctx, confirm, is_passphrase_scheme, print_json, sanitize_terminal, write_private_atomic,
};

/// Largest file read from another password manager.
const MAX_IMPORT_READ_BYTES: usize = 64 * 1024 * 1024;

/// Supported import formats for `dern import`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub enum ImportFormatArg {
    /// Detect format automatically from extension, magic bytes, or headers.
    #[default]
    Auto,
    /// 1Password `.1pux` archive.
    #[value(name = "1pux", alias = "onepux")]
    OnePux,
    /// 1Password CSV export.
    #[value(name = "1p-csv", alias = "1password-csv")]
    OnePasswordCsv,
    /// Bitwarden / Vaultwarden JSON export.
    #[value(name = "bitwarden-json")]
    BitwardenJson,
    /// Bitwarden / Vaultwarden CSV export.
    #[value(name = "bitwarden-csv")]
    BitwardenCsv,
    /// `KeePassXC` / `KeePass2` encrypted `.kdbx` v3/v4 database.
    Kdbx,
    /// Apple Passwords CSV export.
    #[value(name = "apple-csv")]
    AppleCsv,
    /// Google Chrome CSV export.
    #[value(name = "chrome-csv")]
    ChromeCsv,
    /// Microsoft Edge CSV export.
    #[value(name = "edge-csv")]
    EdgeCsv,
    /// Mozilla Firefox CSV export.
    #[value(name = "firefox-csv")]
    FirefoxCsv,
    /// Auto-detected browser CSV export.
    #[value(name = "browser-csv", alias = "csv")]
    BrowserCsv,
    /// Developer `.env` file.
    #[value(name = "dotenv", alias = "env")]
    DotEnv,
    /// Developer JSON secrets file.
    #[value(name = "json", alias = "json-secrets")]
    JsonSecrets,
    /// FIDO Alliance Credential Exchange Format (CXF) passkeys.
    #[value(name = "cxf", alias = "fido-cxf")]
    Cxf,
    /// Dern encrypted `.dern-backup` archive.
    #[value(name = "dern-backup", alias = "backup")]
    DernBackup,
}

/// Duplicate conflict policy for `dern import --on-conflict`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub enum ConflictPolicyArg {
    /// Keep existing item and skip duplicate.
    Skip,
    /// Import duplicate as `"<name> (imported)"`.
    #[default]
    Rename,
    /// Replace existing item in place.
    Overwrite,
    /// Non-destructively merge missing fields, URLs, tags, TOTP, and passkeys.
    Merge,
}

impl ConflictPolicyArg {
    const fn to_import(self) -> DuplicatePolicy {
        match self {
            Self::Skip => DuplicatePolicy::Skip,
            Self::Rename => DuplicatePolicy::CreateConflictCopy,
            Self::Overwrite => DuplicatePolicy::Overwrite,
            Self::Merge => DuplicatePolicy::Merge,
        }
    }
}

/// Supported export formats for `dern export`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub enum ExportFormatArg {
    /// Encrypted Argon2id + XChaCha20-Poly1305 `.dern-backup` archive.
    #[default]
    #[value(name = "dern-backup", alias = "backup")]
    DernBackup,
    /// FIDO Alliance Credential Exchange Format (CXF) passkey JSON.
    Cxf,
    /// Unencrypted CSV export (requires re-authentication + explicit risk acknowledgment).
    #[value(name = "plaintext-csv")]
    PlaintextCsv,
    /// Unencrypted JSON export (requires re-authentication + explicit risk acknowledgment).
    #[value(name = "plaintext-json")]
    PlaintextJson,
}

/// Arguments for `dern import`.
#[derive(Debug, Clone, Args)]
#[allow(clippy::struct_excessive_bools)] // CLI boolean flags map directly to import options
pub struct ImportArgs {
    /// Source file path (or `-` to read UTF-8 text formats from stdin).
    pub file: PathBuf,
    /// Source format (`auto` detects from extension, magic bytes, and headers).
    #[arg(long, value_enum, default_value = "auto")]
    pub format: ImportFormatArg,
    /// Override or target vault name for imported items.
    #[arg(long)]
    pub vault: Option<String>,
    /// Approve an existing destination by exact at:space reference. Give
    /// `REF` alone for a single-vault import, or `SOURCE=REF` (repeatable) to
    /// send the source vault named `SOURCE` to `REF`.
    #[arg(long)]
    pub destination: Vec<String>,
    /// Approve disclosure to other members of that exact destination.
    #[arg(long, requires = "destination", conflicts_with = "personal")]
    pub allow_shared: bool,
    /// Target item name (for `.env` and JSON secrets imports).
    #[arg(long)]
    pub item_name: Option<String>,
    /// Optional keyfile path when unlocking a `.kdbx` database.
    #[arg(long)]
    pub keyfile: Option<PathBuf>,
    /// Policy for handling items colliding with existing vault entries.
    #[arg(long = "on-conflict", value_enum, default_value = "rename")]
    pub on_conflict: ConflictPolicyArg,
    /// Preview planned vaults, item counts, conflicts, and warnings without writing.
    #[arg(long)]
    pub dry_run: bool,
    /// Keep all `.env` keys inside a single `#Env` item instead of smart-splitting.
    #[arg(long)]
    pub single_env_item: bool,
    /// Create new vaults with `Personal` policy instead of `Members`.
    #[arg(long)]
    pub personal: bool,
    /// Skip items rejected by a vault's CUE schema as warnings instead of aborting.
    #[arg(long)]
    pub continue_on_error: bool,
}

/// Arguments for `dern export`.
#[derive(Debug, Clone, Args)]
pub struct ExportArgs {
    /// Output file path (written atomically with mode 0600).
    #[arg(long = "out-file", short = 'o')]
    pub out_file: PathBuf,
    /// Export format (`dern-backup`, `cxf`, `plaintext-csv`, `plaintext-json`).
    #[arg(long, value_enum, default_value = "dern-backup")]
    pub format: ExportFormatArg,
    /// Restrict export to one exact at:space reference.
    #[arg(long)]
    pub vault: Option<String>,
    /// Explicitly acknowledge the risk of unencrypted export (`plaintext-csv`, `plaintext-json`, or `cxf`).
    #[arg(long = "acknowledge-plaintext-risk", alias = "acknowledge-risk")]
    pub acknowledge_plaintext_risk: bool,
    /// For `plaintext-csv`, write every cell exactly as stored so another
    /// password manager re-imports the same values. By default every cell
    /// (passwords included) that a spreadsheet would run as a formula gets a
    /// leading single quote; with `--exact` the file must not be opened in a
    /// spreadsheet.
    #[arg(long)]
    pub exact: bool,
}

fn read_file_bytes_bounded(
    path: &Path,
    what: &str,
    max_bytes: usize,
) -> Result<Zeroizing<Vec<u8>>> {
    if path == Path::new("-") {
        let mut buf = Zeroizing::new(Vec::new());
        let limit = u64::try_from(max_bytes + 1).expect("fits u64");
        std::io::stdin()
            .take(limit)
            .read_to_end(&mut buf)
            .with_context(|| format!("reading {what} from stdin"))?;
        if buf.len() > max_bytes {
            bail!("{what} input exceeds {max_bytes} bytes");
        }
        return Ok(buf);
    }
    let meta =
        std::fs::symlink_metadata(path).with_context(|| format!("checking {}", path.display()))?;
    if meta.file_type().is_symlink() {
        bail!("refusing symlink for {what} file {}", path.display());
    }
    if !meta.is_file() {
        bail!("{what} path {} is not a regular file", path.display());
    }
    if meta.len() > u64::try_from(max_bytes).expect("fits u64") {
        bail!("{what} file {} exceeds {max_bytes} bytes", path.display());
    }
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    Ok(Zeroizing::new(bytes))
}

fn read_import_password(prompt: &str, allow_empty: bool) -> Result<Option<Zeroizing<String>>> {
    if let Ok(pw) = std::env::var("DERN_IMPORT_PASSWORD") {
        let z = Zeroizing::new(pw);
        if z.is_empty() && !allow_empty {
            bail!("DERN_IMPORT_PASSWORD cannot be empty");
        }
        return Ok(if z.is_empty() { None } else { Some(z) });
    }
    let pw = Zeroizing::new(rpassword::prompt_password(prompt).context("reading import password")?);
    if pw.is_empty() {
        if allow_empty {
            return Ok(None);
        }
        bail!("password cannot be empty");
    }
    Ok(Some(pw))
}

fn read_new_backup_password() -> Result<Zeroizing<String>> {
    if let Ok(pw) = std::env::var("DERN_BACKUP_PASSWORD") {
        let z = Zeroizing::new(pw);
        if z.is_empty() {
            bail!("DERN_BACKUP_PASSWORD cannot be empty");
        }
        return Ok(z);
    }
    let p = Zeroizing::new(
        rpassword::prompt_password("New backup password: ").context("reading backup password")?,
    );
    if p.is_empty() {
        bail!("backup password cannot be empty");
    }
    let confirm_pw = Zeroizing::new(
        rpassword::prompt_password("Confirm backup password: ")
            .context("reading backup password confirmation")?,
    );
    if *p != *confirm_pw {
        bail!("backup passwords do not match");
    }
    Ok(p)
}

/// Infers [`ImportFormatArg`] from file path, magic bytes, and UTF-8 headers.
#[must_use]
pub fn detect_import_format(path: &Path, bytes: &[u8]) -> ImportFormatArg {
    if bytes.starts_with(b"DERNBKP1") {
        return ImportFormatArg::DernBackup;
    }
    if bytes.starts_with(&[0x03, 0xD9, 0xA2, 0x9A, 0x67, 0xFB, 0x4B, 0xB5]) {
        return ImportFormatArg::Kdbx;
    }
    if bytes.starts_with(b"PK\x03\x04") {
        return ImportFormatArg::OnePux;
    }

    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        if ext.eq_ignore_ascii_case("1pux") {
            return ImportFormatArg::OnePux;
        }
        if ext.eq_ignore_ascii_case("kdbx") {
            return ImportFormatArg::Kdbx;
        }
        if ext.eq_ignore_ascii_case("dern-backup") {
            return ImportFormatArg::DernBackup;
        }
        if ext.eq_ignore_ascii_case("env") {
            return ImportFormatArg::DotEnv;
        }
        if ext.eq_ignore_ascii_case("csv") {
            return detect_csv_format(bytes);
        }
        if ext.eq_ignore_ascii_case("json") {
            return detect_json_format(bytes);
        }
    }
    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
        let lower = name.to_ascii_lowercase();
        if lower == ".env" || lower.starts_with(".env.") {
            return ImportFormatArg::DotEnv;
        }
    }

    if let Ok(text) = std::str::from_utf8(bytes) {
        let trimmed = text.trim_start();
        if trimmed.starts_with('{') || trimmed.starts_with('[') {
            return detect_json_format(bytes);
        }
        if let Some(first_line) = trimmed.lines().next() {
            if first_line.contains(',') && !first_line.contains('=') {
                return detect_csv_format(bytes);
            }
            if first_line.contains('=') {
                return ImportFormatArg::DotEnv;
            }
        }
    }
    ImportFormatArg::DotEnv
}

fn detect_csv_format(bytes: &[u8]) -> ImportFormatArg {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return ImportFormatArg::BrowserCsv;
    };
    let clean = text.strip_prefix('\u{feff}').unwrap_or(text);
    let header_lower = clean.lines().next().unwrap_or("").to_ascii_lowercase();
    if header_lower.contains("login_uri") || header_lower.contains("login_username") {
        return ImportFormatArg::BitwardenCsv;
    }
    if header_lower.contains("favorite")
        || header_lower.contains("archived")
        || (header_lower.contains("tags") && header_lower.contains("type"))
    {
        return ImportFormatArg::OnePasswordCsv;
    }
    ImportFormatArg::BrowserCsv
}

fn detect_json_format(bytes: &[u8]) -> ImportFormatArg {
    let Ok(val) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return ImportFormatArg::JsonSecrets;
    };
    if let Some(obj) = val.as_object() {
        if obj.contains_key("accounts")
            && obj.get("header").and_then(|h| h.get("version")).is_some()
        {
            return ImportFormatArg::Cxf;
        }
        if obj.contains_key("items")
            && (obj.contains_key("encrypted")
                || obj.contains_key("folders")
                || obj.contains_key("collections"))
        {
            return ImportFormatArg::BitwardenJson;
        }
    }
    ImportFormatArg::JsonSecrets
}

/// Parses raw import bytes into an [`ImportBatch`] using `args` and optional credentials.
pub fn parse_import_batch(
    args: &ImportArgs,
    bytes: &[u8],
    password: Option<&str>,
    keyfile: Option<&[u8]>,
) -> Result<ImportBatch> {
    let limits = ImportLimits::default();
    let format = match args.format {
        ImportFormatArg::Auto => detect_import_format(&args.file, bytes),
        explicit => explicit,
    };
    let vault_name = args
        .vault
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Personal");
    let item_name = args
        .item_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let as_utf8 = || -> Result<Zeroizing<String>> {
        let s = std::str::from_utf8(bytes)
            .map_err(|_| anyhow::anyhow!("import file must be valid UTF-8"))?;
        Ok(Zeroizing::new(s.to_owned()))
    };

    let mut batch = match format {
        ImportFormatArg::Auto => unreachable!("resolved above"),
        ImportFormatArg::OnePux => import_1pux_with_limits(bytes, &limits)?,
        ImportFormatArg::OnePasswordCsv => import_1password_csv(&as_utf8()?)?,
        ImportFormatArg::BitwardenJson => import_bitwarden_json(&as_utf8()?)?,
        ImportFormatArg::BitwardenCsv => import_bitwarden_csv(&as_utf8()?)?,
        ImportFormatArg::Kdbx => {
            let creds = KdbxCredentials {
                password: password.filter(|p| !p.is_empty()),
                keyfile,
            };
            import_kdbx_with_limits(bytes, &creds, &limits)?
        }
        ImportFormatArg::AppleCsv => import_apple_passwords_csv(&as_utf8()?)?,
        ImportFormatArg::ChromeCsv => import_chrome_csv(&as_utf8()?)?,
        ImportFormatArg::EdgeCsv => import_edge_csv(&as_utf8()?)?,
        ImportFormatArg::FirefoxCsv => import_firefox_csv(&as_utf8()?)?,
        ImportFormatArg::BrowserCsv => import_browser_csv(&as_utf8()?)?,
        ImportFormatArg::DotEnv => {
            let mode = if args.single_env_item {
                DotEnvMode::SingleEnvItem
            } else {
                DotEnvMode::SmartSplit
            };
            import_dotenv(&as_utf8()?, vault_name, item_name.unwrap_or("env"), mode)?
        }
        ImportFormatArg::JsonSecrets => {
            import_json_secrets(&as_utf8()?, vault_name, item_name.unwrap_or("secrets"))?
        }
        ImportFormatArg::Cxf => import_cxf_batch(&as_utf8()?, vault_name)?,
        ImportFormatArg::DernBackup => {
            let pw = password
                .filter(|p| !p.is_empty())
                .context("backup password is required for .dern-backup")?;
            let (_header, b) = import_backup_with_limits(bytes, pw, &limits)?;
            b
        }
    };

    if let Some(target_vault) = args
        .vault
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if batch.vaults.len() != 1 {
            bail!("--vault requires one source vault");
        }
        remap_batch_vault(&mut batch, target_vault);
    }

    Ok(batch)
}

/// Renames source vault `source` to `target_vault`, merging it into a vault
/// already carrying that name.
fn rename_batch_vault(batch: &mut ImportBatch, source: &str, target_vault: &str) -> Result<()> {
    let pos = batch
        .vaults
        .iter()
        .position(|v| v.name == source)
        .or_else(|| {
            batch
                .vaults
                .iter()
                .position(|v| v.name.eq_ignore_ascii_case(source))
        })
        .with_context(|| {
            format!(
                "--destination names source vault {:?}, which is not in the import",
                sanitize_terminal(source)
            )
        })?;
    let mut moved = batch.vaults.remove(pos);
    for item in &mut moved.items {
        target_vault.clone_into(&mut item.vault_name);
    }
    if let Some(existing) = batch.vaults.iter_mut().find(|v| v.name == target_vault) {
        if existing.config.is_none() {
            existing.config = moved.config.take();
        }
        existing.items.append(&mut moved.items);
    } else {
        target_vault.clone_into(&mut moved.name);
        batch.vaults.push(moved);
    }
    Ok(())
}

fn remap_batch_vault(batch: &mut ImportBatch, target_vault: &str) {
    let mut merged = ImportedVault::new(target_vault);
    for mut v in batch.vaults.drain(..) {
        if merged.config.is_none() {
            merged.config = v.config.take();
        }
        for mut item in v.items.drain(..) {
            target_vault.clone_into(&mut item.vault_name);
            merged.items.push(item);
        }
    }
    if !merged.items.is_empty() {
        batch.vaults.push(merged);
    }
}

/// Collects existing item summaries across readable vaults for dry-run preview.
pub async fn collect_existing_summaries<N: Network, T: TrustStore, C: Clock>(
    engine: &Engine<N, T, C>,
) -> Result<Vec<ExistingItemSummary>> {
    let views = readable_vaults(engine).await?;
    Ok(views
        .iter()
        .flat_map(ExistingItemSummary::from_vault_view)
        .collect())
}

async fn readable_vaults<N: Network, T: TrustStore, C: Clock>(
    engine: &Engine<N, T, C>,
) -> Result<Vec<VaultView>> {
    let mut views = Vec::new();
    for vref in engine.list_vaults().await? {
        match engine.open_vault(&vref).await {
            Ok(view) => views.push(view),
            // Another account may have deleted a vault it shared. An import
            // never writes there unless told to, so the preview does without.
            Err(_) if vref.authority() != engine.identity().did => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(views)
}

/// Approved destinations: `REF` alone for a single source vault, or
/// `SOURCE=REF` per source vault (keyed by the destination's name after the
/// source vault is renamed to it).
struct ApprovedDestinations {
    single: Option<VaultRef>,
    by_vault: BTreeMap<String, VaultRef>,
}

/// Splits a `--destination` value into an optional source vault name and a reference.
fn parse_destination_spec(spec: &str) -> Result<(Option<&str>, VaultRef)> {
    if let Ok(vref) = VaultRef::parse(spec.trim()) {
        return Ok((None, vref));
    }
    let (source, reference) = spec
        .rsplit_once('=')
        .context("--destination expects REF or SOURCE=REF with an at:space reference")?;
    let source = source.trim();
    if source.is_empty() {
        bail!("--destination SOURCE=REF needs a source vault name");
    }
    Ok((Some(source), VaultRef::parse(reference.trim())?))
}

async fn approve_destination<N: Network, T: TrustStore, C: Clock>(
    engine: &Engine<N, T, C>,
    args: &ImportArgs,
    batch: &mut ImportBatch,
) -> Result<ApprovedDestinations> {
    let mut approved = ApprovedDestinations {
        single: None,
        by_vault: BTreeMap::new(),
    };
    for spec in &args.destination {
        let (source, target) = parse_destination_spec(spec)?;
        let view = engine.open_vault(&target).await?;
        match source {
            None => {
                if batch.vaults.len() != 1 || args.destination.len() != 1 {
                    bail!(
                        "--destination REF requires one source vault; use --destination SOURCE=REF per vault"
                    );
                }
                remap_batch_vault(batch, &view.name);
                approved.single = Some(target.clone());
            }
            Some(source) => {
                rename_batch_vault(batch, source, &view.name)?;
                if let Some(previous) = approved.by_vault.insert(view.name.clone(), target.clone())
                    && previous != target
                {
                    bail!(
                        "two destinations share the name {:?}; rename one first",
                        sanitize_terminal(&view.name)
                    );
                }
            }
        }
        eprintln!(
            "Destination {} ({} members)",
            target,
            view.log.members().len()
        );
    }
    Ok(approved)
}

/// Whether to ask where the items go: someone is at the terminal and has not
/// said. Scripts keep the automatic choice.
fn asks_destination(ctx: &Ctx, args: &ImportArgs, source: ImportSource) -> bool {
    source.is_password_manager()
        && args.destination.is_empty()
        && args.vault.is_none()
        && args.file != Path::new("-")
        && !ctx.is_json()
        && !ctx.is_test_mode()
        && std::io::stdin().is_terminal()
}

/// Asks where each vault of an export goes, in a new vault or one of the
/// account's own, and renames the vaults in `batch` to match. Returns the
/// existing destinations.
async fn ask_destinations<N: Network, T: TrustStore, C: Clock>(
    engine: &Engine<N, T, C>,
    batch: &mut ImportBatch,
) -> Result<BTreeMap<String, VaultRef>> {
    let did = engine.identity().did.as_str();
    let views = readable_vaults(engine).await?;
    let own: Vec<&VaultView> = views
        .iter()
        .filter(|v| can_receive_import(v, did))
        .collect();
    let mut choices = BTreeMap::new();
    for vault in &batch.vaults {
        eprintln!(
            "Where should the {} item(s) in {:?} go?",
            vault.items.len(),
            sanitize_terminal(&vault.name)
        );
        let previous = previous_destination(vault, &views, did)
            .and_then(|p| own.iter().position(|v| v.vault == p.vault));
        eprintln!("  1) Create a new vault");
        for (i, view) in own.iter().enumerate() {
            // The reference only helps to tell two vaults of one name apart.
            let reference = if own.iter().filter(|v| v.name == view.name).count() > 1 {
                format!(" ({})", sanitize_terminal(view.vault.as_str()))
            } else {
                String::new()
            };
            eprintln!(
                "  {}) {}{reference}{}",
                i + 2,
                sanitize_terminal(&view.name),
                if previous == Some(i) {
                    " - imported here before, updates those items"
                } else {
                    ""
                }
            );
        }
        let picked = loop {
            match previous {
                Some(i) => eprint!("Choose 1-{} [{}]: ", own.len() + 1, i + 2),
                None => eprint!("Choose 1-{}: ", own.len() + 1),
            }
            std::io::stderr().flush()?;
            let mut line = String::new();
            if std::io::stdin().read_line(&mut line)? == 0 {
                bail!("no destination chosen, so nothing was imported");
            }
            if let Some(picked) = parse_choice(&line, own.len() + 1, previous.map(|i| i + 2)) {
                break picked;
            }
        };
        let choice = match picked.checked_sub(2) {
            None => ImportDestination::NewVault(Some(ask_vault_name(&vault.name, &views)?)),
            Some(i) => ImportDestination::Existing(own[i].vault.clone()),
        };
        choices.insert(vault.name.clone(), choice);
    }
    Ok(route_import(batch, &views, did, &choices)?)
}

/// Asks for the name of a new vault, offering the first free one like `name`.
fn ask_vault_name(name: &str, views: &[VaultView]) -> Result<String> {
    let suggested = free_vault_name(name, views);
    loop {
        eprint!(
            "Name of the new vault [{}]: ",
            sanitize_terminal(&suggested)
        );
        std::io::stderr().flush()?;
        let mut line = String::new();
        if std::io::stdin().read_line(&mut line)? == 0 {
            bail!("no name chosen, so nothing was imported");
        }
        let typed = line.trim();
        if typed.is_empty() {
            return Ok(suggested);
        }
        if free_vault_name(typed, views) == typed {
            return Ok(typed.to_owned());
        }
        eprintln!("You already have a vault with that name.");
    }
}

/// A menu answer from 1 to `max`, or `default` for an empty line.
fn parse_choice(line: &str, max: usize, default: Option<usize>) -> Option<usize> {
    if line.trim().is_empty() {
        return default;
    }
    line.trim().parse().ok().filter(|n| (1..=max).contains(n))
}

/// One warning for human output, naming the vault and item it concerns.
fn describe_warning(w: &ImportWarning) -> String {
    let place = match (w.vault_name.as_deref(), w.item_name.as_deref()) {
        (Some(vault), Some(item)) => format!(
            "{} / {}: ",
            sanitize_terminal(vault),
            sanitize_terminal(item)
        ),
        (Some(vault), None) => format!("{}: ", sanitize_terminal(vault)),
        (None, Some(item)) => format!("{}: ", sanitize_terminal(item)),
        (None, None) => String::new(),
    };
    format!("{place}{}", sanitize_terminal(&w.message))
}

/// Reads the file to import and works out its format. Only Dern's own backups
/// may be larger than [`MAX_IMPORT_READ_BYTES`].
fn read_import_file(args: &ImportArgs) -> Result<(Zeroizing<Vec<u8>>, ImportFormatArg)> {
    let bytes = read_file_bytes_bounded(&args.file, "import", MAX_BACKUP_BYTES)?;
    let format = match args.format {
        ImportFormatArg::Auto => detect_import_format(&args.file, &bytes),
        explicit => explicit,
    };
    if bytes.len() > MAX_IMPORT_READ_BYTES && !matches!(format, ImportFormatArg::DernBackup) {
        bail!(
            "import file {} exceeds {MAX_IMPORT_READ_BYTES} bytes",
            args.file.display()
        );
    }
    Ok((bytes, format))
}

/// Runs `dern import`.
pub async fn run_import(ctx: &Ctx, args: &ImportArgs) -> Result<i32> {
    let (bytes, detected_format) = read_import_file(args)?;

    let keyfile = args
        .keyfile
        .as_deref()
        .map(|p| read_file_bytes_bounded(p, "keyfile", MAX_IMPORT_READ_BYTES))
        .transpose()?;

    let password = match detected_format {
        ImportFormatArg::Kdbx => read_import_password(
            "KeePass master password (leave blank if keyfile-only): ",
            keyfile.is_some(),
        )?,
        ImportFormatArg::DernBackup => read_import_password("Dern backup password: ", false)?,
        _ => None,
    };

    let mut batch = parse_import_batch(
        args,
        &bytes,
        password.as_deref().map(String::as_str),
        keyfile.as_deref().map(Vec::as_slice),
    )?;
    drop(bytes);
    drop(password);
    drop(keyfile);

    let (engine, _) = ctx.engine().await?;

    let mut approved = approve_destination(&engine, args, &mut batch).await?;
    if asks_destination(ctx, args, batch.source) {
        approved.by_vault = ask_destinations(&engine, &mut batch).await?;
    }
    let options = ApplyOptions {
        destination: approved.single.clone(),
        destinations: approved.by_vault.clone(),
        allow_shared: args.allow_shared,
        duplicate_policy: args.on_conflict.to_import(),
        per_item_overrides: BTreeMap::new(),
        new_vault_policy: if args.personal {
            SpacePolicy::Personal
        } else {
            SpacePolicy::Members
        },
        continue_on_item_error: args.continue_on_error,
    };

    if args.dry_run {
        let existing = if let Some(target) = &approved.single {
            ExistingItemSummary::from_vault_view(&engine.open_vault(target).await?)
        } else {
            collect_existing_summaries(&engine).await?
        };
        let mut preview = build_preview(&batch, &existing);
        // Report every item the destination vaults' CUE types would reject
        // or turn into a note
        // (and anything that would stop the import) before anything is written.
        match plan_import(&engine, &batch, &options).await {
            Ok(plan) => preview
                .warnings
                .extend(plan.converted.into_iter().chain(plan.rejected)),
            Err(e) => preview.warnings.push(ImportWarning::new(
                None::<String>,
                None::<String>,
                dern_import::WarningCode::MalformedField,
                format!("the import would fail: {e}"),
            )),
        }
        batch.zeroize();
        if ctx.is_json() {
            print_json(&preview_to_json(&preview))?;
        } else {
            print_preview_human(&preview);
        }
        return Ok(0);
    }

    let source = batch.source;
    let report = apply_import(&engine, &batch, &options).await?;
    batch.zeroize();

    if ctx.is_json() {
        print_json(&apply_report_to_json(source, &report))?;
    } else {
        println!(
            "Imported from {}: {} item(s) written, {} merged, {} skipped, {} already imported, {} attachment(s), {} passkey(s).",
            source.label(),
            report.written_items,
            report.merged_items,
            report.skipped_items,
            report.unchanged_items,
            report.uploaded_attachments,
            report.imported_passkeys,
        );
        for (name, vref) in &report.created_vaults {
            println!(
                "  created vault: {} ({})",
                sanitize_terminal(name),
                sanitize_terminal(vref.as_str())
            );
        }
        for w in &report.warnings {
            eprintln!("warning: {}", describe_warning(w));
        }
        if source.is_plaintext_file() {
            eprintln!("{}", dern_import::PLAINTEXT_CLEANUP_REMINDER);
        }
    }
    Ok(0)
}

/// Runs `dern export`.
pub async fn run_export(ctx: &Ctx, args: &ExportArgs) -> Result<i32> {
    if args.exact && !matches!(args.format, ExportFormatArg::PlaintextCsv) {
        bail!("--exact applies only to --format plaintext-csv");
    }
    let (engine, _) = ctx.engine().await?;
    let now = SystemClock.now();
    let vref: Option<VaultRef> = match args.vault.as_deref() {
        Some(v) => Some(VaultRef::parse(v)?),
        None => None,
    };

    match args.format {
        ExportFormatArg::DernBackup => {
            let pw = read_new_backup_password()?;
            let mut batch = collect_engine_batch_filtered(&engine, vref.as_ref()).await?;
            let vault_count = batch.vaults.len();
            let item_count = batch.total_items();
            let att_count = batch.total_attachments();
            let warnings: Vec<String> = batch.warnings.iter().map(describe_warning).collect();
            let bytes = Zeroizing::new(export_backup(
                &batch,
                &pw,
                &BackupOptions {
                    account_did: Some(engine.identity().did.clone()),
                    created_at: now,
                    argon2: Argon2Params::DEFAULT,
                },
            )?);
            batch.zeroize();
            write_private_atomic(&args.out_file, &bytes)?;
            if ctx.is_json() {
                print_json(&serde_json::json!({
                    "format": "dern-backup",
                    "outFile": args.out_file.display().to_string(),
                    "vaultCount": vault_count,
                    "itemCount": item_count,
                    "attachmentCount": att_count,
                    "bytes": bytes.len(),
                    "warnings": warnings,
                }))?;
            } else {
                println!(
                    "Exported encrypted .dern-backup ({vault_count} vault(s), {item_count} item(s), {att_count} attachment(s)) to {} (0600).",
                    args.out_file.display()
                );
                warn_incomplete_export(&warnings);
            }
        }
        ExportFormatArg::Cxf => {
            let auth = authorize_sensitive_export(
                ctx,
                ExportFormat::FidoCxf,
                args.acknowledge_plaintext_risk,
                SystemClock.now(),
            )
            .await?;
            let cxf = engine
                .export_passkeys_cxf_authorized(vref.as_ref(), &auth)
                .await?;
            write_private_atomic(&args.out_file, cxf.as_bytes())?;
            let warnings = passkey_export_warnings(&engine, vref.as_ref()).await?;
            if ctx.is_json() {
                print_json(&serde_json::json!({
                    "format": "cxf",
                    "outFile": args.out_file.display().to_string(),
                    "bytes": cxf.len(),
                    "warnings": warnings,
                }))?;
            } else {
                println!(
                    "Exported passkeys (FIDO CXF) to {} (0600).",
                    args.out_file.display()
                );
                warn_incomplete_export(&warnings);
            }
        }
        ExportFormatArg::PlaintextCsv | ExportFormatArg::PlaintextJson => {
            export_plaintext_to_file(ctx, &engine, args, vref.as_ref()).await?;
        }
    }
    Ok(0)
}

async fn export_plaintext_to_file<N: Network, T: TrustStore, C: Clock>(
    ctx: &Ctx,
    engine: &Engine<N, T, C>,
    args: &ExportArgs,
    vref: Option<&VaultRef>,
) -> Result<()> {
    let export_fmt = match args.format {
        ExportFormatArg::PlaintextCsv => ExportFormat::PlaintextCsv,
        ExportFormatArg::PlaintextJson => ExportFormat::PlaintextJson,
        _ => unreachable!(),
    };
    let auth = authorize_sensitive_export(
        ctx,
        export_fmt,
        args.acknowledge_plaintext_risk,
        SystemClock.now(),
    )
    .await?;
    let mut batch = collect_engine_batch_filtered(engine, vref).await?;
    let vault_count = batch.vaults.len();
    let item_count = batch.total_items();
    let warnings: Vec<String> = batch.warnings.iter().map(describe_warning).collect();
    let verify_now = SystemClock.now();
    let exported = match args.format {
        ExportFormatArg::PlaintextCsv => {
            let mode = PlaintextCsvMode::from_exact(args.exact);
            export_plaintext_csv_authorized(&batch, &auth, verify_now, mode)?
        }
        ExportFormatArg::PlaintextJson => {
            export_plaintext_json_authorized(&batch, &auth, verify_now)?
        }
        _ => unreachable!(),
    };
    batch.zeroize();
    write_private_atomic(&args.out_file, exported.contents.as_bytes())?;
    let fmt_name = match args.format {
        ExportFormatArg::PlaintextCsv => "plaintext-csv",
        ExportFormatArg::PlaintextJson => "plaintext-json",
        _ => unreachable!(),
    };
    if ctx.is_json() {
        print_json(&serde_json::json!({
            "format": fmt_name,
            "outFile": args.out_file.display().to_string(),
            "vaultCount": vault_count,
            "itemCount": item_count,
            "bytes": exported.contents.len(),
            "warning": exported.security_warning,
            "warnings": warnings,
        }))?;
    } else {
        println!(
            "Exported {item_count} item(s) across {vault_count} vault(s) ({fmt_name}) to {} (0600).",
            args.out_file.display()
        );
        warn_incomplete_export(&warnings);
        eprintln!("{}", exported.security_warning);
    }
    Ok(())
}

/// What a passkey export of every vault may lack. An export of one vault
/// fails when that vault cannot be read.
pub(crate) async fn passkey_export_warnings<N: Network, T: TrustStore, C: Clock>(
    engine: &Engine<N, T, C>,
    vault: Option<&VaultRef>,
) -> Result<Vec<String>> {
    if vault.is_some() {
        return Ok(Vec::new());
    }
    Ok(engine
        .passkeys_left_out()
        .await?
        .iter()
        .map(|w| sanitize_terminal(w))
        .collect())
}

/// Says which problems the vaults had when they were read for an export.
pub(crate) fn warn_incomplete_export(warnings: &[String]) {
    if warnings.is_empty() {
        return;
    }
    for w in warnings {
        eprintln!("warning: {w}");
    }
    eprintln!(
        "This export may not hold everything. Check the warnings above before you rely on it."
    );
}

async fn collect_engine_batch_filtered<N: Network, T: TrustStore, C: Clock>(
    engine: &Engine<N, T, C>,
    vault_filter: Option<&VaultRef>,
) -> Result<ImportBatch> {
    Ok(match vault_filter {
        Some(target) => dern_import::collect_vault_batch(engine, target).await?,
        None => collect_engine_batch(engine).await?,
    })
}

/// Requires explicit risk acknowledgment (unless `acknowledge_risk` is `true`)
/// and cryptographically verifies the local keyring passphrase or protector
/// before issuing a format-scoped [`ExportAuthorization`].
pub async fn authorize_sensitive_export(
    ctx: &Ctx,
    format: ExportFormat,
    acknowledge_risk: bool,
    now: u64,
) -> Result<ExportAuthorization> {
    let scheme = sealed_scheme(&ctx.keyring_path())?.ok_or_else(|| {
        anyhow::anyhow!(
            "this device is not set up; run `dern init`, `dern recover` or `dern device join`"
        )
    })?;

    if format.requires_reauth() {
        match format {
            ExportFormat::PlaintextCsv | ExportFormat::PlaintextJson => {
                eprintln!("{PLAINTEXT_EXPORT_WARNING}");
            }
            ExportFormat::FidoCxf => {
                eprintln!(
                    "WARNING: FIDO CXF exports contain unencrypted passkey private keys. Store the output securely and delete it after migration."
                );
            }
            ExportFormat::SshPrivateKey => {
                eprintln!(
                    "WARNING: SSH private key exports are unencrypted. Store the output securely and delete it after migration."
                );
            }
            ExportFormat::EncryptedBackup => {}
        }

        let acknowledged = if acknowledge_risk {
            true
        } else if !ctx.is_test_mode() && std::io::stdin().is_terminal() {
            let prompt = match format {
                ExportFormat::FidoCxf => "Proceed with unencrypted FIDO CXF passkey export?",
                ExportFormat::SshPrivateKey => "Proceed with unencrypted SSH private key export?",
                _ => "Proceed with unencrypted plaintext export?",
            };
            confirm(prompt)?
        } else {
            let flag_hint = if format == ExportFormat::FidoCxf {
                "--acknowledge-risk"
            } else {
                "--acknowledge-plaintext-risk"
            };
            bail!(
                "sensitive export ({format}) refused in non-interactive mode without {flag_hint}"
            );
        };
        if !acknowledged {
            bail!("sensitive export cancelled");
        }
    }

    if is_passphrase_scheme(&scheme) {
        let passphrase = if ctx.is_test_mode()
            || std::env::var_os("DERN_PASSPHRASE").is_some()
            || !std::io::stdin().is_terminal()
        {
            ctx.passphrase()?
        } else {
            let p = Zeroizing::new(
                rpassword::prompt_password(
                    "Re-enter Dern passphrase to authorize sensitive export: ",
                )
                .context("reading passphrase for re-authentication")?,
            );
            if p.is_empty() {
                bail!("an empty passphrase is not allowed");
            }
            p
        };

        // Cryptographically verify the passphrase against the sealed keyring on disk.
        let path = ctx.keyring_path();
        let mut pass_owned = passphrase;
        let join = tokio::task::spawn_blocking(move || -> Result<()> {
            let protector = dern_store::PassphraseProtector::new(std::mem::take(&mut *pass_owned))?;
            let ring = dern_store::Keyring::new(&path, protector);
            let _contents = ring
                .load()
                .context("re-authentication failed: invalid Dern passphrase")?;
            Ok(())
        })
        .await;
        match join {
            Ok(res) => res?,
            Err(e) => return Err(anyhow::anyhow!("re-authentication task failed: {e}")),
        }
    } else {
        let sock = dern_agent::socket_path_for_home(ctx.home());
        let mut client = dern_agent::AgentClient::connect(&sock)
            .await
            .with_context(|| {
                format!(
                    "re-authentication failed: keyring scheme {:?} requires a running dern-agent",
                    sanitize_terminal(&scheme)
                )
            })?;
        client.unlock_with_protector(None, None).await.context(
            "re-authentication failed: OS/hardware keyring protector verification failed",
        )?;
    }

    Ok(ExportAuthorization::new(format, true, now, now)?)
}

fn preview_to_json(p: &ImportPreview) -> serde_json::Value {
    let vaults: Vec<serde_json::Value> = p
        .planned_vaults
        .iter()
        .map(|v| {
            serde_json::json!({
                "name": v.name,
                "itemCount": v.item_count,
                "attachmentCount": v.attachment_count,
                "passkeyCount": v.passkey_count,
                "typeCounts": v.type_counts,
                "requiredCoreTypes": v.required_core_types,
            })
        })
        .collect();
    let conflicts: Vec<serde_json::Value> = p
        .conflicts
        .iter()
        .map(|c| {
            serde_json::json!({
                "vaultName": c.vault_name,
                "itemIndex": c.item_index,
                "importedName": c.imported_name,
                "importedKind": c.imported_kind,
                "existingItemId": c.existing_item_id,
                "existingName": c.existing_name,
                "reason": match c.reason {
                    ConflictReason::SameName => "sameName",
                    ConflictReason::SameCredentialId => "sameCredentialId",
                    ConflictReason::SameUrlAndUsername => "sameUrlAndUsername",
                },
            })
        })
        .collect();
    let warnings: Vec<serde_json::Value> = p
        .warnings
        .iter()
        .map(|w| {
            serde_json::json!({
                "vaultName": w.vault_name,
                "itemName": w.item_name,
                "message": w.message,
            })
        })
        .collect();
    serde_json::json!({
        "dryRun": true,
        "source": p.source.label(),
        "plannedVaults": vaults,
        "totalItems": p.total_items,
        "totalAttachments": p.total_attachments,
        "totalAttachmentBytes": p.total_attachment_bytes,
        "totalPasskeys": p.total_passkeys,
        "typeBreakdown": p.type_breakdown,
        "conflicts": conflicts,
        "previouslyImported": p.previously_imported,
        "warnings": warnings,
        "securityReminder": p.security_reminder,
    })
}

fn apply_report_to_json(
    source: ImportSource,
    report: &dern_import::ApplyReport,
) -> serde_json::Value {
    let created: Vec<serde_json::Value> = report
        .created_vaults
        .iter()
        .map(|(n, v)| serde_json::json!({ "name": n, "vault": v.as_str() }))
        .collect();
    let warnings: Vec<serde_json::Value> = report
        .warnings
        .iter()
        .map(|w| {
            serde_json::json!({
                "vaultName": w.vault_name,
                "itemName": w.item_name,
                "message": w.message,
            })
        })
        .collect();
    serde_json::json!({
        "source": source.label(),
        "createdVaults": created,
        "writtenItems": report.written_items,
        "mergedItems": report.merged_items,
        "skippedItems": report.skipped_items,
        "unchangedItems": report.unchanged_items,
        "uploadedAttachments": report.uploaded_attachments,
        "importedPasskeys": report.imported_passkeys,
        "warnings": warnings,
    })
}

fn print_preview_human(p: &ImportPreview) {
    println!("Dry-run preview for {}:", p.source.label());
    println!(
        "  Total: {} item(s), {} attachment(s) ({} bytes), {} passkey(s)",
        p.total_items, p.total_attachments, p.total_attachment_bytes, p.total_passkeys
    );
    if p.previously_imported > 0 {
        println!(
            "  {} item(s) were written by an earlier run of this import",
            p.previously_imported
        );
    }
    for pv in &p.planned_vaults {
        println!(
            "  vault {:<20} {} item(s), {} attachment(s), {} passkey(s)",
            sanitize_terminal(&pv.name),
            pv.item_count,
            pv.attachment_count,
            pv.passkey_count
        );
    }
    if !p.conflicts.is_empty() {
        println!("  Conflicts ({}):", p.conflicts.len());
        for c in &p.conflicts {
            println!(
                "    - {}/{} matches existing {}",
                sanitize_terminal(&c.vault_name),
                sanitize_terminal(&c.imported_name),
                sanitize_terminal(&c.existing_name)
            );
        }
    }
    for w in &p.warnings {
        eprintln!("warning: {}", describe_warning(w));
    }
    eprintln!("{}", p.security_reminder);
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use dern_core::device::{DeviceEvent, DeviceState};
    use dern_core::engine::{Engine, PERSONAL_SKEY};
    use dern_core::export_auth::ExportFormat;
    use dern_core::fsm::StateMachine as _;
    use dern_core::keys::{DeviceKeys, DeviceKind, LocalIdentity};
    use dern_core::nsid;
    use dern_core::ports::SystemClock;
    use dern_core::ports::memory::{MemoryNetwork, MemoryTrust};
    use dern_core::vault::VaultRef;
    use dern_import::{
        ApplyOptions, BackupOptions, DuplicatePolicy, PlaintextCsvMode, apply_import,
        build_preview, collect_engine_batch, export_backup, export_plaintext_csv_authorized,
        export_plaintext_json_authorized, import_backup,
    };
    use dern_store::{AccountProfile, Keyring, PassphraseProtector};

    use super::{
        ConflictPolicyArg, ImportArgs, ImportFormatArg, MAX_IMPORT_READ_BYTES,
        authorize_sensitive_export, collect_existing_summaries, describe_warning,
        detect_import_format, parse_destination_spec, parse_import_batch, read_import_file,
        rename_batch_vault,
    };
    use crate::context::Ctx;

    #[test]
    fn only_dern_backups_may_be_larger_than_other_exports() {
        let dir = tempfile::tempdir().unwrap();
        let read = |name: &str, magic: &[u8]| {
            let path = dir.path().join(name);
            std::fs::write(&path, magic).unwrap();
            let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
            file.set_len(MAX_IMPORT_READ_BYTES as u64 + 1).unwrap();
            read_import_file(&ImportArgs {
                file: path,
                format: ImportFormatArg::Auto,
                vault: None,
                item_name: None,
                keyfile: None,
                destination: Vec::new(),
                allow_shared: false,
                on_conflict: ConflictPolicyArg::Skip,
                dry_run: true,
                single_env_item: false,
                personal: true,
                continue_on_error: false,
            })
        };
        let (_, format) = read("big.dern-backup", b"DERNBKP1").unwrap();
        assert!(matches!(format, ImportFormatArg::DernBackup));
        let err = read("big.1pux", b"PK\x03\x04").unwrap_err();
        assert!(err.to_string().contains("exceeds"), "{err}");
    }

    #[test]
    fn warnings_name_their_vault_and_item() {
        let w = dern_import::ImportWarning::new(
            Some("Personal"),
            Some("Bank\x1b[31m"),
            dern_import::WarningCode::MalformedField,
            "attachment \"a.pdf\" is missing from the export archive",
        );
        let line = describe_warning(&w);
        assert!(line.starts_with("Personal / Bank"));
        assert!(line.contains("a.pdf"));
        assert!(!line.contains('\x1b'));
        let bare = dern_import::ImportWarning::new(
            None::<String>,
            None::<String>,
            dern_import::WarningCode::FallbackType,
            "message",
        );
        assert_eq!(describe_warning(&bare), "message");
    }

    #[test]
    fn destinations_accept_a_reference_or_source_equals_reference() {
        let reference = format!(
            "at:space/did:plc:alice/{}/{}",
            nsid::VAULT_SPACE,
            PERSONAL_SKEY
        );
        let (source, vref) = parse_destination_spec(&reference).unwrap();
        assert_eq!(source, None);
        assert_eq!(vref.as_str(), reference);
        let spec = format!("Private = {reference}");
        let (source, vref) = parse_destination_spec(&spec).unwrap();
        assert_eq!(source, Some("Private"));
        assert_eq!(vref.as_str(), reference);
        assert!(parse_destination_spec("Private=nope").is_err());
        assert!(parse_destination_spec(&format!("={reference}")).is_err());

        let mut batch = dern_import::import_1password_csv(
            "Title,Password,Vault\nA,1,Private\nB,2,Shared\nC,3,Personal\n",
        )
        .unwrap();
        rename_batch_vault(&mut batch, "private", "Personal").unwrap();
        assert_eq!(batch.vaults.len(), 2);
        let personal = batch.vaults.iter().find(|v| v.name == "Personal").unwrap();
        assert_eq!(personal.items.len(), 2);
        assert!(personal.items.iter().all(|i| i.vault_name == "Personal"));
        assert!(rename_batch_vault(&mut batch, "Missing", "Personal").is_err());
    }

    #[test]
    fn auto_detects_supported_import_formats() {
        assert_eq!(
            detect_import_format(PathBuf::from("export.1pux").as_path(), b"PK\x03\x04dummy"),
            ImportFormatArg::OnePux
        );
        assert_eq!(
            detect_import_format(PathBuf::from("db.kdbx").as_path(), b""),
            ImportFormatArg::Kdbx
        );
        assert_eq!(
            detect_import_format(PathBuf::from("arc.bin").as_path(), b"DERNBKP1"),
            ImportFormatArg::DernBackup
        );
        assert_eq!(
            detect_import_format(
                PathBuf::from("bw.csv").as_path(),
                b"folder,favorite,type,name,notes,fields,reprompt,login_uri,login_username,login_password,login_totp\n"
            ),
            ImportFormatArg::BitwardenCsv
        );
        assert_eq!(
            detect_import_format(
                PathBuf::from("chrome.csv").as_path(),
                b"name,url,username,password,note\n"
            ),
            ImportFormatArg::BrowserCsv
        );
        assert_eq!(
            detect_import_format(
                PathBuf::from("bw.json").as_path(),
                br#"{"encrypted":false,"folders":[],"items":[]}"#
            ),
            ImportFormatArg::BitwardenJson
        );
        assert_eq!(
            detect_import_format(PathBuf::from(".env.prod").as_path(), b"API_KEY=secret\n"),
            ImportFormatArg::DotEnv
        );
    }

    #[test]
    fn menu_answers_must_be_on_the_menu() {
        assert_eq!(super::parse_choice(" 2\n", 3, None), Some(2));
        for bad in ["", "0", "4", "-1", "y"] {
            assert_eq!(super::parse_choice(bad, 3, None), None);
        }
        assert_eq!(super::parse_choice("\n", 3, Some(2)), Some(2));
        assert_eq!(super::parse_choice("x", 3, Some(2)), None);
    }

    #[tokio::test]
    async fn import_preview_conflict_resolution_and_backup_round_trip() {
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

        let csv_data =
            b"name,url,username,password,note\nGitHub,https://github.com,alice,pw-1,dev\n";
        let args = ImportArgs {
            file: PathBuf::from("chrome.csv"),
            format: ImportFormatArg::Auto,
            vault: Some("Personal".into()),
            item_name: None,
            keyfile: None,
            destination: Vec::new(),
            allow_shared: false,
            on_conflict: ConflictPolicyArg::Skip,
            dry_run: true,
            single_env_item: false,
            personal: true,
            continue_on_error: false,
        };
        let batch = parse_import_batch(&args, csv_data, None, None).unwrap();
        let existing = collect_existing_summaries(&engine).await.unwrap();
        let preview = build_preview(&batch, &existing);
        assert_eq!(preview.total_items, 1);
        assert_eq!(preview.conflicts.len(), 0);

        // Dry run wrote nothing.
        assert!(
            engine
                .open_vault(&personal)
                .await
                .unwrap()
                .items()
                .is_empty()
        );

        // Apply import, then re-import with conflict detection (`Skip`).
        let report = apply_import(
            &engine,
            &batch,
            &ApplyOptions {
                duplicate_policy: DuplicatePolicy::Skip,
                ..ApplyOptions::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(report.written_items, 1);

        let existing2 = collect_existing_summaries(&engine).await.unwrap();
        let preview2 = build_preview(&batch, &existing2);
        assert_eq!(preview2.conflicts.len(), 1);

        // Export encrypted `.dern-backup` and verify decryption.
        let collected = collect_engine_batch(&engine).await.unwrap();
        let backup_bytes = export_backup(
            &collected,
            "backup-pass-123",
            &BackupOptions {
                account_did: Some("did:plc:alice".into()),
                created_at: 1_700_000_000,
                argon2: dern_core::records::Argon2Params::DEFAULT,
            },
        )
        .unwrap();
        let (hdr, restored) = import_backup(&backup_bytes, "backup-pass-123").unwrap();
        assert_eq!(hdr.account_did.as_deref(), Some("did:plc:alice"));
        assert_eq!(restored.total_items(), 1);
    }

    #[tokio::test]
    async fn sensitive_exports_require_ack_keyring_reauth_and_format_scope() {
        let missing_dir = tempfile::tempdir().unwrap();
        let missing_ctx = Ctx::with_test_passphrase(missing_dir.path().to_path_buf(), "pw");
        assert!(
            authorize_sensitive_export(&missing_ctx, ExportFormat::PlaintextCsv, true, 100)
                .await
                .is_err()
        );

        let dir = tempfile::tempdir().unwrap();
        let pass = "correct-reauth-pw";
        let ring = Keyring::new(
            dir.path().join("keyring.json"),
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

        let good_ctx = Ctx::with_test_passphrase(dir.path().to_path_buf(), pass);
        let bad_ctx = Ctx::with_test_passphrase(dir.path().to_path_buf(), "wrong-pw");

        assert!(
            authorize_sensitive_export(&good_ctx, ExportFormat::PlaintextCsv, false, 100)
                .await
                .is_err()
        );
        assert!(
            authorize_sensitive_export(&good_ctx, ExportFormat::FidoCxf, false, 100)
                .await
                .is_err()
        );
        assert!(
            authorize_sensitive_export(&bad_ctx, ExportFormat::PlaintextCsv, true, 100)
                .await
                .is_err()
        );
        assert!(
            authorize_sensitive_export(&bad_ctx, ExportFormat::FidoCxf, true, 100)
                .await
                .is_err()
        );

        let csv_auth = authorize_sensitive_export(&good_ctx, ExportFormat::PlaintextCsv, true, 100)
            .await
            .unwrap();
        let json_auth =
            authorize_sensitive_export(&good_ctx, ExportFormat::PlaintextJson, true, 100)
                .await
                .unwrap();
        let cxf_auth = authorize_sensitive_export(&good_ctx, ExportFormat::FidoCxf, true, 100)
            .await
            .unwrap();

        let batch = parse_import_batch(
            &ImportArgs {
                file: PathBuf::from(".env"),
                format: ImportFormatArg::DotEnv,
                vault: Some("Personal".into()),
                item_name: Some("app".into()),
                keyfile: None,
                destination: Vec::new(),
                allow_shared: false,
                on_conflict: ConflictPolicyArg::Merge,
                dry_run: false,
                single_env_item: true,
                personal: true,
                continue_on_error: false,
            },
            b"API_KEY=secret-123\n",
            None,
            None,
        )
        .unwrap();
        let exact = PlaintextCsvMode::Exact;
        let exp_csv = export_plaintext_csv_authorized(&batch, &csv_auth, 100, exact).unwrap();
        assert!(exp_csv.security_warning.contains("WARNING"));
        assert!(exp_csv.contents.contains("API_KEY") || exp_csv.contents.contains("app"));
        assert!(export_plaintext_json_authorized(&batch, &json_auth, 100).is_ok());

        // Cross-format misuse is refused cleanly.
        assert!(export_plaintext_csv_authorized(&batch, &cxf_auth, 100, exact).is_err());
        assert!(export_plaintext_json_authorized(&batch, &csv_auth, 100).is_err());
    }
}
