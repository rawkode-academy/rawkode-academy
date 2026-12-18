//! Running `git` and inspecting Git's environment configuration.
//!
//! When Git invokes `tt` as `gpg.x509.program`, it passes `-c` overrides through
//! `GIT_CONFIG_PARAMETERS` and `GIT_CONFIG_COUNT`/`GIT_CONFIG_KEY_<i>`/`GIT_CONFIG_VALUE_<i>`
//! and sets `GIT_EXEC_PATH` / `GIT_DIR`. Reading those environment variables directly avoids
//! unnecessary `git` subprocesses and lets `tt` distinguish Git invocations from other `gpgsm`
//! callers such as Jujutsu (`jj`). When `git` is needed, [`find_git`] checks `GIT_EXEC_PATH`,
//! `PATH`, and standard system locations so GUI clients and IDEs with a stripped `PATH` still
//! work.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context as _, Result, bail};

/// Abstraction for invoking Git subcommands, allowing unit tests to run without spawning `git`.
pub trait GitRunner: Send + Sync {
    /// Runs `git args…` and returns its standard output, or `None` when it exits non-zero.
    fn output(&self, args: &[&str]) -> Result<Option<String>>;
    /// Runs `git args…` and fails with its standard error when it exits non-zero.
    fn run(&self, args: &[&str]) -> Result<String>;
    /// Runs `git args…` and returns raw stdout bytes, failing on non-zero exit.
    fn run_bytes(&self, args: &[&str]) -> Result<Vec<u8>>;
}

/// Real `git` runner using [`find_git`] to locate the `git` binary safely.
#[derive(Debug, Clone)]
pub struct SystemGit {
    program: OsString,
}

impl Default for SystemGit {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemGit {
    /// Builds a runner locating `git` via `GIT_EXEC_PATH`, `PATH`, and standard system paths.
    pub fn new() -> Self {
        SystemGit {
            program: find_git(),
        }
    }
}

impl GitRunner for SystemGit {
    fn output(&self, args: &[&str]) -> Result<Option<String>> {
        let out = Command::new(&self.program)
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .context("running git (is it installed?)")?;
        if !out.status.success() {
            return Ok(None);
        }
        Ok(Some(String::from_utf8_lossy(&out.stdout).into_owned()))
    }

    fn run(&self, args: &[&str]) -> Result<String> {
        let bytes = self.run_bytes(args)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    fn run_bytes(&self, args: &[&str]) -> Result<Vec<u8>> {
        let out = Command::new(&self.program)
            .args(args)
            .stdin(Stdio::null())
            .output()
            .context("running git (is it installed?)")?;
        if !out.status.success() {
            bail!(
                "git {} failed: {}",
                args.join(" "),
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        Ok(out.stdout)
    }
}

/// Locates the `git` executable safely even when GUI clients or IDEs strip `PATH`.
pub fn find_git() -> OsString {
    if let Some(exec_path) = std::env::var_os("GIT_EXEC_PATH") {
        let candidate = PathBuf::from(exec_path).join(git_binary_name());
        if candidate.is_file() {
            return candidate.into_os_string();
        }
    }
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            let candidate = dir.join(git_binary_name());
            if candidate.is_file() {
                return candidate.into_os_string();
            }
        }
    }
    #[cfg(unix)]
    for fallback in [
        "/usr/bin/git",
        "/usr/local/bin/git",
        "/opt/homebrew/bin/git",
        "/run/current-system/sw/bin/git",
    ] {
        let candidate = Path::new(fallback);
        if candidate.is_file() {
            return candidate.as_os_str().to_os_string();
        }
    }
    OsString::from("git")
}

fn git_binary_name() -> &'static str {
    #[cfg(windows)]
    {
        "git.exe"
    }
    #[cfg(not(windows))]
    {
        "git"
    }
}

/// Whether this process appears to have been invoked by Git (as opposed to Jujutsu or a
/// standalone `gpgsm` caller).
pub fn invoked_by_git() -> bool {
    [
        "GIT_EXEC_PATH",
        "GIT_DIR",
        "GIT_CONFIG_PARAMETERS",
        "GIT_CONFIG_COUNT",
    ]
    .iter()
    .any(|var| std::env::var_os(var).is_some_and(|v| !v.is_empty()))
}

/// Reads all values of `key` supplied in `GIT_CONFIG_PARAMETERS` and `GIT_CONFIG_COUNT`.
pub fn env_config_values(key: &str) -> Vec<String> {
    let params = std::env::var("GIT_CONFIG_PARAMETERS").ok();
    let mut counted = Vec::new();
    if let Ok(count_str) = std::env::var("GIT_CONFIG_COUNT")
        && let Ok(count) = count_str.trim().parse::<usize>()
    {
        for i in 0..count.min(4096) {
            if let (Ok(k), Ok(v)) = (
                std::env::var(format!("GIT_CONFIG_KEY_{i}")),
                std::env::var(format!("GIT_CONFIG_VALUE_{i}")),
            ) {
                counted.push((k, v));
            }
        }
    }
    parse_env_config(key, params.as_deref(), &counted)
}

/// Reads the effective (last) value of `key` from Git's environment config variables, if set.
pub fn env_config_get(key: &str) -> Option<String> {
    env_config_values(key).pop()
}

/// Parses Git's `GIT_CONFIG_PARAMETERS` and `GIT_CONFIG_KEY_<i>`/`GIT_CONFIG_VALUE_<i>` entries
/// for `target_key`.
pub(crate) fn parse_env_config(
    target_key: &str,
    params: Option<&str>,
    counted: &[(String, String)],
) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(params) = params {
        for token in split_git_config_parameters(params) {
            if let Some((k, v)) = token.split_once('=')
                && git_config_key_eq(k, target_key)
            {
                out.push(v.to_owned());
            }
        }
    }
    for (k, v) in counted {
        if git_config_key_eq(k, target_key) {
            out.push(v.clone());
        }
    }
    out
}

fn split_git_key(k: &str) -> Option<(&str, Option<&str>, &str)> {
    let (sec, rest) = k.split_once('.')?;
    match rest.rsplit_once('.') {
        Some((sub, var)) => Some((sec, Some(sub), var)),
        None => Some((sec, None, rest)),
    }
}

/// Normalises and compares two Git configuration keys: section and variable name are ASCII
/// case-insensitive, while any middle subsection is case-sensitive.
fn git_config_key_eq(a: &str, b: &str) -> bool {
    match (split_git_key(a), split_git_key(b)) {
        (Some((sa, sub_a, va)), Some((sb, sub_b, vb))) => {
            sa.eq_ignore_ascii_case(sb) && sub_a == sub_b && va.eq_ignore_ascii_case(vb)
        }
        _ => a.eq_ignore_ascii_case(b),
    }
}

/// Splits Git's `GIT_CONFIG_PARAMETERS` format (whitespace-separated single-quoted strings
/// where `'\''` encodes a literal single quote).
fn split_git_config_parameters(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut chars = input.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_ascii_whitespace() {
            chars.next();
            continue;
        }
        let mut token = String::new();
        while let Some(c) = chars.next() {
            if c == '\'' {
                // Single-quoted segment.
                for q in chars.by_ref() {
                    if q == '\'' {
                        break;
                    }
                    token.push(q);
                }
            } else if c == '\\' {
                if let Some(escaped) = chars.next() {
                    token.push(escaped);
                }
            } else if c.is_ascii_whitespace() {
                break;
            } else {
                token.push(c);
            }
        }
        if !token.is_empty() {
            tokens.push(token);
        }
    }
    tokens
}

/// Runs `git args…` and returns its standard output, or `None` when it exits non-zero.
pub fn output(args: &[&str]) -> Result<Option<String>> {
    SystemGit::new().output(args)
}

/// Runs `git args…` and fails with its standard error when it exits non-zero.
pub fn run(args: &[&str]) -> Result<String> {
    SystemGit::new().run(args)
}

/// Runs `git args…` and returns raw stdout bytes, failing with stderr on non-zero exit.
pub fn run_bytes(args: &[&str]) -> Result<Vec<u8>> {
    SystemGit::new().run_bytes(args)
}

/// `git config --get <key>` in Git's environment, checking `GIT_CONFIG_PARAMETERS` and
/// `GIT_CONFIG_COUNT` first before spawning `git`.
pub fn config_get(key: &str) -> Result<Option<String>> {
    if let Some(value) = env_config_get(key) {
        return Ok(Some(value));
    }
    Ok(output(&["config", "--get", key])?.map(|value| value.trim_end_matches('\n').to_owned()))
}

/// `git config --get-all <key>` in Git's environment, falling back to environment config
/// variables if `git` cannot be executed (for example under `jj` without `git`).
pub fn config_get_all(key: &str) -> Result<Vec<String>> {
    match output(&["config", "--get-all", key]) {
        Ok(Some(value)) => Ok(value.lines().map(str::to_owned).collect()),
        Ok(None) => Ok(env_config_values(key)),
        Err(_) => Ok(env_config_values(key)),
    }
}

/// The scope a setup writes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// The repository (`--local`).
    Local,
    /// The user's configuration (`--global`).
    Global,
}

impl Scope {
    fn flag(self) -> &'static str {
        match self {
            Scope::Local => "--local",
            Scope::Global => "--global",
        }
    }

    /// `git config <scope> --get <key>`.
    pub fn get(self, key: &str) -> Result<Option<String>> {
        Ok(output(&["config", self.flag(), "--get", key])?
            .map(|value| value.trim_end_matches('\n').to_owned()))
    }

    /// `git config <scope> --get-all <key>`.
    pub fn get_all(self, key: &str) -> Result<Vec<String>> {
        Ok(output(&["config", self.flag(), "--get-all", key])?
            .map(|value| value.lines().map(str::to_owned).collect())
            .unwrap_or_default())
    }

    /// `git config <scope> <key> <value>`.
    pub fn set(self, key: &str, value: &str) -> Result<()> {
        run(&["config", self.flag(), key, value]).map(drop)
    }

    /// `git config <scope> --add <key> <value>`.
    pub fn add(self, key: &str, value: &str) -> Result<()> {
        run(&["config", self.flag(), "--add", key, value]).map(drop)
    }

    /// `git config <scope> --unset <key>` (no error when it is absent).
    pub fn unset(self, key: &str) -> Result<()> {
        let _ = output(&["config", self.flag(), "--unset-all", key])?;
        Ok(())
    }

    /// Removes the values of `key` equal to `value`.
    pub fn unset_value(self, key: &str, value: &str) -> Result<()> {
        let pattern = format!("^{}$", regex_escape(value));
        let _ = output(&["config", self.flag(), "--unset-all", key, &pattern])?;
        Ok(())
    }
}

fn regex_escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        if "\\.^$|?*+()[]{}".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// `git rev-parse --git-path hooks/pre-push`, absolute.
pub fn hook_path() -> Result<PathBuf> {
    let path = run(&["rev-parse", "--git-path", "hooks/pre-push"])?;
    absolute(Path::new(path.trim_end_matches('\n')))
}

/// `git rev-parse --git-common-dir`, absolute.
pub fn common_dir() -> Result<PathBuf> {
    let path = run(&["rev-parse", "--git-common-dir"])?;
    absolute(Path::new(path.trim_end_matches('\n')))
}

fn absolute(path: &Path) -> Result<PathBuf> {
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .context("the working directory")?
            .join(path)
    };
    Ok(normalise(&joined))
}

/// Resolves `.` and `..` components without touching the file system, and symbolic links of
/// existing ancestors through `canonicalize`.
pub fn normalise(path: &Path) -> PathBuf {
    let mut existing = path.to_path_buf();
    let mut rest = Vec::new();
    while !existing.exists() {
        match (existing.file_name(), existing.parent()) {
            (Some(name), Some(parent)) => {
                rest.push(name.to_owned());
                existing = parent.to_path_buf();
            }
            _ => break,
        }
    }
    let mut out = existing.canonicalize().unwrap_or(existing);
    for name in rest.into_iter().rev() {
        out.push(name);
    }
    out
}

/// Whether `path` is tracked in the working tree.
pub fn is_tracked(path: &Path) -> Result<bool> {
    let Some(text) = path.to_str() else {
        return Ok(false);
    };
    Ok(output(&["ls-files", "--error-unmatch", "--", text])?.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_git_config_parameters_and_counted_env() {
        let params = "'gpg.format=openpgp' 'GPG.FORMAT=x509' 'tt.trustedSigner=did:plc:aaa'";
        let counted = vec![
            ("tt.trustedsigner".to_owned(), "did:plc:bbb".to_owned()),
            ("user.name".to_owned(), "Alice".to_owned()),
        ];
        assert_eq!(
            parse_env_config("gpg.format", Some(params), &counted),
            vec!["openpgp", "x509"]
        );
        assert_eq!(
            parse_env_config("tt.trustedSigner", Some(params), &counted),
            vec!["did:plc:aaa", "did:plc:bbb"]
        );
    }

    #[test]
    fn handles_escaped_quotes_in_git_config_parameters() {
        let params = r"'user.name=O'\''Brien' 'gpg.format=x509'";
        assert_eq!(
            parse_env_config("user.name", Some(params), &[]),
            vec!["O'Brien"]
        );
        assert_eq!(
            parse_env_config("gpg.format", Some(params), &[]),
            vec!["x509"]
        );
    }
}
