//! Push mirrors: the forge copies a repository's branches and tags to the Git hosts its
//! `tartan.cue` lists under `mirrors` (see [`tartan_config::mirrors`]), and keeps them in step.
//!
//! - **When**: after every push the Git host reports, and for every repository once shortly
//!   after the gateway starts and then every `TARTAN_MIRROR_INTERVAL_SECS` (default 600), so a
//!   push missed while the gateway was down, a mirror newly configured, or a mirror changed
//!   behind the forge's back is caught up. Runs of one repository never overlap: a push during a
//!   run queues one more run.
//! - **How**: the gateway keeps a bare copy of each mirrored repository under
//!   `<state dir>/mirrors`, fetches the branches and tags from the Git host into it, and pushes
//!   them to each mirror with `git push --porcelain`, one refspec per ref, never atomically, so
//!   one diverged branch does not hold the others back.
//! - **Safety**: a mirror's URL must start with a prefix its credential's `allow` lists in the
//!   deployment's configuration, and the credential's token (`TARTAN_MIRROR_<ID>_TOKEN`) is only
//!   ever sent to it, as an HTTP header in Git's environment, never in a URL, an argument or a
//!   log. Without `force`, a branch moves only forward, or from the commit the repository had
//!   before the push that rewrote or deleted it (`--force-with-lease`), so commits pushed to
//!   the mirror directly are reported, not lost. Leases live in memory: a rewrite the gateway
//!   did not see is reported as diverged until the branch moves again.
//!
//! What happened last is kept in memory per mirror and served at
//! `GET /-/api/tree/<repo>/-/mirrors`.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use axum::Json;
use base64::Engine as _;
use serde::Serialize;
use tartan_config::deployment::{MirrorCredential, mirror_token_variable};
use tartan_config::mirrors::Mirror;
use tartan_forge::{
    GitLocation, ListChildren, NodeInfo, NodeKind, RepoMirrorsQuery, git_host_forwarding_token,
    git_host_url, group_handle, repo_handle,
};
use tokio::sync::Semaphore;

use crate::ApiError;
use crate::gateway::GatewayState;
use crate::import::git::{command, git_bin, reason, run};

/// The branch whose pushes can change a repository's mirrors.
const CONFIG_BRANCH: &str = "refs/heads/main";
/// How long after a push to the configuration branch the repository is mirrored again, so a
/// mirror the push configures starts without waiting for the next sweep.
const AFTER_CONFIG: Duration = Duration::from_secs(20);
/// How long after the gateway starts every repository is first looked at.
const FIRST_SWEEP: Duration = Duration::from_secs(30);
/// Repositories mirrored at once.
const PARALLEL: usize = 2;
/// The longest a fetch or a push may take.
const TRANSFER_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// Reads an environment variable.
type Env = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// The gateway's push mirrors.
pub struct Mirrors {
    credentials: BTreeMap<String, MirrorCredential>,
    env: Env,
    dir: PathBuf,
    interval: Duration,
    repos: Mutex<HashMap<String, Arc<RepoMirrors>>>,
    slots: Semaphore,
}

impl Default for Mirrors {
    /// No credentials: repositories' mirrors are reported as unconfigured.
    fn default() -> Self {
        Self::new(
            BTreeMap::new(),
            std::env::temp_dir().join("tartan-mirrors"),
            |_| None,
        )
    }
}

/// One repository's mirroring.
#[derive(Default)]
struct RepoMirrors {
    target: Mutex<Option<GitLocation>>,
    work: Mutex<Work>,
    status: Mutex<BTreeMap<String, MirrorStatus>>,
}

#[derive(Default)]
struct Work {
    running: bool,
    again: bool,
    /// Per ref, the commit it pointed at before the pushes not yet mirrored; all zeros when it
    /// did not exist.
    leases: BTreeMap<String, String>,
}

/// How a mirror fared last.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum MirrorState {
    /// Not mirrored yet.
    Pending,
    /// Every branch and tag is the repository's.
    Synced,
    /// Some branches or tags were refused; the others are the repository's.
    Diverged,
    /// The push failed.
    Failed,
    /// The deployment gives this mirror no usable credential.
    Unconfigured,
}

/// A mirror, as `GET /-/api/tree/<repo>/-/mirrors` shows it.
#[derive(Clone, Debug, Serialize)]
pub struct MirrorStatus {
    /// The mirror's name in `mirrors`.
    pub name: String,
    /// The Git remote.
    pub url: String,
    /// The deployment's credential it pushes with.
    pub credential: String,
    /// Whether it overwrites the mirror's refs.
    pub force: bool,
    /// Whether it deletes refs the repository lacks.
    pub prune: bool,
    /// How it fared last.
    pub state: MirrorState,
    /// When the last run finished, in milliseconds since the epoch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at_ms: Option<u64>,
    /// Refs the last run changed on the mirror.
    pub updated: usize,
    /// Refs the mirror refused, with Git's reason.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rejected: Vec<Rejected>,
    /// Why it failed or is unconfigured.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// A ref a mirror refused.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Rejected {
    /// The ref's full name.
    #[serde(rename = "ref")]
    pub name: String,
    /// Git's reason, such as `non-fast-forward` or `stale info`.
    pub reason: String,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn is_zero(sha: &str) -> bool {
    sha.bytes().all(|b| b == b'0')
}

fn mirrored(name: &str) -> bool {
    name.starts_with("refs/heads/") || name.starts_with("refs/tags/")
}

impl Mirrors {
    /// Mirrors pushing with the deployment's `credentials`, keeping copies of repositories in
    /// `dir`. Tokens are read with `env` each time they are used, so a rotated token is picked
    /// up without a restart.
    pub fn new(
        credentials: BTreeMap<String, MirrorCredential>,
        dir: PathBuf,
        env: impl Fn(&str) -> Option<String> + Send + Sync + 'static,
    ) -> Self {
        let interval = std::env::var("TARTAN_MIRROR_INTERVAL_SECS")
            .ok()
            .and_then(|s| s.parse().ok())
            .filter(|s| *s > 0)
            .map_or(Duration::from_secs(600), Duration::from_secs);
        Self {
            credentials,
            env: Arc::new(env),
            dir,
            interval,
            repos: Mutex::default(),
            slots: Semaphore::new(PARALLEL),
        }
    }

    /// Whether the deployment configures any credential: without one, nothing is mirrored.
    fn enabled(&self) -> bool {
        !self.credentials.is_empty()
    }

    fn token(&self, credential: &str) -> Option<String> {
        (self.env)(&mirror_token_variable(credential)).filter(|t| !t.trim().is_empty())
    }

    fn repo(&self, location: &GitLocation) -> Arc<RepoMirrors> {
        let repo = self
            .repos
            .lock()
            .expect("mirrors lock")
            .entry(location.repo_id.clone())
            .or_default()
            .clone();
        *repo.target.lock().expect("target lock") = Some(location.clone());
        repo
    }

    /// Starts the sweeps: once shortly after startup, then every interval.
    pub fn start(state: GatewayState) {
        if !state.mirrors.enabled() {
            return;
        }
        tokio::spawn(async move {
            tokio::time::sleep(FIRST_SWEEP).await;
            loop {
                if let Err(error) = sweep(&state).await {
                    tracing::warn!(error = format!("{error:#}"), "mirror sweep failed");
                }
                tokio::time::sleep(state.mirrors.interval).await;
            }
        });
    }

    /// Records ref updates the Git host reported for `location` and mirrors it.
    pub(crate) fn pushed(
        state: &GatewayState,
        location: GitLocation,
        updates: impl IntoIterator<Item = (String, String)>,
    ) {
        if !state.mirrors.enabled() {
            return;
        }
        let repo = state.mirrors.repo(&location);
        let mut config = false;
        {
            let mut work = repo.work.lock().expect("work lock");
            for (name, old) in updates {
                config |= name == CONFIG_BRANCH;
                if mirrored(&name) {
                    // The earliest old value since the last run is what the mirror has.
                    work.leases.entry(name).or_insert(old);
                }
            }
        }
        kick(state.clone(), repo.clone());
        if config {
            let state = state.clone();
            tokio::spawn(async move {
                tokio::time::sleep(AFTER_CONFIG).await;
                kick(state, repo);
            });
        }
    }

    fn statuses(&self, repo_id: &str) -> Option<BTreeMap<String, MirrorStatus>> {
        let repo = self
            .repos
            .lock()
            .expect("mirrors lock")
            .get(repo_id)?
            .clone();
        let status = repo.status.lock().expect("status lock").clone();
        Some(status)
    }
}

/// Runs `repo`'s mirroring, or queues one more run if it is running.
fn kick(state: GatewayState, repo: Arc<RepoMirrors>) {
    {
        let mut work = repo.work.lock().expect("work lock");
        if work.running {
            work.again = true;
            return;
        }
        work.running = true;
    }
    tokio::spawn(async move {
        loop {
            let leases = std::mem::take(&mut repo.work.lock().expect("work lock").leases);
            let retry = {
                let _slot = state.mirrors.slots.acquire().await;
                match sync(&state, &repo, &leases).await {
                    Ok(retry) => retry,
                    Err(error) => {
                        tracing::warn!(error = format!("{error:#}"), "mirroring failed");
                        true
                    }
                }
            };
            let mut work = repo.work.lock().expect("work lock");
            if retry {
                // Nothing reached the mirrors: keep the earlier leases.
                for (name, old) in leases {
                    work.leases.entry(name).or_insert(old);
                }
            }
            if work.again {
                work.again = false;
                continue;
            }
            work.running = false;
            break;
        }
    });
}

/// Looks at every repository in the tree.
async fn sweep(state: &GatewayState) -> Result<()> {
    let root = state.tree.root_id(&state.client).await?;
    let mut groups = vec![(root, None)];
    while let Some((id, pool)) = groups.pop() {
        let children: Vec<NodeInfo> = group_handle(&state.client, &id, pool)?
            .send(ListChildren {})
            .await?;
        for child in children {
            match child.kind {
                NodeKind::Group => groups.push((child.id, child.pool)),
                NodeKind::Repo => {
                    let Some(location) = child.git_location else {
                        continue;
                    };
                    let location = GitLocation {
                        location,
                        repo_id: child.id,
                        pool: child.pool,
                    };
                    kick(state.clone(), state.mirrors.repo(&location));
                }
            }
        }
    }
    Ok(())
}

/// One run: fetch from the Git host, push to every mirror. Answers whether the leases should
/// be kept for another run because no mirror was reached.
async fn sync(
    state: &GatewayState,
    repo: &RepoMirrors,
    leases: &BTreeMap<String, String>,
) -> Result<bool> {
    let Some(target) = repo.target.lock().expect("target lock").clone() else {
        return Ok(false);
    };
    let mirrors = repo_handle(&state.client, &target.repo_id, target.pool.clone())?
        .send(RepoMirrorsQuery {})
        .await?;
    // Forget mirrors the configuration no longer lists.
    repo.status
        .lock()
        .expect("status lock")
        .retain(|name, _| mirrors.contains_key(name));
    if mirrors.is_empty() {
        return Ok(false);
    }
    let mut usable = Vec::new();
    for (name, mirror) in &mirrors {
        let problem = match state.mirrors.credentials.get(&mirror.credential) {
            None => Some(format!(
                "The deployment has no mirror credential {:?}.",
                mirror.credential
            )),
            Some(credential) if !credential.allows(&mirror.url) => Some(format!(
                "The credential {:?} may not push to this URL.",
                mirror.credential
            )),
            Some(credential) => match state.mirrors.token(&mirror.credential) {
                None => Some(format!(
                    "The credential {:?} has no token ({} is not set).",
                    mirror.credential,
                    mirror_token_variable(&mirror.credential)
                )),
                Some(token) => {
                    usable.push((name, mirror, credential.username.clone(), token));
                    None
                }
            },
        };
        if let Some(detail) = problem {
            record(
                repo,
                name,
                mirror,
                MirrorState::Unconfigured,
                0,
                Vec::new(),
                Some(detail),
            );
        } else {
            let mut status = repo.status.lock().expect("status lock");
            status
                .entry(name.clone())
                .or_insert_with(|| status_of(name, mirror, MirrorState::Pending));
        }
    }
    if usable.is_empty() {
        return Ok(false);
    }

    let copy = Copy::open(&state.mirrors.dir, &target.repo_id).await?;
    if let Err(error) = copy.fetch(&target.location).await {
        let detail = format!("Could not read the repository: {error:#}");
        for (name, mirror, ..) in &usable {
            record(
                repo,
                name,
                mirror,
                MirrorState::Failed,
                0,
                Vec::new(),
                Some(detail.clone()),
            );
        }
        return Ok(true);
    }
    let refs = copy.refs().await?;
    let mut reached = false;
    for (name, mirror, username, token) in usable {
        let header = format!(
            "Authorization: Basic {}",
            base64::engine::general_purpose::STANDARD.encode(format!("{username}:{token}"))
        );
        let remote = if mirror.prune && !mirror.force {
            match copy.remote_refs(&mirror.url, &header).await {
                Ok(remote) => Some(remote),
                Err(error) => {
                    record(
                        repo,
                        name,
                        mirror,
                        MirrorState::Failed,
                        0,
                        Vec::new(),
                        Some(format!("{error:#}")),
                    );
                    continue;
                }
            }
        } else {
            None
        };
        let plan = plan(mirror, &refs, leases, remote.as_ref());
        match copy.push(&mirror.url, &header, &plan).await {
            Ok(pushed) => {
                reached = true;
                let state = if pushed.rejected.is_empty() {
                    MirrorState::Synced
                } else {
                    MirrorState::Diverged
                };
                record(
                    repo,
                    name,
                    mirror,
                    state,
                    pushed.updated,
                    pushed.rejected,
                    None,
                );
            }
            Err(error) => record(
                repo,
                name,
                mirror,
                MirrorState::Failed,
                0,
                Vec::new(),
                Some(format!("{error:#}")),
            ),
        }
    }
    Ok(!reached)
}

fn status_of(name: &str, mirror: &Mirror, state: MirrorState) -> MirrorStatus {
    MirrorStatus {
        name: name.to_owned(),
        url: mirror.url.clone(),
        credential: mirror.credential.clone(),
        force: mirror.force,
        prune: mirror.prune,
        state,
        at_ms: None,
        updated: 0,
        rejected: Vec::new(),
        detail: None,
    }
}

fn record(
    repo: &RepoMirrors,
    name: &str,
    mirror: &Mirror,
    state: MirrorState,
    updated: usize,
    rejected: Vec<Rejected>,
    detail: Option<String>,
) {
    if matches!(state, MirrorState::Failed | MirrorState::Diverged) {
        tracing::warn!(
            mirror = name,
            ?state,
            ?detail,
            rejected = rejected.len(),
            "mirror not in step"
        );
    }
    let mut status = status_of(name, mirror, state);
    status.at_ms = Some(now_ms());
    status.updated = updated;
    status.rejected = rejected;
    status.detail = detail;
    repo.status
        .lock()
        .expect("status lock")
        .insert(name.to_owned(), status);
}

/// What to push to one mirror: `--force-with-lease` options and refspecs.
#[derive(Debug, Default, PartialEq, Eq)]
struct Plan {
    options: Vec<String>,
    refspecs: Vec<String>,
}

/// Plans the push of `refs` (name to commit) to `mirror`. `remote` is the mirror's refs, read
/// only when it prunes without forcing.
fn plan(
    mirror: &Mirror,
    refs: &BTreeMap<String, String>,
    leases: &BTreeMap<String, String>,
    remote: Option<&BTreeSet<String>>,
) -> Plan {
    let mut plan = Plan::default();
    if mirror.force {
        if mirror.prune {
            plan.options.push("--prune".into());
        }
        plan.refspecs.extend([
            "+refs/heads/*:refs/heads/*".into(),
            "+refs/tags/*:refs/tags/*".into(),
        ]);
        return plan;
    }
    for name in refs.keys() {
        if let Some(old) = leases.get(name).filter(|old| !is_zero(old)) {
            plan.options
                .push(format!("--force-with-lease={name}:{old}"));
        }
        plan.refspecs.push(format!("{name}:{name}"));
    }
    // Refs deleted here go only if the mirror still has what was deleted.
    for (name, old) in leases {
        if !refs.contains_key(name) && !is_zero(old) {
            plan.options
                .push(format!("--force-with-lease={name}:{old}"));
            plan.refspecs.push(format!(":{name}"));
        }
    }
    if let Some(remote) = remote {
        for name in remote {
            let leased = leases.get(name).is_some_and(|old| !is_zero(old));
            if !refs.contains_key(name) && !leased {
                plan.refspecs.push(format!(":{name}"));
            }
        }
    }
    plan
}

/// What a push did.
#[derive(Debug, Default, PartialEq, Eq)]
struct Pushed {
    updated: usize,
    rejected: Vec<Rejected>,
}

/// Reads `git push --porcelain`'s report: `<flag>\t<from>:<to>\t<summary>` per ref.
fn porcelain(stdout: &str) -> Pushed {
    let mut pushed = Pushed::default();
    for line in stdout.lines() {
        let mut parts = line.splitn(3, '\t');
        let (Some(flag), Some(refs), summary) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let Some((_, to)) = refs.split_once(':') else {
            continue;
        };
        match flag {
            " " | "+" | "-" | "*" => pushed.updated += 1,
            "!" => pushed.rejected.push(Rejected {
                name: to.to_owned(),
                reason: summary
                    .unwrap_or_default()
                    .trim()
                    .trim_start_matches("[rejected]")
                    .trim_start_matches("[remote rejected]")
                    .trim()
                    .trim_start_matches('(')
                    .trim_end_matches(')')
                    .to_owned(),
            }),
            _ => {}
        }
    }
    pushed
}

/// The gateway's bare copy of one repository.
struct Copy {
    dir: PathBuf,
}

impl Copy {
    async fn open(parent: &std::path::Path, repo_id: &str) -> Result<Self> {
        let dir = parent.join(format!("{repo_id}.git"));
        if !dir.join("HEAD").exists() {
            tokio::fs::create_dir_all(&dir).await?;
            let mut init = command(&git_bin(), &[]);
            init.args(["init", "--quiet", "--bare"]).arg(&dir);
            run(init, "make a copy of the repository").await?;
        }
        Ok(Self { dir })
    }

    fn git(&self, headers: &[String]) -> tokio::process::Command {
        let mut git = command(&git_bin(), headers);
        git.env("GIT_DIR", &self.dir).env("LC_ALL", "C");
        git
    }

    /// Makes the copy's branches and tags the Git host's.
    async fn fetch(&self, location: &str) -> Result<()> {
        let (owner, name) = location
            .split_once('/')
            .context("the repository has no Git host location")?;
        let url = git_host_url(owner, name)?;
        let headers: Vec<String> = git_host_forwarding_token()?
            .map(|token| format!("Authorization: Bearer {token}"))
            .into_iter()
            .collect();
        let mut fetch = self.git(&headers);
        fetch.args([
            "fetch",
            "--quiet",
            "--prune",
            "--no-tags",
            "--",
            &url,
            "+refs/heads/*:refs/heads/*",
            "+refs/tags/*:refs/tags/*",
        ]);
        tokio::time::timeout(TRANSFER_TIMEOUT, run(fetch, "fetch from the Git host"))
            .await
            .context("the fetch took too long")??;
        Ok(())
    }

    /// The copy's branches and tags, with their commits.
    async fn refs(&self) -> Result<BTreeMap<String, String>> {
        let mut list = self.git(&[]);
        list.args([
            "for-each-ref",
            "--format=%(refname) %(objectname)",
            "refs/heads/",
            "refs/tags/",
        ]);
        Ok(run(list, "list the branches and tags")
            .await?
            .lines()
            .filter_map(|line| line.split_once(' '))
            .map(|(name, sha)| (name.to_owned(), sha.to_owned()))
            .collect())
    }

    /// The mirror's branches and tags.
    async fn remote_refs(&self, url: &str, header: &str) -> Result<BTreeSet<String>> {
        let mut list = self.git(&[header.to_owned()]);
        list.args([
            "ls-remote",
            "--refs",
            "--",
            url,
            "refs/heads/*",
            "refs/tags/*",
        ]);
        let listed = tokio::time::timeout(
            Duration::from_secs(120),
            run(list, "list the mirror's refs"),
        )
        .await
        .context("the mirror did not answer in time")??;
        Ok(listed
            .lines()
            .filter_map(|line| line.split_once('\t'))
            .map(|(_, name)| name.to_owned())
            .filter(|name| mirrored(name))
            .collect())
    }

    async fn push(&self, url: &str, header: &str, plan: &Plan) -> Result<Pushed> {
        if plan.refspecs.is_empty() {
            return Ok(Pushed::default());
        }
        let mut push = self.git(&[header.to_owned()]);
        push.args(["push", "--porcelain", "--no-verify"])
            .args(&plan.options)
            .args(["--", url])
            .args(&plan.refspecs);
        let output = tokio::time::timeout(TRANSFER_TIMEOUT, push.output())
            .await
            .context("the push took too long")?
            .context("run git to push to the mirror")?;
        let pushed = porcelain(&String::from_utf8_lossy(&output.stdout));
        if !output.status.success() && pushed.rejected.is_empty() {
            anyhow::bail!(
                "git could not push to the mirror: {}",
                reason(&output.stderr)
            );
        }
        Ok(pushed)
    }
}

/// `GET /-/api/tree/<repo>/-/mirrors`: the repository's mirrors and how each fared last.
pub(crate) async fn status(
    state: &GatewayState,
    repo: &NodeInfo,
) -> Result<Json<Vec<MirrorStatus>>, ApiError> {
    let mirrors = repo_handle(&state.client, &repo.id, repo.pool.clone())?
        .send(RepoMirrorsQuery {})
        .await?;
    let known = state.mirrors.statuses(&repo.id).unwrap_or_default();
    let enabled = state.mirrors.enabled();
    Ok(Json(
        mirrors
            .iter()
            .map(|(name, mirror)| match known.get(name) {
                Some(status) if status.url == mirror.url => status.clone(),
                _ if !enabled => {
                    let mut status = status_of(name, mirror, MirrorState::Unconfigured);
                    status.detail = Some("The deployment configures no mirror credential.".into());
                    status
                }
                _ => status_of(name, mirror, MirrorState::Pending),
            })
            .collect(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "1111111111111111111111111111111111111111";
    const B: &str = "2222222222222222222222222222222222222222";
    const ZERO: &str = "0000000000000000000000000000000000000000";

    fn mirror(force: bool, prune: bool) -> Mirror {
        Mirror {
            url: "https://github.com/acme/web.git".into(),
            credential: "github".into(),
            force,
            prune,
        }
    }

    fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
            .collect()
    }

    #[test]
    fn forced_mirrors_take_everything() {
        let plan = plan(
            &mirror(true, true),
            &map(&[("refs/heads/main", A)]),
            &BTreeMap::new(),
            None,
        );
        assert_eq!(plan.options, ["--prune"]);
        assert_eq!(
            plan.refspecs,
            ["+refs/heads/*:refs/heads/*", "+refs/tags/*:refs/tags/*"]
        );
    }

    #[test]
    fn unforced_mirrors_move_forward_or_from_the_lease() {
        let refs = map(&[
            ("refs/heads/main", B),
            ("refs/heads/new", A),
            ("refs/tags/v1", A),
        ]);
        let leases = map(&[
            ("refs/heads/main", A),
            ("refs/heads/new", ZERO),
            ("refs/heads/gone", A),
            ("refs/heads/never", ZERO),
        ]);
        let plan = plan(&mirror(false, false), &refs, &leases, None);
        assert_eq!(
            plan.options,
            [
                format!("--force-with-lease=refs/heads/main:{A}"),
                format!("--force-with-lease=refs/heads/gone:{A}"),
            ]
        );
        assert_eq!(
            plan.refspecs,
            [
                "refs/heads/main:refs/heads/main",
                "refs/heads/new:refs/heads/new",
                "refs/tags/v1:refs/tags/v1",
                ":refs/heads/gone",
            ]
        );
    }

    #[test]
    fn unforced_pruning_deletes_what_the_repository_lacks() {
        let refs = map(&[("refs/heads/main", A)]);
        let leases = map(&[("refs/heads/gone", A)]);
        let remote: BTreeSet<String> = ["refs/heads/main", "refs/heads/gone", "refs/heads/extra"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        let plan = plan(&mirror(false, true), &refs, &leases, Some(&remote));
        assert_eq!(
            plan.refspecs,
            [
                "refs/heads/main:refs/heads/main",
                ":refs/heads/gone",
                ":refs/heads/extra"
            ]
        );
    }

    #[test]
    fn reads_the_porcelain_report() {
        let pushed = porcelain(concat!(
            "To https://github.com/acme/web.git\n",
            " \trefs/heads/main:refs/heads/main\t1111111..2222222\n",
            "=\trefs/heads/same:refs/heads/same\t[up to date]\n",
            "*\trefs/heads/new:refs/heads/new\t[new branch]\n",
            "-\t:refs/heads/gone\t[deleted]\n",
            "!\trefs/heads/dev:refs/heads/dev\t[rejected] (non-fast-forward)\n",
            "!\trefs/heads/x:refs/heads/x\t[rejected] (stale info)\n",
            "Done\n",
        ));
        assert_eq!(pushed.updated, 3);
        assert_eq!(
            pushed.rejected,
            [
                Rejected {
                    name: "refs/heads/dev".into(),
                    reason: "non-fast-forward".into()
                },
                Rejected {
                    name: "refs/heads/x".into(),
                    reason: "stale info".into()
                },
            ]
        );
    }
}
