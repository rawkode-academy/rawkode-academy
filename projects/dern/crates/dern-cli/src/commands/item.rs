//! `dern item ...` and `dern run`.

use std::collections::BTreeMap;

use anyhow::{Context as _, Result, bail};
use clap::Subcommand;
use dern_core::engine::ItemInput;
use dern_core::item::ItemType;
use dern_core::membership::Role;
use dern_core::ports::{Clock as _, SystemClock};

use crate::context::{
    Ctx, confirm_account, parse_duration, print_join, resolve_account, resolve_vault,
};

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
            print_join(&engine, &format!("Shared {name} with {did}."), &shared).await?;
        }
    }
    Ok(0)
}

/// Runs a command with a vault's environment. With `clean`, the child gets
/// only the vault's variables and `PATH`, not the rest of this process's
/// environment.
pub async fn exec(ctx: &Ctx, vault: &str, clean: bool, command: &[String]) -> Result<i32> {
    let (engine, _) = ctx.engine().await?;
    let env = engine.env(&resolve_vault(&engine, vault).await?).await?;
    spawn(&env, clean, command)
}

/// Exact names a vault may not set (compared in upper case): they change
/// how the child process, its shell or the tools it starts find and load
/// code, configuration, certificates or proxies.
const FORBIDDEN_EXACT: &[&str] = &[
    // Shells.
    "BASH_ENV",
    "ENV",
    "BASHOPTS",
    "SHELLOPTS",
    "PROMPT_COMMAND",
    "PS1",
    "PS2",
    "PS3",
    "PS4",
    "IFS",
    "CDPATH",
    "GLOBIGNORE",
    "ZDOTDIR",
    "SHELL",
    "HOME",
    // Where programs and libraries are found.
    "PATH",
    "MANPATH",
    "GCONV_PATH",
    "LOCPATH",
    "NLSPATH",
    "GLIBC_TUNABLES",
    "HOSTALIASES",
    "LOCALDOMAIN",
    "RES_OPTIONS",
    "TMPDIR",
    // Programs other tools start.
    "EDITOR",
    "VISUAL",
    "PAGER",
    "MANPAGER",
    "BROWSER",
    "LESSOPEN",
    "LESSCLOSE",
    "LESSKEY",
    "VIMINIT",
    "EXINIT",
    "MYVIMRC",
    // Language runtimes.
    "NODE_OPTIONS",
    "NODE_PATH",
    "NODE_TLS_REJECT_UNAUTHORIZED",
    "NODE_EXTRA_CA_CERTS",
    "NODE_REPL_EXTERNAL_MODULE",
    "CLASSPATH",
    "JDK_JAVA_OPTIONS",
    "_JAVA_OPTIONS",
    "MAVEN_OPTS",
    "GRADLE_OPTS",
    "PHPRC",
    "PHP_INI_SCAN_DIR",
    "GOFLAGS",
    "GOROOT",
    "GOTOOLCHAIN",
    "GOPROXY",
    "GOSUMDB",
    "GONOSUMDB",
    "GOINSECURE",
    "GOPRIVATE",
    "RUSTC",
    "RUSTDOC",
    "RUSTC_WRAPPER",
    "RUSTC_WORKSPACE_WRAPPER",
    "RUSTFLAGS",
    "RUSTDOCFLAGS",
    "CARGO_HOME",
    // TLS trust and proxies.
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "CURL_CA_BUNDLE",
    "REQUESTS_CA_BUNDLE",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "FTP_PROXY",
    "NO_PROXY",
];

/// Prefixes a vault may not set (compared in upper case), for families of
/// variables that load code or configuration.
const FORBIDDEN_PREFIXES: &[&str] = &[
    "DERN_",
    "LD_",
    "DYLD_",
    "BASH_FUNC_",
    "GIT_",
    "SSH_",
    "XDG_",
    "MALLOC_",
    "PYTHON",
    "PERL",
    "RUBY",
    "GEM_",
    "BUNDLE_",
    "LUA_",
    "JAVA_",
    "DOTNET_",
    "CORECLR_",
    "COR_",
    "NPM_CONFIG_",
    "CARGO_BUILD_",
    "CARGO_TARGET_",
];

/// Variables a vault may not set: names that are not plain identifiers, or
/// that change how the child process loads code. Only vault owners choose
/// names (see `Engine::env`); this is a second layer against an owner's
/// config passing through a name it should not.
fn forbidden(name: &str) -> bool {
    let mut chars = name.chars();
    let identifier = chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !identifier {
        return true;
    }
    let upper = name.to_ascii_uppercase();
    FORBIDDEN_EXACT.contains(&upper.as_str())
        || FORBIDDEN_PREFIXES.iter().any(|p| upper.starts_with(p))
}

/// Spawns `command` with `env` added to the environment, or with only `env`
/// and this process's `PATH` when `clean`. Dern's own variables (passphrase, account password, recovery
/// kit) are removed first, and variables that would change how the child
/// loads code are refused.
pub fn spawn(env: &BTreeMap<String, String>, clean: bool, command: &[String]) -> Result<i32> {
    let Some((program, args)) = command.split_first() else {
        bail!("no command given");
    };
    let mut cmd = std::process::Command::new(program);
    cmd.args(args);
    if clean {
        cmd.env_clear();
        if let Some(path) = std::env::var_os("PATH") {
            cmd.env("PATH", path);
        }
    } else {
        for (k, _) in std::env::vars_os() {
            if k.to_string_lossy()
                .to_ascii_uppercase()
                .starts_with("DERN_")
            {
                cmd.env_remove(&k);
            }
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
        /// Whatever the case, loader and Dern variables are refused.
        #[test]
        fn loader_prefixes_are_refused_in_any_case(rest in "[A-Za-z0-9_]{0,12}", prefix in "[lL][dD]_|[dD][yY][lL][dD]_|[dD][eE][rR][nN]_") {
            let name = format!("{prefix}{rest}");
            prop_assert!(forbidden(&name));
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
            "A=B",
            "A\0B",
            "1ABC",
            "WITH SPACE",
            "",
        ] {
            assert!(forbidden(bad), "{bad}");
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
            assert!(!forbidden(ok), "{ok}");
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
            assert!(forbidden(bad), "{bad}");
        }
    }
}
