//! The Git side of an import, with the `git` command (`TARTAN_GIT_BIN`, else `git` on
//! `PATH`). Initial imports push all branches and tags together. Refreshes update only main.
//!
//! Credentials reach Git as `http.extraHeader` through `GIT_CONFIG_*` environment variables,
//! never on the command line or in the clone's configuration, and Git never prompts.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use tokio::io::AsyncReadExt;
use tokio::process::Command;

/// Maximum time a single non-streaming `git` helper command may run.
const COMMAND_TIMEOUT: Duration = Duration::from_secs(120);
/// Maximum time a `git clone` / `git fetch` / `git push` import transfer may run.
const TRANSFER_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// A bare clone in a directory of its own, removed when dropped.
pub(crate) struct Clone {
    bin: String,
    dir: tempfile::TempDir,
    // Never written to the repository. Only a refresh can use a read-only alternate.
    alternate: Option<std::ffi::OsString>,
}

pub(crate) fn git_bin() -> String {
    std::env::var("TARTAN_GIT_BIN").unwrap_or_else(|_| "git".to_owned())
}

/// A `git` command that never prompts, reads no global or system configuration, restricts
/// protocols to `https` by default, and sends `headers` with every HTTP request.
pub(crate) fn command(bin: &str, headers: &[String]) -> Command {
    configured(Command::new(bin), headers)
}

/// What a `git` command and its helpers may use.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Limits {
    /// The largest file one may write.
    pub(crate) file_bytes: u64,
    /// The address space of each process.
    pub(crate) memory_bytes: u64,
}

/// [`command`] without headers and with `limits`, for a server that may mean harm.
pub(crate) fn limited_command(bin: &str, limits: Limits) -> Command {
    let mut shell = Command::new("sh");
    // POSIX counts files in blocks of 512 bytes; shells count memory in KiB.
    shell
        .arg("-c")
        .arg("ulimit -f \"$1\" && ulimit -v \"$2\" && shift 2 && exec \"$@\"")
        .arg("sh")
        .arg((limits.file_bytes / 512).to_string())
        .arg((limits.memory_bytes / 1024).to_string())
        .arg(bin);
    configured(shell, &[])
}

fn configured(mut command: Command, headers: &[String]) -> Command {
    command
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "http.followRedirects=false",
        ])
        .env("GIT_ALLOW_PROTOCOL", "https")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES")
        .env_remove("GIT_OBJECT_DIRECTORY")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_COUNT", headers.len().to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    for (at, header) in headers.iter().enumerate() {
        command
            .env(format!("GIT_CONFIG_KEY_{at}"), "http.extraHeader")
            .env(format!("GIT_CONFIG_VALUE_{at}"), header);
    }
    command
}

/// Restricts `GIT_ALLOW_PROTOCOL` for `url`: `https` for external remotes, `http` only for
/// loopback test fixtures or operator-configured internal Git hosts, and `file` exclusively in
/// unit tests.
pub(crate) fn configure_protocol(command: &mut Command, url: &str, allow_internal_http: bool) {
    let protocol = if url.starts_with("https://") {
        "https"
    } else if url.starts_with("http://") && (allow_internal_http || is_loopback_url(url)) {
        "http"
    } else if cfg!(test) && (url.starts_with("file://") || !url.contains("://")) {
        "file"
    } else {
        "https"
    };
    command.env("GIT_ALLOW_PROTOCOL", protocol);
}

fn is_loopback_url(url: &str) -> bool {
    reqwest::Url::parse(url).is_ok_and(|parsed| {
        parsed.scheme() == "http"
            && matches!(parsed.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))
    })
}

/// Runs `command` with a bounded timeout, failing with its standard error (which never holds the
/// headers).
pub(crate) async fn run(mut command: Command, what: &str) -> Result<String> {
    let output = tokio::time::timeout(COMMAND_TIMEOUT, command.output())
        .await
        .with_context(|| format!("git timed out trying to {what}"))?
        .with_context(|| format!("run git to {what}"))?;
    if !output.status.success() {
        bail!("git could not {what}: {}", reason(&output.stderr));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

// Git rewrites the current line with CR. Only expose known local counters to the UI,
// never arbitrary remote output, URLs or credentials.
fn progress(line: &[u8]) -> Option<String> {
    let line = std::str::from_utf8(line).ok()?;
    let (stage, rest) = line.split_once(':')?;
    match stage {
        "Receiving objects"
        | "Resolving deltas"
        | "Counting objects"
        | "Compressing objects"
        | "Writing objects" => {}
        _ => return None,
    }
    let (percent, _) = rest.split_once('%')?;
    let percent = percent.trim().parse::<u8>().ok().filter(|n| *n <= 100)?;
    if stage == "Writing objects" && percent == 100 && line.trim_end().ends_with("done.") {
        return Some("Waiting for Tartan to confirm the push".to_owned());
    }
    Some(format!("{stage} {percent}%"))
}

#[tracing::instrument(name = "import.git.transfer", skip_all, fields(phase = what))]
async fn transfer(mut command: Command, what: &str, mut report: impl FnMut(String)) -> Result<()> {
    tokio::time::timeout(TRANSFER_TIMEOUT, async {
        let started = std::time::Instant::now();
        let mut child = command
            .env("LC_ALL", "C")
            .stdout(Stdio::null())
            .spawn()
            .with_context(|| format!("run git to {what}"))?;
        let mut stderr = child.stderr.take().context("read Git progress")?;
        let mut buf = [0u8; 8192];
        let mut line = Vec::new();
        let mut errors = Vec::new();
        loop {
            let n = stderr.read(&mut buf).await?;
            for &byte in &buf[..n] {
                if matches!(byte, b'\r' | b'\n') {
                    if let Some(detail) = progress(&line) {
                        report(detail);
                    } else if byte == b'\n' && errors.len() < 16384 {
                        errors.extend_from_slice(&line);
                        errors.push(b'\n');
                    }
                    line.clear();
                } else if line.len() < buf.len() {
                    line.push(byte);
                }
            }
            if n == 0 {
                break;
            }
        }
        let status = child.wait().await?;
        tracing::info!(phase = what, elapsed_ms = started.elapsed().as_millis() as u64, %status, "Git import transfer finished");
        if !status.success() {
            errors.extend_from_slice(&line);
            bail!("git could not {what}: {}", reason(&errors));
        }
        Ok(())
    })
    .await
    .with_context(|| format!("git timed out trying to {what}"))?
}

impl Clone {
    fn empty(parent: &Path) -> Result<Self> {
        Ok(Self {
            bin: git_bin(),
            dir: tempfile::Builder::new()
                .prefix("tartan-import-")
                .tempdir_in(parent)?,
            alternate: None,
        })
    }

    /// Clones `source` bare into a new directory under `parent`: its branches and tags, without
    /// GitHub's pull request refs.
    #[tracing::instrument(name = "import.git.clone_bare", skip_all)]
    pub(crate) async fn bare(
        source: &Remote,
        parent: &Path,
        report: impl FnMut(String),
    ) -> Result<Self> {
        let made = Self::empty(parent)?;
        let mut clone = command(&made.bin, &source.headers);
        configure_protocol(&mut clone, &source.url, false);
        clone
            .arg("clone")
            .arg("--bare")
            .arg("--progress")
            .arg("--")
            .arg(&source.url)
            .arg(made.dir.path());
        transfer(clone, "clone the repository", report).await?;
        Ok(made)
    }

    fn git(&self, headers: &[String]) -> Command {
        let mut command = command(&self.bin, headers);
        command.env("GIT_DIR", self.dir.path());
        if let Some(objects) = &self.alternate {
            command.env("GIT_ALTERNATE_OBJECT_DIRECTORIES", objects);
        }
        command
    }

    /// The clone's refs under `refs/heads/` and `refs/tags/`.
    pub(crate) async fn refs(&self) -> Result<Vec<String>> {
        let mut list = self.git(&[]);
        list.args([
            "for-each-ref",
            "--format=%(refname)",
            "refs/heads/",
            "refs/tags/",
        ]);
        Ok(run(list, "list the branches and tags")
            .await?
            .lines()
            .map(str::to_owned)
            .collect())
    }

    /// Pushes `refspecs` to `url`, sending `headers`.
    #[tracing::instrument(name = "import.git.push", skip_all, fields(refspecs = refspecs.len()))]
    pub(crate) async fn push(
        &self,
        url: &str,
        headers: &[String],
        refspecs: &[String],
        report: impl FnMut(String),
    ) -> Result<()> {
        if refspecs.is_empty() {
            return Ok(());
        }
        let mut push = self.git(headers);
        configure_protocol(&mut push, url, true);
        // The initial push sends the whole freshly packed clone to an empty repository.
        // Reuse its deltas without another search for delta candidates.
        push.args([
            "-c",
            "pack.window=0",
            "push",
            "--progress",
            "--atomic",
            "--",
            url,
        ]);
        push.args(refspecs);
        transfer(push, "push to the Git host", report).await
    }
}

/// What Git said went wrong, without its hints or the URL it talked to.
pub(crate) fn reason(stderr: &[u8]) -> String {
    String::from_utf8_lossy(stderr)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("hint:") && !line.starts_with("To "))
        .collect::<Vec<_>>()
        .join("; ")
}

mod refresh;
pub(crate) use refresh::{Preview, Remote, refresh_main};

/// The refspecs that push every branch and tag of `refs` under the same name, except the
/// branch `renamed.0`, which is pushed as `renamed.1`.
pub(crate) fn refspecs(refs: &[String], renamed: Option<(&str, &str)>) -> Vec<String> {
    refs.iter()
        .map(|name| match renamed {
            Some((from, to)) if name == &format!("refs/heads/{from}") => {
                format!("{name}:refs/heads/{to}")
            }
            _ => format!("{name}:{name}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_local_git_counters_reach_the_import_page() {
        assert_eq!(
            progress(b"Receiving objects:  45% (9/20), 1 MiB").as_deref(),
            Some("Receiving objects 45%")
        );
        assert_eq!(
            progress(b"Writing objects: 100% (2/2), done.").as_deref(),
            Some("Waiting for Tartan to confirm the push")
        );
        assert_eq!(progress(b"remote: Counting objects: 10%"), None);
        assert_eq!(progress(b"Resolving deltas: 101%"), None);
    }

    #[test]
    fn git_errors_keep_the_reason_only() {
        let stderr = b"error: atomic push failed\nTo http://walgit/x.git\n ! [rejected] master -> main (fetch first)\nhint: pull first\n";
        assert_eq!(
            reason(stderr),
            "error: atomic push failed; ! [rejected] master -> main (fetch first)"
        );
    }

    #[test]
    fn the_default_branch_is_pushed_as_main() {
        let refs = vec![
            "refs/heads/master".to_owned(),
            "refs/heads/dev".to_owned(),
            "refs/tags/v1".to_owned(),
        ];
        assert_eq!(
            refspecs(&refs, Some(("master", "main"))),
            vec![
                "refs/heads/master:refs/heads/main",
                "refs/heads/dev:refs/heads/dev",
                "refs/tags/v1:refs/tags/v1",
            ]
        );
        assert_eq!(
            refspecs(&refs, None)[0],
            "refs/heads/master:refs/heads/master"
        );
    }

    #[tokio::test]
    async fn clones_and_pushes() {
        let dir = tempfile::tempdir().expect("succeeds");
        let source = dir.path().join("source");
        let sh = |args: &[&str], cwd: &Path| {
            let status = std::process::Command::new("git")
                .args(args)
                .current_dir(cwd)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_AUTHOR_NAME", "a")
                .env("GIT_AUTHOR_EMAIL", "a@example.com")
                .env("GIT_COMMITTER_NAME", "a")
                .env("GIT_COMMITTER_EMAIL", "a@example.com")
                .status()
                .expect("succeeds");
            assert!(status.success(), "git {args:?}");
        };
        std::fs::create_dir_all(&source).expect("succeeds");
        sh(&["init", "-q", "-b", "master"], &source);
        std::fs::write(source.join("README.md"), "hello\n").expect("succeeds");
        sh(&["add", "README.md"], &source);
        sh(&["commit", "-q", "-m", "first"], &source);
        sh(&["tag", "v1"], &source);

        let origin = Remote {
            url: source.to_str().expect("succeeds").into(),
            headers: vec![],
        };
        let clone = Clone::bare(&origin, dir.path(), |_| {})
            .await
            .expect("succeeds");
        let refs = clone.refs().await.expect("succeeds");
        assert_eq!(refs, vec!["refs/heads/master", "refs/tags/v1"]);
        let target = dir.path().join("target.git");
        sh(
            &["init", "-q", "--bare", target.to_str().expect("succeeds")],
            dir.path(),
        );
        let mut updates = Vec::new();
        clone
            .push(
                target.to_str().expect("succeeds"),
                &[],
                &refspecs(&refs, Some(("master", "main"))),
                |detail| updates.push(detail),
            )
            .await
            .expect("succeeds");
        assert!(
            updates
                .iter()
                .any(|line| line.starts_with("Writing objects"))
        );
        let pushed = std::process::Command::new("git")
            .args([
                "--git-dir",
                target.to_str().expect("succeeds"),
                "for-each-ref",
                "--format=%(refname)",
            ])
            .output()
            .expect("succeeds");
        assert_eq!(
            String::from_utf8_lossy(&pushed.stdout),
            "refs/heads/main\nrefs/tags/v1\n"
        );
        let kept = clone.dir.path().to_owned();
        drop(clone);
        assert!(!kept.exists(), "the clone is removed");
    }
}
