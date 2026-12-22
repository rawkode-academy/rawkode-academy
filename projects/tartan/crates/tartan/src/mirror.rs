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
use tartan_config::mirrors::{Mirror, known_hosts_name};
use tartan_forge::{
    GitLocation, ListChildren, NodeInfo, NodeKind, RepoMirrorsQuery, group_handle, repo_handle,
};
use tartan_telemetry::{Operation, step};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

use crate::ApiError;
use crate::gateway::GatewayState;
use crate::push::{
    Copy, KNOWN_HOSTS, Plan, Prune, Pushed, RejectCode, Rejected, Ssh, explain, hosts_for, is_zero,
    make_key, mirrored, public_key, push_falling_back,
};
use crate::secrets::SecretStore;
use zeroize::Zeroizing;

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

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// A mirror's SSH key pair.
struct Key {
    public: String,
    private: Zeroizing<String>,
}

impl Mirrors {
    /// Mirrors keeping their keys in `secrets`, trusting the host keys of the
    /// public forges and the
    /// deployment's `known_hosts` lines, keeping copies of repositories in `dir`.
    pub fn new(secrets: Arc<dyn SecretStore>, known_hosts: Vec<String>, dir: PathBuf) -> Self {
        let interval = std::env::var("TARTAN_MIRROR_INTERVAL_SECS")
            .ok()
            .and_then(|s| s.parse().ok())
            .filter(|s| *s > 0)
            .map_or(Duration::from_secs(600), Duration::from_secs);
        Self {
            secrets,
            known_hosts: KNOWN_HOSTS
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
                let pem = make_key(&format!("tartan mirror {name}"))?;
                self.secrets.put(&secret, pem.as_bytes()).await?;
                Zeroizing::new(pem.as_bytes().to_vec())
            }
        };
        let private = std::str::from_utf8(&private).context("the mirror key is not text")?;
        let public = public_key(private)?;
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
        let public = public_key(private)?;
        Ok(Some(public))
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
        let hosts = hosts_for(&state.mirrors.known_hosts, &mirror.url);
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
                let (state, detail) = state_after(&pushed);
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

/// Plans the push of `refs` (name to commit) to `mirror`. `remote` is the mirror's refs, read
/// only when it prunes without forcing.
fn plan(
    mirror: &Mirror,
    refs: &BTreeMap<String, String>,
    leases: &BTreeMap<String, String>,
    remote: Option<&BTreeSet<String>>,
) -> Plan {
    if mirror.force {
        return Plan::forced(if mirror.prune {
            Prune::Delete
        } else {
            Prune::Keep
        });
    }
    let mut plan = Plan::leased(refs, leases);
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

/// The mirror's state after a push, and what to do about it.
fn state_after(pushed: &Pushed) -> (MirrorState, Option<String>) {
    if pushed.rejected.is_empty() {
        (MirrorState::Synced, None)
    } else if pushed
        .rejected
        .iter()
        .any(|r| r.code == RejectCode::Declined)
    {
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
                format!("--force-with-lease=refs/heads/gone:{A}"),
                format!("--force-with-lease=refs/heads/main:{A}"),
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
    fn refusals_without_rules_are_divergence() {
        let refused = |code| Pushed {
            rejected: vec![Rejected {
                name: "refs/heads/main".into(),
                code,
                at_ms: 0,
                reason: String::new(),
            }],
            ..Pushed::default()
        };
        assert_eq!(
            state_after(&refused(RejectCode::FetchFirst)),
            (MirrorState::Diverged, None)
        );
        assert_eq!(
            state_after(&refused(RejectCode::Declined)).0,
            MirrorState::Blocked
        );
        assert_eq!(state_after(&Pushed::default()), (MirrorState::Synced, None));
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
