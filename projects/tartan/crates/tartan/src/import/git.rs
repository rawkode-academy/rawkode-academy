//! The Git side of an import, with the `git` command (`TARTAN_GIT_BIN`, else `git` on
//! `PATH`): a bare clone of the source, a commit adding Tartan's configuration, and one push of
//! every branch and tag to the Git host.
//!
//! Credentials reach Git as `http.extraHeader` through `GIT_CONFIG_*` environment variables,
//! never on the command line or in the clone's configuration, and Git never prompts.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use anyhow::{Context, Result, bail};
use tokio::process::Command;

/// A bare clone in a directory of its own, removed when dropped.
pub(crate) struct Clone {
    bin: String,
    dir: PathBuf,
}

impl Drop for Clone {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn git_bin() -> String {
    std::env::var("TARTAN_GIT_BIN").unwrap_or_else(|_| "git".to_owned())
}

/// A `git` command that never prompts, reads no global or system configuration, and sends
/// `headers` with every HTTP request.
fn command(bin: &str, headers: &[String]) -> Command {
    let mut command = Command::new(bin);
    command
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

/// Runs `command`, failing with its standard error (which never holds the headers).
async fn run(mut command: Command, what: &str) -> Result<String> {
    let output = command
        .output()
        .await
        .with_context(|| format!("run git to {what}"))?;
    if !output.status.success() {
        bail!("git could not {what}: {}", reason(&output.stderr));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

impl Clone {
    /// Clones `url` bare into a new directory under `parent`: its branches and tags, without
    /// GitHub's pull request refs.
    pub(crate) async fn bare(url: &str, header: Option<String>, parent: &Path) -> Result<Self> {
        let bin = git_bin();
        let dir = parent.join(format!("tartan-import-{}", random_suffix()));
        let headers: Vec<String> = header.into_iter().collect();
        let mut clone = command(&bin, &headers);
        clone
            .arg("clone")
            .arg("--bare")
            .arg("--quiet")
            .arg("--")
            .arg(url)
            .arg(&dir);
        let made = Self { bin, dir };
        run(clone, "clone the repository").await?;
        Ok(made)
    }

    fn git(&self, headers: &[String]) -> Command {
        let mut command = command(&self.bin, headers);
        command.env("GIT_DIR", &self.dir);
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
    pub(crate) async fn push(
        &self,
        url: &str,
        headers: &[String],
        refspecs: &[String],
    ) -> Result<()> {
        if refspecs.is_empty() {
            return Ok(());
        }
        let mut push = self.git(headers);
        push.args(["push", "--quiet", "--atomic", "--", url]);
        push.args(refspecs);
        run(push, "push to the Git host").await?;
        Ok(())
    }
}

/// What Git said went wrong, without its hints or the URL it talked to.
fn reason(stderr: &[u8]) -> String {
    String::from_utf8_lossy(stderr)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("hint:") && !line.starts_with("To "))
        .collect::<Vec<_>>()
        .join("; ")
}

fn random_suffix() -> String {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).unwrap_or_default();
    hex::encode(bytes)
}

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

        let clone = Clone::bare(source.to_str().expect("succeeds"), None, dir.path())
            .await
            .expect("succeeds");
        let refs = clone.refs().await.expect("succeeds");
        assert_eq!(refs, vec!["refs/heads/master", "refs/tags/v1"]);
        let target = dir.path().join("target.git");
        sh(
            &["init", "-q", "--bare", target.to_str().expect("succeeds")],
            dir.path(),
        );
        clone
            .push(
                target.to_str().expect("succeeds"),
                &[],
                &refspecs(&refs, Some(("master", "main"))),
            )
            .await
            .expect("succeeds");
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
        let kept = clone.dir.clone();
        drop(clone);
        assert!(!kept.exists(), "the clone is removed");
    }
}
