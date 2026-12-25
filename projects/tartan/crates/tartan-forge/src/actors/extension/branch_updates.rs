//! The `git` import: reading refs and commits, deploy keys, and the queue of branch updates, tags
//! and pushes to other Git hosts that calls asked for. A request is stored in the transaction of
//! the call that made it, runs once the call has committed, and stays stored until the extension
//! has been told what came of it.

use super::*;
use crate::actors::repo_access::AccessRule;
use crate::branch_updates::{
    BranchOutcome, BranchStrategy, BranchUpdate, CiApproval, LandingRule, RefRequest, RefusalCode,
    RemoteFetch, TagCreation,
};
use crate::clients::existing_repo_handle;
use crate::git_objects::ObjectNotServed;
use crate::ref_gates::{
    GateRefs, GateReply, GatedRepo, RefChange, RefVia, ask_ref_gates, ref_gates,
};
use crate::remotes::{KeyOwner, PushMode, RemotePush};
use tartan_config::access::BUILDS_RUN;
use tartan_config::remotes::{known_hosts_name, valid_url};
use tartan_extensions::{
    Against, GitAccess, GitApproval, GitChangedPaths, GitCommit, GitCommitList, GitCommitQuery,
    GitFetch, GitPermission, GitPush, GitPushMode, GitStrategy, GitTag, GitUpdate, Manifest,
};

/// Attempts at one update, or at telling the extension its outcome, before giving up.
const MAX_ATTEMPTS: i64 = 5;
/// Updates an installation may have waiting.
const MAX_PENDING: i64 = 64;

pub(super) const BRANCH_UPDATES_SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS _tartan_branch_updates (
        job TEXT PRIMARY KEY,
        request TEXT NOT NULL,
        outcome TEXT,
        attempts INTEGER NOT NULL DEFAULT 0
    );
";

/// Runs the installation's pending branch updates. Scheduled by the actor itself.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RunBranchUpdates {}

impl Action for RunBranchUpdates {
    type Output = ();

    const NAME: &'static str = "runBranchUpdates";
}

impl Handler<RunBranchUpdates> for Extension {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, _action: RunBranchUpdates) -> Result<()> {
        self.run_branch_updates_later(&ctx);
        Ok(())
    }
}

/// Whom a call acts for, when it may move branches.
pub(super) struct GitGrant<'a> {
    pub(super) viewer: &'a Caller,
    pub(super) held: &'a Held,
}

/// The person behind a call, whose effects are being applied, and their rights as the gateway
/// sent them.
#[derive(Clone, Copy)]
pub(super) struct CalledBy<'a> {
    pub(super) viewer: &'a Caller,
    pub(super) rights: &'a [String],
}

/// Stable handles for one installation. The repository location is looked
/// up per operation because a repository can move while the actor is alive.
#[derive(Clone)]
pub(super) struct GitBindings {
    pub(super) browser: Arc<dyn crate::GitBrowser>,
    pub(super) objects: Arc<dyn crate::GitObjectReader>,
    pub(super) remotes: Arc<dyn crate::Remotes>,
}

/// The installation repository's refs, for one call.
struct RepoGit {
    bindings: GitBindings,
    client: rivetkit::client::Client,
    repo_id: String,
    may_read: bool,
    update_refusal: Option<String>,
    tag_refusal: Option<String>,
    deploy_key_refusal: Option<String>,
    keys: KeyOwner,
    spec: InstallationSpec,
    manifest: Manifest,
    fetch_refusal: Option<String>,
    approve_refusal: Option<String>,
}

impl RepoGit {
    fn new(
        bindings: GitBindings,
        client: rivetkit::client::Client,
        spec: &InstallationSpec,
        manifest: &Manifest,
        grant: Option<&GitGrant<'_>>,
    ) -> Self {
        Self {
            bindings,
            client,
            repo_id: spec.repo_id.clone(),
            may_read: manifest.permissions.git.contains(&GitPermission::Read),
            update_refusal: update_refusal(spec, manifest, grant),
            tag_refusal: tag_refusal(manifest, grant),
            deploy_key_refusal: deploy_key_refusal(manifest, grant),
            keys: key_owner(spec),
            spec: spec.clone(),
            manifest: manifest.clone(),
            fetch_refusal: proposal_refusal(spec, manifest, grant, Right::Participate),
            approve_refusal: proposal_refusal(spec, manifest, grant, Right::Write),
        }
    }

    fn readable(&self) -> Result<()> {
        if !self.may_read {
            bail!("the manifest does not declare permissions.git read");
        }
        Ok(())
    }
}

#[async_trait]
impl GitAccess for RepoGit {
    async fn opening_client(&self, commit: &str, number: u32) -> Result<Option<String>> {
        self.readable()?;
        if !crate::provenance::enabled() {
            return Ok(None);
        }
        let location = git_location(&self.client, &self.repo_id).await?;
        let (owner, name) = split(&location)?;
        let note = services()?
            .branch_updater
            .provenance(owner, name, commit, None)
            .await?;
        Ok(note.opening_client(number))
    }

    async fn resolve(&self, ref_name: &str) -> Result<Option<String>> {
        self.readable()?;
        let location = git_location(&self.client, &self.repo_id).await?;
        let (owner, name) = split(&location)?;
        crate::services::resolve_ref(self.bindings.browser.as_ref(), owner, name, ref_name).await
    }

    async fn is_ancestor(&self, ancestor: &str, commit: &str) -> Result<bool> {
        self.readable()?;
        let location = git_location(&self.client, &self.repo_id).await?;
        let (owner, name) = split(&location)?;
        self.bindings
            .objects
            .is_ancestor(owner, name, ancestor, commit)
            .await
    }

    async fn commits(&self, query: &GitCommitQuery) -> Result<GitCommitList> {
        self.readable()?;
        let location = git_location(&self.client, &self.repo_id).await?;
        let (owner, name) = split(&location)?;
        let found = self
            .bindings
            .objects
            .commits(
                owner,
                name,
                &crate::CommitRange {
                    since: query.since.clone(),
                    until: query.until.clone(),
                    path: query.path.clone(),
                    limit: usize::try_from(query.limit)?,
                    closing_lines: self.spec.extension_id == tartan_config::issues::ID,
                },
            )
            .await?;
        Ok(GitCommitList {
            commits: found
                .commits
                .into_iter()
                .map(|commit| GitCommit {
                    id: commit.id,
                    change_id: commit.change_id,
                    author: commit.author,
                    time_ms: commit.time_ms,
                    message: commit.message,
                })
                .collect(),
            truncated: found.truncated,
        })
    }

    async fn changed_paths(
        &self,
        base: &str,
        commit: &str,
        against: Against,
    ) -> Result<Option<GitChangedPaths>> {
        self.readable()?;
        let location = git_location(&self.client, &self.repo_id).await?;
        let (owner, name) = split(&location)?;
        let found = self
            .bindings
            .objects
            .compare(owner, name, (base, commit), against)
            .await;
        match found {
            Ok(found) => Ok(Some(GitChangedPaths {
                paths: found.paths,
                truncated: found.truncated,
            })),
            Err(error) if error.downcast_ref::<ObjectNotServed>().is_some() => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn update_refusal(&self) -> Option<String> {
        self.update_refusal.clone()
    }

    fn tag_refusal(&self) -> Option<String> {
        self.tag_refusal.clone()
    }

    fn push_refusal(&self, url: &str) -> Option<String> {
        push_refusal(&self.spec, &self.manifest, url)
    }

    async fn deploy_key(&self, name: &str) -> Result<Option<String>> {
        self.bindings.remotes.deploy_key(&self.keys, name).await
    }

    fn deploy_key_refusal(&self) -> Option<String> {
        self.deploy_key_refusal.clone()
    }

    async fn make_deploy_key(&self, name: &str) -> Result<String> {
        self.bindings
            .remotes
            .make_deploy_key(&self.keys, name)
            .await
    }

    fn fetch_refusal(&self) -> Option<String> {
        self.fetch_refusal.clone()
    }

    fn approve_refusal(&self) -> Option<String> {
        self.approve_refusal.clone()
    }
}

pub(super) async fn git_location(
    client: &rivetkit::client::Client,
    repo_id: &str,
) -> Result<String> {
    Ok(existing_repo_handle(client, repo_id)?
        .send(crate::RepoStatusQuery {})
        .await?
        .git_location)
}

fn split(location: &str) -> Result<(&str, &str)> {
    location
        .split_once('/')
        .ok_or_else(|| anyhow!("the repository has no Git host location"))
}

/// Why a call may not move branches, if it may not.
fn update_refusal(
    spec: &InstallationSpec,
    manifest: &Manifest,
    grant: Option<&GitGrant<'_>>,
) -> Option<String> {
    if !manifest.permissions.git.contains(&GitPermission::Update) {
        return Some("grant".to_owned());
    }
    if spec.project.is_some() {
        return Some(
            "branches belong to the repository: install this on the repository".to_owned(),
        );
    }
    (!may(grant, GitPermission::Update, Right::Write, manifest)).then(|| "write".to_owned())
}

/// Why a call may not create tags, if it may not. A project's installation may: a new tag
/// changes nothing that the rest of the repository relies on.
fn tag_refusal(manifest: &Manifest, grant: Option<&GitGrant<'_>>) -> Option<String> {
    if !manifest.permissions.git.contains(&GitPermission::Tag) {
        return Some("grant".to_owned());
    }
    (!may(grant, GitPermission::Tag, Right::Write, manifest)).then(|| "write".to_owned())
}

/// The reason of a push to a host the configuration does not name.
const EGRESS_DENIED: &str = "egress_denied";

/// Why an installation may not push to `url`, if it may not. The hosts it reaches are those of
/// the remotes in its configuration, which was applied from the repository's main branch.
fn push_refusal(spec: &InstallationSpec, manifest: &Manifest, url: &str) -> Option<String> {
    if !manifest.permissions.git.contains(&GitPermission::Push) {
        return Some("grant".to_owned());
    }
    if spec.project.is_some() {
        return Some(
            "branches belong to the repository: install this on the repository".to_owned(),
        );
    }
    let settings: Value = serde_json::from_str(&spec.config).unwrap_or_default();
    let named = valid_url(url)
        && manifest
            .egress
            .remotes(&settings)
            .into_iter()
            .any(|remote| valid_url(remote) && known_hosts_name(remote) == known_hosts_name(url));
    (!named).then(|| EGRESS_DENIED.to_owned())
}

/// Why a call may not make a deploy key, if it may not.
fn deploy_key_refusal(manifest: &Manifest, grant: Option<&GitGrant<'_>>) -> Option<String> {
    if !manifest.permissions.git.contains(&GitPermission::Push) {
        return Some("grant".to_owned());
    }
    let may = may(grant, GitPermission::Push, Right::Admin, manifest);
    (!may).then(|| "admin".to_owned())
}

fn key_owner(spec: &InstallationSpec) -> KeyOwner {
    KeyOwner {
        installation_id: spec.installation_id.clone(),
        repo_id: spec.repo_id.clone(),
    }
}

/// Why a call may not use `git.fetch`, or `git.approve` for `right` write, if it may not.
fn proposal_refusal(
    spec: &InstallationSpec,
    manifest: &Manifest,
    grant: Option<&GitGrant<'_>>,
    right: Right,
) -> Option<String> {
    if !manifest.permissions.git.contains(&GitPermission::Fetch) {
        return Some("grant".to_owned());
    }
    if spec.project.is_some() {
        return Some(
            "proposals belong to the repository: install this on the repository".to_owned(),
        );
    }
    (!holds(grant, right)).then(|| right.as_str().to_owned())
}

/// Whether the call acts for a person who has `right`, or a permission of the extension's own
/// that lets it use `git` for them.
fn may(
    grant: Option<&GitGrant<'_>>,
    git: GitPermission,
    right: Right,
    manifest: &Manifest,
) -> bool {
    grant.is_some_and(|grant| {
        grant.viewer.kind != CallerKind::Ext && grant.held.may_git(git, right, manifest)
    })
}

/// Whether the call acts for a person who has `right`, or who may run CI where that takes
/// `write`.
fn holds(grant: Option<&GitGrant<'_>>, right: Right) -> bool {
    let allow = match right {
        Right::Write => vec![BUILDS_RUN.to_owned()],
        _ => Vec::new(),
    };
    grant.is_some_and(|grant| {
        grant.viewer.kind != CallerKind::Ext && grant.held.allows(right, &allow)
    })
}

/// The stored form of the update a call asked for.
pub(super) fn requested(update: GitUpdate, by: Option<CalledBy<'_>>) -> Result<BranchUpdate> {
    let Some(by) = by else {
        bail!("a branch update needs a person to act for");
    };
    Ok(BranchUpdate {
        job: update.job,
        target: update.target,
        expected_target: update.expected_target,
        source: update.source,
        expected_source: update.expected_source,
        strategy: match update.strategy {
            GitStrategy::FastForward => BranchStrategy::FastForward,
            GitStrategy::Rebase => BranchStrategy::Rebase,
            GitStrategy::Squash => BranchStrategy::Squash,
        },
        message: update.message,
        delete_source: update.delete_source,
        principal: principal(by.viewer),
        rights: by.rights.to_vec(),
        at_ms: crate::sql::now_ms(),
    })
}

/// The stored form of the tag a call asked for.
pub(super) fn requested_tag(tag: GitTag, by: Option<CalledBy<'_>>) -> Result<TagCreation> {
    let Some(by) = by else {
        bail!("a tag needs a person to act for");
    };
    Ok(TagCreation {
        job: tag.job,
        name: tag.name,
        commit: tag.commit,
        message: tag.message,
        principal: principal(by.viewer),
        rights: by.rights.to_vec(),
        at_ms: crate::sql::now_ms(),
    })
}

/// The stored form of the push a call asked for.
pub(super) fn requested_push(push: GitPush) -> RemotePush {
    RemotePush {
        job: push.job,
        deploy_key: push.deploy_key,
        url: push.url,
        host_key: push.host_key,
        mode: match push.mode {
            GitPushMode::FastForward => PushMode::FastForward,
            GitPushMode::ForceWithLease => PushMode::ForceWithLease,
            GitPushMode::Force => PushMode::Force,
        },
        branches: push.branches,
        leases: push
            .leases
            .into_iter()
            .map(|lease| (lease.ref_name, lease.commit))
            .collect(),
    }
}

/// The stored form of the fetch a call asked for.
pub(super) fn requested_fetch(fetch: GitFetch, viewer: Option<&Caller>) -> Result<RemoteFetch> {
    let Some(viewer) = viewer else {
        bail!("a fetch needs a person to act for");
    };
    Ok(RemoteFetch {
        job: fetch.job,
        url: fetch.url,
        branch: fetch.branch,
        target: fetch.target,
        onto: fetch.onto,
        principal: principal(viewer),
    })
}

/// The stored form of the approval a call asked for.
pub(super) fn requested_approval(
    approval: GitApproval,
    viewer: Option<&Caller>,
) -> Result<CiApproval> {
    let Some(viewer) = viewer else {
        bail!("an approval needs a person to act for");
    };
    Ok(CiApproval {
        job: approval.job,
        proposal: approval.source,
        commit: approval.commit,
        principal: principal(viewer),
    })
}

/// The person `viewer` is or acts for.
pub(super) fn principal(viewer: &Caller) -> String {
    viewer
        .on_behalf_of
        .clone()
        .unwrap_or_else(|| viewer.id.clone())
}

/// Stores the updates a call asked for, in the call's transaction.
pub(super) async fn store(
    tx: &SqliteTransaction,
    updates: &[RefRequest],
) -> Result<(), StageError> {
    if updates.is_empty() {
        return Ok(());
    }
    let pending = tx
        .execute("SELECT count(*) FROM _tartan_branch_updates", None)
        .await?;
    let pending = pending
        .rows
        .first()
        .map_or(Ok(0), |row| crate::sql::integer(row, 0))?;
    let requested = i64::try_from(updates.len()).unwrap_or(i64::MAX);
    if pending.saturating_add(requested) > MAX_PENDING {
        return Err(StageError::Rejected(anyhow!(
            "installation exceeded maximum of {MAX_PENDING} pending branch updates"
        )));
    }
    for update in updates {
        let stored = tx
            .execute(
                "INSERT INTO _tartan_branch_updates (job, request) VALUES (?, ?)
                 ON CONFLICT (job) DO NOTHING",
                Some(vec![
                    param_text(update.job()),
                    param_text(
                        serde_json::to_string(update)
                            .map_err(|error| StageError::Rejected(error.into()))?,
                    ),
                ]),
            )
            .await?;
        if stored.changes != 1 {
            return Err(StageError::Rejected(anyhow!(
                "branch update {:?} is still pending",
                update.job()
            )));
        }
    }
    Ok(())
}

/// The queue is worked off in two lanes at once: another repository's server may be slow, and
/// must not hold up branches that land.
#[derive(Clone, Copy)]
enum Lane {
    Here,
    Elsewhere,
}

impl Lane {
    fn jobs(self) -> &'static str {
        match self {
            Self::Here => {
                "SELECT job FROM _tartan_branch_updates
                 WHERE json_extract(request, '$.url') IS NULL ORDER BY rowid"
            }
            Self::Elsewhere => {
                "SELECT job FROM _tartan_branch_updates
                 WHERE json_extract(request, '$.url') IS NOT NULL ORDER BY rowid"
            }
        }
    }
}

/// A row of the queue.
struct Pending {
    update: RefRequest,
    outcome: Option<BranchOutcome>,
    attempts: i64,
}

impl Extension {
    /// The `git` import of a call, or `None` when the manifest does not declare it.
    pub(super) fn git(
        &self,
        ctx: &Ctx<Self>,
        spec: &InstallationSpec,
        loaded: &Loaded,
        grant: Option<&GitGrant<'_>>,
    ) -> Option<Arc<dyn GitAccess>> {
        let manifest = &loaded.package.manifest;
        if manifest.permissions.git.is_empty() {
            return None;
        }
        let client = ctx.client().ok()?;
        Some(Arc::new(RepoGit::new(
            self.git_bindings.clone(),
            client,
            spec,
            manifest,
            grant,
        )))
    }

    /// Deletes the installation's deploy keys, if its extension may have any.
    pub(super) async fn forget_deploy_keys(&self, ctx: &Ctx<Self>) -> Result<()> {
        let Some(spec) = self.spec(ctx).await? else {
            return Ok(());
        };
        let services = services()?;
        let loaded = services
            .extensions
            .load(&spec.extension_id, &spec.version, &spec.digest)
            .await;
        // A package that no longer loads may have made some.
        if loaded.is_ok_and(|loaded| {
            let git = &loaded.package.manifest.permissions.git;
            !git.contains(&GitPermission::Push)
        }) {
            return Ok(());
        }
        services.remotes.forget_deploy_keys(&self.id).await
    }

    /// Runs the queue in the background, keeping the actor awake until it has been worked off.
    pub(super) fn run_branch_updates_later(self: &Arc<Self>, ctx: &Ctx<Self>) {
        let (this, ctx) = (Arc::clone(self), ctx.clone());
        ctx.clone().wait_until(async move {
            let run = ctx.keep_awake(this.run_branch_updates(&ctx));
            if let Err(error) = run.await {
                tracing::warn!(installation = %this.id, %error, "branch updates stopped; retrying");
                schedule(&ctx, 1).await;
            }
        });
    }

    async fn run_branch_updates(&self, ctx: &Ctx<Self>) -> Result<()> {
        let (here, elsewhere) = tokio::join!(
            self.run_lane(ctx, Lane::Here),
            self.run_lane(ctx, Lane::Elsewhere)
        );
        here.and(elsewhere)
    }

    async fn run_lane(&self, ctx: &Ctx<Self>, lane: Lane) -> Result<()> {
        let running = match lane {
            Lane::Here => &self.updating,
            Lane::Elsewhere => &self.fetching,
        };
        let _running = running.lock().await;
        let jobs = ctx.sql().query(lane.jobs(), None).await?;
        // The installation may have been removed, or its settings changed, since they were asked for.
        if !jobs.rows.is_empty() && !self.ask_plan(ctx).await? {
            return Ok(());
        }
        let mut retry = None;
        for row in &jobs.rows {
            let job = text(row, 0)?;
            let Some(pending) = pending(ctx, &job).await? else {
                continue;
            };
            let attempts = pending.attempts + 1;
            if let Err(error) = self.run_branch_update(ctx, pending).await {
                tracing::warn!(installation = %self.id, %job, attempts, error = %format!("{error:#}"),
                    "branch update did not finish");
                ctx.sql()
                    .execute(
                        "UPDATE _tartan_branch_updates SET attempts = attempts + 1 WHERE job = ?",
                        Some(vec![param_text(job.as_str())]),
                    )
                    .await?;
                retry = Some(retry.map_or(attempts, |least: i64| least.min(attempts)));
            }
        }
        if let Some(attempts) = retry {
            schedule(ctx, attempts).await;
        }
        Ok(())
    }

    /// Carries out one update unless an earlier attempt did, then tells the extension.
    #[tracing::instrument(name = "extension.branch_update", skip_all,
        fields(installation = %self.id, job = %pending.update.job(), target = %pending.update.target()))]
    async fn run_branch_update(&self, ctx: &Ctx<Self>, pending: Pending) -> Result<()> {
        let update = pending.update;
        let last = pending.attempts + 1 >= MAX_ATTEMPTS;
        let ran_before = pending.outcome.is_some();
        let outcome = match pending.outcome {
            Some(outcome) => outcome,
            None => {
                let ran = async {
                    let (spec, loaded) = self.installed(ctx).await?;
                    if let RefRequest::Start(start) = &update {
                        return self.start_build(ctx, &spec, start).await;
                    }
                    let location = git_location(&ctx.client()?, &spec.repo_id).await?;
                    if let RefRequest::Push(push) = &update {
                        // The configuration may have changed since the call asked.
                        let manifest = &loaded.package.manifest;
                        if let Some(message) = push_refusal(&spec, manifest, &push.url) {
                            return Ok(BranchOutcome::Refused {
                                code: RefusalCode::EgressDenied,
                                message,
                            });
                        }
                        let remotes = &services()?.remotes;
                        let pushed = remotes.push(&location, &key_owner(&spec), push).await?;
                        return Ok(BranchOutcome::Pushed(pushed));
                    }
                    let (owner, name) = split(&location)?;
                    if let Some(message) = self.vetoed(ctx, &spec, &update).await? {
                        return Ok(BranchOutcome::Refused {
                            code: RefusalCode::Refused,
                            message,
                        });
                    }
                    let updater = &services()?.branch_updater;
                    match &update {
                        RefRequest::Update(update) => {
                            let rule = AccessRule::for_update(ctx.client()?, &spec, update);
                            let rule = rule.as_ref().map(|rule| rule as &dyn LandingRule);
                            updater.run(owner, name, update, rule).await
                        }
                        RefRequest::Tag(tag) => updater.tag(owner, name, tag).await,
                        RefRequest::Push(_) | RefRequest::Start(_) => {
                            bail!("it does not move refs here")
                        }
                        RefRequest::Fetch(fetch) => updater.fetch(owner, name, fetch).await,
                        RefRequest::Approve(approval) => {
                            updater.approve(owner, name, approval).await
                        }
                    }
                };
                let outcome = match ran.await {
                    Ok(outcome) => outcome,
                    Err(error) if last => BranchOutcome::Refused {
                        code: RefusalCode::Failed,
                        message: format!("{error:#}"),
                    },
                    Err(error) => return Err(error),
                };
                // Telling the extension has its own attempts, and never moves the branch again.
                ctx.sql()
                    .execute(
                        "UPDATE _tartan_branch_updates SET outcome = ?, attempts = 0 WHERE job = ?",
                        Some(vec![
                            param_text(serde_json::to_string(&outcome)?),
                            param_text(update.job()),
                        ]),
                    )
                    .await?;
                outcome
            }
        };
        match self.tell(ctx, &update, &outcome).await {
            Err(error) if last && ran_before => {
                tracing::error!(installation = %self.id, job = %update.job(),
                    error = %format!("{error:#}"), "gave up telling the extension about a branch update");
                forget(ctx, update.job()).await
            }
            told => told,
        }
    }

    /// Why another extension does not let the update happen, if one does not.
    async fn vetoed(
        &self,
        ctx: &Ctx<Self>,
        spec: &InstallationSpec,
        request: &RefRequest,
    ) -> Result<Option<String>> {
        let client = ctx.client()?;
        let mut gates = ref_gates(&client, &spec.repo_id).await?;
        gates.retain(|gate| gate.installation_id != self.id);
        if gates.is_empty() {
            return Ok(None);
        }
        let (changes, principal, rights) = match request {
            RefRequest::Update(update) => {
                let mut changes = vec![RefChange {
                    ref_name: update.target.clone(),
                    old: Some(update.expected_target.clone()),
                    new: Some(update.expected_source.clone()),
                }];
                if update.delete_source {
                    changes.push(RefChange {
                        ref_name: update.source.clone(),
                        old: Some(update.expected_source.clone()),
                        new: None,
                    });
                }
                (changes, &update.principal, &update.rights)
            }
            RefRequest::Tag(tag) => {
                let change = RefChange {
                    ref_name: tag.name.clone(),
                    old: None,
                    new: Some(tag.commit.clone()),
                };
                (vec![change], &tag.principal, &tag.rights)
            }
            // It moves nothing in this repository.
            RefRequest::Push(_) | RefRequest::Start(_) => return Ok(None),
            // Proposals are no branch or tag that another extension could guard.
            RefRequest::Fetch(_) | RefRequest::Approve(_) => return Ok(None),
        };
        let ask = GateRefs {
            plan: None,
            changes,
            via: RefVia::Update {
                extension: spec.extension_id.clone(),
            },
            viewer: Caller::user(principal),
            rights: rights.clone(),
        };
        let repo = GatedRepo {
            id: &spec.repo_id,
            pool: ctx.inner().client_pool_name().map(str::to_owned),
        };
        match ask_ref_gates(&client, &repo, &gates, &ask).await? {
            GateReply::Allow => Ok(None),
            GateReply::Veto(message) => Ok(Some(message)),
            GateReply::NeedsCommits => bail!("a gate asked about commits the repository lacks"),
        }
    }

    /// Delivers `git.updated`, `git.tagged`, `git.pushed`, `git.fetched`, `git.approved` or
    /// `build.started` and forgets the request in one transaction.
    async fn tell(
        &self,
        ctx: &Ctx<Self>,
        update: &RefRequest,
        outcome: &BranchOutcome,
    ) -> Result<()> {
        let _call = self.calls.write().await;
        let (spec, loaded) = self.installed(ctx).await?;
        let envelope = Envelope {
            id: format!("{}:{}", self.id, update.job()),
            seq: 0,
            source: "host:git".to_owned(),
            kind: update.event_kind().to_owned(),
            at_ms: crate::sql::now_ms(),
            data: update.event_data(outcome),
            traceparent: None,
            tracestate: None,
        };
        let limits = loaded.package.manifest.limits_for(CallEntry::Event);
        let tx = self.begin_call_tx(ctx, "ext_git_updated", limits).await?;
        let staged = async {
            let mut env = self.environment(
                &spec,
                &loaded,
                CallEntry::Event,
                self.tx_sql(ctx, tx.clone()),
            );
            env.git = self.git(ctx, &spec, &loaded, None);
            env.builds = self.builds(ctx, &spec, &loaded, Starter::Nobody);
            let event = to_extension_event(&envelope, &spec);
            let called = loaded.component.on_event(env, &event).await?;
            if let Err(error) = called.result {
                bail!("on-event refused {}: {error:?}", update.event_kind());
            }
            let prepared =
                self.prepare_effects(&spec, &loaded.package.manifest, None, called.effects)?;
            let staged = self.stage_effects_in_tx(&tx, &spec, prepared).await?;
            tx.execute(
                "DELETE FROM _tartan_branch_updates WHERE job = ?",
                Some(vec![param_text(update.job())]),
            )
            .await?;
            Ok(staged)
        };
        let staged = match staged.await {
            Ok(staged) => staged,
            Err(error) => {
                let _ = tx.rollback().await;
                return Err(error);
            }
        };
        if let Err(error) = tx.commit().await {
            let _ = tx.rollback().await;
            return Err(error);
        }
        self.finish_committed_effects(ctx, staged).await
    }
}

async fn pending(ctx: &Ctx<Extension>, job: &str) -> Result<Option<Pending>> {
    let found = ctx
        .sql()
        .query(
            "SELECT request, outcome, attempts FROM _tartan_branch_updates WHERE job = ?",
            Some(vec![param_text(job)]),
        )
        .await?;
    let Some(row) = found.rows.first() else {
        return Ok(None);
    };
    Ok(Some(Pending {
        update: serde_json::from_str(&text(row, 0)?)?,
        outcome: crate::sql::optional_text(row, 1)?
            .map(|json| serde_json::from_str(&json))
            .transpose()?,
        attempts: crate::sql::integer(row, 2)?,
    }))
}

async fn forget(ctx: &Ctx<Extension>, job: &str) -> Result<()> {
    ctx.sql()
        .execute(
            "DELETE FROM _tartan_branch_updates WHERE job = ?",
            Some(vec![param_text(job)]),
        )
        .await?;
    Ok(())
}

/// Forgets every pending update: a removed installation moves no branches.
pub(super) async fn forget_all(ctx: &Ctx<Extension>) -> Result<()> {
    ctx.sql()
        .execute("DELETE FROM _tartan_branch_updates", None)
        .await?;
    Ok(())
}

/// Whether updates are waiting, such as after a restart.
pub(super) async fn waiting(ctx: &Ctx<Extension>) -> Result<bool> {
    let found = ctx
        .sql()
        .query("SELECT 1 FROM _tartan_branch_updates LIMIT 1", None)
        .await?;
    Ok(!found.rows.is_empty())
}

/// Runs the queue `attempts` steps of a growing delay from now; at once for none.
pub(super) async fn schedule(ctx: &Ctx<Extension>, attempts: i64) {
    let delay = Duration::from_secs(u64::try_from(attempts * attempts * 2).unwrap_or(0));
    let scheduled = match rivetkit::action::encode_positional(&RunBranchUpdates {}) {
        Ok(args) => ctx
            .schedule()
            .after(delay, RunBranchUpdates::NAME, &args)
            .await
            .map(|_| ()),
        Err(error) => Err(error),
    };
    if let Err(error) = scheduled {
        tracing::error!(%error, "could not schedule branch updates");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(git: &str) -> Manifest {
        Manifest::parse(
            format!(
                r#"{{"id":"a","name":"A","version":"1.0.0","api":"tartan:ext@0.2.0",
                    "storage":{{"scope":"repo"}},"permissions":{{"git":{git}}}}}"#
            )
            .as_bytes(),
        )
        .expect("valid manifest")
    }

    fn installation() -> InstallationSpec {
        InstallationSpec {
            installation_id: "i".into(),
            extension_id: "a".into(),
            version: "1.0.0".into(),
            digest: "d".into(),
            config: "{}".into(),
            parent_id: "g".into(),
            repo_id: "r".into(),
            path: "acme/api".into(),
            project: None,
        }
    }

    #[tokio::test]
    async fn local_git_bindings_preserve_read_checks_and_key_ownership() -> Result<()> {
        struct Branch;
        #[async_trait]
        impl crate::GitBrowser for Branch {
            async fn browse(
                &self,
                owner: &str,
                name: &str,
                rest: &str,
                _: Option<&str>,
                _: Option<&str>,
            ) -> Result<crate::BrowseReply> {
                assert_eq!((owner, name, rest), ("acme", "api", "resolve/main"));
                Ok(crate::BrowseReply {
                    status: 200,
                    content_type: None,
                    cache_control: None,
                    etag: None,
                    body: br#"{"kind":"branch","ref":"main","path":"","sha":"abc"}"#.to_vec(),
                })
            }
        }
        let bindings = GitBindings {
            browser: Arc::new(Branch),
            objects: Arc::new(crate::WalgitClient::new("http://127.0.0.1:1", None)),
            remotes: Arc::new(crate::NoRemotes),
        };
        let spec = installation();
        let client = rivetkit::client::Client::new(rivetkit::client::ClientConfig::new(
            "http://127.0.0.1:1",
        ));
        let git = RepoGit::new(bindings, client, &spec, &manifest("[]"), None);
        let denied = git
            .resolve("refs/heads/main")
            .await
            .expect_err("no read permission");
        assert!(denied.to_string().contains("permissions.git read"));
        assert_eq!(git.deploy_key("default").await?, None);
        let browser = git.bindings.browser.as_ref();
        assert_eq!(
            crate::services::resolve_ref(browser, "acme", "api", "refs/heads/main")
                .await?
                .as_deref(),
            Some("abc")
        );
        assert_eq!(
            crate::services::resolve_ref(browser, "acme", "api", "refs/tags/main").await?,
            None
        );
        Ok(())
    }

    #[test]
    fn only_a_writer_through_a_repository_installation_moves_branches() {
        let mut spec = installation();
        let person = Caller::user("acct_1");
        let holding = |rights: &[&str]| Held::of(rights, "a", std::iter::empty());
        let write = holding(&["read", "write"]);
        let read = holding(&["read"]);
        let grant = |held| GitGrant {
            viewer: &person,
            held,
        };
        let update = manifest(r#"["read","update"]"#);
        assert_eq!(update_refusal(&spec, &update, Some(&grant(&write))), None);
        assert_eq!(
            update_refusal(&spec, &update, Some(&grant(&read))).as_deref(),
            Some("write")
        );
        assert_eq!(
            update_refusal(&spec, &update, None).as_deref(),
            Some("write")
        );
        assert_eq!(
            update_refusal(&spec, &manifest(r#"["read"]"#), Some(&grant(&write))).as_deref(),
            Some("grant")
        );
        let tags = manifest(r#"["tag"]"#);
        assert_eq!(tag_refusal(&tags, Some(&grant(&write))), None);
        assert_eq!(
            tag_refusal(&tags, Some(&grant(&read))).as_deref(),
            Some("write")
        );
        assert_eq!(tag_refusal(&tags, None).as_deref(), Some("write"));
        assert_eq!(
            tag_refusal(&update, Some(&grant(&write))).as_deref(),
            Some("grant")
        );
        // Whoever may take part proposes; only a writer lets CI run.
        let take_part = holding(&["read", "participate"]);
        let fetch = manifest(r#"["fetch"]"#);
        let refused = |rights, right| proposal_refusal(&spec, &fetch, Some(&grant(rights)), right);
        assert_eq!(refused(&take_part, Right::Participate), None);
        assert_eq!(refused(&write, Right::Participate), None);
        assert_eq!(
            refused(&read, Right::Participate).as_deref(),
            Some("participate")
        );
        assert_eq!(refused(&take_part, Right::Write).as_deref(), Some("write"));
        assert_eq!(refused(&write, Right::Write), None);
        assert_eq!(
            proposal_refusal(&spec, &update, Some(&grant(&write)), Right::Write).as_deref(),
            Some("grant")
        );
        spec.project = Some(crate::actors::installations::ProjectRef {
            name: "web".into(),
            root: "web".into(),
            ..Default::default()
        });
        assert!(update_refusal(&spec, &update, Some(&grant(&write))).is_some());
    }

    #[test]
    fn an_installation_reaches_only_the_hosts_its_configuration_names() {
        let manifest = Manifest::parse(
            br#"{"id":"a","name":"A","version":"1.0.0","api":"tartan:ext@0.2.0",
                "storage":{"scope":"repo"},"permissions":{"git":["push"]},
                "egress":{"from":["mirrors.*.url"]}}"#,
        )
        .expect("valid");
        let mut spec = InstallationSpec {
            installation_id: "i".into(),
            extension_id: "a".into(),
            version: "1.0.0".into(),
            digest: "d".into(),
            config: json!({
                "note": "git@example.com:acme/web.git",
                "mirrors": {
                    "gitlab": {"url": "git@gitlab.com:acme/web.git"},
                    "other": {"url": "ssh://git@git.example.org:2222/web.git"},
                },
            })
            .to_string(),
            parent_id: "g".into(),
            repo_id: "r".into(),
            path: "acme/api".into(),
            project: None,
        };
        for (url, reached) in [
            ("git@gitlab.com:acme/web.git", true),
            ("ssh://git@gitlab.com:22/acme/other.git", true),
            ("ssh://git@git.example.org:2222/web.git", true),
            ("ssh://git@git.example.org/web.git", false),
            ("git@example.com:acme/web.git", false),
            ("https://gitlab.com/acme/web.git", false),
        ] {
            let refusal = push_refusal(&spec, &manifest, url);
            assert_eq!(refusal.is_none(), reached, "{url}: {refusal:?}");
        }
        spec.config = "{}".into();
        assert_eq!(
            push_refusal(&spec, &manifest, "git@gitlab.com:acme/web.git").as_deref(),
            Some(EGRESS_DENIED)
        );
    }

    #[test]
    fn only_an_admin_makes_deploy_keys() {
        let manifest = Manifest::parse(
            br#"{"id":"a","name":"A","version":"1.0.0","api":"tartan:ext@0.2.0",
                "storage":{"scope":"repo"},"permissions":{"git":["push"]},
                "egress":{"from":["url"]}}"#,
        )
        .expect("valid");
        let person = Caller::user("acct_1");
        let refusal = |rights: &[&str]| {
            let held = Held::of(rights, "a", std::iter::empty());
            let grant = GitGrant {
                viewer: &person,
                held: &held,
            };
            deploy_key_refusal(&manifest, Some(&grant))
        };
        assert_eq!(refusal(&["read", "write"]).as_deref(), Some("admin"));
        assert_eq!(refusal(&["read", "write", "admin"]), None);
        assert_eq!(
            deploy_key_refusal(&manifest, None).as_deref(),
            Some("admin")
        );
    }

    #[test]
    fn an_agent_pushes_as_the_person_it_acts_for() {
        let update = GitUpdate {
            job: "1".into(),
            target: "refs/heads/main".into(),
            expected_target: "a".repeat(40),
            source: "refs/heads/topic".into(),
            expected_source: "b".repeat(40),
            strategy: GitStrategy::Rebase,
            message: None,
            delete_source: false,
        };
        let agent = Caller::agent("t1", "acct_1");
        let rights = ["read".to_owned(), "pulls.land".to_owned()];
        let by = CalledBy {
            viewer: &agent,
            rights: &rights,
        };
        let stored = requested(update.clone(), Some(by)).expect("a person");
        assert_eq!(stored.principal, "acct_1");
        assert_eq!(stored.rights, rights);
        assert!(requested(update, None).is_err());
    }
}
