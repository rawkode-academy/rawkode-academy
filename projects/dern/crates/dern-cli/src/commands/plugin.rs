//! `dern plugin <init|run> <aws|gh|stripe>`: scoped shell plugins with
//! `env_policy` enforcement and child stdout/stderr secret masking.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use clap::{Subcommand, ValueEnum};
use dern_core::env_policy::{validate_env, validate_name};
use dern_core::ports::{Clock as _, SystemClock};
use zeroize::Zeroizing;

use crate::context::{
    Ctx, ensure_private_dir, print_json, resolve_vault, sanitize_terminal, write_private_atomic,
};
use crate::masking::{spawn_env_masked, zeroize_env_map};
use crate::secret_ref::{EngineSecretResolver, ResolveError, SecretRef, resolve_with_agent};

/// Supported third-party CLI shell plugins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum PluginKind {
    /// Amazon Web Services CLI (`aws`).
    Aws,
    /// GitHub CLI (`gh`).
    Gh,
    /// Stripe CLI (`stripe`).
    Stripe,
}

impl PluginKind {
    /// Canonical lowercase plugin name and binary executable name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Aws => "aws",
            Self::Gh => "gh",
            Self::Stripe => "stripe",
        }
    }

    /// Expected shell alias snippet for this plugin.
    #[must_use]
    pub fn shell_alias(self) -> String {
        let name = self.as_str();
        format!("alias {name}=\"dern plugin run {name} --\"")
    }
}

/// Shell plugin subcommands (`dern plugin ...`).
#[derive(Subcommand)]
pub enum PluginCommand {
    /// Configure a scoped credential mapping for `aws`, `gh`, or `stripe`.
    Init {
        /// Target CLI plugin (`aws`, `gh`, `stripe`).
        #[arg(value_enum)]
        plugin: PluginKind,
        /// Vault name or reference containing the credential item.
        #[arg(long)]
        vault: Option<String>,
        /// Item name, ID, or `dern://<vault>/<item>` prefix.
        #[arg(long)]
        item: Option<String>,
        /// Explicit scoped variable bindings (`ENV_VAR=dern://...` or `ENV_VAR=field`), repeatable.
        #[arg(long = "env")]
        bindings: Vec<String>,
        /// Print only the shell alias command.
        #[arg(long)]
        shell_alias: bool,
    },
    /// Run `aws`, `gh`, or `stripe` with scoped vault credentials and output masking.
    Run {
        /// Target CLI plugin (`aws`, `gh`, `stripe`).
        #[arg(value_enum)]
        plugin: PluginKind,
        /// Override vault name or reference without re-running `init`.
        #[arg(long)]
        vault: Option<String>,
        /// Override item name or ID without re-running `init`.
        #[arg(long)]
        item: Option<String>,
        /// Clear inherited environment variables except `PATH` and scoped credentials.
        #[arg(long)]
        clean: bool,
        /// Disable `<concealed by dern>` masking on child `stdout`/`stderr`.
        #[arg(long = "no-masking")]
        no_masking: bool,
        /// Arguments passed to the wrapped CLI (`aws`, `gh`, or `stripe`).
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
}

/// Non-secret persisted plugin configuration stored in `~/.dern/plugins/<plugin>.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginConfig {
    /// Target plugin.
    pub plugin: PluginKind,
    /// Optional vault coordinate.
    pub vault: Option<String>,
    /// Optional item coordinate.
    pub item: Option<String>,
    /// Map of `ENV_VAR -> dern://...` reference string (never contains secrets).
    pub bindings: BTreeMap<String, String>,
}

impl PluginConfig {
    fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "plugin": self.plugin.as_str(),
            "vault": self.vault,
            "item": self.item,
            "bindings": self.bindings,
        })
    }

    fn from_json_str(raw: &str, expected: PluginKind) -> Result<Self> {
        let v: serde_json::Value =
            serde_json::from_str(raw).context("parsing plugin configuration JSON")?;
        let obj = v
            .as_object()
            .context("plugin configuration must be a JSON object")?;
        let plug_str = obj
            .get("plugin")
            .and_then(|p| p.as_str())
            .context("plugin config missing `plugin`")?;
        if plug_str != expected.as_str() {
            bail!(
                "plugin config mismatch: expected {:?}, found {:?}",
                expected.as_str(),
                sanitize_terminal(plug_str)
            );
        }
        let vault = obj.get("vault").and_then(|x| x.as_str()).map(str::to_owned);
        let item = obj.get("item").and_then(|x| x.as_str()).map(str::to_owned);
        let bindings_obj = obj
            .get("bindings")
            .and_then(|b| b.as_object())
            .context("plugin config missing `bindings`")?;
        let mut bindings = BTreeMap::new();
        for (env_var, raw_ref) in bindings_obj {
            validate_name(env_var)?;
            let ref_str = raw_ref
                .as_str()
                .with_context(|| format!("binding for {env_var} must be a string"))?;
            let parsed = SecretRef::parse(ref_str)?;
            bindings.insert(env_var.clone(), parsed.canonical_uri());
        }
        if bindings.is_empty() {
            bail!("plugin configuration has no credential bindings");
        }
        Ok(Self {
            plugin: expected,
            vault,
            item,
            bindings,
        })
    }
}

fn plugin_config_path(home: &Path, plugin: PluginKind) -> PathBuf {
    home.join("plugins")
        .join(format!("{}.json", plugin.as_str()))
}

fn save_plugin_config(home: &Path, cfg: &PluginConfig) -> Result<PathBuf> {
    let dir = home.join("plugins");
    ensure_private_dir(&dir)?;
    let path = plugin_config_path(home, cfg.plugin);
    let json = serde_json::to_vec_pretty(&cfg.to_json())?;
    write_private_atomic(&path, &json)?;
    Ok(path)
}

fn load_plugin_config(home: &Path, plugin: PluginKind) -> Result<PluginConfig> {
    let path = plugin_config_path(home, plugin);
    let meta = std::fs::symlink_metadata(&path).with_context(|| {
        format!(
            "plugin `{}` is not configured ({}); run `dern plugin init {} --vault <vault> --item <item>`",
            plugin.as_str(),
            path.display(),
            plugin.as_str()
        )
    })?;
    if meta.file_type().is_symlink() {
        bail!("refusing symlink for plugin config {}", path.display());
    }
    if !meta.is_file() {
        bail!("plugin config {} is not a regular file", path.display());
    }
    let raw = std::fs::read_to_string(&path)
        .with_context(|| format!("reading plugin config {}", path.display()))?;
    PluginConfig::from_json_str(&raw, plugin)
}

/// Runs `dern plugin ...`.
pub async fn run(ctx: &Ctx, cmd: PluginCommand) -> Result<i32> {
    match cmd {
        PluginCommand::Init {
            plugin,
            vault,
            item,
            bindings,
            shell_alias,
        } => {
            run_init(
                ctx,
                plugin,
                vault.as_deref(),
                item.as_deref(),
                &bindings,
                shell_alias,
            )
            .await
        }
        PluginCommand::Run {
            plugin,
            vault,
            item,
            clean,
            no_masking,
            args,
        } => {
            run_exec(
                ctx,
                plugin,
                vault.as_deref(),
                item.as_deref(),
                clean,
                no_masking,
                &args,
            )
            .await
        }
    }
}

async fn run_init(
    ctx: &Ctx,
    plugin: PluginKind,
    vault: Option<&str>,
    item: Option<&str>,
    explicit_bindings: &[String],
    shell_alias_only: bool,
) -> Result<i32> {
    let (vault_resolved, item_resolved) = split_vault_item_hint(vault, item)?;

    let bindings = if explicit_bindings.is_empty() {
        let item_name = item_resolved.as_deref().ok_or_else(|| {
            anyhow::anyhow!(
                "pass `--item <name>` (with optional `--vault <vault>`) or explicit `--env ENV_VAR=dern://...` bindings"
            )
        })?;
        let vault_name = vault_resolved.as_deref().unwrap_or("Personal");
        infer_bindings_via_ctx(ctx, plugin, vault_name, item_name).await?
    } else {
        parse_explicit_bindings(
            explicit_bindings,
            vault_resolved.as_deref(),
            item_resolved.as_deref(),
        )?
    };

    let cfg = PluginConfig {
        plugin,
        vault: vault_resolved,
        item: item_resolved,
        bindings,
    };
    let path = save_plugin_config(ctx.home(), &cfg)?;

    if ctx.is_json() {
        print_json(&serde_json::json!({
            "plugin": cfg.plugin.as_str(),
            "configPath": path.display().to_string(),
            "bindings": cfg.bindings,
            "shellAlias": cfg.plugin.shell_alias(),
        }))?;
        return Ok(0);
    }

    if shell_alias_only {
        println!("{}", cfg.plugin.shell_alias());
        return Ok(0);
    }

    println!(
        "Configured `{}` shell plugin in {}:",
        cfg.plugin.as_str(),
        path.display()
    );
    for (k, v) in &cfg.bindings {
        println!("  {} <- {}", sanitize_terminal(k), sanitize_terminal(v));
    }
    println!("Optional shell alias:");
    println!("  {}", cfg.plugin.shell_alias());
    Ok(0)
}

async fn run_exec(
    ctx: &Ctx,
    plugin: PluginKind,
    vault_override: Option<&str>,
    item_override: Option<&str>,
    clean: bool,
    no_masking: bool,
    args: &[String],
) -> Result<i32> {
    let cfg = if item_override.is_some() {
        let (v, i) = split_vault_item_hint(vault_override, item_override)?;
        let item_name = i.as_deref().context("missing item name")?;
        let vault_name = v.as_deref().unwrap_or("Personal");
        let bindings = infer_bindings_via_ctx(ctx, plugin, vault_name, item_name).await?;
        PluginConfig {
            plugin,
            vault: v,
            item: i,
            bindings,
        }
    } else {
        load_plugin_config(ctx.home(), plugin)?
    };

    let (mut env_map, mut secrets_to_mask) = resolve_plugin_bindings(ctx, &cfg).await?;
    validate_env(&env_map)?;

    let command = build_plugin_command(plugin, args);
    let mask = !no_masking;
    let res = spawn_env_masked(
        env_map.clone(),
        std::mem::take(&mut secrets_to_mask),
        clean,
        mask,
        &command,
    )
    .await;
    zeroize_env_map(&mut env_map);
    res
}

/// Builds `[<plugin_binary>, ...args]`, stripping a redundant leading `<plugin_binary>`.
#[must_use]
pub fn build_plugin_command(plugin: PluginKind, args: &[String]) -> Vec<String> {
    let bin = plugin.as_str();
    let tail = match args.first() {
        Some(first) if first == bin => &args[1..],
        _ => args,
    };
    let mut cmd = Vec::with_capacity(1 + tail.len());
    cmd.push(bin.to_owned());
    cmd.extend(tail.iter().cloned());
    cmd
}

fn split_vault_item_hint(
    vault: Option<&str>,
    item: Option<&str>,
) -> Result<(Option<String>, Option<String>)> {
    if let Some(raw_item) = item
        && raw_item
            .get(..7)
            .is_some_and(|p| p.eq_ignore_ascii_case("dern://"))
    {
        let stripped = &raw_item[7..];
        let mut parts = stripped.splitn(3, '/');
        let v_raw = parts
            .next()
            .filter(|s| !s.is_empty())
            .context("invalid dern://vault/item")?;
        let i_raw = parts
            .next()
            .filter(|s| !s.is_empty())
            .context("invalid dern://vault/item")?;
        let v = crate::secret_ref::percent_decode_strict(v_raw, "vault")?;
        let i = crate::secret_ref::percent_decode_strict(i_raw, "item")?;
        return Ok((Some(v), Some(i)));
    }
    Ok((vault.map(str::to_owned), item.map(str::to_owned)))
}

fn parse_explicit_bindings(
    raw_bindings: &[String],
    default_vault: Option<&str>,
    default_item: Option<&str>,
) -> Result<BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    for entry in raw_bindings {
        let (env_var, target) = entry.split_once('=').with_context(|| {
            format!(
                "binding {:?} must be `ENV_VAR=dern://...` or `ENV_VAR=field`",
                sanitize_terminal(entry)
            )
        })?;
        validate_name(env_var)?;
        let uri = if target
            .trim()
            .get(..7)
            .is_some_and(|p| p.eq_ignore_ascii_case("dern://"))
        {
            SecretRef::parse(target.trim())?.canonical_uri()
        } else {
            let v = default_vault.unwrap_or("Personal");
            let i = default_item.with_context(|| {
                format!(
                    "binding `{}={}` uses a bare field name; pass `--item <name>` or a full `dern://` ref",
                    sanitize_terminal(env_var),
                    sanitize_terminal(target)
                )
            })?;
            let r = SecretRef {
                vault: v.to_owned(),
                item: i.to_owned(),
                field: Some(target.trim().to_owned()),
                section: None,
                attribute: None,
            };
            r.canonical_uri()
        };
        out.insert(env_var.to_owned(), uri);
    }
    Ok(out)
}

async fn infer_bindings_via_ctx(
    ctx: &Ctx,
    plugin: PluginKind,
    vault_arg: &str,
    item_arg: &str,
) -> Result<BTreeMap<String, String>> {
    if let Some(mut client) = ctx.agent_session().await? {
        let vaults = client.list_vaults().await?;
        let matched = vaults
            .iter()
            .find(|v| v.vault == vault_arg || v.name.eq_ignore_ascii_case(vault_arg))
            .with_context(|| format!("vault {:?} not found", sanitize_terminal(vault_arg)))?;
        let detail = client.get_item(&matched.vault, item_arg).await?;
        return infer_plugin_bindings(
            plugin,
            &matched.name,
            &detail.name,
            &detail.fields,
            &detail.evaluated,
        );
    }

    let (engine, _) = ctx.engine().await?;
    let vref = resolve_vault(&engine, vault_arg).await?;
    let view = engine.open_vault(&vref).await?;
    let resolved = engine.get_item(&vref, item_arg).await?;
    infer_plugin_bindings(
        plugin,
        &view.name,
        &resolved.plaintext.name,
        &resolved.plaintext.fields,
        &resolved.value,
    )
}

/// Infers scoped plugin environment variable bindings from an item's fields.
pub fn infer_plugin_bindings(
    plugin: PluginKind,
    vault_name: &str,
    item_name: &str,
    fields: &BTreeMap<String, String>,
    evaluated: &serde_json::Value,
) -> Result<BTreeMap<String, String>> {
    let has_field = |candidate: &str| -> Option<String> {
        if fields.contains_key(candidate) {
            return Some(candidate.to_owned());
        }
        if let Some(obj) = evaluated.as_object()
            && obj.contains_key(candidate)
        {
            return Some(candidate.to_owned());
        }
        for k in fields.keys() {
            if k.eq_ignore_ascii_case(candidate) {
                return Some(k.clone());
            }
        }
        None
    };

    let make_ref = |field_name: &str| -> String {
        SecretRef {
            vault: vault_name.to_owned(),
            item: item_name.to_owned(),
            field: Some(field_name.to_owned()),
            section: None,
            attribute: None,
        }
        .canonical_uri()
    };

    let mut bindings = BTreeMap::new();
    match plugin {
        PluginKind::Aws => infer_aws_bindings(item_name, has_field, make_ref, &mut bindings)?,
        PluginKind::Gh => {
            let f = [
                "GH_TOKEN",
                "GITHUB_TOKEN",
                "token",
                "key",
                "password",
                "value",
            ]
            .into_iter()
            .find_map(has_field)
            .with_context(|| {
                format!(
                    "item {:?} does not expose a GitHub token field (`GH_TOKEN`, `token`, `key`, `password`, or `value`)",
                    sanitize_terminal(item_name)
                )
            })?;
            bindings.insert("GH_TOKEN".to_owned(), make_ref(&f));
        }
        PluginKind::Stripe => {
            let f = [
                "STRIPE_API_KEY",
                "apiKey",
                "api_key",
                "secretKey",
                "secret_key",
                "key",
                "secret",
                "token",
                "password",
                "value",
            ]
            .into_iter()
            .find_map(has_field)
            .with_context(|| {
                format!(
                    "item {:?} does not expose a Stripe API key field (`STRIPE_API_KEY`, `apiKey`, `key`, `secret`, or `value`)",
                    sanitize_terminal(item_name)
                )
            })?;
            bindings.insert("STRIPE_API_KEY".to_owned(), make_ref(&f));
        }
    }

    for env_var in bindings.keys() {
        validate_name(env_var)?;
    }
    Ok(bindings)
}

fn infer_aws_bindings(
    item_name: &str,
    has_field: impl Fn(&str) -> Option<String>,
    make_ref: impl Fn(&str) -> String,
    bindings: &mut BTreeMap<String, String>,
) -> Result<()> {
    if let Some(f) = [
        "AWS_ACCESS_KEY_ID",
        "accessKeyId",
        "access_key_id",
        "key",
        "username",
    ]
    .into_iter()
    .find_map(&has_field)
    {
        bindings.insert("AWS_ACCESS_KEY_ID".to_owned(), make_ref(&f));
    }
    if let Some(f) = [
        "AWS_SECRET_ACCESS_KEY",
        "secretAccessKey",
        "secret_access_key",
        "secret",
        "password",
    ]
    .into_iter()
    .find_map(&has_field)
    {
        bindings.insert("AWS_SECRET_ACCESS_KEY".to_owned(), make_ref(&f));
    }
    if let Some(f) = ["AWS_SESSION_TOKEN", "sessionToken", "session_token"]
        .into_iter()
        .find_map(&has_field)
    {
        bindings.insert("AWS_SESSION_TOKEN".to_owned(), make_ref(&f));
    }
    if let Some(f) = [
        "AWS_DEFAULT_REGION",
        "AWS_REGION",
        "region",
        "defaultRegion",
    ]
    .into_iter()
    .find_map(&has_field)
    {
        bindings.insert("AWS_DEFAULT_REGION".to_owned(), make_ref(&f));
    }
    if !bindings.contains_key("AWS_ACCESS_KEY_ID")
        && !bindings.contains_key("AWS_SECRET_ACCESS_KEY")
    {
        bail!(
            "item {:?} does not expose AWS credential fields (expected accessKeyId/secretAccessKey, key/secret, or AWS_ACCESS_KEY_ID/AWS_SECRET_ACCESS_KEY)",
            sanitize_terminal(item_name)
        );
    }
    Ok(())
}

async fn resolve_plugin_bindings(
    ctx: &Ctx,
    cfg: &PluginConfig,
) -> Result<(BTreeMap<String, String>, Vec<Zeroizing<String>>)> {
    let now_secs = SystemClock.now();
    let mut env_map = BTreeMap::new();
    let mut secrets = Vec::new();

    if let Some(mut client) = ctx.agent_session().await? {
        for (env_var, raw_ref) in &cfg.bindings {
            validate_name(env_var)?;
            let parsed = SecretRef::parse(raw_ref)?;
            let val = resolve_with_agent(&mut client, &parsed, now_secs)
                .await
                .map_err(ResolveError::into_anyhow)?;
            if !val.is_empty() {
                secrets.push(val.clone());
            }
            env_map.insert(env_var.clone(), (*val).clone());
        }
        return Ok((env_map, secrets));
    }

    let (engine, _) = ctx.engine().await?;
    let mut resolver = EngineSecretResolver::new(&engine);
    for (env_var, raw_ref) in &cfg.bindings {
        validate_name(env_var)?;
        let parsed = SecretRef::parse(raw_ref)?;
        let val = resolver
            .resolve_ref(&parsed, now_secs)
            .await
            .map_err(ResolveError::into_anyhow)?;
        if !val.is_empty() {
            secrets.push(val.clone());
        }
        env_map.insert(env_var.clone(), (*val).clone());
    }
    Ok((env_map, secrets))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use dern_core::engine::{Engine, ItemInput, PERSONAL_SKEY};
    use dern_core::item::ItemType;
    use dern_core::nsid;
    use dern_core::ports::SystemClock;
    use dern_core::ports::memory::{MemoryNetwork, MemoryTrust};
    use dern_core::vault::VaultRef;
    use zeroize::Zeroizing;

    use super::{
        PluginConfig, PluginKind, build_plugin_command, infer_plugin_bindings, load_plugin_config,
        parse_explicit_bindings, save_plugin_config,
    };
    use crate::masking::run_masked_capture;
    use crate::secret_ref::{EngineSecretResolver, SecretRef};

    #[test]
    fn plugin_config_persistence_refuses_forbidden_env_and_never_stores_secrets() {
        let dir = tempfile::tempdir().unwrap();

        // Forbidden env_policy variables like GH_CONFIG_DIR or AWS_CONFIG_FILE are refused.
        assert!(
            parse_explicit_bindings(
                &["GH_CONFIG_DIR=dern://Personal/GitHub/dir".to_owned()],
                None,
                None
            )
            .is_err()
        );
        assert!(
            parse_explicit_bindings(
                &["AWS_CONFIG_FILE=dern://Personal/AWS/cfg".to_owned()],
                None,
                None
            )
            .is_err()
        );

        let bindings = infer_plugin_bindings(
            PluginKind::Aws,
            "Personal",
            "AWS Prod",
            &BTreeMap::from([
                ("key".into(), "AKIAEXAMPLE123".into()),
                ("secret".into(), "aws-super-secret-xyz".into()),
                ("region".into(), "eu-west-2".into()),
            ]),
            &serde_json::Value::Null,
        )
        .unwrap();
        assert_eq!(bindings.len(), 3);
        let cfg = PluginConfig {
            plugin: PluginKind::Aws,
            vault: Some("Personal".into()),
            item: Some("AWS Prod".into()),
            bindings,
        };
        let saved_path = save_plugin_config(dir.path(), &cfg).unwrap();
        let disk_contents = std::fs::read_to_string(&saved_path).unwrap();
        assert!(!disk_contents.contains("AKIAEXAMPLE123"));
        assert!(!disk_contents.contains("aws-super-secret-xyz"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&saved_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let reloaded = load_plugin_config(dir.path(), PluginKind::Aws).unwrap();
        assert_eq!(reloaded, cfg);

        assert_eq!(
            build_plugin_command(PluginKind::Gh, &["pr".into(), "list".into()]),
            vec!["gh", "pr", "list"]
        );
        assert_eq!(
            build_plugin_command(PluginKind::Aws, &["aws".into(), "s3".into(), "ls".into()]),
            vec!["aws", "s3", "ls"]
        );
    }

    #[tokio::test]
    async fn plugin_resolves_scoped_credentials_and_masks_output() {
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

        engine
            .put_item(
                &personal,
                ItemInput {
                    name: "Stripe".into(),
                    kind: ItemType::parse("#ApiKey").unwrap(),
                    fields: BTreeMap::from([("key".into(), "sk_live_stripe_98765".into())]),
                    notes: None,
                },
            )
            .await
            .unwrap();

        let item = engine.get_item(&personal, "Stripe").await.unwrap();
        let bindings = infer_plugin_bindings(
            PluginKind::Stripe,
            "Personal",
            &item.plaintext.name,
            &item.plaintext.fields,
            &item.value,
        )
        .unwrap();
        let mut resolver = EngineSecretResolver::new(&engine);
        let mut env = BTreeMap::new();
        let mut secrets = Vec::new();
        for (k, uri) in bindings {
            let val = resolver
                .resolve_ref(&SecretRef::parse(&uri).unwrap(), 1_700_000_000)
                .await
                .unwrap();
            secrets.push(Zeroizing::new((*val).clone()));
            env.insert(k, (*val).clone());
        }
        assert_eq!(env["STRIPE_API_KEY"], "sk_live_stripe_98765");

        let (code, stdout, _) = run_masked_capture(
            env,
            secrets,
            false,
            true,
            &[
                "sh".into(),
                "-c".into(),
                "printf 'stripe=%s\n' \"$STRIPE_API_KEY\"".into(),
            ],
        )
        .await
        .unwrap();
        assert_eq!(code, 0);
        assert_eq!(
            String::from_utf8(stdout).unwrap(),
            "stripe=<concealed by dern>\n"
        );
    }
}
