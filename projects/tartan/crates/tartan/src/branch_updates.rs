//! Moves branches on the Git host for extensions: fast-forward, rebase or squash, computed in a
//! bare copy under the state directory and pushed with a lease on every ref it touches. It
//! creates their tags the same way, and brings in branches of other repositories.
//!
//! New commits are a function of the request alone, so an update run twice makes the same
//! commits and the second run sees that they landed.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use async_trait::async_trait;
use tartan_config::access::BUILDS_TRUSTED;
use tartan_config::{ConfigSource, DirEntry};
use tartan_forge::{
    BranchOutcome, BranchStrategy, BranchUpdate, BranchUpdater, CiApproval, LandingRule, PROPOSALS,
    RefusalCode, RemoteFetch, TagCreation, forwarded_pusher, git_host_forwarding_token,
    git_host_url,
};
use tokio::io::AsyncWriteExt as _;

use crate::import::git::{command, configure_protocol, git_bin, reason};

mod remote;

/// Maximum time for a fetch from or a push to the Git host.
const TRANSFER_TIMEOUT: Duration = Duration::from_secs(15 * 60);
/// Maximum time for one local Git command.
const COMMAND_TIMEOUT: Duration = Duration::from_secs(120);
/// Fetches from other repositories at a time, over all repositories.
const REMOTE_FETCHES: usize = 2;
/// Asks the Git host for refs that it does not list for everybody, such as proposals.
const ALL_REFS: &str = "--server-option=ref-view=all";
/// Conflicting files a refusal names.
const CONFLICTS_NAMED: usize = 10;

/// The [`BranchUpdater`] over the forge's Git host.
#[derive(Debug)]
pub struct GitBranchUpdater {
    dir: PathBuf,
    /// Holds a directory for each fetch from another repository while it runs.
    proposals: PathBuf,
    // One update per repository at a time: they share a copy.
    locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    fetches: tokio::sync::Semaphore,
    private_remotes: bool,
}

impl GitBranchUpdater {
    /// Keeps its copies of repositories under `state_dir`.
    pub fn new(state_dir: &std::path::Path) -> Self {
        let proposals = state_dir.join("proposals");
        // What a forge that was killed in the middle of a fetch left behind.
        if let Err(error) = std::fs::remove_dir_all(&proposals)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(%error, "could not clear old fetches");
        }
        Self {
            dir: state_dir.join("branch-updates"),
            proposals,
            locks: Mutex::default(),
            fetches: tokio::sync::Semaphore::new(REMOTE_FETCHES),
            private_remotes: false,
        }
    }

    /// Also fetches from this machine, over plain HTTP, and from private addresses, for tests.
    #[cfg(any(test, feature = "dev-identity"))]
    #[must_use]
    pub fn with_private_remotes(mut self) -> Self {
        self.private_remotes = true;
        self
    }

    fn lock(&self, key: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.locks
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .entry(key.to_owned())
            .or_default()
            .clone()
    }

    /// The copy of the Git host location `owner/name`, pushing as `principal`.
    fn copy(&self, owner: &str, name: &str, principal: &str) -> Result<Copy> {
        for part in [owner, name] {
            ensure!(
                !part.is_empty() && !part.starts_with('.') && !part.contains(['/', '\\']),
                "invalid Git host location"
            );
        }
        ensure!(!principal.contains(char::is_control), "invalid principal");
        let mut headers = Vec::new();
        if let Some(token) = git_host_forwarding_token()? {
            headers.push(format!("Authorization: Bearer {token}"));
            headers.push(format!("X-Walgit-Principal: {principal}"));
        }
        Ok(Copy {
            dir: self.dir.join(owner).join(format!("{name}.git")),
            url: git_host_url(owner, name)?,
            headers,
        })
    }
}

#[async_trait]
impl BranchUpdater for GitBranchUpdater {
    async fn provenance(
        &self,
        owner: &str,
        name: &str,
        sha: &str,
        event: Option<&tartan_forge::provenance::Observation>,
    ) -> Result<tartan_forge::provenance::Note> {
        ensure!(tartan_forge::provenance::enabled(), "agent notes disabled");
        let copy = self.copy(owner, name, "tartan-notes")?;
        let lock = self.lock(&format!("{owner}/{name}"));
        let _running = lock.lock().await;
        copy.provenance(sha, event).await
    }

    #[tracing::instrument(name = "branch_update.run", skip_all, fields(owner, name, target = %update.target))]
    async fn run(
        &self,
        owner: &str,
        name: &str,
        update: &BranchUpdate,
        rule: Option<&dyn LandingRule>,
    ) -> Result<BranchOutcome> {
        let copy = self.copy(owner, name, &pusher(&update.principal, &update.rights))?;
        let lock = self.lock(&format!("{owner}/{name}"));
        let _running = lock.lock().await;
        copy.run(update, rule).await
    }

    #[tracing::instrument(name = "branch_update.tag", skip_all, fields(owner, name, tag = %tag.name))]
    async fn tag(&self, owner: &str, name: &str, tag: &TagCreation) -> Result<BranchOutcome> {
        let copy = self.copy(owner, name, &pusher(&tag.principal, &tag.rights))?;
        let lock = self.lock(&format!("{owner}/{name}"));
        let _running = lock.lock().await;
        copy.tag(tag).await
    }

    #[tracing::instrument(name = "branch_update.fetch", skip_all, fields(owner, name, target = %fetch.target))]
    async fn fetch(&self, owner: &str, name: &str, fetch: &RemoteFetch) -> Result<BranchOutcome> {
        let copy = self.copy(owner, name, &fetch.principal)?;
        let _fetching = self.fetches.acquire().await?;
        let known = {
            let lock = self.lock(&format!("{owner}/{name}"));
            let _running = lock.lock().await;
            copy.bring(&fetch.onto).await?
        };
        // Without the lock: the other server may be slow, and branches here must land meanwhile.
        tokio::fs::create_dir_all(&self.proposals).await?;
        let own = tempfile::tempdir_in(&self.proposals)?;
        copy.fetch(fetch, known, own.path(), self.private_remotes)
            .await
    }

    #[tracing::instrument(name = "branch_update.approve", skip_all, fields(owner, name, proposal = %approval.proposal))]
    async fn approve(
        &self,
        owner: &str,
        name: &str,
        approval: &CiApproval,
    ) -> Result<BranchOutcome> {
        let copy = self.copy(owner, name, &approval.principal)?;
        let lock = self.lock(&format!("{owner}/{name}"));
        let _running = lock.lock().await;
        copy.approve(approval).await
    }
}

/// The name to push under: that of `account`, marked unless its `rights` have CI trust it.
fn pusher(account: &str, rights: &[String]) -> String {
    let trusted = rights.iter().any(|right| right == BUILDS_TRUSTED);
    forwarded_pusher(account, trusted)
}

/// The files of one commit in a [`Copy`].
struct Files<'a> {
    copy: &'a Copy,
    commit: &'a str,
}

#[async_trait]
impl ConfigSource for Files<'_> {
    async fn list(&self, dir: &str) -> Result<Option<Vec<DirEntry>>> {
        let tree = format!("{}:{dir}", self.commit);
        let kind = self.copy.git(&["cat-file", "-t", &tree], None).await?;
        if kind.code != Some(0) || kind.line() != "tree" {
            return Ok(None);
        }
        let listed = self.copy.git(&["ls-tree", "-z", &tree], None).await?;
        ensure!(listed.code == Some(0), "could not list {dir:?}");
        let entries = String::from_utf8_lossy(&listed.stdout)
            .split_terminator('\0')
            .filter_map(|entry| {
                let (about, name) = entry.split_once('\t')?;
                Some(DirEntry {
                    name: name.to_owned(),
                    is_dir: about.split(' ').nth(1) == Some("tree"),
                })
            })
            .collect();
        Ok(Some(entries))
    }

    async fn read(&self, path: &str) -> Result<Option<Vec<u8>>> {
        let blob = format!("{}:{path}", self.commit);
        let found = self.copy.git(&["cat-file", "-t", &blob], None).await?;
        if found.code != Some(0) || found.line() != "blob" {
            return Ok(None);
        }
        let read = self.copy.git(&["cat-file", "blob", &blob], None).await?;
        ensure!(read.code == Some(0), "could not read {path:?}");
        Ok(Some(read.stdout))
    }
}

fn refused(code: RefusalCode, message: impl Into<String>) -> BranchOutcome {
    BranchOutcome::Refused {
        code,
        message: message.into(),
    }
}

fn short(ref_name: &str) -> &str {
    if ref_name.starts_with(PROPOSALS) {
        return "the proposed branch";
    }
    ref_name.strip_prefix("refs/heads/").unwrap_or(ref_name)
}

/// What a Git command answered.
struct Answer {
    code: Option<i32>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

impl Answer {
    fn line(&self) -> String {
        String::from_utf8_lossy(&self.stdout)
            .lines()
            .next()
            .unwrap_or_default()
            .to_owned()
    }
}

/// Where the two branches are on the Git host.
#[derive(Default)]
struct Tips {
    target: Option<String>,
    source: Option<String>,
}

/// A commit made or chosen to land, or why there is none.
type Made = std::result::Result<String, BranchOutcome>;

/// A bare copy of one repository and how to reach the original.
struct Copy {
    dir: PathBuf,
    url: String,
    headers: Vec<String>,
}

impl Copy {
    async fn git(&self, args: &[&str], stdin: Option<&[u8]>) -> Result<Answer> {
        self.spawn(args, stdin, false).await
    }

    /// A command that talks to the Git host.
    async fn remote(&self, args: &[&str]) -> Result<Answer> {
        self.spawn(args, None, true).await
    }

    async fn spawn(&self, args: &[&str], stdin: Option<&[u8]>, remote: bool) -> Result<Answer> {
        let mut git = command(&git_bin(), if remote { &self.headers } else { &[] });
        if remote {
            configure_protocol(&mut git, &self.url, true);
        }
        git.args(["-c", "core.quotePath=false"])
            .args(args)
            .env("GIT_DIR", &self.dir)
            .env("LC_ALL", "C");
        if stdin.is_some() {
            git.stdin(Stdio::piped());
        }
        let limit = if remote {
            TRANSFER_TIMEOUT
        } else {
            COMMAND_TIMEOUT
        };
        let what = args.first().copied().unwrap_or_default();
        let mut child = git.spawn().with_context(|| format!("run git {what}"))?;
        if let (Some(bytes), Some(mut pipe)) = (stdin, child.stdin.take()) {
            pipe.write_all(bytes).await?;
        }
        let output = tokio::time::timeout(limit, child.wait_with_output())
            .await
            .with_context(|| format!("git {what} took too long"))??;
        Ok(Answer {
            code: output.status.code(),
            stdout: output.stdout,
            stderr: output.stderr,
        })
    }

    /// The first line of a local command that must succeed.
    async fn line(&self, args: &[&str]) -> Result<String> {
        let answer = self.git(args, None).await?;
        let what = args.first().copied().unwrap_or_default();
        ensure!(
            answer.code == Some(0),
            "git {what} failed: {}",
            reason(&answer.stderr)
        );
        Ok(answer.line())
    }

    async fn open(&self) -> Result<()> {
        if !self.dir.join("HEAD").exists() {
            tokio::fs::create_dir_all(&self.dir).await?;
            self.line(&["init", "--quiet", "--bare"]).await?;
        }
        Ok(())
    }

    async fn provenance(
        &self,
        sha: &str,
        event: Option<&tartan_forge::provenance::Observation>,
    ) -> Result<tartan_forge::provenance::Note> {
        use tartan_forge::provenance::{Note, REF};
        Note::decode(sha, None)?;
        for _ in 0..4 {
            let old = self.bring(REF).await?;
            if old.is_none() {
                self.line(&["update-ref", "-d", REF]).await?;
            }
            let mut note = self.local_note(sha).await?;
            let Some(event) = event else { return Ok(note) };
            let Some(data) = note.append(event)? else {
                return Ok(note);
            };
            let written = self
                .git(
                    &[
                        "-c",
                        "user.name=Tartan",
                        "-c",
                        "user.email=forge@invalid",
                        "notes",
                        "--ref",
                        REF,
                        "add",
                        "-f",
                        "-F",
                        "-",
                        sha,
                    ],
                    Some(&data),
                )
                .await?;
            ensure!(written.code == Some(0), "cannot write provenance");
            let lease = format!("--force-with-lease={REF}:{}", old.as_deref().unwrap_or(""));
            let pushed = self
                .remote(&[
                    "push",
                    "--quiet",
                    &lease,
                    "--",
                    &self.url,
                    &format!("{REF}:{REF}"),
                ])
                .await?;
            if pushed.code == Some(0) {
                return Ok(note);
            }
        }
        bail!("cannot publish provenance with lease")
    }

    async fn local_note(&self, sha: &str) -> Result<tartan_forge::provenance::Note> {
        use tartan_forge::provenance::{Note, REF};
        let listed = self
            .git(&["notes", "--ref", REF, "list", sha], None)
            .await?;
        if listed.code == Some(1)
            && String::from_utf8_lossy(&listed.stderr).contains("no note found")
        {
            return Note::decode(sha, None);
        }
        ensure!(listed.code == Some(0), "cannot resolve provenance");
        let blob = listed.line();
        ensure!(
            self.line(&["cat-file", "-s", &blob])
                .await?
                .parse::<usize>()?
                <= 262144,
            "oversize note"
        );
        let raw = self.git(&["cat-file", "blob", &blob], None).await?;
        ensure!(raw.code == Some(0), "cannot read provenance");
        Note::decode(sha, Some(&raw.stdout))
    }

    async fn tips(&self, update: &BranchUpdate) -> Result<Tips> {
        let listed = self
            .remote(&[
                "ls-remote",
                "--refs",
                ALL_REFS,
                "--",
                &self.url,
                &update.target,
                &update.source,
            ])
            .await?;
        ensure!(
            listed.code == Some(0),
            "could not read the branches: {}",
            reason(&listed.stderr)
        );
        let mut tips = Tips::default();
        for line in String::from_utf8_lossy(&listed.stdout).lines() {
            let Some((sha, name)) = line.split_once('\t') else {
                continue;
            };
            if name == update.target {
                tips.target = Some(sha.to_owned());
            } else if name == update.source {
                tips.source = Some(sha.to_owned());
            }
        }
        Ok(tips)
    }

    /// The files at `commit`, which the copy has.
    fn at<'a>(&'a self, commit: &'a str) -> Files<'a> {
        Files { copy: self, commit }
    }

    async fn has_commit(&self, sha: &str) -> Result<bool> {
        let found = self
            .git(&["cat-file", "-e", &format!("{sha}^{{commit}}")], None)
            .await?;
        Ok(found.code == Some(0))
    }

    async fn is_ancestor(&self, ancestor: &str, of: &str) -> Result<bool> {
        let answer = self
            .git(&["merge-base", "--is-ancestor", ancestor, of], None)
            .await?;
        match answer.code {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => bail!("could not compare the branches: {}", reason(&answer.stderr)),
        }
    }

    async fn run(
        &self,
        update: &BranchUpdate,
        rule: Option<&dyn LandingRule>,
    ) -> Result<BranchOutcome> {
        self.open().await?;
        let tips = self.tips(update).await?;
        let target_moved = || {
            refused(
                RefusalCode::TargetMoved,
                format!("{} moved", short(&update.target)),
            )
        };
        let source_moved = || {
            refused(
                RefusalCode::SourceMoved,
                format!("{} moved or was deleted", short(&update.source)),
            )
        };
        let Some(live_target) = tips.target.clone() else {
            return Ok(target_moved());
        };
        let mut fetch = vec!["fetch", "--quiet", "--no-tags", ALL_REFS, "--", &self.url];
        let target_spec = format!("+{0}:{0}", update.target);
        let source_spec = format!("+{0}:{0}", update.source);
        fetch.push(&target_spec);
        if tips.source.is_some() {
            fetch.push(&source_spec);
        }
        let fetched = self.remote(&fetch).await?;
        ensure!(
            fetched.code == Some(0),
            "could not fetch the branches: {}",
            reason(&fetched.stderr)
        );
        if !self.has_commit(&update.expected_target).await? {
            return Ok(target_moved());
        }
        if !self.has_commit(&update.expected_source).await? {
            return Ok(source_moved());
        }

        let to = match self.make(update).await? {
            Ok(to) => to,
            Err(refusal) => return Ok(refusal),
        };
        if self.is_ancestor(&to, &live_target).await? {
            return Ok(self.landed(update, &to, tips.source.is_none()).await);
        }
        if live_target != update.expected_target {
            return Ok(target_moved());
        }
        if tips.source.as_deref() != Some(&update.expected_source) {
            return Ok(source_moved());
        }
        if let Some(rule) = rule {
            let (before, after) = (self.at(&update.expected_target), self.at(&to));
            if let Some(why) = rule.refusal(&before, &after).await? {
                return Ok(refused(RefusalCode::Refused, why));
            }
        }

        let target_lease = format!(
            "--force-with-lease={}:{}",
            update.target, update.expected_target
        );
        let source_lease = format!(
            "--force-with-lease={}:{}",
            update.source, update.expected_source
        );
        let land = format!("{to}:{}", update.target);
        let delete = format!(":{}", update.source);
        let mut push = vec![
            "push",
            "--porcelain",
            "--atomic",
            "--no-verify",
            &target_lease,
        ];
        if update.delete_source {
            push.push(&source_lease);
        }
        push.extend(["--", &self.url, &land]);
        if update.delete_source {
            push.push(&delete);
        }
        let pushed = self.remote(&push).await;
        if let Ok(answer) = &pushed
            && answer.code == Some(0)
        {
            return Ok(self.landed(update, &to, update.delete_source).await);
        }
        // The push may have landed even so, or lost a race: the refs say which.
        let now = self.tips(update).await?;
        if now.target.as_deref() == Some(&to) {
            return Ok(self.landed(update, &to, now.source.is_none()).await);
        }
        if now.target.as_deref() != Some(&update.expected_target) {
            return Ok(target_moved());
        }
        if update.delete_source && now.source.as_deref() != Some(&update.expected_source) {
            return Ok(source_moved());
        }
        rejected(&pushed?)
    }

    /// The commit `tag` names on the Git host, or `None` when there is no such tag.
    async fn tagged(&self, tag: &str) -> Result<Option<String>> {
        let peeled = format!("{tag}^{{}}");
        let listed = self
            .remote(&["ls-remote", "--", &self.url, tag, &peeled])
            .await?;
        ensure!(
            listed.code == Some(0),
            "could not read the tag: {}",
            reason(&listed.stderr)
        );
        let mut found = None;
        for line in String::from_utf8_lossy(&listed.stdout).lines() {
            match line.split_once('\t') {
                // An annotated tag is listed as itself, then as what it names.
                Some((sha, name)) if name == peeled => return Ok(Some(sha.to_owned())),
                Some((sha, name)) if name == tag => found = Some(sha.to_owned()),
                _ => {}
            }
        }
        Ok(found)
    }

    async fn tag(&self, tag: &TagCreation) -> Result<BranchOutcome> {
        self.open().await?;
        let exists = |at: &str| {
            if at == tag.commit {
                BranchOutcome::Tagged
            } else {
                let at = at.get(..10).unwrap_or(at);
                refused(
                    RefusalCode::TagExists,
                    format!("{} already exists, at {at}", short_tag(&tag.name)),
                )
            }
        };
        if let Some(at) = self.tagged(&tag.name).await? {
            return Ok(exists(&at));
        }
        if !self.has_commit(&tag.commit).await? {
            let fetched = self
                .remote(&[
                    "fetch",
                    "--quiet",
                    "--no-tags",
                    "--",
                    &self.url,
                    &tag.commit,
                ])
                .await?;
            if fetched.code != Some(0) {
                let why = reason(&fetched.stderr);
                if why.contains("not our ref") || why.contains("unadvertised object") {
                    return Ok(commit_missing(&tag.commit));
                }
                bail!("could not fetch the commit: {why}");
            }
            if !self.has_commit(&tag.commit).await? {
                return Ok(commit_missing(&tag.commit));
            }
        }
        let object = match &tag.message {
            Some(message) => self.write("tag", &annotated(tag, message)).await?,
            None => tag.commit.clone(),
        };
        // An empty lease: the push fails if the tag has appeared since.
        let lease = format!("--force-with-lease={}:", tag.name);
        let create = format!("{object}:{}", tag.name);
        let pushed = self
            .remote(&[
                "push",
                "--porcelain",
                "--no-verify",
                &lease,
                "--",
                &self.url,
                &create,
            ])
            .await;
        if let Ok(answer) = &pushed
            && answer.code == Some(0)
        {
            return Ok(BranchOutcome::Tagged);
        }
        // The push may have landed even so, or lost a race: the ref says which.
        if let Some(at) = self.tagged(&tag.name).await? {
            return Ok(exists(&at));
        }
        rejected(&pushed?)
    }

    /// Fetches the ref `name` from the Git host into the copy and answers its commit.
    async fn bring(&self, name: &str) -> Result<Option<String>> {
        self.open().await?;
        let spec = format!("+{name}:{name}");
        let fetched = self
            .remote(&[
                "fetch",
                "--quiet",
                "--no-tags",
                ALL_REFS,
                "--",
                &self.url,
                &spec,
            ])
            .await?;
        if fetched.code != Some(0) {
            let why = reason(&fetched.stderr);
            if why.contains("couldn't find remote ref") {
                return Ok(None);
            }
            bail!("could not fetch {name}: {why}");
        }
        self.line(&["rev-parse", "--verify", name]).await.map(Some)
    }

    /// Copies a branch of another repository to the Git host. `known` is the commit of the
    /// branch it is meant for, which the copy has, and `own` an empty directory for this fetch.
    async fn fetch(
        &self,
        fetch: &RemoteFetch,
        known: Option<String>,
        own: &Path,
        private: bool,
    ) -> Result<BranchOutcome> {
        let Some(known) = known else {
            return Ok(refused(
                RefusalCode::TargetMoved,
                format!("there is no branch {}", short(&fetch.onto)),
            ));
        };
        let from = match remote::Remote::find(&fetch.url, private).await {
            Ok(from) => from,
            Err(refusal) => return Ok(refusal),
        };
        let proposal = Copy {
            dir: own.to_owned(),
            url: self.url.clone(),
            headers: self.headers.clone(),
        };
        proposal.open().await?;
        let objects = std::path::absolute(self.dir.join("objects"))?;
        let borrowed = objects.to_str().context("a path that is not UTF-8")?;
        tokio::fs::write(own.join("objects/info/alternates"), format!("{borrowed}\n")).await?;
        let commit = match from.fetch(&fetch.branch, own, &known).await? {
            Ok(commit) => commit,
            Err(refusal) => return Ok(refusal),
        };
        let base = proposal.git(&["merge-base", &known, &commit], None).await?;
        match base.code {
            Some(0) => {}
            Some(1) => {
                return Ok(refused(
                    RefusalCode::Unrelated,
                    format!(
                        "the branch has no history in common with {}",
                        short(&fetch.onto)
                    ),
                ));
            }
            _ => bail!("could not compare the branches: {}", reason(&base.stderr)),
        }
        proposal
            .push(
                &commit,
                &fetch.target,
                BranchOutcome::Fetched {
                    commit: commit.clone(),
                },
            )
            .await
    }

    /// Points the ref that CI runs at the approved commit.
    async fn approve(&self, approval: &CiApproval) -> Result<BranchOutcome> {
        if self.bring(&approval.proposal).await?.as_deref() != Some(&approval.commit) {
            return Ok(refused(
                RefusalCode::SourceMoved,
                "the pull request has other commits now",
            ));
        }
        self.push(
            &approval.commit,
            &approval.checks(),
            BranchOutcome::Approved,
        )
        .await
    }

    /// Points the Git host's ref `to` at `commit`, wherever it was, which means `done`.
    async fn push(&self, commit: &str, to: &str, done: BranchOutcome) -> Result<BranchOutcome> {
        let spec = format!("+{commit}:{to}");
        let pushed = self
            .remote(&["push", "--porcelain", "--no-verify", "--", &self.url, &spec])
            .await?;
        if pushed.code == Some(0) {
            return Ok(done);
        }
        rejected(&pushed)
    }

    /// The outcome of an update that landed. A deleted source's ref goes from the copy too.
    async fn landed(&self, update: &BranchUpdate, to: &str, source_deleted: bool) -> BranchOutcome {
        if source_deleted
            && let Err(error) = self.git(&["update-ref", "-d", &update.source], None).await
        {
            tracing::debug!(%error, "could not drop a deleted branch from the copy");
        }
        BranchOutcome::Landed {
            from: update.expected_target.clone(),
            to: to.to_owned(),
            source_deleted,
        }
    }

    /// The commit the target should move to.
    async fn make(&self, update: &BranchUpdate) -> Result<Made> {
        let (target, source) = (&update.expected_target, &update.expected_source);
        let empty = || {
            Err(refused(
                RefusalCode::Empty,
                format!("{} already has these changes", short(&update.target)),
            ))
        };
        if self.is_ancestor(source, target).await? {
            return Ok(empty());
        }
        let forward = self.is_ancestor(target, source).await?;
        let made = match update.strategy {
            BranchStrategy::FastForward if !forward => Err(refused(
                RefusalCode::NotFastForward,
                format!(
                    "{} has commits that {} does not",
                    short(&update.target),
                    short(&update.source)
                ),
            )),
            // Untouched commits keep their signatures.
            BranchStrategy::FastForward | BranchStrategy::Rebase if forward => Ok(source.clone()),
            BranchStrategy::Squash => self.squash(update).await?,
            BranchStrategy::FastForward | BranchStrategy::Rebase => self.rebase(update).await?,
        };
        if made.as_ref().is_ok_and(|to| to == target) {
            return Ok(empty());
        }
        Ok(made)
    }

    async fn squash(&self, update: &BranchUpdate) -> Result<Made> {
        let (target, source) = (&update.expected_target, &update.expected_source);
        let base = self.git(&["merge-base", target, source], None).await?;
        if base.code != Some(0) {
            return Ok(Err(unrelated()));
        }
        let tree = match self.merge(&base.line(), target, source).await? {
            Ok(tree) => tree,
            Err(refusal) => return Ok(Err(refusal)),
        };
        if tree == self.tree(target).await? {
            return Ok(Ok(target.clone()));
        }
        let raw = self.git(&["cat-file", "commit", source], None).await?;
        ensure!(raw.code == Some(0), "could not read {source}");
        let message = update.message.as_deref().unwrap_or_default();
        let commit = squashed(&raw.stdout, &tree, target, update.at_ms, message)?;
        Ok(Ok(self.write("commit", &commit).await?))
    }

    async fn rebase(&self, update: &BranchUpdate) -> Result<Made> {
        let (target, source) = (&update.expected_target, &update.expected_source);
        if self.git(&["merge-base", target, source], None).await?.code != Some(0) {
            return Ok(Err(unrelated()));
        }
        let range = format!("{target}..{source}");
        let listed = self
            .git(
                &["rev-list", "--reverse", "--topo-order", "--parents", &range],
                None,
            )
            .await?;
        ensure!(
            listed.code == Some(0),
            "could not list the commits: {}",
            reason(&listed.stderr)
        );
        let listed = String::from_utf8_lossy(&listed.stdout);
        let commits: Option<Vec<(&str, &str)>> = listed
            .lines()
            .map(|line| match line.split(' ').collect::<Vec<_>>()[..] {
                [commit, parent] => Some((commit, parent)),
                _ => None,
            })
            .collect();
        let Some(commits) = commits else {
            return Ok(Err(refused(
                RefusalCode::MergeCommits,
                format!(
                    "{} has merge commits: squash it, or rebase the branch first",
                    short(&update.source)
                ),
            )));
        };
        let mut onto = target.clone();
        let mut onto_tree = self.tree(target).await?;
        for (commit, parent) in commits {
            let tree = match self.merge(parent, &onto, commit).await? {
                Ok(tree) => tree,
                Err(refusal) => return Ok(Err(refusal)),
            };
            // The target already has this change; a commit that was empty from the start stays.
            if tree == onto_tree && self.tree(commit).await? != self.tree(parent).await? {
                continue;
            }
            let raw = self.git(&["cat-file", "commit", commit], None).await?;
            ensure!(raw.code == Some(0), "could not read {commit}");
            let Some(replayed) = replayed(&raw.stdout, &tree, &onto, update.at_ms)? else {
                return Ok(Err(refused(
                    RefusalCode::Conflict,
                    format!("commit {commit} has an unresolved Jujutsu conflict"),
                )));
            };
            onto = self.write("commit", &replayed).await?;
            onto_tree = tree;
        }
        Ok(Ok(onto))
    }

    async fn tree(&self, commit: &str) -> Result<String> {
        self.line(&["rev-parse", "--verify", &format!("{commit}^{{tree}}")])
            .await
    }

    /// The tree of merging `theirs` into `ours` from `base`.
    async fn merge(&self, base: &str, ours: &str, theirs: &str) -> Result<Made> {
        let merged = self
            .git(
                &[
                    "merge-tree",
                    "--write-tree",
                    "--name-only",
                    "--no-messages",
                    &format!("--merge-base={base}"),
                    ours,
                    theirs,
                ],
                None,
            )
            .await?;
        match merged.code {
            Some(0) => Ok(Ok(merged.line())),
            Some(1) => {
                let said = String::from_utf8_lossy(&merged.stdout);
                let files: Vec<&str> = said.lines().skip(1).filter(|l| !l.is_empty()).collect();
                let mut message = format!(
                    "conflicts in {}",
                    files[..files.len().min(CONFLICTS_NAMED)].join(", ")
                );
                if files.len() > CONFLICTS_NAMED {
                    message.push_str(&format!(" and {} more", files.len() - CONFLICTS_NAMED));
                }
                Ok(Err(refused(RefusalCode::Conflict, message)))
            }
            _ => bail!("git merge-tree failed: {}", reason(&merged.stderr)),
        }
    }

    /// Writes a commit or a tag to the copy.
    async fn write(&self, kind: &str, object: &[u8]) -> Result<String> {
        let written = self
            .git(&["hash-object", "-t", kind, "-w", "--stdin"], Some(object))
            .await?;
        ensure!(
            written.code == Some(0),
            "could not write a {kind}: {}",
            reason(&written.stderr)
        );
        Ok(written.line())
    }
}

fn short_tag(ref_name: &str) -> &str {
    ref_name.strip_prefix("refs/tags/").unwrap_or(ref_name)
}

fn commit_missing(commit: &str) -> BranchOutcome {
    refused(
        RefusalCode::CommitMissing,
        format!("the repository has no commit {commit}"),
    )
}

/// The outcome of a push that did not land although nothing moved: a refusal when the Git host
/// rejected it, otherwise an error, because it may work later.
fn rejected(push: &Answer) -> Result<BranchOutcome> {
    let said = String::from_utf8_lossy(&push.stdout);
    let rejected: Vec<&str> = said.lines().filter(|line| line.starts_with('!')).collect();
    if rejected.is_empty() {
        bail!("the push failed: {}", reason(&push.stderr));
    }
    Ok(refused(
        RefusalCode::Refused,
        format!("the Git host refused the push: {}", rejected.join("; ")),
    ))
}

/// An annotated tag's object. The forge makes the tag, for the account it names in the
/// address: it knows no name or email address that the person signs commits with.
fn annotated(tag: &TagCreation, message: &str) -> Vec<u8> {
    let account: String = tag
        .principal
        .chars()
        .filter(|c| !matches!(c, '<' | '>') && !c.is_whitespace())
        .collect();
    format!(
        "object {}\ntype commit\ntag {}\ntagger Tartan <{account}@tartan.invalid> {} +0000\n\n{}\n",
        tag.commit,
        short_tag(&tag.name),
        tag.at_ms.div_euclid(1000),
        message.trim_end(),
    )
    .into_bytes()
}

fn unrelated() -> BranchOutcome {
    refused(
        RefusalCode::Conflict,
        "the branches have no history in common",
    )
}

/// A raw commit's headers, each with its continuation lines, and its message.
fn parts(raw: &[u8]) -> Result<(Vec<&[u8]>, &[u8])> {
    let end = raw
        .windows(2)
        .position(|pair| pair == b"\n\n")
        .context("a commit without a message")?;
    let mut headers: Vec<&[u8]> = Vec::new();
    let mut start = 0;
    let head = &raw[..end];
    for at in 0..=head.len() {
        let ends = at == head.len() || (head[at] == b'\n' && head.get(at + 1) != Some(&b' '));
        if ends {
            headers.push(&head[start..at]);
            start = at + 1;
        }
    }
    Ok((headers, &raw[end + 2..]))
}

/// `committer`'s identity at `at_ms`. `<identity> <seconds> <zone>`.
fn committed(committer: &[u8], at_ms: i64) -> Result<Vec<u8>> {
    let identity = committer
        .iter()
        .rposition(|byte| *byte == b'>')
        .map(|end| &committer[..=end])
        .context("a commit without a committer")?;
    let mut line = identity.to_vec();
    line.extend_from_slice(format!(" {} +0000", at_ms.div_euclid(1000)).as_bytes());
    Ok(line)
}

/// `raw` again with another tree and parent, committed at `at_ms`. Its author, message and other
/// headers, such as Jujutsu's change id, stay; its signature no longer holds and goes. `None`
/// for a commit that records a Jujutsu conflict, whose tree is not its content.
fn replayed(raw: &[u8], tree: &str, parent: &str, at_ms: i64) -> Result<Option<Vec<u8>>> {
    let (headers, message) = parts(raw)?;
    let mut out = format!("tree {tree}\nparent {parent}\n").into_bytes();
    for header in headers {
        let key = header.split(|byte| *byte == b' ').next().unwrap_or(header);
        match key {
            b"tree" | b"parent" | b"gpgsig" | b"gpgsig-sha256" | b"mergetag" => continue,
            b"jj:trees" => return Ok(None),
            b"committer" => out.extend_from_slice(&committed(header, at_ms)?),
            _ => out.extend_from_slice(header),
        }
        out.push(b'\n');
    }
    out.push(b'\n');
    out.extend_from_slice(message);
    Ok(Some(out))
}

/// One commit with `message` by the author of `raw`, the source's newest commit.
fn squashed(raw: &[u8], tree: &str, parent: &str, at_ms: i64, message: &str) -> Result<Vec<u8>> {
    let (headers, _) = parts(raw)?;
    let find = |key: &[u8]| {
        headers
            .iter()
            .find(|header| header.starts_with(key))
            .copied()
            .context("a commit without an author")
    };
    let mut out = format!("tree {tree}\nparent {parent}\n").into_bytes();
    out.extend_from_slice(find(b"author ")?);
    out.push(b'\n');
    out.extend_from_slice(&committed(find(b"committer ")?, at_ms)?);
    out.extend_from_slice(b"\n\n");
    out.extend_from_slice(message.trim_end().as_bytes());
    out.push(b'\n');
    Ok(out)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod provenance_tests {
    use super::*;
    use tartan_forge::provenance::{Observation, REF};

    #[tokio::test]
    async fn rejected_opening_is_recoverable_only_from_original_evidence() -> Result<()> {
        use crate::mcp_oauth::ReportedClient;
        use serde_json::json;
        use tartan_forge::provenance::McpOpening;

        let root = tempfile::tempdir()?;
        let repo = root.path().join("host.git");
        let copy = |name: &str| Copy {
            dir: root.path().join(name),
            url: repo.display().to_string(),
            headers: vec![],
        };
        let host = copy("host.git");
        host.open().await?;
        let writer = copy("writer.git");
        let reader = copy("reader.git");
        let tree = host.write("tree", b"").await?;
        let commit = |message: &str| {
            format!(
                "tree {tree}\nauthor Test <test@invalid> 100 +0000\ncommitter Test <test@invalid> 100 +0000\n\n{message}\n"
            )
        };
        let original = host.write("commit", commit("opening").as_bytes()).await?;
        let moved = host
            .write("commit", commit("replacement").as_bytes())
            .await?;
        host.line(&["update-ref", "refs/heads/topic", &original])
            .await?;
        let client = ReportedClient::parse(&json!({"name":"codex","version":"1.2.3"}));
        let reply =
            json!({"created":true,"pull":{"number":7,"head_sha":original,"created_ms":123}});
        let client = client.context("reported client")?;
        let opening = McpOpening {
            client: Some(client.name),
            version: client.version,
        };
        let (sha, event) = opening.event(&reply)?.context("fresh opening")?;

        host.line(&["config", "receive.hideRefs", REF]).await?;
        assert!(writer.provenance(sha, Some(&event)).await.is_err());
        // Failed writes in the local copy must not appear in the badge.
        assert_eq!(writer.provenance(sha, None).await?.opening_client(7), None);
        host.line(&["update-ref", "refs/heads/topic", &moved])
            .await?;
        let mut replay = reply.clone();
        replay["created"] = json!(false);
        replay["pull"]["head_sha"] = json!(moved);
        assert!(McpOpening::default().event(&replay)?.is_none());
        replay["created"] = json!(null);
        assert!(McpOpening::default().event(&replay)?.is_none());

        host.line(&["config", "--unset", "receive.hideRefs"])
            .await?;
        writer.provenance(sha, Some(&event)).await?;
        let tip = host.line(&["rev-parse", REF]).await?;
        writer.provenance(sha, Some(&event)).await?;
        assert_eq!(tip, host.line(&["rev-parse", REF]).await?);
        let other = Observation {
            id: 8,
            client: None,
            version: None,
            ..event.clone()
        };
        writer.provenance(sha, Some(&other)).await?;
        let note = reader.provenance(sha, None).await?;
        assert_eq!(note.opening_client(7).as_deref(), Some("codex"));
        assert_eq!(note.opening_client(8).as_deref(), Some(""));
        assert_eq!(note.opening_client(9), None);
        assert_eq!(
            reader.provenance(&moved, None).await?.opening_client(7),
            None
        );
        assert_eq!(host.line(&["rev-parse", "refs/heads/topic"]).await?, moved);
        Ok(())
    }

    #[tokio::test]
    async fn concurrent_publishers_preserve_observations() -> Result<()> {
        let root = tempfile::tempdir()?;
        let repo = root.path().join("host.git");
        let copy = |name: &str| Copy {
            dir: root.path().join(name),
            url: repo.display().to_string(),
            headers: vec![],
        };
        let host = copy("host.git");
        host.open().await?;
        let one = copy("one.git");
        let two = copy("two.git");
        let sha = "a".repeat(40);
        let event = Observation {
            kind: "push_tip".into(),
            id: 1,
            at_ms: 100,
            source: "mcp_oauth".into(),
            client: None,
            version: None,
        };
        let second = Observation {
            id: 2,
            ..event.clone()
        };
        let (a, b) = tokio::join!(
            one.provenance(&sha, Some(&event)),
            two.provenance(&sha, Some(&second))
        );
        a?;
        b?;
        let tip = host.line(&["rev-parse", REF]).await?;
        assert_eq!(one.provenance(&sha, Some(&event)).await?.events.len(), 2);
        assert_eq!(tip, host.line(&["rev-parse", REF]).await?);
        assert_eq!(two.provenance(&sha, None).await?.events.len(), 2);
        assert!(
            two.provenance(&"b".repeat(40), None)
                .await?
                .events
                .is_empty()
        );
        Ok(())
    }
}
