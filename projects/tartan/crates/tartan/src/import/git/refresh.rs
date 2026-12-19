//! Refresh one existing main branch. A preview identifies the two repositories and both
//! tips. Every accepted update is a proven fast-forward from that exact Tartan tip.

use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use tokio::time::timeout;

use super::{Clone, command, configure_protocol, git_bin, run, transfer};

const MAIN: &str = "refs/heads/main";
const SOURCE: &str = "refs/tartan/source";

/// A destination or source with credentials only for that remote.
pub(crate) struct Remote {
    pub url: String,
    pub headers: Vec<String>,
}

impl Remote {
    /// Only advertise heads. Never send a GitHub token to the forge or follow a redirect.
    async fn main(&self, remote: &str, allow_internal_http: bool) -> Result<String> {
        let mut ls = command(&git_bin(), &self.headers);
        configure_protocol(&mut ls, &self.url, allow_internal_http);
        ls.args(["ls-remote", "--refs", "--", &self.url, MAIN]);
        let output = timeout(Duration::from_secs(45), ls.output())
            .await
            .with_context(|| format!("{remote} did not answer in time"))?
            .context("start git ls-remote")?;
        ensure!(
            output.status.success(),
            "Could not read {remote}. Check the repository and credentials."
        );
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .find_map(|line| {
                let (sha, name) = line.split_once('\t')?;
                (name == MAIN && valid_sha(sha)).then(|| sha.to_owned())
            })
            .with_context(|| format!("{remote} has no main branch to refresh."))
    }
}

// GitHub and the configured Git host both use SHA-1 refs. Check before putting any value
// from an API request into a revision expression, refspec or lease.
fn valid_sha(sha: &str) -> bool {
    sha.len() == 40 && crate::code_routes::is_full_sha(sha) && sha.bytes().any(|c| c != b'0')
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Preview {
    pub repository: String,
    pub path: String,
    pub repo_id: String,
    pub from: String,
    pub to: String,
}

impl Preview {
    #[tracing::instrument(name = "import.git.preview", skip_all, fields(%repository, %path))]
    pub(crate) async fn read(
        repository: String,
        path: String,
        repo_id: String,
        source: &Remote,
        target: &Remote,
    ) -> Result<Self> {
        let (from, to) =
            tokio::try_join!(target.main("Tartan", true), source.main("GitHub", false))?;
        Ok(Self {
            repository,
            path,
            repo_id,
            from,
            to,
        })
    }

    pub(crate) fn matches(&self, repository: &str, path: &str, id: &str) -> bool {
        self.repository == repository
            && self.path == path
            && self.repo_id == id
            && valid_sha(&self.from)
            && valid_sha(&self.to)
            && self.from != self.to
    }
}

impl Clone {
    /// Borrow objects but never refs or configuration from the server's cache. Only
    /// advertise the selected main tip (and its ancestors) during GitHub negotiation.
    async fn for_refresh(parent: &Path, objects: Option<&Path>, from: &str) -> Result<Self> {
        let mut repo = Self::empty(parent)?;
        let mut init = command(&repo.bin, &[]);
        init.args(["init", "--quiet", "--bare", "--object-format=sha1"])
            .arg(repo.dir.path());
        run(init, "initialize the temporary repository").await?;

        if let Some(objects) = objects.and_then(|path| path.canonicalize().ok())
            && let Ok(path) = std::env::join_paths([objects])
        {
            repo.alternate = Some(path);
            let mut exists = repo.git(&[]);
            exists.args(["cat-file", "-e", &format!("{from}^{{commit}}")]);
            if exists.output().await?.status.success() {
                let mut base = repo.git(&[]);
                base.args(["update-ref", "refs/tartan/base", from]);
                run(base, "select the cached main commit").await?;
            } else {
                repo.alternate = None;
            }
        }
        Ok(repo)
    }

    async fn fetch_main(
        &self,
        source: &Remote,
        expected: &str,
        mut report: impl FnMut(String),
    ) -> Result<()> {
        let mut fetch = self.git(&source.headers);
        configure_protocol(&mut fetch, &source.url, false);
        fetch.args([
            "fetch",
            "--no-tags",
            "--no-recurse-submodules",
            "--no-auto-maintenance",
            "--progress",
        ]);
        if self.alternate.is_some() {
            fetch.arg("--negotiation-tip=refs/tartan/base");
            report("Fetching changes since Tartan’s cached main commit".into());
        } else {
            report("Fetching GitHub main".into());
        }
        fetch.args(["--", &source.url, &format!("{MAIN}:{SOURCE}")]);
        transfer(fetch, "fetch GitHub main", |step| {
            report(format!("Fetching GitHub main · {step}"))
        })
        .await?;
        let mut tip = self.git(&[]);
        tip.args(["rev-parse", "--verify", &format!("{SOURCE}^{{commit}}")]);
        ensure!(
            run(tip, "verify the fetched commit").await?.trim() == expected,
            "GitHub main changed after the preview. Compare again."
        );
        Ok(())
    }

    /// Both operations are required. The ancestry proof protects against rewrites.
    /// The explicit lease protects against a concurrent push, deletion or rewind
    /// between preview and receive-pack. Only the verified object id can be pushed.
    async fn advance(
        &self,
        target: &Remote,
        preview: &Preview,
        mut report: impl FnMut(String),
    ) -> Result<()> {
        let mut proof = self.git(&[]);
        proof.args(["merge-base", "--is-ancestor", &preview.from, &preview.to]);
        ensure!(
            proof.output().await?.status.success(),
            "Could not prove a fast-forward from Tartan main to GitHub main. No update was sent."
        );
        report("Fast-forwarding Tartan main".into());
        let mut push = self.git(&target.headers);
        configure_protocol(&mut push, &target.url, true);
        push.args([
            "push",
            "--progress",
            "--atomic",
            &format!("--force-with-lease={MAIN}:{}", preview.from),
            "--",
            &target.url,
            &format!("{}:{MAIN}", preview.to),
        ]);
        transfer(push, "update Tartan main", |step| {
            report(format!("Updating Tartan main · {step}"))
        })
        .await
        .context("Could not confirm the update. Compare main again before retrying.")
    }
}

#[tracing::instrument(name = "import.git.refresh_main", skip_all, fields(repository = %preview.repository, path = %preview.path))]
pub(crate) async fn refresh_main(
    preview: &Preview,
    source: &Remote,
    target: &Remote,
    objects: Option<&Path>,
    mut report: impl FnMut(String),
) -> Result<()> {
    ensure!(
        valid_sha(&preview.from) && valid_sha(&preview.to) && preview.from != preview.to,
        "Invalid refresh tips"
    );
    ensure!(
        target.main("Tartan", true).await? == preview.from,
        "Tartan main changed after the preview. Compare again."
    );
    let repo = Clone::for_refresh(&std::env::temp_dir(), objects, &preview.from).await?;
    repo.fetch_main(source, &preview.to, &mut report).await?;
    repo.advance(target, preview, report).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn git(dir: &Path, args: &[&str]) -> String {
        let output = std::process::Command::new("git")
            .current_dir(dir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .args(args)
            .output()
            .expect("git");
        assert!(
            output.status.success(),
            "git {args:?} {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout)
            .expect("Git output")
            .trim()
            .to_owned()
    }

    struct Pair {
        dir: tempfile::TempDir,
        src: PathBuf,
        dst: PathBuf,
        source: Remote,
        target: Remote,
    }

    impl Pair {
        fn new() -> Self {
            let dir = tempfile::tempdir().expect("temporary directory");
            git(
                dir.path(),
                &["init", "--quiet", "--initial-branch=main", "source"],
            );
            let src = dir.path().join("source");
            let dst = dir.path().join("target.git");
            git(
                &src,
                &["commit", "--quiet", "--allow-empty", "-m", "initial"],
            );
            git(&src, &["commit", "--quiet", "--allow-empty", "-m", "base"]);
            git(
                dir.path(),
                &["clone", "--quiet", "--bare", "source", "target.git"],
            );
            git(&dst, &["branch", "local-only", "main"]);
            git(&dst, &["tag", "stable", "main"]);
            std::fs::write(src.join("env.cue"), "package cuenv\nname: \"web\"\n").expect("write");
            git(&src, &["add", "env.cue"]);
            git(&src, &["commit", "--quiet", "-m", "new project"]);
            git(&src, &["branch", "source-only"]);
            git(&src, &["tag", "new-tag"]);
            let remote = |dir: &Path| Remote {
                url: format!("file://{}", dir.display()),
                headers: vec![],
            };
            Self {
                dir,
                source: remote(&src),
                target: remote(&dst),
                src,
                dst,
            }
        }
        async fn preview(&self) -> Result<Preview> {
            Preview::read(
                "acme/mono".into(),
                "mono".into(),
                "repo-id".into(),
                &self.source,
                &self.target,
            )
            .await
        }
    }

    #[tokio::test]
    async fn a_warm_fetch_only_downloads_new_objects_and_never_writes_the_cache() -> Result<()> {
        let pair = Pair::new();
        let preview = pair.preview().await?;
        let objects = pair.dst.join("objects");
        let mut repo = Clone::for_refresh(pair.dir.path(), Some(&objects), &preview.from).await?;
        assert!(repo.alternate.is_some());
        repo.fetch_main(&pair.source, &preview.to, |_| {}).await?;
        assert_eq!(pair.target.main("Tartan", true).await?, preview.from);
        assert_eq!(
            git(&pair.dst, &["for-each-ref", "--format=%(refname)"]),
            "refs/heads/local-only\nrefs/heads/main\nrefs/tags/stable"
        );
        // The old commit is borrowed, not downloaded as part of the incoming history.
        let alternate = repo.alternate.take();
        let exists = |sha: &str| {
            let mut read = repo.git(&[]);
            read.args(["cat-file", "-e", sha]);
            read
        };
        assert!(!exists(&preview.from).output().await?.status.success());
        assert!(exists(&preview.to).output().await?.status.success());
        repo.alternate = alternate;
        repo.advance(&pair.target, &preview, |_| {}).await?;
        assert_eq!(pair.preview().await?.from, preview.to);
        assert_eq!(git(&pair.dst, &["rev-parse", "local-only"]), preview.from);
        assert_eq!(
            git(&pair.dst, &["rev-parse", "refs/tags/stable"]),
            preview.from
        );
        assert_eq!(
            git(&pair.dst, &["for-each-ref", "--format=%(refname)"]),
            "refs/heads/local-only\nrefs/heads/main\nrefs/tags/stable"
        );
        Ok(())
    }

    #[tokio::test]
    async fn cold_cache_and_only_main() -> Result<()> {
        let pair = Pair::new();
        let preview = pair.preview().await?;
        let mut steps = Vec::new();
        refresh_main(
            &preview,
            &pair.source,
            &pair.target,
            Some(&pair.dir.path().join("absent")),
            |m| steps.push(m),
        )
        .await?;
        assert!(steps.iter().any(|s| s == "Fast-forwarding Tartan main"));
        let done = pair.preview().await?;
        assert_eq!(done.from, preview.to);
        assert!(!done.matches("acme/mono", "mono", "repo-id"));
        assert_eq!(
            git(&pair.dst, &["for-each-ref", "--format=%(refname)"]),
            "refs/heads/local-only\nrefs/heads/main\nrefs/tags/stable"
        );
        Ok(())
    }

    #[tokio::test]
    async fn a_race_after_the_ancestry_check_cannot_recreate_or_advance_a_moved_ref() -> Result<()>
    {
        for delete in [true, false] {
            let pair = Pair::new();
            let preview = pair.preview().await?;
            let previous = git(&pair.dst, &["rev-parse", "main~1"]);
            let failed = refresh_main(&preview, &pair.source, &pair.target, None, |step| {
                if step == "Fast-forwarding Tartan main" {
                    if delete {
                        git(&pair.dst, &["update-ref", "-d", MAIN]);
                    } else {
                        git(&pair.dst, &["update-ref", MAIN, &previous]);
                    }
                }
            })
            .await;
            assert!(failed.is_err());
            if delete {
                assert!(pair.preview().await.is_err());
            } else {
                assert_eq!(pair.preview().await?.from, previous);
            }
        }
        Ok(())
    }

    #[tokio::test]
    async fn an_outdated_or_divergent_source_cannot_move_main() -> Result<()> {
        let pair = Pair::new();
        let preview = pair.preview().await?;
        assert!(preview.matches("acme/mono", "mono", "repo-id"));
        assert!(!preview.matches("acme/mono", "mono", "replacement"));
        assert!(!preview.matches("acme/other", "mono", "repo-id"));
        git(
            &pair.src,
            &["commit", "--quiet", "--allow-empty", "-m", "newer"],
        );
        let stale = refresh_main(&preview, &pair.source, &pair.target, None, |_| {})
            .await
            .expect_err("stale");
        assert!(stale.to_string().contains("GitHub main changed"), "{stale}");
        git(&pair.src, &["checkout", "--quiet", "--orphan", "unrelated"]);
        git(
            &pair.src,
            &[
                "commit",
                "--quiet",
                "--allow-empty",
                "-m",
                "different history",
            ],
        );
        git(&pair.src, &["branch", "-f", "main", "unrelated"]);
        let other = pair.preview().await?;
        let diverged = refresh_main(
            &other,
            &pair.source,
            &pair.target,
            Some(&pair.dst.join("objects")),
            |_| {},
        )
        .await
        .expect_err("divergent");
        assert!(diverged.to_string().contains("fast-forward"), "{diverged}");
        assert_eq!(pair.preview().await?.from, preview.from);
        Ok(())
    }

    #[test]
    fn pasteable_revision_expressions_are_never_commit_ids() {
        for invalid in [
            "main",
            "HEAD~3",
            "--all",
            "refs/heads/main",
            &"0".repeat(40),
            &"F".repeat(40),
            &"1".repeat(64),
        ] {
            assert!(!valid_sha(invalid));
        }
    }
}
