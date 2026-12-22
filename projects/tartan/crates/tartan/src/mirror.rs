//! Push mirrors: the forge copies a repository's branches and tags to the Git hosts its
//! `tartan.cue` lists under `mirrors` (see [`tartan_config::mirrors`]), and keeps them in step.
//!
//! - **Access**: the forge makes an Ed25519 SSH key for each mirror (one per repository and
//!   mirror name), keeps its private half in the forge's [`SecretStore`], and shows the public
//!   half at `GET /-/api/tree/<repo>/-/mirrors`. The mirror's admins add it to the remote as a
//!   deploy key with write access. Nobody configures a token or a secret.
//! - **When**: after every push the Git host reports, and for every repository once shortly
//!   after the gateway starts and then every `TARTAN_MIRROR_INTERVAL_SECS` (default 600), so a
//!   push missed while the gateway was down, a mirror newly configured or newly granted access,
//!   or a mirror changed behind the forge's back is caught up. Runs of one repository never
//!   overlap: a push during a run queues one more run.
//! - **How**: the gateway keeps a bare copy of each mirrored repository under
//!   `<state dir>/mirrors`, fetches the branches and tags from the Git host into it, and pushes
//!   them to each mirror with `git push --porcelain` over SSH, one refspec per ref, never
//!   atomically, so one diverged branch does not hold the others back. SSH checks the remote's
//!   host key against GitHub's published keys and those the deployment adds
//!   (`mirrors: known_hosts`); a host it does not know is never pushed to.
//! - **Safety**: without `force`, a branch moves only forward, or from the commit the
//!   mirror was last seen to hold (`--force-with-lease`), so commits pushed to the mirror
//!   directly are reported, not lost. The lease is the commit the mirror last confirmed for the
//!   ref, or, when the forge has not pushed it since it started, the commit the repository had
//!   before the push that rewrote or deleted it. When that guess is wrong (the mirror was behind,
//!   for example after the repository caught up with it), the refused update is pushed again
//!   without a lease, which the mirror takes only as a fast-forward. What the mirror confirmed
//!   lives in memory.
//! - **Refusals**: each refused ref carries a [`RejectCode`]. A mirror whose own rules declined
//!   a push (a GitHub ruleset or protected branch) is `blocked`, not `diverged`.
//!
//! What happened last is kept in memory per mirror and served with the public keys.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use axum::Json;
use serde::Serialize;
use ssh_key::{LineEnding, PrivateKey};
use tartan_config::mirrors::{Mirror, known_hosts_name};
use tartan_forge::{
    GitLocation, ListChildren, NodeInfo, NodeKind, RepoMirrorsQuery, git_host_forwarding_token,
    git_host_url, group_handle, repo_handle,
};
use tartan_telemetry::{Operation, step};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

use crate::ApiError;
use crate::gateway::GatewayState;
use crate::import::git::{command, git_bin, reason, run};
use crate::secrets::SecretStore;
use zeroize::Zeroizing;

/// GitHub's SSH host keys, as GitHub publishes them
/// (<https://docs.github.com/en/authentication/keeping-your-account-and-data-secure/githubs-ssh-key-fingerprints>).
pub const GITHUB_KNOWN_HOSTS: [&str; 3] = [
    "github.com ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl",
    "github.com ecdsa-sha2-nistp256 AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTYAAABBBEmKSENjQEezOmxkZMy7opKgwFB9nkt5YRrYMjNuG5N87uRgg6CLrbo5wAdT/y6v0mKV0U2w0WZ2YB/++Tpockg=",
    "github.com ssh-rsa AAAAB3NzaC1yc2EAAAADAQABAAABgQCj7ndNxQowgcQnjshcLrqPEiiphnt+VTTvDP6mHBL9j1aNUkY4Ue1gvwnGLVlOhGeYrnZaMgRK6+PKCUXaDbC7qtbW8gIkhL7aGCsOr/C56SJMy/BCZfxd1nWzAOxSDPgVsmerOBYfNqltV9/hWCqBywINIR+5dIg6JTJ72pcEpEjcYgXkE2YEFXV1JHnsKgbLWNlhScqb2UmyRkQyytRLtL+38TGxkxCflmO+5Z8CSSNY7GidjMIZ7Q4zMjA2n1nGrlTDkzwDCsw+wqFPGQA179cnfGWOWRVruj16z6XyvxvjJwbz0wQZ75XK5tKSb7FNyeIEs4TT4jk+S4dhPeAUC5y+bDYirYgM4GC7uEnztnZyaVWQ7B381AK4Qdrwt51ZqExKbQpTUNn+EjqoTwvqNj4kqx5QUCI0ThS/YkOxJCXmPUWZbhjpCg56i+2aB6CmK2JGhn57K5mj0MNdBXA4/WnwH6XoPWJzK5Nyu2zB3nAZp+S5hpQs+p1vN1/wsjk=",
];

/// The operation of bringing one repository's mirrors in step.
const SYNC: &str = "mirror.sync";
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
/// Maximum refspecs passed to a single `git push` invocation to avoid `E2BIG`.
const PUSH_BATCH_REFS: usize = 200;
/// Maximum combined argument bytes for one `git push` batch.
const PUSH_BATCH_BYTES: usize = 64 * 1024;
/// Most of the mirror's `remote:` lines kept per run, and the longest each may be.
pub const REMOTE_LINES: usize = 40;
const REMOTE_LINE_CHARS: usize = 400;
/// Most refs pushed one at a time after a push the mirror declined as a whole.
const SINGLE_PUSHES: usize = 100;

/// The gateway's push mirrors.
pub struct Mirrors {
    secrets: Arc<dyn SecretStore>,
    known_hosts: Vec<String>,
    ssh: String,
    dir: PathBuf,
    interval: Duration,
    repos: Mutex<HashMap<String, Arc<RepoMirrors>>>,
    slots: Semaphore,
    shutdown: CancellationToken,
    alive: Arc<AtomicBool>,
}

impl Default for Mirrors {
    /// Keys in memory, copies in the temporary directory: for tests that do not mirror.
    fn default() -> Self {
        let objects: Arc<dyn object_store::ObjectStore> =
            Arc::new(object_store::memory::InMemory::new());
        Self::new(
            Arc::new(crate::secrets::ObjectSecrets::new(objects, None).expect("no key")),
            Vec::new(),
            std::env::temp_dir().join("tartan-mirrors"),
        )
    }
}

/// One repository's mirroring.
#[derive(Default)]
struct RepoMirrors {
    target: Mutex<Option<GitLocation>>,
    work: Mutex<Work>,
    status: Mutex<BTreeMap<String, MirrorStatus>>,
    /// Per mirror, per ref, the commit the mirror last confirmed it holds.
    confirmed: Mutex<BTreeMap<String, BTreeMap<String, String>>>,
}

impl RepoMirrors {
    fn lock_target(&self) -> MutexGuard<'_, Option<GitLocation>> {
        self.target.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn lock_work(&self) -> MutexGuard<'_, Work> {
        self.work.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn lock_status(&self) -> MutexGuard<'_, BTreeMap<String, MirrorStatus>> {
        self.status.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn lock_confirmed(&self) -> MutexGuard<'_, BTreeMap<String, BTreeMap<String, String>>> {
        self.confirmed.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Ensures `Work::running` is cleared even if a mirror task panics or is cancelled mid-flight.
struct RunningGuard {
    repo: Arc<RepoMirrors>,
    active: bool,
}

impl RunningGuard {
    fn new(repo: Arc<RepoMirrors>) -> Self {
        Self { repo, active: true }
    }

    fn disarm(&mut self) {
        self.active = false;
    }
}

impl Drop for RunningGuard {
    fn drop(&mut self) {
        if self.active {
            self.repo.lock_work().running = false;
        }
    }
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
    /// Some branches or tags were refused because the mirror has commits the repository lacks;
    /// the others are the repository's.
    Diverged,
    /// The mirror's own rules declined some branches or tags, such as a GitHub ruleset or a
    /// protected branch; the others are the repository's.
    Blocked,
    /// The push failed, for example because the deploy key is not added yet.
    Failed,
    /// The forge cannot push to this mirror as configured, such as to a host it has no host
    /// key for.
    Unconfigured,
}

impl MirrorState {
    /// The state as metrics name it.
    fn name(&self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Synced => "synced",
            Self::Diverged => "diverged",
            Self::Blocked => "blocked",
            Self::Failed => "failed",
            Self::Unconfigured => "unconfigured",
        }
    }
}

/// A mirror, as `GET /-/api/tree/<repo>/-/mirrors` shows it.
#[derive(Clone, Debug, Serialize)]
pub struct MirrorStatus {
    /// The mirror's name in `mirrors`.
    pub name: String,
    /// The Git remote.
    pub url: String,
    /// The deploy key to add to the mirror with write access, as an `authorized_keys` line.
    pub public_key: String,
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
    /// When every branch and tag was last the repository's, in milliseconds since the epoch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub synced_ms: Option<u64>,
    /// Refs the mirror refused, with Git's reason.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rejected: Vec<Rejected>,
    /// What the mirror said about the last run (Git's `remote:` lines), such as which rule
    /// declined a push. At most [`REMOTE_LINES`] lines.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub remote: Vec<String>,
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
    /// What kind of refusal it was.
    pub code: RejectCode,
    /// When the mirror refused it, in milliseconds since the epoch.
    pub at_ms: u64,
    /// Git's reason, such as `non-fast-forward` or `stale info`.
    pub reason: String,
}

/// Why a mirror refused a ref.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RejectCode {
    /// The mirror has commits the repository lacks (`fetch first`).
    FetchFirst,
    /// The update is not a fast-forward of the mirror's commit.
    NonFastForward,
    /// The mirror does not hold the commit the push expected (`stale info`).
    StaleLease,
    /// The mirror's own rules declined it, such as a GitHub ruleset, a protected branch or a
    /// pre-receive hook.
    Declined,
    /// Any other refusal; the reason says what.
    Other,
}

impl RejectCode {
    /// Classifies a `git push --porcelain` summary such as `[rejected] (fetch first)`.
    fn of(summary: &str) -> Self {
        if summary.contains("[remote rejected]") {
            return Self::Declined;
        }
        if summary.contains("fetch first") {
            Self::FetchFirst
        } else if summary.contains("non-fast-forward") {
            Self::NonFastForward
        } else if summary.contains("stale info") {
            Self::StaleLease
        } else {
            Self::Other
        }
    }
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

/// A mirror's SSH key pair.
struct Key {
    public: String,
    private: Zeroizing<String>,
}

impl Mirrors {
    /// Mirrors keeping their keys in `secrets`, trusting GitHub's host keys and the
    /// deployment's `known_hosts` lines, keeping copies of repositories in `dir`.
    pub fn new(secrets: Arc<dyn SecretStore>, known_hosts: Vec<String>, dir: PathBuf) -> Self {
        let interval = std::env::var("TARTAN_MIRROR_INTERVAL_SECS")
            .ok()
            .and_then(|s| s.parse().ok())
            .filter(|s| *s > 0)
            .map_or(Duration::from_secs(600), Duration::from_secs);
        Self {
            secrets,
            known_hosts: GITHUB_KNOWN_HOSTS
                .iter()
                .map(|line| (*line).to_owned())
                .chain(known_hosts)
                .collect(),
            ssh: "ssh".to_owned(),
            dir,
            interval,
            repos: Mutex::default(),
            slots: Semaphore::new(PARALLEL),
            shutdown: CancellationToken::new(),
            alive: Arc::new(AtomicBool::new(true)),
        }
    }

    /// Associates a shutdown token with this mirror manager so delayed kicks and sweeps stop on
    /// graceful shutdown.
    #[must_use]
    pub fn with_shutdown(mut self, shutdown: CancellationToken) -> Self {
        self.shutdown = shutdown;
        self
    }

    /// Whether the background mirror supervisor is alive (or has not exited unexpectedly).
    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Acquire)
    }

    /// Runs `program` instead of `ssh`: tests stand in for an SSH server with it.
    #[must_use]
    pub fn with_ssh(mut self, program: impl Into<String>) -> Self {
        self.ssh = program.into();
        self
    }

    fn lock_repos(&self) -> MutexGuard<'_, HashMap<String, Arc<RepoMirrors>>> {
        self.repos.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn repo(&self, location: &GitLocation) -> Arc<RepoMirrors> {
        let repo = self
            .lock_repos()
            .entry(location.repo_id.clone())
            .or_default()
            .clone();
        *repo.lock_target() = Some(location.clone());
        repo
    }

    /// The SSH key of mirror `name` of repository `repo_id`, made the first time it is asked for.
    async fn key(&self, repo_id: &str, name: &str) -> Result<Key> {
        let secret = format!("mirrors/{repo_id}/{name}");
        let private = match self.secrets.get(&secret).await? {
            Some(private) => private,
            None => {
                // One gateway makes keys, so there is no race to settle here.
                let mut seed = Zeroizing::new([0u8; 32]);
                getrandom::fill(&mut *seed).map_err(|e| anyhow::anyhow!("no randomness: {e}"))?;
                let mut made = PrivateKey::from(ssh_key::private::Ed25519Keypair::from_seed(&seed));
                made.set_comment(format!("tartan mirror {name}"));
                let pem = made.to_openssh(LineEnding::LF)?;
                self.secrets.put(&secret, pem.as_bytes()).await?;
                Zeroizing::new(pem.as_bytes().to_vec())
            }
        };
        let private = std::str::from_utf8(&private).context("the mirror key is not text")?;
        let public = PrivateKey::from_openssh(private)
            .context("the mirror key does not parse")?
            .public_key()
            .to_openssh()?;
        Ok(Key {
            public,
            private: Zeroizing::new(private.to_owned()),
        })
    }

    /// Reads the existing public key for mirror `name` without creating a new secret in storage.
    async fn existing_public_key(&self, repo_id: &str, name: &str) -> Result<Option<String>> {
        let secret = format!("mirrors/{repo_id}/{name}");
        let Some(private) = self.secrets.get(&secret).await? else {
            return Ok(None);
        };
        let private = std::str::from_utf8(&private).context("the mirror key is not text")?;
        let public = PrivateKey::from_openssh(private)
            .context("the mirror key does not parse")?
            .public_key()
            .to_openssh()?;
        Ok(Some(public))
    }

    /// The `known_hosts` lines for the host of `url`; empty when the forge does not know it.
    fn hosts_for(&self, url: &str) -> Vec<&str> {
        let Some(host) = known_hosts_name(url) else {
            return Vec::new();
        };
        self.known_hosts
            .iter()
            .filter(|line| {
                line.split_whitespace()
                    .next()
                    .is_some_and(|hosts| hosts.split(',').any(|h| h == host))
            })
            .map(String::as_str)
            .collect()
    }

    /// Starts the sweeps: once shortly after startup, then every interval, stopping cleanly
    /// when `shutdown` fires.
    pub fn start(state: GatewayState, shutdown: CancellationToken) -> tokio::task::JoinHandle<()> {
        let alive = state.mirrors.alive.clone();
        alive.store(true, Ordering::Release);
        tokio::spawn(async move {
            struct AliveGuard {
                alive: Arc<AtomicBool>,
                shutdown: CancellationToken,
            }
            impl Drop for AliveGuard {
                fn drop(&mut self) {
                    if !self.shutdown.is_cancelled() {
                        self.alive.store(false, Ordering::Release);
                    }
                }
            }
            let _guard = AliveGuard {
                alive,
                shutdown: shutdown.clone(),
            };
            tokio::select! {
                () = shutdown.cancelled() => return,
                () = tokio::time::sleep(FIRST_SWEEP) => {}
            }
            loop {
                if shutdown.is_cancelled() {
                    return;
                }
                if let Err(error) = sweep(&state, &shutdown).await {
                    tracing::warn!(error = format!("{error:#}"), "mirror sweep failed");
                }
                tokio::select! {
                    () = shutdown.cancelled() => return,
                    () = tokio::time::sleep(state.mirrors.interval) => {}
                }
            }
        })
    }

    /// Records ref updates the Git host reported for `location` and mirrors it.
    pub(crate) fn pushed(
        state: &GatewayState,
        location: GitLocation,
        updates: impl IntoIterator<Item = (String, String)>,
    ) {
        if state.mirrors.shutdown.is_cancelled() {
            return;
        }
        let repo = state.mirrors.repo(&location);
        let mut config = false;
        {
            let mut work = repo.lock_work();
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
            let shutdown = state.mirrors.shutdown.clone();
            tokio::spawn(async move {
                tokio::select! {
                    () = shutdown.cancelled() => return,
                    () = tokio::time::sleep(AFTER_CONFIG) => {}
                }
                kick(state, repo);
            });
        }
    }

    fn statuses(&self, repo_id: &str) -> Option<BTreeMap<String, MirrorStatus>> {
        let repo = self.lock_repos().get(repo_id)?.clone();
        let status = repo.lock_status().clone();
        Some(status)
    }
}

/// Runs `repo`'s mirroring, or queues one more run if it is running.
fn kick(state: GatewayState, repo: Arc<RepoMirrors>) {
    if state.mirrors.shutdown.is_cancelled() {
        return;
    }
    {
        let mut work = repo.lock_work();
        if work.running {
            work.again = true;
            return;
        }
        work.running = true;
    }
    tokio::spawn(run_repo_loop(state, repo));
}

async fn run_repo_loop(state: GatewayState, repo: Arc<RepoMirrors>) {
    let mut guard = RunningGuard::new(repo.clone());
    loop {
        if state.mirrors.shutdown.is_cancelled() {
            let mut work = repo.lock_work();
            work.running = false;
            guard.disarm();
            break;
        }
        let leases = std::mem::take(&mut repo.lock_work().leases);
        let queued = Instant::now();
        let retry = {
            let _slot = tokio::select! {
                () = state.mirrors.shutdown.cancelled() => {
                    let mut work = repo.lock_work();
                    for (name, old) in leases {
                        work.leases.entry(name).or_insert(old);
                    }
                    work.running = false;
                    guard.disarm();
                    break;
                }
                permit = state.mirrors.slots.acquire() => permit,
            };
            tartan_telemetry::metrics()
                .mirror_queue_wait
                .record(queued.elapsed().as_secs_f64(), &[]);
            let span = tracing::info_span!(
                "mirror.sync",
                repo_id = tracing::field::Empty,
                lease_count = leases.len(),
                outcome = tracing::field::Empty,
                otel.status_code = tracing::field::Empty,
                error.message = tracing::field::Empty,
            );
            let syncing = Operation::new(SYNC, span).run(sync(&state, &repo, &leases));
            match syncing.await {
                Ok(retry) => retry,
                Err(error) => {
                    tracing::warn!(error = format!("{error:#}"), "mirroring failed");
                    true
                }
            }
        };
        let mut work = repo.lock_work();
        if retry {
            // Nothing reached the mirrors: keep the earlier leases.
            for (name, old) in leases {
                work.leases.entry(name).or_insert(old);
            }
        }
        if work.again && !state.mirrors.shutdown.is_cancelled() {
            work.again = false;
            continue;
        }
        work.running = false;
        guard.disarm();
        break;
    }
}

/// Looks at every repository in the tree with bounded task concurrency.
async fn sweep(state: &GatewayState, shutdown: &CancellationToken) -> Result<()> {
    let root = state.tree.root_id(&state.client).await?;
    let mut groups = vec![(root, None)];
    let mut in_flight: JoinSet<()> = JoinSet::new();
    while let Some((id, pool)) = groups.pop() {
        if shutdown.is_cancelled() {
            break;
        }
        let children: Vec<NodeInfo> = group_handle(&state.client, &id, pool)?
            .send(ListChildren {})
            .await?;
        for child in children {
            if shutdown.is_cancelled() {
                break;
            }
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
                    let repo = state.mirrors.repo(&location);
                    let claimed = {
                        let mut work = repo.lock_work();
                        if work.running {
                            work.again = true;
                            false
                        } else {
                            work.running = true;
                            true
                        }
                    };
                    if !claimed {
                        continue;
                    }
                    while in_flight.len() >= PARALLEL {
                        tokio::select! {
                            () = shutdown.cancelled() => {
                                repo.lock_work().running = false;
                                return Ok(());
                            }
                            _ = in_flight.join_next() => {}
                        }
                    }
                    in_flight.spawn(run_repo_loop(state.clone(), repo));
                }
            }
        }
    }
    while in_flight.join_next().await.is_some() {}
    Ok(())
}

/// One run: fetch from the Git host, push to every mirror. Answers whether the leases should
/// be kept for another run because no mirror was reached.
async fn sync(
    state: &GatewayState,
    repo: &RepoMirrors,
    leases: &BTreeMap<String, String>,
) -> Result<bool> {
    let Some(target) = repo.lock_target().clone() else {
        return Ok(false);
    };
    tracing::Span::current().record("repo_id", target.repo_id.as_str());
    let mirrors = repo_handle(&state.client, &target.repo_id, target.pool.clone())?
        .send(RepoMirrorsQuery {})
        .await?;
    // Forget mirrors the configuration no longer lists.
    repo.lock_status()
        .retain(|name, _| mirrors.contains_key(name));
    repo.lock_confirmed()
        .retain(|name, _| mirrors.contains_key(name));
    if mirrors.is_empty() {
        return Ok(false);
    }
    let mut usable = Vec::new();
    for (name, mirror) in &mirrors {
        let key = match state.mirrors.key(&target.repo_id, name).await {
            Ok(key) => key,
            Err(error) => {
                let detail =
                    format!("The forge could not make or read this mirror's key: {error:#}");
                record(
                    repo,
                    name,
                    mirror,
                    "",
                    MirrorState::Failed,
                    Pushed::default(),
                    Some(detail),
                );
                continue;
            }
        };
        let hosts = state.mirrors.hosts_for(&mirror.url);
        if hosts.is_empty() {
            let detail = format!(
                "The forge has no SSH host key for {}: the deployment can add one under mirrors: known_hosts.",
                known_hosts_name(&mirror.url).unwrap_or_default()
            );
            record(
                repo,
                name,
                mirror,
                &key.public,
                MirrorState::Unconfigured,
                Pushed::default(),
                Some(detail),
            );
            continue;
        }
        {
            let mut status = repo.lock_status();
            status
                .entry(name.clone())
                .or_insert_with(|| status_of(name, mirror, &key.public, MirrorState::Pending));
        }
        let hosts = hosts.join("\n");
        usable.push((name, mirror, key, hosts));
    }
    if usable.is_empty() {
        return Ok(false);
    }

    let copy = Copy::open(&state.mirrors.dir, &target.repo_id).await?;
    if let Err(error) = step(SYNC, "fetch", copy.fetch(&target.location)).await {
        let detail = format!("Could not read the repository: {error:#}");
        for (name, mirror, key, _) in &usable {
            record(
                repo,
                name,
                mirror,
                &key.public,
                MirrorState::Failed,
                Pushed::default(),
                Some(detail.clone()),
            );
        }
        return Ok(true);
    }
    let refs = copy.refs().await?;
    let mut reached = false;
    for (name, mirror, key, hosts) in usable {
        let ssh = match Ssh::new(&state.mirrors.ssh, &key.private, &hosts) {
            Ok(ssh) => ssh,
            Err(error) => {
                record(
                    repo,
                    name,
                    mirror,
                    &key.public,
                    MirrorState::Failed,
                    Pushed::default(),
                    Some(format!("{error:#}")),
                );
                continue;
            }
        };
        let remote = if mirror.prune && !mirror.force {
            match step(SYNC, "list_remote", copy.remote_refs(&mirror.url, &ssh)).await {
                Ok(remote) => Some(remote),
                Err(error) => {
                    record(
                        repo,
                        name,
                        mirror,
                        &key.public,
                        MirrorState::Failed,
                        Pushed::default(),
                        Some(explain(&error)),
                    );
                    continue;
                }
            }
        } else {
            None
        };
        let confirmed = repo.lock_confirmed().get(name).cloned().unwrap_or_default();
        let leases = lease_for(leases, &confirmed);
        let plan = plan(mirror, &refs, &leases, remote.as_ref());
        match step(
            SYNC,
            "push",
            push_falling_back(&copy, &mirror.url, &ssh, &plan),
        )
        .await
        {
            Ok(pushed) => {
                reached = true;
                {
                    let mut all = repo.lock_confirmed();
                    let seen = all.entry(name.clone()).or_default();
                    for to in &pushed.confirmed {
                        if let Some(sha) = refs.get(to) {
                            seen.insert(to.clone(), sha.clone());
                        }
                    }
                    for to in &pushed.deleted {
                        seen.remove(to);
                    }
                }
                let (state, detail) = pushed.state();
                record(repo, name, mirror, &key.public, state, pushed, detail);
            }
            Err(error) => record(
                repo,
                name,
                mirror,
                &key.public,
                MirrorState::Failed,
                Pushed::default(),
                Some(explain(&error)),
            ),
        }
    }
    Ok(!reached)
}

/// The leases to push with: what the mirror last confirmed for a ref, or else the commit the
/// repository had before the pushes not yet mirrored.
fn lease_for(
    pending: &BTreeMap<String, String>,
    confirmed: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let mut leases = pending.clone();
    for (name, sha) in confirmed {
        if let Some(lease) = leases.get_mut(name) {
            lease.clone_from(sha);
        }
    }
    leases
}

/// Pushes `plan`, then pushes again without a lease every update refused only because the
/// mirror did not hold the leased commit. The mirror takes those only as fast-forwards, so a
/// mirror that was behind catches up and one with commits of its own is still reported.
/// Deletions are never retried without their lease.
///
/// A mirror can decline a whole push for one ref (GitHub's rules do), so when more than one
/// ref was declined, each is pushed again on its own, keeping its lease: the refs the mirror's
/// rules accept go through and only the one that breaks them stays declined.
async fn push_falling_back(copy: &Copy, url: &str, ssh: &Ssh, plan: &Plan) -> Result<Pushed> {
    let mut pushed = copy.push(url, ssh, plan).await?;
    let retry = stale_updates(plan, &pushed);
    if !retry.refspecs.is_empty() {
        pushed.rejected.retain(|r| !retry.covers(&r.name));
        let again = copy.push(url, ssh, &retry).await?;
        pushed.merge(again);
    }
    let singles = declined_singly(plan, &pushed);
    if singles.is_empty() {
        return Ok(pushed);
    }
    for single in singles {
        let Some(name) = single.target() else {
            continue;
        };
        let again = copy.push(url, ssh, &single).await?;
        pushed.rejected.retain(|r| r.name != name);
        // A stale lease on its own still falls back to a fast-forward.
        let retry = stale_updates(&single, &again);
        let mut again = again;
        if !retry.refspecs.is_empty() {
            again.rejected.retain(|r| !retry.covers(&r.name));
            let last = copy.push(url, ssh, &retry).await?;
            again.merge(last);
        }
        pushed.merge(again);
    }
    Ok(pushed)
}

/// When the mirror declined more than one ref of `plan`, one plan per declined ref (with its
/// lease), at most [`SINGLE_PUSHES`].
fn declined_singly(plan: &Plan, pushed: &Pushed) -> Vec<Plan> {
    let declined: BTreeSet<&str> = pushed
        .rejected
        .iter()
        .filter(|r| r.code == RejectCode::Declined)
        .map(|r| r.name.as_str())
        .collect();
    if declined.len() < 2 || plan.options.iter().any(|opt| opt == "--prune") {
        return Vec::new();
    }
    plan.refspecs
        .iter()
        .filter_map(|spec| {
            let (_, to) = spec.split_once(':')?;
            if !declined.contains(to) {
                return None;
            }
            let lease = format!("--force-with-lease={to}:");
            Some(Plan {
                options: plan
                    .options
                    .iter()
                    .filter(|opt| opt.starts_with(&lease))
                    .cloned()
                    .collect(),
                refspecs: vec![spec.clone()],
            })
        })
        .take(SINGLE_PUSHES)
        .collect()
}

/// The updates in `plan` that `pushed` refused as stale, as a plan without leases.
fn stale_updates(plan: &Plan, pushed: &Pushed) -> Plan {
    let stale: BTreeSet<&str> = pushed
        .rejected
        .iter()
        .filter(|r| r.code == RejectCode::StaleLease)
        .map(|r| r.name.as_str())
        .collect();
    Plan {
        options: Vec::new(),
        refspecs: plan
            .refspecs
            .iter()
            .filter(|spec| {
                spec.split_once(':')
                    .is_some_and(|(from, to)| !from.is_empty() && stale.contains(to))
            })
            .cloned()
            .collect(),
    }
}

/// A failed push's reason, with what to do when the deploy key is missing.
fn explain(error: &anyhow::Error) -> String {
    let message = format!("{error:#}");
    if message.contains("Permission denied") || message.contains("publickey") {
        format!("{message}. Add the public key to the mirror as a deploy key with write access.")
    } else {
        message
    }
}

/// The SSH command a push runs: the mirror's key, its host keys only, never a prompt.
/// Overwrites the temporary key file before dropping so private key bytes are not left on disk.
struct Ssh {
    dir: tempfile::TempDir,
    key_len: usize,
    program: String,
}

impl Ssh {
    fn new(program: &str, private: &str, known_hosts: &str) -> Result<Self> {
        use std::io::Write as _;
        use std::os::unix::fs::OpenOptionsExt as _;
        let dir = tempfile::Builder::new()
            .prefix("tartan-mirror-ssh-")
            .tempdir()?;
        let mut key = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(dir.path().join("key"))?;
        key.write_all(private.as_bytes())?;
        key.flush()?;
        std::fs::write(dir.path().join("known_hosts"), format!("{known_hosts}\n"))?;
        Ok(Self {
            dir,
            key_len: private.len(),
            program: program.to_owned(),
        })
    }

    /// `GIT_SSH_COMMAND`: Git runs it with the shell, so every path is quoted.
    fn command(&self) -> String {
        let quote = |path: &std::path::Path| {
            format!("'{}'", path.display().to_string().replace('\'', r"'\''"))
        };
        format!(
            "{} -F /dev/null -i {} -o IdentitiesOnly=yes -o IdentityAgent=none -o UserKnownHostsFile={} -o GlobalKnownHostsFile=/dev/null -o StrictHostKeyChecking=yes -o BatchMode=yes -o ConnectTimeout=30",
            quote(std::path::Path::new(&self.program)),
            quote(&self.dir.path().join("key")),
            quote(&self.dir.path().join("known_hosts")),
        )
    }
}

impl Drop for Ssh {
    fn drop(&mut self) {
        use std::io::Write as _;
        let key_path = self.dir.path().join("key");
        if let Ok(mut file) = std::fs::OpenOptions::new().write(true).open(&key_path) {
            let zeros = vec![0u8; self.key_len];
            let _ = file.write_all(&zeros);
            let _ = file.flush();
            let _ = file.set_len(0);
        }
        let _ = std::fs::remove_file(&key_path);
    }
}

fn status_of(name: &str, mirror: &Mirror, public_key: &str, state: MirrorState) -> MirrorStatus {
    MirrorStatus {
        name: name.to_owned(),
        url: mirror.url.clone(),
        public_key: public_key.to_owned(),
        force: mirror.force,
        prune: mirror.prune,
        state,
        at_ms: None,
        synced_ms: None,
        updated: 0,
        rejected: Vec::new(),
        remote: Vec::new(),
        detail: None,
    }
}

fn record(
    repo: &RepoMirrors,
    name: &str,
    mirror: &Mirror,
    public_key: &str,
    state: MirrorState,
    pushed: Pushed,
    detail: Option<String>,
) {
    tartan_telemetry::metrics().record_mirror_result(state.name());
    if matches!(
        state,
        MirrorState::Failed | MirrorState::Diverged | MirrorState::Blocked
    ) {
        tracing::warn!(
            mirror = name,
            ?state,
            ?detail,
            rejected = pushed.rejected.len(),
            "mirror not in step"
        );
    }
    let now = now_ms();
    let mut all = repo.lock_status();
    let synced_ms = if state == MirrorState::Synced {
        Some(now)
    } else {
        all.get(name).and_then(|before| before.synced_ms)
    };
    let mut status = status_of(name, mirror, public_key, state);
    status.at_ms = Some(now);
    status.synced_ms = synced_ms;
    status.updated = pushed.updated;
    status.rejected = pushed.rejected;
    for rejected in &mut status.rejected {
        rejected.at_ms = now;
    }
    status.remote = pushed.remote;
    status.detail = detail;
    all.insert(name.to_owned(), status);
}

/// What to push to one mirror: `--force-with-lease` options and refspecs.
#[derive(Debug, Default, PartialEq, Eq)]
struct Plan {
    options: Vec<String>,
    refspecs: Vec<String>,
}

impl Plan {
    /// The ref a one-refspec plan pushes to.
    fn target(&self) -> Option<String> {
        match self.refspecs.as_slice() {
            [only] => only.split_once(':').map(|(_, to)| to.to_owned()),
            _ => None,
        }
    }

    /// Whether one of the refspecs pushes to `name`.
    fn covers(&self, name: &str) -> bool {
        self.refspecs
            .iter()
            .any(|spec| spec.split_once(':').is_some_and(|(_, to)| to == name))
    }

    /// Splits a plan into bounded `git push` batches so large ref lists never hit `E2BIG`,
    /// preserving each ref's matching `--force-with-lease` option in its batch.
    fn batches(&self) -> Vec<Plan> {
        if self.refspecs.is_empty() {
            return Vec::new();
        }
        if self.options.iter().any(|opt| opt == "--prune")
            || (self.refspecs.len() <= PUSH_BATCH_REFS
                && self
                    .options
                    .iter()
                    .chain(&self.refspecs)
                    .map(|s| s.len() + 1)
                    .sum::<usize>()
                    <= PUSH_BATCH_BYTES)
        {
            return vec![Plan {
                options: self.options.clone(),
                refspecs: self.refspecs.clone(),
            }];
        }
        let mut lease_by_ref: HashMap<&str, &str> = HashMap::new();
        let mut global_options = Vec::new();
        for opt in &self.options {
            if let Some(rest) = opt.strip_prefix("--force-with-lease=")
                && let Some((ref_name, _)) = rest.rsplit_once(':')
            {
                lease_by_ref.insert(ref_name, opt.as_str());
            } else {
                global_options.push(opt.clone());
            }
        }
        let mut batches = Vec::new();
        let mut current = Plan {
            options: global_options.clone(),
            refspecs: Vec::new(),
        };
        let mut current_bytes: usize = global_options.iter().map(|s| s.len() + 1).sum();
        for refspec in &self.refspecs {
            let target_ref = refspec
                .split_once(':')
                .map_or(refspec.as_str(), |(_, to)| to);
            let lease_opt = lease_by_ref.get(target_ref).copied();
            let add_bytes = refspec.len() + 1 + lease_opt.map_or(0, |o| o.len() + 1);
            if !current.refspecs.is_empty()
                && (current.refspecs.len() >= PUSH_BATCH_REFS
                    || current_bytes + add_bytes > PUSH_BATCH_BYTES)
            {
                batches.push(current);
                current = Plan {
                    options: global_options.clone(),
                    refspecs: Vec::new(),
                };
                current_bytes = global_options.iter().map(|s| s.len() + 1).sum();
            }
            if let Some(opt) = lease_opt {
                current.options.push(opt.to_owned());
            }
            current.refspecs.push(refspec.clone());
            current_bytes += add_bytes;
        }
        if !current.refspecs.is_empty() {
            batches.push(current);
        }
        batches
    }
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
    /// Refs the mirror now holds as the repository has them, changed or already up to date.
    confirmed: Vec<String>,
    /// Refs deleted on the mirror.
    deleted: Vec<String>,
    /// The mirror's `remote:` lines.
    remote: Vec<String>,
}

impl Pushed {
    fn merge(&mut self, other: Pushed) {
        self.updated += other.updated;
        self.rejected.extend(other.rejected);
        self.confirmed.extend(other.confirmed);
        self.deleted.extend(other.deleted);
        for line in other.remote {
            if self.remote.len() < REMOTE_LINES && !self.remote.contains(&line) {
                self.remote.push(line);
            }
        }
    }

    /// The mirror's state after this push, and what to do about it.
    fn state(&self) -> (MirrorState, Option<String>) {
        if self.rejected.is_empty() {
            (MirrorState::Synced, None)
        } else if self.rejected.iter().any(|r| r.code == RejectCode::Declined) {
            (
                MirrorState::Blocked,
                Some(
                    "The mirror's own rules declined the push, such as a GitHub ruleset or a protected branch. Let this deploy key bypass them, or relax them."
                        .to_owned(),
                ),
            )
        } else {
            (MirrorState::Diverged, None)
        }
    }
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
        let summary = summary.unwrap_or_default().trim();
        match flag {
            " " | "+" | "*" => {
                pushed.updated += 1;
                pushed.confirmed.push(to.to_owned());
            }
            "=" => pushed.confirmed.push(to.to_owned()),
            "-" => {
                pushed.updated += 1;
                pushed.deleted.push(to.to_owned());
            }
            "!" => pushed.rejected.push(Rejected {
                name: to.to_owned(),
                code: RejectCode::of(summary),
                at_ms: 0,
                reason: summary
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

/// What the mirror said during a push: Git's `remote:` lines, without colours or blank lines,
/// at most [`REMOTE_LINES`] of at most [`REMOTE_LINE_CHARS`] characters each.
fn remote_lines(stderr: &[u8]) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for line in String::from_utf8_lossy(stderr).lines() {
        let Some(rest) = line.trim_start().strip_prefix("remote:") else {
            continue;
        };
        let clean: String = strip_ansi(rest)
            .trim()
            .chars()
            .take(REMOTE_LINE_CHARS)
            .collect();
        if clean.is_empty() || clean.chars().all(|c| c == '-' || c == '—') {
            continue;
        }
        if lines.len() == REMOTE_LINES {
            break;
        }
        lines.push(clean);
    }
    lines
}

/// `text` without ANSI escape sequences or other control characters.
fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for next in chars.by_ref() {
                    if next.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            continue;
        }
        if !c.is_control() || c == '\t' {
            out.push(c);
        }
    }
    out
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

    /// A Git command that talks to a mirror over `ssh`, and only over SSH.
    fn git_ssh(&self, ssh: &Ssh) -> tokio::process::Command {
        let mut git = self.git(&[]);
        git.env("GIT_SSH_COMMAND", ssh.command())
            .env("GIT_SSH_VARIANT", "ssh")
            .env("GIT_ALLOW_PROTOCOL", "ssh");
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
        if url.starts_with("http://") {
            fetch.env("GIT_ALLOW_PROTOCOL", "http");
        }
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
    async fn remote_refs(&self, url: &str, ssh: &Ssh) -> Result<BTreeSet<String>> {
        let mut list = self.git_ssh(ssh);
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

    async fn push(&self, url: &str, ssh: &Ssh, plan: &Plan) -> Result<Pushed> {
        let batches = plan.batches();
        if batches.is_empty() {
            return Ok(Pushed::default());
        }
        let mut total = Pushed::default();
        for batch in batches {
            let mut push = self.git_ssh(ssh);
            push.args(["push", "--porcelain", "--no-verify"])
                .args(&batch.options)
                .args(["--", url])
                .args(&batch.refspecs);
            let output = tokio::time::timeout(TRANSFER_TIMEOUT, push.output())
                .await
                .context("the push took too long")?
                .context("run git to push to the mirror")?;
            let mut pushed = porcelain(&String::from_utf8_lossy(&output.stdout));
            pushed.remote = remote_lines(&output.stderr);
            if !output.status.success() && pushed.rejected.is_empty() {
                anyhow::bail!(
                    "git could not push to the mirror: {}",
                    reason(&output.stderr)
                );
            }
            total.merge(pushed);
        }
        Ok(total)
    }
}

/// `GET /-/api/tree/<repo>/-/mirrors`: the repository's mirrors, the deploy key (if already
/// provisioned) to add to each, and how each fared last. Never creates SSH keys in storage on
/// `GET`.
#[tracing::instrument(name = "mirror.status", skip(state, repo), fields(repo_id = %repo.id))]
pub(crate) async fn status(
    state: &GatewayState,
    repo: &NodeInfo,
) -> Result<Json<Vec<MirrorStatus>>, ApiError> {
    let mirrors = repo_handle(&state.client, &repo.id, repo.pool.clone())?
        .send(RepoMirrorsQuery {})
        .await?;
    let known = state.mirrors.statuses(&repo.id).unwrap_or_default();
    let mut listed = Vec::new();
    for (name, mirror) in &mirrors {
        if let Some(status) = known.get(name)
            && status.url == mirror.url
        {
            listed.push(status.clone());
            continue;
        }
        let public_key = state
            .mirrors
            .existing_public_key(&repo.id, name)
            .await
            .map_err(ApiError::Unavailable)?
            .unwrap_or_default();
        listed.push(status_of(name, mirror, &public_key, MirrorState::Pending));
    }
    Ok(Json(listed))
}

/// `POST /-/api/tree/<repo>/-/mirrors/<name>/key`: provisions the SSH deploy key for a
/// configured mirror (or returns the existing one) and answers with its updated [`MirrorStatus`].
#[tracing::instrument(
    name = "mirror.provision_key",
    skip(state, repo),
    fields(repo_id = %repo.id, mirror = %name)
)]
pub(crate) async fn provision_key(
    state: &GatewayState,
    repo: &NodeInfo,
    name: &str,
) -> Result<Json<MirrorStatus>, ApiError> {
    let mirrors = repo_handle(&state.client, &repo.id, repo.pool.clone())?
        .send(RepoMirrorsQuery {})
        .await?;
    let Some(mirror) = mirrors.get(name) else {
        return Err(ApiError::NotFound(format!("mirror {name}")));
    };
    let key = state
        .mirrors
        .key(&repo.id, name)
        .await
        .map_err(ApiError::Unavailable)?;

    let status = state
        .mirrors
        .statuses(&repo.id)
        .and_then(|known| known.get(name).cloned())
        .filter(|existing| existing.url == mirror.url)
        .map(|mut existing| {
            existing.public_key.clone_from(&key.public);
            existing
        })
        .unwrap_or_else(|| status_of(name, mirror, &key.public, MirrorState::Pending));

    if let Some(repo_mirrors) = state.mirrors.lock_repos().get(&repo.id).cloned() {
        let mut statuses = repo_mirrors.lock_status();
        if let Some(existing) = statuses.get_mut(name)
            && existing.url == mirror.url
        {
            existing.public_key.clone_from(&key.public);
        }
    }

    Ok(Json(status))
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "1111111111111111111111111111111111111111";
    const B: &str = "2222222222222222222222222222222222222222";
    const ZERO: &str = "0000000000000000000000000000000000000000";

    fn mirror(force: bool, prune: bool) -> Mirror {
        Mirror {
            url: "git@github.com:acme/web.git".into(),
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
            "!\trefs/heads/y:refs/heads/y\t[rejected] (fetch first)\n",
            "!\trefs/heads/z:refs/heads/z\t[remote rejected] (push declined due to repository rule violations)\n",
            "Done\n",
        ));
        assert_eq!(pushed.updated, 3);
        assert_eq!(
            pushed.confirmed,
            ["refs/heads/main", "refs/heads/same", "refs/heads/new"]
        );
        assert_eq!(pushed.deleted, ["refs/heads/gone"]);
        assert_eq!(
            pushed.rejected,
            [
                Rejected {
                    name: "refs/heads/dev".into(),
                    code: RejectCode::NonFastForward,
                    at_ms: 0,
                    reason: "non-fast-forward".into()
                },
                Rejected {
                    name: "refs/heads/x".into(),
                    code: RejectCode::StaleLease,
                    at_ms: 0,
                    reason: "stale info".into()
                },
                Rejected {
                    name: "refs/heads/y".into(),
                    code: RejectCode::FetchFirst,
                    at_ms: 0,
                    reason: "fetch first".into()
                },
                Rejected {
                    name: "refs/heads/z".into(),
                    code: RejectCode::Declined,
                    at_ms: 0,
                    reason: "push declined due to repository rule violations".into()
                },
            ]
        );
        assert_eq!(pushed.state().0, MirrorState::Blocked);
    }

    #[test]
    fn keeps_what_the_mirror_said() {
        let stderr = concat!(
            "remote: error: GH013: Repository rule violations found for refs/heads/x.\n",
            "remote: \u{1b}[1;31m- Push cannot contain secrets\u{1b}[0m\n",
            "remote:\n",
            "remote: ------\n",
            "To github.com:acme/web.git\n",
            "error: failed to push some refs\n",
        );
        assert_eq!(
            remote_lines(stderr.as_bytes()),
            [
                "error: GH013: Repository rule violations found for refs/heads/x.",
                "- Push cannot contain secrets",
            ]
        );
        let many = "remote: line\n".repeat(REMOTE_LINES + 5);
        assert_eq!(remote_lines(many.as_bytes()).len(), REMOTE_LINES);
    }

    #[test]
    fn a_wholesale_decline_is_pushed_again_ref_by_ref_with_leases() {
        let refs = map(&[("refs/heads/main", B), ("refs/heads/bad", B)]);
        let leases = map(&[("refs/heads/main", A)]);
        let plan = plan(&mirror(false, false), &refs, &leases, None);
        let pushed = porcelain(concat!(
            "!\trefs/heads/bad:refs/heads/bad\t[remote rejected] (push declined due to repository rule violations)\n",
            "!\trefs/heads/main:refs/heads/main\t[remote rejected] (push declined due to repository rule violations)\n",
        ));
        let singles = declined_singly(&plan, &pushed);
        assert_eq!(
            singles,
            [
                Plan {
                    options: Vec::new(),
                    refspecs: vec!["refs/heads/bad:refs/heads/bad".into()],
                },
                Plan {
                    options: vec![format!("--force-with-lease=refs/heads/main:{A}")],
                    refspecs: vec!["refs/heads/main:refs/heads/main".into()],
                },
            ]
        );
        assert_eq!(singles[1].target().as_deref(), Some("refs/heads/main"));
        // One declined ref is already alone.
        let one = porcelain(
            "!\trefs/heads/bad:refs/heads/bad\t[remote rejected] (push declined due to repository rule violations)\n",
        );
        assert!(declined_singly(&plan, &one).is_empty());
    }

    #[test]
    fn refusals_without_rules_are_divergence() {
        let pushed = porcelain("!\trefs/heads/main:refs/heads/main\t[rejected] (fetch first)\n");
        assert_eq!(pushed.state(), (MirrorState::Diverged, None));
        assert_eq!(porcelain("").state(), (MirrorState::Synced, None));
    }

    #[test]
    fn leases_prefer_what_the_mirror_confirmed() {
        let pending = map(&[("refs/heads/main", A), ("refs/heads/new", ZERO)]);
        let confirmed = map(&[("refs/heads/main", B), ("refs/heads/other", B)]);
        assert_eq!(
            lease_for(&pending, &confirmed),
            map(&[("refs/heads/main", B), ("refs/heads/new", ZERO)])
        );
    }

    #[test]
    fn stale_updates_are_pushed_again_without_a_lease_but_deletions_are_not() {
        // Tartan's main was rebased onto the mirror's: the lease is Tartan's old commit, which
        // the mirror never had, so the fast-forward is refused as stale.
        let refs = map(&[("refs/heads/main", B), ("refs/heads/dev", B)]);
        let leases = map(&[
            ("refs/heads/main", A),
            ("refs/heads/dev", A),
            ("refs/heads/gone", A),
        ]);
        let plan = plan(&mirror(false, false), &refs, &leases, None);
        let pushed = porcelain(concat!(
            "!\trefs/heads/main:refs/heads/main\t[rejected] (stale info)\n",
            "!\trefs/heads/dev:refs/heads/dev\t[rejected] (fetch first)\n",
            "!\t:refs/heads/gone\t[rejected] (stale info)\n",
        ));
        let retry = stale_updates(&plan, &pushed);
        assert!(retry.options.is_empty());
        assert_eq!(retry.refspecs, ["refs/heads/main:refs/heads/main"]);
        assert!(retry.covers("refs/heads/main"));
        assert!(!retry.covers("refs/heads/gone"));
    }

    #[test]
    fn large_plans_batch_refspecs_with_matching_leases() {
        let mut refs = BTreeMap::new();
        let mut leases = BTreeMap::new();
        for i in 0..550 {
            let name = format!("refs/heads/branch-{i:04}");
            refs.insert(name.clone(), B.to_owned());
            if i % 2 == 0 {
                leases.insert(name, A.to_owned());
            }
        }
        let plan = plan(&mirror(false, false), &refs, &leases, None);
        let batches = plan.batches();
        assert!(
            batches.len() >= 3,
            "expected >=3 batches, got {}",
            batches.len()
        );
        let mut seen_refs = BTreeSet::new();
        for batch in &batches {
            assert!(batch.refspecs.len() <= PUSH_BATCH_REFS);
            let total_bytes: usize = batch
                .options
                .iter()
                .chain(&batch.refspecs)
                .map(|s| s.len() + 1)
                .sum();
            assert!(total_bytes <= PUSH_BATCH_BYTES);
            for refspec in &batch.refspecs {
                let target = refspec.split_once(':').expect("colon").1;
                seen_refs.insert(target.to_owned());
                let expected_opt = format!("--force-with-lease={target}:{A}");
                assert_eq!(
                    batch.options.contains(&expected_opt),
                    leases.contains_key(target)
                );
            }
        }
        assert_eq!(seen_refs.len(), 550);
    }

    #[test]
    fn running_guard_resets_running_flag_on_drop() {
        let repo = Arc::new(RepoMirrors::default());
        repo.lock_work().running = true;
        {
            let _guard = RunningGuard::new(repo.clone());
            assert!(repo.lock_work().running);
        }
        assert!(!repo.lock_work().running);
    }

    #[tokio::test]
    async fn existing_public_key_is_read_only_and_key_provisioning_is_idempotent() {
        let mirrors = Mirrors::default();
        assert!(
            mirrors
                .existing_public_key("repo-1", "github")
                .await
                .expect("read missing")
                .is_none(),
            "reading an unprovisioned mirror must not create a key"
        );
        assert!(
            mirrors
                .secrets
                .get("mirrors/repo-1/github")
                .await
                .expect("secret lookup")
                .is_none(),
            "secret store must remain empty after existing_public_key"
        );

        let first = mirrors.key("repo-1", "github").await.expect("provision");
        assert!(first.public.starts_with("ssh-ed25519 "), "{}", first.public);
        let second = mirrors.key("repo-1", "github").await.expect("idempotent");
        assert_eq!(first.public, second.public);
        assert_eq!(
            mirrors
                .existing_public_key("repo-1", "github")
                .await
                .expect("read provisioned")
                .as_deref(),
            Some(first.public.as_str())
        );
    }
}
