//! The repository actor: one per repository. Git storage belongs to the [`GitHost`]; this
//! actor owns the repository's forge state and turns the host's ref events into forge events.
//!
//! [`GitHost`]: crate::GitHost

use std::sync::Arc;

use anyhow::{Context as _, Result, bail};
use async_trait::async_trait;
use rivetkit::prelude::*;
use rivetkit::{Handler, action};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::actors::group::NodeInfo;
use crate::actors::group::moves::Relocate;
use crate::actors::installations::{
    self, Applied, INSTALLATIONS_SCHEMA, InstallationInfo, InstallationQuery, ListInstallations,
    Packages, Plan,
};
use crate::actors::issue_keys::IssueOwners;
use crate::actors::oci::{
    ListOciTagged, ListOciTags, MoveReleaseTag, OCI_SCHEMA, OciBlobQuery, PromoteOciImage,
    PutOciManifest, RecordOciBlob, ResolveOciManifest,
};
use crate::actors::projects::{self, ListProjects, PROJECTS_SCHEMA, ProjectInfo, ProjectQuery};
use crate::actors::repo_access::{self, MirroredBranches};
use crate::actors::revisions::{ChangeRevisions, REVISIONS_SCHEMA};
use crate::actors::signing::{
    self, BranchSignatures, CONFIG_BRANCH, ConfigStatusQuery, Gate, ProofReferenced,
    RecheckSignature, RefSignatures, SIGNING_SCHEMA, SignatureQuery, Verify, VerifySchedules,
};
use crate::actors::{CallerSpan, trace_actor_rpc};
use crate::actors::{Destroy, apply_schema, destroy_quietly, key_id, table_exists};
use crate::clients::TypedClientExt;
use crate::event_log::{EVENT_LOG_SCHEMA, ReadEvents, ReadRecentEvents, append, read, read_recent};
use crate::outbox::{Flush, Outbox, SubscriberSource};
use crate::plan::{PlanEntry, PlanQuery, Subscriber, WhoWants};
use crate::rollup::{self, ChildCount, PushOpenIssues, ROLLUP_SCHEMA, ReportOpenIssues};
use crate::services::services;
use crate::sql::{param_integer, param_text, text};
use crate::{Envelope, NodePath, RefEvent};
use crate::{PullEvents, Pulled};
use tartan_telemetry::{Operation, step, wait};

/// The operation of applying the configuration at the head of `main`.
const APPLY: &str = "config.apply";

/// The repository actor.
#[derive(Debug)]
pub struct Repo {
    pub(crate) id: String,
    pub(crate) outbox: Arc<Outbox>,
    // One reconciliation at a time; each applies the latest recorded `main`.
    reconciling: tokio::sync::Mutex<()>,
    // One `verify` run at a time (design D8, *Serialised runs*).
    pub(crate) verifying: tokio::sync::Mutex<()>,
    // Set by a `verify` wake that found a run in progress, so the run looks at the queue again.
    pub(crate) verify_rerun: std::sync::atomic::AtomicBool,
    // Serialises `ensure_verify_at`, so two callers never both register a schedule. Never held
    // while `verifying` is acquired.
    pub(crate) verify_schedule_lock: tokio::sync::Mutex<()>,
    // Extensions are told that they were removed, or are back, one round at a time.
    syncing: tokio::sync::Mutex<()>,
    // Set once every installation's registrations are known.
    backfilled: tokio::sync::OnceCell<()>,
}

// `node` records where the repository is in the tree and on the Git host. A repository created
// in an org-based forge also has the old `repo (id, org_id, org_slug, slug)` table, which is
// read until the migration records its `node` row.
const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS node (
        id TEXT PRIMARY KEY,
        parent_id TEXT NOT NULL,
        path TEXT NOT NULL,
        git_owner TEXT NOT NULL,
        git_name TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS host_pushes (
        seq INTEGER PRIMARY KEY
    );
    CREATE TABLE IF NOT EXISTS host_ref_updates (
        seq INTEGER NOT NULL,
        ref_name TEXT NOT NULL,
        PRIMARY KEY (seq, ref_name)
    );
    CREATE TABLE IF NOT EXISTS repo_visibility (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        private INTEGER NOT NULL
    );
    CREATE TABLE IF NOT EXISTS repo_image (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        url TEXT
    );
    DROP TABLE IF EXISTS repo_mirrors;
    CREATE TABLE IF NOT EXISTS config_head (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        sha TEXT NOT NULL,
        applied INTEGER NOT NULL DEFAULT 0
    );
";

/// Where a repository actor runs, and what it is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoStatus {
    /// Whether the applied configuration restricts browsing to the people of `access`.
    pub private: bool,
    /// Who else may do what, in the applied configuration.
    #[serde(default)]
    pub access: tartan_config::access::Access,
    /// The repository actor's id.
    pub id: String,
    /// The parent group's id.
    pub parent_id: String,
    /// The repository's path.
    pub path: NodePath,
    /// Its location on the Git host, `owner/name`.
    pub git_location: String,
    /// The Rivet pool hosting the actor.
    pub pool: Option<String>,
    /// The open issues of the repository's installations.
    #[serde(default)]
    pub open_issues: u64,
    /// The image file the applied configuration names.
    #[serde(default)]
    pub image: Option<RepoImage>,
}

/// An image file in the repository: its path from the repository's root, at a commit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoImage {
    /// The file's path from the repository's root.
    pub path: String,
    /// The commit to read it at: the configuration's.
    pub sha: String,
}

/// Where a repository is: in the tree, and on the Git host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RepoNode {
    pub(crate) parent_id: String,
    pub(crate) path: NodePath,
    pub(crate) git_owner: String,
    pub(crate) git_name: String,
}

impl RepoNode {
    /// The Git host's `owner/name` for the repository.
    pub(crate) fn git_location(&self) -> String {
        format!("{}/{}", self.git_owner, self.git_name)
    }
}

/// Creates the repository on the Git host and records its identity. Sent by its parent group;
/// repeating it changes nothing.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Init {
    /// The repository actor's id, which is also its key.
    pub id: String,
    /// The parent group's id.
    pub parent_id: String,
    /// The repository's path.
    pub path: NodePath,
    /// The Git host owner it is stored under.
    pub git_owner: String,
    /// The Git host name it is stored under.
    pub git_name: String,
}

impl Action for Init {
    type Output = ();

    const NAME: &'static str = "init";
}

/// Records where a repository created in an org now is in the tree; its Git host location
/// stays `<org>/<repo>`. Sent by its group during migration; repeating it changes nothing.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Adopt {
    /// The repository actor's id.
    pub id: String,
    /// The group, which was its org.
    pub parent_id: String,
    /// Its path, `<org>/<repo>`.
    pub path: NodePath,
    /// The Git host owner, the org's slug.
    pub git_owner: String,
    /// The Git host name, the repository's slug.
    pub git_name: String,
}

impl Action for Adopt {
    type Output = ();

    const NAME: &'static str = "adopt";
}

/// Records ref events from the Git host. Events already recorded are skipped, so the host may
/// deliver them more than once. Returns how many forge events were appended.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RecordRefEvents {
    /// The host's events for this repository, in its log order.
    pub events: Vec<RefEvent>,
}

impl Action for RecordRefEvents {
    type Output = u32;

    const NAME: &'static str = "recordRefEvents";
}

/// Reads `main` from the Git host again and applies the configuration at its commit, whether or
/// not it was applied before: for a push the forge never heard of, and for a configuration that
/// stayed unapplied after its retries. It moves no ref, and the signing rule holds as for a push.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RefreshMain {}

/// What a [`RefreshMain`] did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum RefreshOutcome {
    /// The configuration at `commit` is being applied.
    Applying {
        /// `main`'s commit on the Git host.
        commit: String,
        /// The commit the forge had last heard of, `None` when it had heard of none.
        known: Option<String>,
    },
    /// The repository has no `main`.
    NoMain,
    /// `main` moved during the refresh, and that push applies its own configuration.
    Moved,
    /// `main` is at a commit the forge never heard of, and a signing rule is in force. Only a
    /// push is checked against the rule, so nothing is applied.
    Unchecked {
        /// `main`'s commit on the Git host.
        commit: String,
    },
}

impl Action for RefreshMain {
    type Output = RefreshOutcome;

    const NAME: &'static str = "refreshMain";
}

/// Deletes what the repository holds outside its own actor (spec forge-tree, *Deleting*): its
/// installations stop receiving events and are destroyed, and the Git host drops its storage.
/// Sent by its parent group before it removes the child; repeating it changes nothing. The
/// actor itself is destroyed last, with [`Destroy`](crate::actors::Destroy).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct DeleteRepo {
    /// The Git host's `owner/name` from the parent record. If initialization never
    /// finished, there is no repository node to read it from.
    pub git_location: Option<String>,
}

impl Action for DeleteRepo {
    type Output = ();

    const NAME: &'static str = "deleteRepo";
}

/// Tells the extensions that were removed, or are back, so. The repository schedules it when an
/// earlier attempt failed for some.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SyncInstallations {
    /// How many attempts failed before.
    pub attempt: u32,
}

impl Action for SyncInstallations {
    type Output = ();

    const NAME: &'static str = "syncInstallations";
}

/// What and where the repository actor is.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RepoStatusQuery {}

impl Action for RepoStatusQuery {
    type Output = RepoStatus;

    const NAME: &'static str = "status";
}

/// The image file the latest applied repository configuration names, if any.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RepoImageQuery {}

impl Action for RepoImageQuery {
    type Output = Option<RepoImage>;

    const NAME: &'static str = "image";
}

crate::actors::action_set!(
    RepoActions = [
        Init,
        Adopt,
        RecordRefEvents,
        RepoStatusQuery,
        RepoImageQuery,
        MirroredBranches,
        RecordOciBlob,
        OciBlobQuery,
        ResolveOciManifest,
        ListOciTags,
        PutOciManifest,
        ListOciTagged,
        PromoteOciImage,
        MoveReleaseTag,
        InstallationQuery,
        IssueOwners,
        ListInstallations,
        ListProjects,
        ProjectQuery,
        ReadEvents,
        ReadRecentEvents,
        crate::ReadWebhookEvents,
        Flush,
        PlanQuery,
        WhoWants,
        SyncInstallations,
        PullEvents,
        ReportOpenIssues,
        PushOpenIssues,
        Verify,
        SignatureQuery,
        RefSignatures,
        BranchSignatures,
        ConfigStatusQuery,
        RecheckSignature,
        ProofReferenced,
        VerifySchedules,
        ChangeRevisions,
        ReconcileConfig,
        RefreshMain,
        Relocate,
        DeleteRepo,
        Destroy,
    ]
);

#[async_trait]
impl Actor for Repo {
    type Input = ();
    type Actions = RepoActions;
    type Events = ();
    type ConnParams = ();
    type Action = action::Raw;

    crate::actors::note_callers!();

    async fn create(ctx: &Ctx<Self>) -> Result<Self> {
        apply_schema(ctx.sql(), EVENT_LOG_SCHEMA).await?;
        apply_schema(ctx.sql(), SCHEMA).await?;
        installations::migrate(ctx.sql()).await?;
        apply_schema(ctx.sql(), INSTALLATIONS_SCHEMA).await?;
        installations::upgrade(ctx.sql()).await?;
        apply_schema(ctx.sql(), PROJECTS_SCHEMA).await?;
        for column in [
            "display_name",
            "group_name",
            "image",
            "ci_pipelines",
            "ci_refs",
            "ci_environments",
            "ci_schedules",
            "ci_manual",
            "ci_inputs",
            "applied_sha",
        ] {
            crate::actors::add_column(ctx.sql(), "projects", column, "TEXT").await?;
        }
        crate::actors::add_column(ctx.sql(), "repo_image", "sha", "TEXT").await?;
        for column in ["checked_sha", "report"] {
            crate::actors::add_column(ctx.sql(), "project_discovery", column, "TEXT").await?;
        }
        apply_schema(ctx.sql(), SIGNING_SCHEMA).await?;
        apply_schema(ctx.sql(), REVISIONS_SCHEMA).await?;
        apply_schema(ctx.sql(), ROLLUP_SCHEMA).await?;
        apply_schema(ctx.sql(), OCI_SCHEMA).await?;
        apply_schema(ctx.sql(), repo_access::ACCESS_SCHEMA).await?;
        let id = key_id(ctx.key())?;
        let outbox = Outbox::new(format!("repo:{id}"));
        outbox.set_repo(id.clone());
        Ok(Self {
            outbox,
            id,
            reconciling: tokio::sync::Mutex::new(()),
            verifying: tokio::sync::Mutex::new(()),
            verify_rerun: std::sync::atomic::AtomicBool::new(false),
            verify_schedule_lock: tokio::sync::Mutex::new(()),
            syncing: tokio::sync::Mutex::new(()),
            backfilled: tokio::sync::OnceCell::new(),
        })
    }

    async fn on_start(self: Arc<Self>, ctx: Ctx<Self>) -> Result<()> {
        self.outbox.flush_later(&ctx, SubscriberSource::Forge);
        // Queued signature checks are scheduled first; a schedule lost to a crash is recovered
        // and a surviving one is not duplicated.
        if let Err(error) = self.schedule_queue(&ctx).await {
            // The next push or start schedules the queue again.
            tracing::error!(repo = %self.id, %error, "could not schedule queued signature checks");
        }
        // Verified records the identity actor was not told of are told now.
        let (repo, background) = (Arc::clone(&self), ctx.clone());
        ctx.wait_until(async move {
            if let Err(error) = repo.replay_recorded(&background).await {
                tracing::warn!(repo = %repo.id, %error, "could not replay verified signature records");
            }
        });
        projects::resume_timed_out_discovery(&ctx).await?;
        // A configuration recorded but not applied before the actor stopped is applied now.
        self.reconcile_later(&ctx);
        // A repository not counted yet asks its installations for their counts; one counted
        // reports a total its parent may not have yet.
        self.push_open_issues_later(&ctx);
        Ok(())
    }
}

impl Repo {
    /// Reports the repository's open-issue total to its group in the background, retrying on
    /// failure. Before the first count, it asks each installation to report its own.
    fn push_open_issues_later(self: &Arc<Self>, ctx: &Ctx<Self>) {
        let (repo, ctx) = (Arc::clone(self), ctx.clone());
        ctx.clone().wait_until(async move {
            if let Err(error) = repo.push_open_issues(&ctx).await {
                tracing::warn!(repo = %repo.id, %error, "could not report open issues; retrying");
                rollup::schedule_retry(&ctx, &repo.id).await;
            }
        });
    }

    async fn push_open_issues(&self, ctx: &Ctx<Self>) -> Result<()> {
        let client = ctx.client()?;
        if !rollup::counted(ctx.sql()).await? {
            for installation in installations::list_all(ctx).await? {
                let pool = ctx.inner().client_pool_name().map(str::to_owned);
                crate::extension_handle(&client, &installation.installation_id, pool)?
                    .send(PushOpenIssues {})
                    .await?;
            }
            // Every installation has been asked; their reports arrive as they count.
            rollup::record(ctx.sql(), Vec::new()).await?;
        }
        let Some(report) = rollup::pending(ctx.sql(), &self.id).await? else {
            return Ok(());
        };
        let version = report.version;
        // Before its identity is recorded a repository has no group to report to; Init or
        // Adopt starts it again.
        let Ok(node) = self.node(ctx).await else {
            return Ok(());
        };
        client
            .get_typed::<crate::Group>(
                crate::actors::GROUP,
                [node.parent_id.as_str()],
                rivetkit::client::GetOptions::default(),
            )?
            .send(report)
            .await?;
        rollup::mark_reported_to(ctx.sql(), version, ("node", &node.parent_id)).await
    }

    pub(crate) fn source(&self) -> String {
        format!("repo:{}", self.id)
    }

    /// Where the repository is, or an error before [`Init`]. A repository created in an org
    /// that is not migrated yet is read from its old table: its group has the org's id, its path
    /// is `<org>/<repo>`, and so is its Git host location.
    pub(crate) async fn node(&self, ctx: &Ctx<Self>) -> Result<RepoNode> {
        let result = ctx
            .sql()
            .query(
                "SELECT parent_id, path, git_owner, git_name FROM node",
                None,
            )
            .await?;
        if let Some(row) = result.rows.first() {
            return Ok(RepoNode {
                parent_id: text(row, 0)?,
                path: text(row, 1)?.parse()?,
                git_owner: text(row, 2)?,
                git_name: text(row, 3)?,
            });
        }
        if table_exists(ctx.sql(), "repo").await? {
            let result = ctx
                .sql()
                .query("SELECT org_id, org_slug, slug FROM repo", None)
                .await?;
            if let Some(row) = result.rows.first() {
                let (org_slug, slug) = (text(row, 1)?, text(row, 2)?);
                return Ok(RepoNode {
                    parent_id: text(row, 0)?,
                    path: format!("{org_slug}/{slug}").parse()?,
                    git_owner: org_slug,
                    git_name: slug,
                });
            }
        }
        bail!("repository {} has not been initialized", self.id)
    }
}

impl Handler<Init> for Repo {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: Init) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "repo", Init::NAME, async move {
            if action.id != self.id {
                bail!("init for repository {} sent to {}", action.id, self.id);
            }
            let services = services()?;
            services
                .git_admin()
                .create_repo(&action.git_owner, &action.git_name)
                .await?;
            let clone_url = services.clone_url(&action.path);
            let source = self.source();
            crate::sql::run_tx(ctx.sql(), "init_repo", move |tx| async move {
                let inserted = insert_node(
                    &tx,
                    &action.id,
                    &action.parent_id,
                    &action.path,
                    &action.git_owner,
                    &action.git_name,
                )
                .await?;
                if inserted {
                    let data = json!({
                        "repo_id": action.id,
                        "parent_id": action.parent_id,
                        "path": action.path,
                        "clone_url": clone_url,
                    });
                    append(&tx, &source, "repo.ready", data).await?;
                }
                Ok(())
            })
            .await?;
            self.outbox.flush_later(&ctx, SubscriberSource::Forge);
            self.push_open_issues_later(&ctx);
            Ok(())
        })
        .await
    }
}

async fn insert_node(
    tx: &rivetkit::SqliteTransaction,
    id: &str,
    parent_id: &str,
    path: &NodePath,
    git_owner: &str,
    git_name: &str,
) -> Result<bool> {
    let inserted = tx
        .execute(
            "INSERT OR IGNORE INTO node (id, parent_id, path, git_owner, git_name)
             VALUES (?, ?, ?, ?, ?)",
            Some(vec![
                param_text(id),
                param_text(parent_id),
                param_text(path.to_string()),
                param_text(git_owner),
                param_text(git_name),
            ]),
        )
        .await?;
    Ok(inserted.changes == 1)
}

impl Handler<Adopt> for Repo {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: Adopt) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "repo", Adopt::NAME, async move {
            if action.id != self.id {
                bail!("adopt for repository {} sent to {}", action.id, self.id);
            }
            crate::sql::run_tx(ctx.sql(), "adopt_repo", move |tx| async move {
                insert_node(
                    &tx,
                    &action.id,
                    &action.parent_id,
                    &action.path,
                    &action.git_owner,
                    &action.git_name,
                )
                .await?;
                Ok(())
            })
            .await?;
            // A migrated repository is counted from its installations' own records.
            self.push_open_issues_later(&ctx);
            Ok(())
        })
        .await
    }
}

impl Repo {
    async fn relocate(self: &Arc<Self>, ctx: &Ctx<Self>, to: Relocate) -> Result<()> {
        // A plan being written counts its revision from the one it read.
        let _reconciling = self.reconciling.lock().await;
        let (id, source) = (self.id.clone(), self.source());
        let clone_url = services()?.clone_url(&to.path);
        let known = crate::sql::run_tx(ctx.sql(), "relocate_repo", move |tx| async move {
            let result = tx.execute("SELECT parent_id, path FROM node", None).await?;
            let Some(row) = result.rows.first() else {
                return Ok(false);
            };
            let (parent, from) = (text(row, 0)?, text(row, 1)?);
            let path = to.path.to_string();
            if parent == to.parent_id && from == path {
                return Ok(true);
            }
            tx.execute(
                "UPDATE node SET parent_id = ?, path = ?",
                Some(vec![
                    param_text(to.parent_id.as_str()),
                    param_text(path.as_str()),
                ]),
            )
            .await?;
            if parent != to.parent_id {
                rollup::report_again(&tx).await?;
            }
            // Every extension reads where it is installed again with its next call or event.
            tx.execute(
                "UPDATE installations
                 SET revision = (SELECT MAX(revision) FROM installations) + 1",
                None,
            )
            .await?;
            if from != path {
                let data = json!({
                    "repo_id": id,
                    "parent_id": to.parent_id,
                    "from": from,
                    "path": path,
                    "clone_url": clone_url,
                    "by": to.by,
                });
                append(&tx, &source, "repo.moved", data).await?;
            }
            Ok(true)
        })
        .await?;
        if known {
            self.outbox.flush_later(ctx, SubscriberSource::Forge);
            self.push_open_issues_later(ctx);
        }
        Ok(())
    }
}

impl Handler<Relocate> for Repo {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: Relocate) -> Result<Vec<NodeInfo>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "repo", Relocate::NAME, async move {
            self.relocate(&ctx, action).await?;
            Ok(Vec::new())
        })
        .await
    }
}

impl Handler<RecordRefEvents> for Repo {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: RecordRefEvents) -> Result<u32> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "repo", RecordRefEvents::NAME, async move {
            self.handle_record_ref_events(ctx, action).await
        })
        .await
    }
}

impl Repo {
    async fn handle_record_ref_events(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: RecordRefEvents,
    ) -> Result<u32> {
        let location = self.node(&ctx).await?.git_location();
        let mut events = Vec::with_capacity(action.events.len());
        let mut observations = Vec::new();
        for mut event in action.events {
            if event.repo != location {
                bail!(
                    "ref event for {} sent to repository at {location}",
                    event.repo
                );
            }
            // A push that a gate is still reading.
            if event.ref_name.starts_with(crate::ref_gates::INCOMING) {
                continue;
            }
            let seq: u64 = event.walgit.seq.parse()?;
            if event.ref_name == crate::provenance::REF {
                // Never trigger CI or recursively annotate a notes update.
                continue;
            }
            let (account, observation) = crate::provenance::split_marker(&event.pusher, seq);
            event.pusher = account.to_owned();
            if let Some(observation) = observation
                && event.ref_name.starts_with("refs/heads/")
                && event.action != "delete"
            {
                observations.push((event.new.clone(), observation));
            }
            events.push((seq, event));
        }
        // The host's log order; a stable sort keeps the order of updates within one push.
        events.sort_by_key(|(seq, _)| *seq);

        let source = self.source();
        let (appended, config_moved, queued) =
            crate::sql::run_tx(ctx.sql(), "record_ref_events", move |tx| async move {
                let mut appended = 0_u32;
                let mut config_head = None;
                let mut queued = false;
                for (seq, event) in events {
                    let (pusher, trusted) = crate::walgit::read_pusher(&event.pusher);
                    // Preserve attribution and CI trust, but a mirror import never closes issues.
                    let imported = pusher.strip_suffix(";import");
                    let pusher = imported.unwrap_or(pusher);
                    let seq_param = param_integer(i64::try_from(seq)?);
                    let new_push = tx
                        .execute(
                            "INSERT OR IGNORE INTO host_pushes (seq) VALUES (?)",
                            Some(vec![seq_param.clone()]),
                        )
                        .await?;
                    if new_push.changes == 1 {
                        let data = json!({
                            "host_seq": seq,
                            "pusher": pusher,
                            "entry_kind": event.walgit.entry_kind,
                        });
                        append(&tx, &source, "push.accepted", data).await?;
                        appended += 1;
                    }
                    let new_update = tx
                        .execute(
                            "INSERT OR IGNORE INTO host_ref_updates (seq, ref_name)
                             VALUES (?, ?)",
                            Some(vec![seq_param, param_text(event.ref_name.as_str())]),
                        )
                        .await?;
                    if new_update.changes == 1 {
                        let mut data = json!({
                            "host_seq": seq,
                            "action": event.action,
                            "ref_type": event.ref_type,
                            "ref_name": event.ref_name,
                            "old": event.old,
                            "new": event.new,
                            "pusher": pusher,
                        });
                        if imported.is_some() {
                            data["imported"] = json!(true);
                        }
                        if !trusted {
                            data["trusted"] = json!(false);
                        }
                        append(&tx, &source, "ref.updated", data).await?;
                        appended += 1;
                        if signing::is_checked_ref(&event.ref_name, &event.new) {
                            signing::enqueue(
                                &tx,
                                i64::try_from(seq)?,
                                &event.ref_name,
                                &event.old,
                                &event.new,
                            )
                            .await?;
                            queued = true;
                        } else if signing::is_zero(&event.new) {
                            signing::record_deletion(&tx, i64::try_from(seq)?, &event.ref_name)
                                .await?;
                        }
                        let moved = event.ref_name == CONFIG_BRANCH
                            && !event.new.bytes().all(|b| b == b'0');
                        if moved {
                            config_head = Some(event.new.clone());
                        }
                    }
                }
                if let Some(sha) = &config_head {
                    tx.execute(
                        "INSERT INTO config_head (id, sha, applied) VALUES (1, ?, 0)
                         ON CONFLICT (id) DO UPDATE SET sha = excluded.sha, applied = 0",
                        Some(vec![param_text(sha.as_str())]),
                    )
                    .await?;
                }
                Ok((appended, config_head.is_some(), queued))
            })
            .await?;
        if appended > 0 {
            self.outbox.flush_later(&ctx, SubscriberSource::Forge);
            self.wake_ci_later(&ctx);
        }
        if config_moved {
            self.reconcile_later(&ctx);
        }
        if queued {
            // The rows are recorded, and a redelivery of these events would queue nothing, so
            // a failure to register the schedule is not the push's failure: the next push or
            // `on_start` registers it.
            if let Err(error) = self.ensure_verify_at(&ctx, crate::sql::now_ms()).await {
                tracing::warn!(repo = %self.id, error = %format!("{error:#}"),
                    "could not schedule signature checks; the next push or restart does");
            }
        }
        // Commit audit and CI first. On redelivery those inserts deduplicate,
        // while any missing notes can still be retried.
        for (sha, observation) in observations {
            let (owner, name) = location.split_once('/').context("invalid Git location")?;
            services()?
                .branch_updater
                .provenance(owner, name, &sha, Some(&observation))
                .await?;
        }
        Ok(appended)
    }
}

/// The repository at one commit, read through the Git host.
pub(crate) struct HostSource<'a> {
    pub(crate) tree: &'a dyn crate::GitTreeReader,
    pub(crate) owner: String,
    pub(crate) name: String,
    pub(crate) rev: String,
}

impl HostSource<'_> {
    /// Discover CUE and its lockfile through the same reader used by embedded files.
    pub(crate) async fn scan(
        &self,
        limits: tartan_config::Limits,
    ) -> Result<std::collections::BTreeMap<String, String>> {
        self.tree
            .files(
                &self.owner,
                &self.name,
                &self.rev,
                tartan_config::tree_wants,
                limits.files,
                limits.dirs,
                limits.bytes,
            )
            .await
    }
}

#[async_trait]
impl tartan_config::ConfigSource for HostSource<'_> {
    async fn list(&self, dir: &str) -> Result<Option<Vec<tartan_config::DirEntry>>> {
        self.tree
            .list_dir(&self.owner, &self.name, &self.rev, dir)
            .await
    }

    async fn read(&self, path: &str) -> Result<Option<Vec<u8>>> {
        self.tree
            .read_file(&self.owner, &self.name, &self.rev, path)
            .await
    }
}

impl Handler<DeleteRepo> for Repo {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: DeleteRepo) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "repo", DeleteRepo::NAME, async move {
            // No configuration is applied while the installations are removed.
            let _reconciling = self.reconciling.lock().await;
            let client = ctx.client()?;
            for installation in installations::all(&ctx).await? {
                destroy_quietly(
                    client.get_typed::<crate::Extension>(
                        crate::actors::EXTENSION,
                        [installation.installation_id.as_str()],
                        rivetkit::client::GetOptions::default(),
                    ),
                    "installation",
                    &installation.installation_id,
                )
                .await;
            }
            // Destroy any existing CiLedger actor for this repository without resurrecting one.
            destroy_quietly(
                crate::clients::existing_ci_ledger_handle(&client, &self.id),
                "ci_ledger",
                &self.id,
            )
            .await;
            let location = match action.git_location {
                Some(location) => Some(location),
                None => self.node(&ctx).await.ok().map(|node| node.git_location()),
            };
            if let Some((owner, name)) = location.as_deref().and_then(|l| l.split_once('/')) {
                services()?.git_admin().delete_repo(owner, name).await?;
            }
            Ok(())
        })
        .await
    }
}

impl Handler<Destroy> for Repo {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, _action: Destroy) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "repo", Destroy::NAME, async move { ctx.destroy() }).await
    }
}

impl Repo {
    /// The image file of the applied configuration, if it names one.
    async fn image(&self, ctx: &Ctx<Self>) -> Result<Option<RepoImage>> {
        let stored = ctx
            .sql()
            .query("SELECT url, sha FROM repo_image WHERE id = 1", None)
            .await?;
        let Some(row) = stored.rows.first() else {
            return Ok(None);
        };
        let path = crate::sql::optional_text(row, 0)?;
        let sha = crate::sql::optional_text(row, 1)?;
        // Before images were paths, `url` held an absolute URL and no commit.
        Ok(path.zip(sha).map(|(path, sha)| RepoImage { path, sha }))
    }

    async fn is_private(&self, ctx: &Ctx<Self>, node: &RepoNode) -> Result<bool> {
        let visibility = ctx
            .sql()
            .query("SELECT private FROM repo_visibility", None)
            .await?;
        if let Some(row) = visibility.rows.first() {
            return Ok(crate::sql::integer(row, 0)? != 0);
        }
        // Before visibility was stored, "private" was an ignored CUE field. Recover it
        // from the last accepted commit, never a newer refused or unsigned head.
        let applied = ctx
            .sql()
            .query("SELECT sha FROM config_applied WHERE id = 1", None)
            .await?;
        let Some(row) = applied.rows.first() else {
            return Ok(false);
        };
        let source = HostSource {
            tree: services()?.git_tree(),
            owner: node.git_owner.clone(),
            name: node.git_name.clone(),
            rev: text(row, 0)?,
        };
        let files = tartan_config::load(&source, tartan_config::LIMITS).await?;
        let private = tartan_config::evaluate(files).await?.private;
        // A concurrent reconciliation always wins.
        ctx.sql()
            .execute(
                "INSERT OR IGNORE INTO repo_visibility (id, private) VALUES (1, ?)",
                Some(vec![param_integer(i64::from(private))]),
            )
            .await?;
        let current = ctx
            .sql()
            .query("SELECT private FROM repo_visibility", None)
            .await?;
        match current.rows.first() {
            Some(row) => Ok(crate::sql::integer(row, 0)? != 0),
            None => Ok(private),
        }
    }
}

impl Handler<RepoImageQuery> for Repo {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        _action: RepoImageQuery,
    ) -> Result<Option<RepoImage>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "repo", RepoImageQuery::NAME, async move {
            self.image(&ctx).await
        })
        .await
    }
}

impl Handler<RepoStatusQuery> for Repo {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        _action: RepoStatusQuery,
    ) -> Result<RepoStatus> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "repo", RepoStatusQuery::NAME, async move {
            let node = self.node(&ctx).await?;
            Ok(RepoStatus {
                private: self.is_private(&ctx, &node).await?,
                access: repo_access::applied(&ctx).await?,
                id: self.id.clone(),
                git_location: node.git_location(),
                parent_id: node.parent_id,
                path: node.path,
                pool: ctx.inner().client_pool_name().map(str::to_owned),
                open_issues: rollup::total(ctx.sql()).await?.count,
                image: self.image(&ctx).await?,
            })
        })
        .await
    }
}

/// What one attempt to apply the configuration came to.
pub(crate) enum Reconciled {
    /// The configuration was applied or refused, or there is none to apply.
    Done,
    /// It could not be evaluated for a reason that may pass, such as the Git host or the
    /// registry failing; it stays unapplied and is tried again.
    Later(String),
}

/// Scheduled action to retry repository configuration reconciliation with exponential backoff
/// instead of pinning a background `tokio::time::sleep` loop in memory.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ReconcileConfig {
    /// 1-indexed retry attempt number (0 for an initial run).
    #[serde(default)]
    pub attempt: u32,
}

impl Action for ReconcileConfig {
    type Output = ();

    const NAME: &'static str = "reconcileConfig";
}

impl Repo {
    /// Has the repository's CI read the events appended since it last did.
    pub(crate) fn wake_ci_later(&self, ctx: &Ctx<Self>) {
        if !services()
            .ok()
            .is_some_and(|s| s.ci_config.is_some() || s.ci_runner.availability().is_enabled())
        {
            return;
        }
        let repo_id = self.id.clone();
        let pool = ctx.inner().client_pool_name().map(str::to_owned);
        let wake_ctx = ctx.clone();
        ctx.wait_until(async move {
            if let Ok(client) = wake_ctx.client()
                && let Ok(handle) = crate::ci_ledger_handle(&client, &repo_id, pool)
                && let Err(error) = handle.send(crate::WakeFromRepo {}).await
            {
                tracing::warn!(
                    repo = %repo_id,
                    %error,
                    "could not wake ci_ledger; cursor reconciliation will recover"
                );
            }
        });
    }

    /// Applies the latest recorded `main` in the background, scheduling retries via Rivet's
    /// durable scheduler with exponential backoff and jitter when transient failures occur.
    pub(crate) fn reconcile_later(self: &Arc<Self>, ctx: &Ctx<Self>) {
        let repo = Arc::clone(self);
        let ctx = ctx.clone();
        ctx.clone().wait_until(async move {
            repo.run_reconcile_attempt(&ctx, 0).await;
            repo.sync_installations(&ctx, 0).await;
        });
    }

    async fn run_reconcile_attempt(&self, ctx: &Ctx<Self>, attempt: u32) {
        let next_attempt = attempt.saturating_add(1);
        let next_delay = crate::clock::RetryPolicy::reconcile().delay_for_failure(next_attempt);
        let last = next_delay.is_none();
        let span = tracing::info_span!(
            "config.apply",
            repo_id = %self.id,
            attempt,
            outcome = tracing::field::Empty,
            otel.status_code = tracing::field::Empty,
            error.message = tracing::field::Empty,
        );
        let applied = Operation::new(APPLY, span)
            .run(self.reconcile(ctx, last))
            .await;
        let reason = match applied {
            Ok(Reconciled::Done) => return,
            Ok(Reconciled::Later(reason)) => reason,
            Err(error) => format!("{error:#}"),
        };
        let Some(delay) = next_delay else {
            tracing::warn!(
                repo = %self.id,
                %reason,
                attempt,
                "could not apply the repository's configuration; circuit breaker reached, it stays unapplied"
            );
            return;
        };
        tracing::info!(
            repo = %self.id,
            %reason,
            attempt = next_attempt,
            ?delay,
            "could not apply the repository's configuration yet; scheduling retry"
        );
        let scheduled = match rivetkit::action::encode_positional(&ReconcileConfig {
            attempt: next_attempt,
        }) {
            Ok(args) => {
                ctx.schedule()
                    .after(delay, ReconcileConfig::NAME, &args)
                    .await
            }
            Err(error) => Err(error),
        };
        if let Err(error) = scheduled {
            tracing::error!(
                repo = %self.id,
                %error,
                "could not schedule repository configuration reconciliation retry"
            );
        }
    }

    /// Applies the configuration at the latest recorded `main`, unless it is applied already.
    /// It waits for this process's module sync first, so the registry holds every module the
    /// deployment lists and the packages available are known.
    ///
    /// When the signing rule covers `main`, the head update's signature check decides first
    /// (design D11, *Configuration gating*): while it is queued nothing is applied and the head
    /// stays unapplied, and a non-compliant head is refused. A configuration that changes the
    /// rule in force is applied only from a descendant of the commit that set the rule; `last`
    /// says this is reconciliation's last try, when an ancestry check that cannot be made
    /// refuses instead of trying again.
    pub(crate) async fn reconcile(&self, ctx: &Ctx<Self>, last: bool) -> Result<Reconciled> {
        let _reconciling = wait(APPLY, "wait_for_turn", self.reconciling.lock()).await;
        let head = ctx
            .sql()
            .query("SELECT sha, applied FROM config_head WHERE id = 1", None)
            .await?;
        let Some(row) = head.rows.first() else {
            return Ok(Reconciled::Done);
        };
        let (sha, applied) = (text(row, 0)?, crate::sql::integer(row, 1)? != 0);
        if applied {
            return Ok(Reconciled::Done);
        }
        match step(APPLY, "check_signature", self.signing_gate(ctx)).await? {
            // The scheduled `verify` action reconciles once the check resolves.
            Gate::Waiting => return Ok(Reconciled::Done),
            Gate::Refused(problem) => {
                installations::refuse(ctx, &self.outbox, &self.source(), &sha, "", vec![problem])
                    .await?;
                self.mark_applied(ctx, &sha).await?;
                return Ok(Reconciled::Done);
            }
            Gate::Open => {}
        }
        let available = wait(
            APPLY,
            "wait_for_module_sync",
            services()?.extensions.available(),
        )
        .await;
        let node = self.node(ctx).await?;
        let source = HostSource {
            tree: services()?.git_tree(),
            owner: node.git_owner.clone(),
            name: node.git_name.clone(),
            rev: sha.clone(),
        };
        let evaluated = match step(
            APPLY,
            "read_config",
            tartan_config::load(&source, tartan_config::LIMITS),
        )
        .await
        {
            Ok(files) => step(APPLY, "evaluate", tartan_config::evaluate(files)).await,
            Err(error) => Err(error),
        };
        let config = match evaluated {
            Ok(config) => Some(config),
            Err(error) if error.is_transient() => return Ok(Reconciled::Later(error.to_string())),
            Err(error) => {
                let problems = vec![error.to_string()];
                installations::refuse(ctx, &self.outbox, &self.source(), &sha, "", problems)
                    .await?;
                None
            }
        };
        if let Some(config) = config {
            // The rule changes only through descent (design D11).
            let current = ctx
                .sql()
                .query(
                    "SELECT rule, config_commit FROM signing_rule WHERE id = 1",
                    None,
                )
                .await?;
            if let Some(row) = current.rows.first() {
                let (rule, config_commit) = (text(row, 0)?, text(row, 1)?);
                let wanted = config.signing.as_ref().map(|rule| rule.to_json());
                if wanted.as_deref() != Some(rule.as_str()) {
                    let descends = services()?
                        .git_objects()
                        .is_ancestor(&node.git_owner, &node.git_name, &config_commit, &sha)
                        .await;
                    let refusal = match descends {
                        Ok(true) => None,
                        Ok(false) => Some(format!(
                            "signing: the signing rule can only change in a descendant of {config_commit}"
                        )),
                        Err(_) if last => Some(format!(
                            "signing: could not check that {sha} descends from {config_commit}"
                        )),
                        Err(error) => {
                            return Ok(Reconciled::Later(format!(
                                "could not check that {sha} descends from {config_commit}: {error:#}"
                            )));
                        }
                    };
                    if let Some(problem) = refusal {
                        installations::refuse(
                            ctx,
                            &self.outbox,
                            &self.source(),
                            &sha,
                            "",
                            vec![problem],
                        )
                        .await?;
                        self.mark_applied(ctx, &sha).await?;
                        return Ok(Reconciled::Done);
                    }
                }
            }
            let signers = config
                .signing
                .as_ref()
                .map(|rule| rule.signers())
                .unwrap_or_default();
            let defaults = config.projects;
            let access = config.access.unwrap_or_default();
            let wanted = installations::wanted(config.extensions);
            let applied = Applied {
                sha: sha.clone(),
                signing: config.signing.as_ref().map(|rule| rule.to_json()),
                private: config.private,
                image: config.image,
                access: serde_json::to_string(&access)?,
            };
            let mut plan = Plan::load(ctx).await?;
            let mut packages = Packages::new(&available);
            let mut own = packages.resolve(ctx, &wanted).await?;
            if let Ok(installed) = &own {
                let problems =
                    repo_access::problems(ctx, &access, installed, &mut packages).await?;
                if !problems.is_empty() {
                    own = Err(problems);
                }
            }
            if own.is_ok()
                && let Some(inventory) = &config.inventory
                && let Err(problems) =
                    crate::inventory::reconcile(&ctx.client()?, &self.id, &node, &sha, inventory)
                        .await?
            {
                own = Err(problems);
            }
            let accepted = own.is_ok();
            match own {
                Ok(packages) => {
                    plan.configure(None, &sha, &wanted, &packages)?;
                    plan.apply(applied);
                }
                Err(problems) => {
                    let source = self.source();
                    installations::refuse(ctx, &self.outbox, &source, &sha, "", problems).await?;
                }
            }
            // Stored with the projects', so the whole push applies at once.
            let mut plan = Some(plan);
            let projects = self.apply_projects(ctx, &node, &sha, defaults, &available, &mut plan);
            let projects = step(APPLY, "apply_projects", projects).await;
            // The projects could not be read, or are what they were.
            if let Some(plan) = plan {
                step(APPLY, "install", self.store_plan(ctx, plan, &sha)).await?;
            }
            if accepted && !signers.is_empty() {
                self.know_rule_signers(ctx, signers);
            }
            if let Reconciled::Later(reason) = projects? {
                return Ok(Reconciled::Later(reason));
            }
        }
        self.mark_applied(ctx, &sha).await?;
        Ok(Reconciled::Done)
    }

    /// Stores the repository's own part of a push whose projects did not store it with theirs.
    async fn store_plan(&self, ctx: &Ctx<Self>, plan: Plan, sha: &str) -> Result<()> {
        let changes = plan.finish(sha);
        crate::sql::run_tx(ctx.sql(), "config_applied", move |tx| async move {
            changes.store(&tx).await
        })
        .await?;
        self.outbox.flush_later(ctx, SubscriberSource::Forge);
        Ok(())
    }

    /// Tells the extensions that were removed, or are back, so.
    async fn sync_installations(&self, ctx: &Ctx<Self>, attempt: u32) {
        let _syncing = self.syncing.lock().await;
        let Err(error) = ctx.keep_awake(installations::sync(ctx, &self.id)).await else {
            return;
        };
        let attempt = attempt.saturating_add(1);
        let error = format!("{error:#}");
        // The next start or push tries again.
        let Some(delay) = crate::clock::RetryPolicy::delivery().delay_for_failure(attempt) else {
            tracing::error!(repo = %self.id, %error, "could not tell every extension that it was removed");
            return;
        };
        tracing::warn!(repo = %self.id, %error, "could not tell every extension that it was removed; retrying");
        let scheduled = match rivetkit::action::encode_positional(&SyncInstallations { attempt }) {
            Ok(args) => {
                ctx.schedule()
                    .after(delay, SyncInstallations::NAME, &args)
                    .await
            }
            Err(error) => Err(error),
        };
        if let Err(error) = scheduled {
            tracing::error!(repo = %self.id, %error, "could not schedule telling the extensions");
        }
    }

    /// Fills in, once, what installations made before the plan held their events registered for.
    async fn backfill_plan(&self, ctx: &Ctx<Self>) -> Result<()> {
        self.backfilled
            .get_or_try_init(|| installations::backfill(ctx))
            .await
            .copied()
    }

    /// Marks the configuration at `sha` handled, unless `main` has moved since.
    async fn mark_applied(&self, ctx: &Ctx<Self>, sha: &str) -> Result<()> {
        ctx.sql()
            .execute(
                "UPDATE config_head SET applied = 1 WHERE id = 1 AND sha = ?",
                Some(vec![param_text(sha)]),
            )
            .await?;
        Ok(())
    }

    /// Makes the rule's signers known to the identity actor, in the background.
    fn know_rule_signers(&self, ctx: &Ctx<Self>, signers: std::collections::BTreeSet<String>) {
        let (background, repo) = (ctx.clone(), self.id.clone());
        ctx.wait_until(async move {
            let identity = match background.client().and_then(|c| crate::identity_handle(&c)) {
                Ok(identity) => identity,
                Err(error) => {
                    tracing::warn!(%repo, %error, "could not reach the identity actor");
                    return;
                }
            };
            for did in signers {
                let known = identity
                    .send(tartan_identity_api::KnowDid {
                        did: did.clone(),
                        because: tartan_identity_api::KnownAs::RuleSigner,
                    })
                    .await;
                if let Err(error) = known {
                    tracing::warn!(%repo, %did, %error, "could not make a rule signer known");
                }
            }
        });
    }
}

impl Handler<ReconcileConfig> for Repo {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: ReconcileConfig) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "repo", ReconcileConfig::NAME, async move {
            self.run_reconcile_attempt(&ctx, action.attempt).await;
            self.sync_installations(&ctx, 0).await;
            Ok(())
        })
        .await
    }
}

impl Handler<RefreshMain> for Repo {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        _action: RefreshMain,
    ) -> Result<RefreshOutcome> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "repo", RefreshMain::NAME, async move {
            self.refresh_main(&ctx).await
        })
        .await
    }
}

impl Repo {
    async fn refresh_main(self: &Arc<Self>, ctx: &Ctx<Self>) -> Result<RefreshOutcome> {
        // Read before asking the host, so a push recorded meanwhile is never undone.
        let known = ctx
            .sql()
            .query("SELECT sha FROM config_head WHERE id = 1", None)
            .await?
            .rows
            .first()
            .map(|row| text(row, 0))
            .transpose()?;
        let node = self.node(ctx).await?;
        let Some(commit) = services()?
            .resolve_ref(&node.git_owner, &node.git_name, CONFIG_BRANCH)
            .await?
        else {
            return Ok(RefreshOutcome::NoMain);
        };
        if known.as_deref() != Some(commit.as_str()) {
            let rule = ctx
                .sql()
                .query("SELECT 1 FROM signing_rule WHERE id = 1", None)
                .await?;
            if !rule.rows.is_empty() {
                return Ok(RefreshOutcome::Unchecked { commit });
            }
        }
        let changed = match &known {
            Some(known) => {
                ctx.sql()
                    .execute(
                        "UPDATE config_head SET sha = ?, applied = 0 WHERE id = 1 AND sha = ?",
                        Some(vec![
                            param_text(commit.as_str()),
                            param_text(known.as_str()),
                        ]),
                    )
                    .await?
            }
            None => {
                ctx.sql()
                    .execute(
                        "INSERT OR IGNORE INTO config_head (id, sha, applied) VALUES (1, ?, 0)",
                        Some(vec![param_text(commit.as_str())]),
                    )
                    .await?
            }
        };
        if changed.changes == 0 {
            return Ok(RefreshOutcome::Moved);
        }
        self.reconcile_later(ctx);
        Ok(RefreshOutcome::Applying { commit, known })
    }
}

impl Handler<InstallationQuery> for Repo {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: InstallationQuery,
    ) -> Result<Option<InstallationInfo>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "repo", InstallationQuery::NAME, async move {
            installations::ready(&ctx, &action.project, &action.extension_id).await
        })
        .await
    }
}

impl Handler<ListInstallations> for Repo {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: ListInstallations,
    ) -> Result<Vec<InstallationInfo>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "repo", ListInstallations::NAME, async move {
            installations::list(&ctx, &action.project).await
        })
        .await
    }
}

impl Handler<PlanQuery> for Repo {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: PlanQuery,
    ) -> Result<Option<PlanEntry>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "repo", PlanQuery::NAME, async move {
            self.backfill_plan(&ctx).await?;
            let node = self.node(&ctx).await?;
            installations::entry(&ctx, &node, &self.id, &action.installation_id).await
        })
        .await
    }
}

impl Handler<WhoWants> for Repo {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: WhoWants) -> Result<Vec<Subscriber>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "repo", WhoWants::NAME, async move {
            self.backfill_plan(&ctx).await?;
            installations::who_wants(&ctx, &self.id, &action).await
        })
        .await
    }
}

impl Handler<SyncInstallations> for Repo {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: SyncInstallations) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "repo", SyncInstallations::NAME, async move {
            self.sync_installations(&ctx, action.attempt).await;
            Ok(())
        })
        .await
    }
}

impl Handler<ReadEvents> for Repo {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: ReadEvents) -> Result<Vec<Envelope>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "repo", ReadEvents::NAME, async move {
            read(ctx.sql(), &self.source(), action.after, action.limit).await
        })
        .await
    }
}

impl Handler<ReadRecentEvents> for Repo {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: ReadRecentEvents,
    ) -> Result<Vec<Envelope>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "repo", ReadRecentEvents::NAME, async move {
            read_recent(ctx.sql(), &self.source(), action.before, action.limit).await
        })
        .await
    }
}

impl Handler<PullEvents> for Repo {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: PullEvents) -> Result<Pulled> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "repo", PullEvents::NAME, async move {
            self.outbox.pull(&ctx, action).await
        })
        .await
    }
}

impl Handler<Flush> for Repo {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, _action: Flush) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "repo", Flush::NAME, async move {
            self.outbox.flush(&ctx, SubscriberSource::Forge).await
        })
        .await
    }
}

impl Handler<ReportOpenIssues> for Repo {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: ReportOpenIssues) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "repo", ReportOpenIssues::NAME, async move {
            let changed = rollup::record(
                ctx.sql(),
                vec![ChildCount {
                    child: action.child,
                    count: action.count,
                    version: action.version,
                }],
            )
            .await?;
            if changed {
                self.push_open_issues_later(&ctx);
            }
            Ok(())
        })
        .await
    }
}

impl Handler<PushOpenIssues> for Repo {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, _action: PushOpenIssues) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "repo", PushOpenIssues::NAME, async move {
            self.push_open_issues_later(&ctx);
            Ok(())
        })
        .await
    }
}

impl Handler<ListProjects> for Repo {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        _action: ListProjects,
    ) -> Result<Vec<ProjectInfo>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "repo", ListProjects::NAME, async move {
            projects::list(&ctx).await
        })
        .await
    }
}

impl Handler<ProjectQuery> for Repo {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: ProjectQuery,
    ) -> Result<Option<ProjectInfo>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "repo", ProjectQuery::NAME, async move {
            projects::get(&ctx, &action.name).await
        })
        .await
    }
}

#[cfg(test)]
mod tree_source_tests {
    use super::HostSource;
    use crate::GitTreeReader;
    use anyhow::Result;
    use async_trait::async_trait;
    use tartan_config::{ConfigSource, DirEntry};

    struct ConfigTree(&'static str);

    #[async_trait]
    impl GitTreeReader for ConfigTree {
        async fn list_dir(
            &self,
            _: &str,
            _: &str,
            _: &str,
            dir: &str,
        ) -> Result<Option<Vec<DirEntry>>> {
            assert!(dir.is_empty());
            Ok(Some(vec![DirEntry {
                name: "env.cue".into(),
                is_dir: false,
            }]))
        }

        async fn read_file(
            &self,
            _: &str,
            _: &str,
            _: &str,
            path: &str,
        ) -> Result<Option<Vec<u8>>> {
            tokio::task::yield_now().await;
            let text = match path {
                "env.cue" => format!(
                    "@extern(embed)\npackage cuenv\nname: \"{}\"\nconfig: _ @embed(file=settings.txt, type=text)\n",
                    self.0
                ),
                "settings.txt" => self.0.to_string(),
                _ => return Ok(None),
            };
            Ok(Some(text.into_bytes()))
        }
    }

    #[tokio::test]
    async fn independent_scans_and_embeds_share_only_their_own_reader() -> Result<()> {
        async fn load(tree: &dyn GitTreeReader) -> Result<tartan_config::ConfigFiles> {
            let source = HostSource {
                tree,
                owner: "acme".into(),
                name: "api".into(),
                rev: "same".into(),
            };
            let limits = tartan_config::TREE_LIMITS;
            let cue = source.scan(limits).await?;
            Ok(tartan_config::load_tree(&source, cue, limits).await?)
        }
        let (a, b) = tokio::try_join!(load(&ConfigTree("alpha")), load(&ConfigTree("beta")))?;
        for (files, expected) in [(a, "alpha"), (b, "beta")] {
            assert!(files.get("env.cue").expect("CUE").contains(expected));
            assert_eq!(files.get("settings.txt"), Some(expected));
        }
        Ok(())
    }

    struct TreeOnly;

    #[async_trait]
    impl GitTreeReader for TreeOnly {
        async fn list_dir(
            &self,
            owner: &str,
            name: &str,
            rev: &str,
            path: &str,
        ) -> Result<Option<Vec<DirEntry>>> {
            assert_eq!((owner, name, rev, path), ("acme", "api", "rev1", ""));
            Ok(Some(vec![DirEntry {
                name: "tartan.cue".into(),
                is_dir: false,
            }]))
        }

        async fn read_file(
            &self,
            owner: &str,
            name: &str,
            rev: &str,
            path: &str,
        ) -> Result<Option<Vec<u8>>> {
            assert_eq!(
                (owner, name, rev, path),
                ("acme", "api", "rev1", "tartan.cue")
            );
            Ok(Some(b"package repo".to_vec()))
        }
    }

    #[tokio::test]
    async fn config_source_and_default_walk_only_need_tree_reads() -> Result<()> {
        let source = HostSource {
            tree: &TreeOnly,
            owner: "acme".into(),
            name: "api".into(),
            rev: "rev1".into(),
        };
        let entries = source.list("").await?.expect("root");
        assert_eq!(entries[0].name, "tartan.cue");
        let expected = source.read("tartan.cue").await?.expect("file");
        let walk = |limit| {
            source.tree.files(
                &source.owner,
                &source.name,
                &source.rev,
                |p| p.ends_with(".cue"),
                1,
                1,
                limit,
            )
        };
        let files = walk(expected.len()).await?;
        assert_eq!(files["tartan.cue"].as_bytes(), expected);
        assert!(walk(expected.len() - 1).await.is_err());
        Ok(())
    }
}
