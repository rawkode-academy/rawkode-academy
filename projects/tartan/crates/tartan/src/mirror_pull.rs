//! Pulled `main`: a repository's `main` follows a public remote's (`mirrors: <name>: pull` in its
//! `tartan.cue`, or `mirrors: pull` in the deployment's configuration, which works before the
//! repository's own configuration has arrived).
//!
//! About every minute the forge reads both tips and, when the remote's `main` is ahead, fast-forwards
//! the repository's `main` to it with the same proven fast-forward an admin's "Refresh main" uses
//! ([`refresh_main`]). `main` never moves backwards and diverged histories are left alone. The
//! remote is read without credentials, so only public remotes can be followed, and the update is
//! pushed with the forge's own Git host credential: it arrives as an ordinary push, so
//! configuration, projects, CI and push mirrors all see it.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use tartan_forge::{
    ListChildren, NodeKind, NodePath, RepoMirrorsQuery, git_host_forwarding_token,
    git_host_local_objects, git_host_url, group_handle, repo_handle,
};
use tokio_util::sync::CancellationToken;

use crate::gateway::GatewayState;
use crate::import::git::{Preview, Remote, refresh_main};

/// How long after startup the first round starts.
const FIRST_ROUND: Duration = Duration::from_secs(45);
/// How often the remotes are read.
const INTERVAL: Duration = Duration::from_secs(60);

/// What one round did for one repository.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Followed {
    /// Both `main`s were the same commit.
    UpToDate,
    /// The repository's `main` moved forward from the first commit to the second.
    Advanced(String, String),
}

/// Reads both tips and fast-forwards `target`'s `main` to `source`'s when it is behind.
///
/// # Errors
///
/// Fails when either remote cannot be read, or when `source`'s `main` is not a descendant of
/// `target`'s (the histories diverged, or the target is ahead): nothing is changed then.
pub(crate) async fn follow_main(
    source: &Remote,
    target: &Remote,
    objects: Option<&Path>,
    describe: (&str, &str, &str),
) -> Result<Followed> {
    let (repository, path, repo_id) = describe;
    let preview = Preview::read(
        repository.to_owned(),
        path.to_owned(),
        repo_id.to_owned(),
        source,
        target,
    )
    .await?;
    if preview.from == preview.to {
        return Ok(Followed::UpToDate);
    }
    refresh_main(&preview, source, target, objects, |_| {}).await?;
    Ok(Followed::Advanced(preview.from, preview.to))
}

/// Starts the rounds, stopping cleanly when `shutdown` fires. `deployment` maps repository paths
/// to the remotes the deployment's configuration has them follow.
pub fn start(
    state: GatewayState,
    deployment: BTreeMap<String, String>,
    shutdown: CancellationToken,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        // The last error per repository and remote, so a lasting divergence is logged once.
        let mut last_errors: HashMap<(String, String), String> = HashMap::new();
        tokio::select! {
            () = shutdown.cancelled() => return,
            () = tokio::time::sleep(FIRST_ROUND) => {}
        }
        loop {
            if let Err(error) = round(&state, &deployment, &shutdown, &mut last_errors).await {
                tracing::warn!(error = format!("{error:#}"), "pulled main round failed");
            }
            tokio::select! {
                () = shutdown.cancelled() => return,
                () = tokio::time::sleep(INTERVAL) => {}
            }
        }
    })
}

async fn round(
    state: &GatewayState,
    deployment: &BTreeMap<String, String>,
    shutdown: &CancellationToken,
    last_errors: &mut HashMap<(String, String), String>,
) -> Result<()> {
    // (repo id, Git host location, remote), each followed once per round.
    let mut follows: BTreeSet<(String, String, String)> = BTreeSet::new();
    for (path, pull) in deployment {
        let Ok(node_path) = path.parse::<NodePath>() else {
            continue;
        };
        match state.tree.resolve(&state.client, &node_path).await {
            Ok(Some(node)) if node.kind == NodeKind::Repo => {
                if let Some(location) = node.git_location {
                    follows.insert((node.id, location, pull.clone()));
                }
            }
            Ok(_) => tracing::debug!(%path, "no repository to follow its pulled remote yet"),
            Err(error) => tracing::debug!(%path, error = ?error, "could not resolve repository"),
        }
    }
    let root = state.tree.root_id(&state.client).await?;
    let mut groups = vec![(root, None)];
    while let Some((id, pool)) = groups.pop() {
        let children = group_handle(&state.client, &id, pool)?
            .send(ListChildren {})
            .await?;
        for child in children {
            if shutdown.is_cancelled() {
                return Ok(());
            }
            match child.kind {
                NodeKind::Group => groups.push((child.id, child.pool)),
                NodeKind::Repo => {
                    let Some(location) = child.git_location else {
                        continue;
                    };
                    let mirrors = match repo_handle(&state.client, &child.id, child.pool.clone())?
                        .send(RepoMirrorsQuery {})
                        .await
                    {
                        Ok(mirrors) => mirrors,
                        Err(error) => {
                            tracing::debug!(repo_id = %child.id, error = format!("{error:#}"), "could not read mirrors");
                            continue;
                        }
                    };
                    for pull in mirrors.into_values().filter_map(|m| m.pull) {
                        follows.insert((child.id.clone(), location.clone(), pull));
                    }
                }
            }
        }
    }
    for (repo_id, location, pull) in follows {
        if shutdown.is_cancelled() {
            return Ok(());
        }
        let key = (repo_id.clone(), pull.clone());
        match follow(&location, &repo_id, &pull).await {
            Ok(Followed::UpToDate) => {
                last_errors.remove(&key);
            }
            Ok(Followed::Advanced(from, to)) => {
                last_errors.remove(&key);
                tracing::info!(
                    %repo_id,
                    remote = %pull,
                    %from,
                    %to,
                    "fast-forwarded main from its pulled remote"
                );
            }
            Err(error) => {
                let error = format!("{error:#}");
                if last_errors.get(&key) != Some(&error) {
                    tracing::warn!(
                        %repo_id,
                        remote = %pull,
                        error = %error,
                        "could not follow the pulled remote's main"
                    );
                    last_errors.insert(key, error);
                }
            }
        }
    }
    Ok(())
}

async fn follow(location: &str, repo_id: &str, pull: &str) -> Result<Followed> {
    let (owner, name) = location
        .split_once('/')
        .context("the repository has no Git host location")?;
    let target = Remote {
        url: git_host_url(owner, name)?,
        headers: git_host_forwarding_token()?
            .map(|token| format!("Authorization: Bearer {token}"))
            .into_iter()
            .collect(),
    };
    let source = Remote {
        url: pull.to_owned(),
        headers: Vec::new(),
    };
    let objects = git_host_local_objects(owner, name);
    follow_main(
        &source,
        &target,
        objects.as_deref(),
        (pull, location, repo_id),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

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

    fn remote(dir: &Path) -> Remote {
        Remote {
            url: format!("file://{}", dir.display()),
            headers: vec![],
        }
    }

    #[tokio::test]
    async fn follows_main_forward_and_never_backwards() {
        let dir = tempfile::tempdir().expect("temporary directory");
        git(
            dir.path(),
            &["init", "--quiet", "--initial-branch=main", "source"],
        );
        let src = dir.path().join("source");
        git(&src, &["commit", "--quiet", "--allow-empty", "-m", "base"]);
        git(
            dir.path(),
            &["clone", "--quiet", "--bare", "source", "target.git"],
        );
        let dst = dir.path().join("target.git");
        let describe = ("upstream", "acme/web", "repo_1");

        // Same tips: nothing to do.
        assert_eq!(
            follow_main(&remote(&src), &remote(&dst), None, describe)
                .await
                .expect("up to date"),
            Followed::UpToDate
        );

        // The remote moves ahead: main fast-forwards to it.
        let from = git(&src, &["rev-parse", "main"]);
        git(&src, &["commit", "--quiet", "--allow-empty", "-m", "ahead"]);
        let to = git(&src, &["rev-parse", "main"]);
        assert_eq!(
            follow_main(&remote(&src), &remote(&dst), None, describe)
                .await
                .expect("advanced"),
            Followed::Advanced(from, to.clone())
        );
        assert_eq!(git(&dst, &["rev-parse", "main"]), to);

        // The repository moves ahead of the remote: main is left where it is.
        git(dir.path(), &["clone", "--quiet", "target.git", "work"]);
        let work = dir.path().join("work");
        git(
            &work,
            &["commit", "--quiet", "--allow-empty", "-m", "tartan only"],
        );
        git(&work, &["push", "--quiet", "origin", "main"]);
        let ahead = git(&dst, &["rev-parse", "main"]);
        assert!(
            follow_main(&remote(&src), &remote(&dst), None, describe)
                .await
                .is_err()
        );
        assert_eq!(git(&dst, &["rev-parse", "main"]), ahead);
    }
}
