//! The group actor: one per group, the root group included. It owns the group's children,
//! groups and repositories sharing one namespace, and in the root the index from Git host
//! locations to repositories.
//!
//! The registered actor name stays `org` (design D1): Rivet finds an actor by name and key, so
//! a group migrated from an org keeps its repository list, event log and subscriber cursors.

pub(crate) mod moves;

use std::sync::Arc;

use anyhow::{Result, bail};
use async_trait::async_trait;
use rivetkit::prelude::*;
use rivetkit::{Handler, action};

use crate::actors::{CallerSpan, trace_actor_rpc};
use crate::clients::TypedClientExt;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::actors::group::moves::{
    AttachChild, DetachChild, ReleaseSlug, Relocate, ReopenGroup, ReserveSlug,
};
use crate::actors::repo::{Adopt as AdoptRepo, DeleteRepo, Init as InitRepo};
use crate::actors::{Destroy, apply_schema, destroy_quietly, key_id, table_exists};
use crate::event_log::{EVENT_LOG_SCHEMA, ReadEvents, append, read};
use crate::outbox::{Flush, Outbox, SubscriberSource};
use crate::rollup::{self, ChildCount, PushOpenIssues, ROLLUP_SCHEMA, ReportOpenIssues};
use crate::services::services;
use crate::sql::{integer, optional_text, param_optional_text, param_text, text};
use crate::{
    Envelope, NodePath, Placement, RootGroup, Slug, forge_handle, group_handle, repo_handle,
};

/// The group actor.
#[derive(Debug)]
pub struct Group {
    id: String,
    outbox: Arc<Outbox>,
}

// `grp` records the group itself: the root has no parent and an empty path. `children` holds
// groups and repositories together, so a slug names at most one of them. `git_locations` is
// filled only in the root group: it maps a Git host `owner/name` to the repository stored there.
// `closed` has a row once the group is being deleted: it accepts no new children.
const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS grp (
        id TEXT PRIMARY KEY,
        parent_id TEXT,
        path TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS children (
        slug TEXT PRIMARY KEY,
        kind TEXT NOT NULL,
        id TEXT NOT NULL UNIQUE,
        pool TEXT,
        git_location TEXT,
        ready INTEGER NOT NULL DEFAULT 0
    );
    CREATE TABLE IF NOT EXISTS git_locations (
        location TEXT PRIMARY KEY,
        repo_id TEXT NOT NULL,
        pool TEXT
    );
    CREATE TABLE IF NOT EXISTS closed (
        id INTEGER PRIMARY KEY CHECK (id = 1)
    );
";

/// What a node of the tree is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeKind {
    /// A group: it holds groups and repositories.
    Group,
    /// A repository: a leaf.
    Repo,
}

impl NodeKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Group => "group",
            Self::Repo => "repo",
        }
    }

    pub(crate) fn parse(text: &str) -> Result<Self> {
        match text {
            "group" => Ok(Self::Group),
            "repo" => Ok(Self::Repo),
            other => bail!("unknown node kind {other:?}"),
        }
    }
}

impl std::fmt::Display for NodeKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A group or repository as its parent knows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeInfo {
    /// Group or repository.
    pub kind: NodeKind,
    /// The node actor's id.
    pub id: String,
    /// The parent group's id.
    pub parent_id: String,
    /// The node's path.
    pub path: NodePath,
    /// The Rivet pool the node's actor was created in; `None` is the default pool.
    pub pool: Option<String>,
    /// A repository's clone URL, `<public url>/<path>.git`.
    pub clone_url: Option<String>,
    /// A repository's location on the Git host, `owner/name`.
    pub git_location: Option<String>,
    /// The open issues in the node and below it, as its parent last heard; filled in listings.
    #[serde(default)]
    pub open_issues: u64,
}

impl NodeInfo {
    /// The node's own slug, or `None` if `path` is empty (root).
    pub fn slug(&self) -> Option<&Slug> {
        self.path.slug()
    }
}

/// What a group is and where it runs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupStatus {
    /// The group actor's id.
    pub id: String,
    /// The parent group's id; `None` for the root.
    pub parent_id: Option<String>,
    /// The group's path; empty for the root.
    pub path: NodePath,
    /// The Rivet pool hosting the actor.
    pub pool: Option<String>,
    /// The open issues in the group and below it.
    #[serde(default)]
    pub open_issues: u64,
}

/// Records the group's identity. Sent by its parent, or by the forge actor for the root;
/// repeating it changes nothing.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InitGroup {
    /// The group actor's id, which is also its key.
    pub id: String,
    /// The parent group's id; `None` for the root.
    pub parent_id: Option<String>,
    /// The group's path; empty for the root.
    pub path: NodePath,
}

impl Action for InitGroup {
    type Output = ();

    const NAME: &'static str = "initGroup";
}

/// Creates a child of the group, or returns the existing child of that kind with that slug.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CreateChild {
    /// Group or repository.
    pub kind: NodeKind,
    /// The child's slug.
    pub slug: Slug,
    /// The move that creates it, which may take the slug that was kept for it.
    #[serde(default)]
    pub for_move: Option<String>,
}

/// What a [`CreateChild`] came to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CreateChildReply {
    /// The child, created now or before.
    Created(NodeInfo),
    /// The slug is taken by a child of another kind; nothing was created.
    Taken(NodeKind),
    /// The child's path would be longer than 1024 bytes; nothing was created.
    PathTooLong,
    /// The group is being deleted; nothing was created.
    Closed,
    /// The slug is kept for a node that is moving there; nothing was created.
    Reserved,
}

impl Action for CreateChild {
    type Output = CreateChildReply;

    const NAME: &'static str = "createChild";
}

/// Finds a ready child of the group by slug.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ResolveChild {
    /// The child's slug.
    pub slug: Slug,
}

impl Action for ResolveChild {
    type Output = Option<NodeInfo>;

    const NAME: &'static str = "resolveChild";
}

/// Every ready child of the group, by slug.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ListChildren {}

impl Action for ListChildren {
    type Output = Vec<NodeInfo>;

    const NAME: &'static str = "listChildren";
}

/// What and where the group actor is.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct GroupStatusQuery {}

impl Action for GroupStatusQuery {
    type Output = GroupStatus;

    const NAME: &'static str = "status";
}

/// Deletes a child of the group (spec forge-tree, *Deleting*): an empty group, or a repository
/// with its installations and its Git host storage. The slug is free afterwards, and a node
/// created there later is a new one. Repeating it after a failure resumes it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DeleteChild {
    /// The child's slug.
    pub slug: Slug,
}

/// What a [`DeleteChild`] came to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeleteChildReply {
    /// The child, now deleted.
    Deleted(NodeInfo),
    /// The group has no child with that slug.
    NotFound,
    /// The child is a group that still has children; nothing was deleted.
    NotEmpty,
}

impl Action for DeleteChild {
    type Output = DeleteChildReply;

    const NAME: &'static str = "deleteChild";
}

/// Closes a group for deletion if it has no children, after which it accepts none. Answers
/// whether it is closed and has none. Sent by its parent.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct CloseGroup {
    /// A child that may still be there, because it is moving away and the group goes with that.
    #[serde(default)]
    pub leaving: Option<String>,
}

impl Action for CloseGroup {
    type Output = bool;

    const NAME: &'static str = "closeGroup";
}

/// Drops a deleted repository's Git host location from the index. Answered by the root group.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ForgetLocation {
    /// The Git host's `owner/name`.
    pub location: String,
}

impl Action for ForgetLocation {
    type Output = ();

    const NAME: &'static str = "forgetLocation";
}

/// A repository at a Git host location.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitLocation {
    /// The Git host's `owner/name`.
    pub location: String,
    /// The repository actor's id.
    pub repo_id: String,
    /// The pool the repository actor was created in.
    pub pool: Option<String>,
}

/// Records that a repository is stored at a Git host location. Sent to the root group before a
/// repository is marked ready, so no ref event can arrive for a location the forge does not
/// know; repeating it changes nothing.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RecordLocation {
    /// The location and its repository.
    pub location: GitLocation,
}

impl Action for RecordLocation {
    type Output = ();

    const NAME: &'static str = "recordLocation";
}

/// Finds the repository stored at a Git host location. Answered by the root group.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ResolveLocation {
    /// The Git host's `owner/name`.
    pub location: String,
}

impl Action for ResolveLocation {
    type Output = Option<GitLocation>;

    const NAME: &'static str = "resolveLocation";
}

/// Turns an org actor into a top-level group with the same id and slug (design D5). Its ready
/// repositories become its children at their old Git host location `<org>/<repo>`; pending ones
/// are finished as a retried create would finish them. Returns every repository's location for
/// the root's index. Repeating it changes nothing.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Adopt {
    /// The org's id, which is also the group's.
    pub id: String,
    /// The org's slug, which becomes the group's path.
    pub slug: Slug,
    /// The root group's id: the new parent.
    pub root_id: String,
}

impl Action for Adopt {
    type Output = Vec<GitLocation>;

    const NAME: &'static str = "adopt";
}

/// Adds an adopted group to the root, with its repositories' locations. Sent by the forge
/// actor during migration; repeating it changes nothing.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AdoptChild {
    /// The group's slug.
    pub slug: Slug,
    /// The group actor's id.
    pub id: String,
    /// The pool it runs in.
    pub pool: Option<String>,
    /// Its repositories' locations.
    pub locations: Vec<GitLocation>,
    /// Whether to record `group.created`: the org was still pending, so no `org.created`
    /// announced it.
    pub announce: bool,
}

impl Action for AdoptChild {
    type Output = ();

    const NAME: &'static str = "adoptChild";
}

crate::actors::action_set!(
    GroupActions = [
        InitGroup,
        CreateChild,
        ResolveChild,
        ListChildren,
        GroupStatusQuery,
        RecordLocation,
        ResolveLocation,
        Adopt,
        AdoptChild,
        ReadEvents,
        Flush,
        ReportOpenIssues,
        PushOpenIssues,
        DeleteChild,
        CloseGroup,
        ForgetLocation,
        ReserveSlug,
        ReleaseSlug,
        ReopenGroup,
        DetachChild,
        AttachChild,
        Relocate,
        Destroy,
    ]
);

#[async_trait]
impl Actor for Group {
    type Input = ();
    type Actions = GroupActions;
    type Events = ();
    type ConnParams = ();
    type Action = action::Raw;

    crate::actors::note_callers!();

    async fn create(ctx: &Ctx<Self>) -> Result<Self> {
        apply_schema(ctx.sql(), EVENT_LOG_SCHEMA).await?;
        apply_schema(ctx.sql(), SCHEMA).await?;
        apply_schema(ctx.sql(), moves::SCHEMA).await?;
        apply_schema(ctx.sql(), ROLLUP_SCHEMA).await?;
        let id = key_id(ctx.key())?;
        let outbox = Outbox::new(group_source(&id));
        Ok(Self { outbox, id })
    }

    async fn on_start(self: Arc<Self>, ctx: Ctx<Self>) -> Result<()> {
        self.outbox.flush_later(&ctx, SubscriberSource::Forge);
        // A total its parent may not have yet is reported again.
        self.push_open_issues_later(&ctx);
        Ok(())
    }
}

/// The event source of group `id`.
pub(crate) fn group_source(id: &str) -> String {
    format!("group:{id}")
}

/// A child row: its info and whether it is ready.
struct ChildRow {
    info: NodeInfo,
    ready: bool,
}

impl Group {
    /// Reports the group's open-issue total to its parent in the background, retrying on
    /// failure. The root has no parent: its total is the forge's.
    fn push_open_issues_later(self: &Arc<Self>, ctx: &Ctx<Self>) {
        let (group, ctx) = (Arc::clone(self), ctx.clone());
        ctx.clone().wait_until(async move {
            if let Err(error) = group.push_open_issues(&ctx).await {
                tracing::warn!(group = %group.id, %error, "could not report open issues; retrying");
                rollup::schedule_retry(&ctx, &group.id).await;
            }
        });
    }

    async fn push_open_issues(&self, ctx: &Ctx<Self>) -> Result<()> {
        let Some(report) = rollup::pending(ctx.sql(), &self.id).await? else {
            return Ok(());
        };
        let version = report.version;
        // Before its identity is recorded a group has no parent to report to; InitGroup or
        // Adopt starts it again.
        let Ok((parent, _)) = self.identity(ctx).await else {
            return Ok(());
        };
        if let Some(parent) = &parent {
            ctx.client()?
                .get_typed::<Group>(
                    crate::actors::GROUP,
                    [parent.as_str()],
                    rivetkit::client::GetOptions::default(),
                )?
                .send(report)
                .await?;
            return rollup::mark_reported_to(ctx.sql(), version, ("grp", parent)).await;
        }
        rollup::mark_reported(ctx.sql(), version).await
    }

    fn source(&self) -> String {
        group_source(&self.id)
    }

    /// The group's parent and path, or an error before [`InitGroup`] or [`Adopt`].
    async fn identity(&self, ctx: &Ctx<Self>) -> Result<(Option<String>, NodePath)> {
        let result = ctx
            .sql()
            .query("SELECT parent_id, path FROM grp", None)
            .await?;
        match result.rows.first() {
            Some(row) => {
                let path = text(row, 1)?;
                let path = if path.is_empty() {
                    NodePath::root()
                } else {
                    path.parse()?
                };
                Ok((optional_text(row, 0)?, path))
            }
            None => bail!("group {} has not been initialized", self.id),
        }
    }

    /// The root group's id: this group's, or the forge actor's answer.
    async fn root_id(&self, ctx: &Ctx<Self>, parent: Option<&String>) -> Result<String> {
        match parent {
            None => Ok(self.id.clone()),
            Some(_) => Ok(forge_handle(&ctx.client()?)?.send(RootGroup {}).await?.id),
        }
    }

    async fn child(
        &self,
        ctx: &Ctx<Self>,
        own: &NodePath,
        slug: &Slug,
    ) -> Result<Option<ChildRow>> {
        let result = ctx
            .sql()
            .query(
                "SELECT kind, id, pool, git_location, ready FROM children WHERE slug = ?",
                Some(vec![param_text(slug.as_str())]),
            )
            .await?;
        let Some(row) = result.rows.first() else {
            return Ok(None);
        };
        let info = self.child_info(own, slug.clone(), row)?;
        Ok(Some(ChildRow {
            info,
            ready: integer(row, 4)? != 0,
        }))
    }

    /// Builds a child's info from a `kind, id, pool, git_location` row.
    fn child_info(
        &self,
        own: &NodePath,
        slug: Slug,
        row: &[rivetkit::ColumnValue],
    ) -> Result<NodeInfo> {
        let kind = NodeKind::parse(&text(row, 0)?)?;
        let path = own.child(&slug)?;
        let clone_url = match kind {
            NodeKind::Repo => Some(services()?.clone_url(&path)),
            NodeKind::Group => None,
        };
        Ok(NodeInfo {
            kind,
            id: text(row, 1)?,
            parent_id: self.id.clone(),
            path,
            pool: optional_text(row, 2)?,
            clone_url,
            git_location: optional_text(row, 3)?,
            open_issues: 0,
        })
    }

    /// Initializes a pending child's actor, indexes a repository's location, and marks the child
    /// ready with its event. Every step is idempotent, so a retry after a failure resumes here.
    ///
    /// `root_id` is the root group's id when the caller knows it; otherwise it is looked up.
    /// The migration passes it, because the forge actor is busy migrating.
    async fn finish_child(
        &self,
        ctx: &Ctx<Self>,
        root_id: Option<&str>,
        info: &NodeInfo,
    ) -> Result<()> {
        let client = ctx.client()?;
        match info.kind {
            NodeKind::Group => {
                group_handle(&client, &info.id, info.pool.clone())?
                    .send(InitGroup {
                        id: info.id.clone(),
                        parent_id: Some(self.id.clone()),
                        path: info.path.clone(),
                    })
                    .await?;
            }
            NodeKind::Repo => {
                let location = info.git_location.clone().ok_or_else(|| {
                    anyhow::anyhow!("repository {} has no Git host location", info.id)
                })?;
                let Some((git_owner, git_name)) = location.split_once('/') else {
                    bail!("Git host location {location:?} is not owner/name");
                };
                repo_handle(&client, &info.id, info.pool.clone())?
                    .send(InitRepo {
                        id: info.id.clone(),
                        parent_id: self.id.clone(),
                        path: info.path.clone(),
                        git_owner: git_owner.to_owned(),
                        git_name: git_name.to_owned(),
                    })
                    .await?;
                let entry = GitLocation {
                    location,
                    repo_id: info.id.clone(),
                    pool: info.pool.clone(),
                };
                let root_id = match root_id {
                    Some(id) => id.to_owned(),
                    None => {
                        let (parent, _) = self.identity(ctx).await?;
                        self.root_id(ctx, parent.as_ref()).await?
                    }
                };
                if root_id == self.id {
                    record_location(ctx, &entry).await?;
                } else {
                    group_handle(&client, &root_id, None)?
                        .send(RecordLocation { location: entry })
                        .await?;
                }
            }
        }

        // The group may have moved meanwhile, after it told its children.
        let (_, own) = self.identity(ctx).await?;
        let slug = info
            .slug()
            .ok_or_else(|| anyhow::anyhow!("child path {} has no slug", info.path))?;
        let mut event = info.clone();
        event.path = own.child(slug)?;
        if event.path != info.path {
            event.clone_url = match info.kind {
                NodeKind::Repo => Some(services()?.clone_url(&event.path)),
                NodeKind::Group => None,
            };
            let relocate = Relocate {
                parent_id: self.id.clone(),
                path: event.path.clone(),
                by: None,
            };
            match info.kind {
                NodeKind::Group => {
                    let child = group_handle(&client, &info.id, info.pool.clone())?;
                    child.send(relocate).await?;
                }
                NodeKind::Repo => {
                    let child = repo_handle(&client, &info.id, info.pool.clone())?;
                    child.send(relocate).await?;
                }
            }
        }

        let source = self.source();
        crate::sql::run_tx(ctx.sql(), "finish_child", move |tx| async move {
            let slug = event
                .slug()
                .ok_or_else(|| anyhow::anyhow!("child path {} has no slug", event.path))?;
            let marked = tx
                .execute(
                    "UPDATE children SET ready = 1 WHERE slug = ? AND ready = 0",
                    Some(vec![param_text(slug.as_str())]),
                )
                .await?;
            if marked.changes == 1 {
                let (kind, data) = created_event(&event);
                append(&tx, &source, kind, data).await?;
            }
            Ok(())
        })
        .await?;
        self.outbox.flush_later(ctx, SubscriberSource::Forge);
        Ok(())
    }
}

/// The event a parent records when a child is ready: `group.created` or `repo.created`.
fn created_event(info: &NodeInfo) -> (&'static str, serde_json::Value) {
    match info.kind {
        NodeKind::Group => (
            "group.created",
            json!({
                "group_id": info.id,
                "parent_id": info.parent_id,
                "path": info.path,
                "slug": info.slug(),
                "pool": info.pool,
            }),
        ),
        NodeKind::Repo => (
            "repo.created",
            json!({
                "repo_id": info.id,
                "parent_id": info.parent_id,
                "path": info.path,
                "slug": info.slug(),
                "pool": info.pool,
                "clone_url": info.clone_url,
            }),
        ),
    }
}

async fn record_location<A: Actor>(ctx: &Ctx<A>, entry: &GitLocation) -> Result<()> {
    ctx.sql()
        .execute(
            "INSERT OR IGNORE INTO git_locations (location, repo_id, pool) VALUES (?, ?, ?)",
            Some(vec![
                param_text(entry.location.as_str()),
                param_text(entry.repo_id.as_str()),
                param_optional_text(entry.pool.clone()),
            ]),
        )
        .await?;
    Ok(())
}

impl Handler<InitGroup> for Group {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: InitGroup) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, crate::actors::GROUP, InitGroup::NAME, async move {
            if action.id != self.id {
                bail!("init for group {} sent to group {}", action.id, self.id);
            }
            let source = self.source();
            crate::sql::run_tx(ctx.sql(), "init_group", move |tx| async move {
                let inserted = tx
                    .execute(
                        "INSERT OR IGNORE INTO grp (id, parent_id, path) VALUES (?, ?, ?)",
                        Some(vec![
                            param_text(action.id.as_str()),
                            param_optional_text(action.parent_id.clone()),
                            param_text(action.path.to_string()),
                        ]),
                    )
                    .await?;
                // The root is not created by anyone, so it records no event.
                if inserted.changes == 1 && action.parent_id.is_some() {
                    let data = json!({
                        "group_id": action.id,
                        "parent_id": action.parent_id,
                        "path": action.path,
                    });
                    append(&tx, &source, "group.ready", data).await?;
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

impl Handler<CreateChild> for Group {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: CreateChild,
    ) -> Result<CreateChildReply> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(
            caller,
            crate::actors::GROUP,
            CreateChild::NAME,
            async move { self.handle_create_child(ctx, action).await },
        )
        .await
    }
}

impl Group {
    async fn handle_create_child(
        &self,
        ctx: Ctx<Self>,
        action: CreateChild,
    ) -> Result<CreateChildReply> {
        let (_, own) = self.identity(&ctx).await?;
        let Ok(path) = own.child(&action.slug) else {
            return Ok(CreateChildReply::PathTooLong);
        };
        if self.child(&ctx, &own, &action.slug).await?.is_none() {
            let target = format!("{}/{path}", action.kind);
            let pool = forge_handle(&ctx.client()?)?
                .send(Placement { target })
                .await?;
            let id = ulid::Ulid::new().to_string().to_lowercase();
            // New repositories live at `tartan/<id>` on the Git host, which names a repository
            // by two segments whatever its depth in the tree.
            let git_location = match action.kind {
                NodeKind::Repo => Some(format!("tartan/{id}")),
                NodeKind::Group => None,
            };
            // A concurrent create of the same slug keeps the first row, and a group closed for
            // deletion takes none. A slug kept for a move goes to that move alone.
            ctx.sql()
                .execute(
                    "INSERT OR IGNORE INTO children (slug, kind, id, pool, git_location)
                     SELECT ?, ?, ?, ?, ? WHERE NOT EXISTS (SELECT 1 FROM closed)
                       AND NOT EXISTS (
                         SELECT 1 FROM reserved WHERE slug = ? AND move_id IS NOT ?)",
                    Some(vec![
                        param_text(action.slug.as_str()),
                        param_text(action.kind.as_str()),
                        param_text(id),
                        param_optional_text(pool),
                        param_optional_text(git_location),
                        param_text(action.slug.as_str()),
                        param_optional_text(action.for_move.clone()),
                    ]),
                )
                .await?;
        }
        let Some(row) = self.child(&ctx, &own, &action.slug).await? else {
            if closed(&ctx).await? {
                return Ok(CreateChildReply::Closed);
            }
            let kept = ctx
                .sql()
                .query(
                    "SELECT 1 FROM reserved WHERE slug = ?",
                    Some(vec![param_text(action.slug.as_str())]),
                )
                .await?;
            if !kept.rows.is_empty() {
                return Ok(CreateChildReply::Reserved);
            }
            bail!("{path} vanished while being created");
        };
        if row.info.kind != action.kind {
            return Ok(CreateChildReply::Taken(row.info.kind));
        }
        if !row.ready {
            self.finish_child(&ctx, None, &row.info).await?;
        }
        Ok(CreateChildReply::Created(row.info))
    }
}

impl Handler<ResolveChild> for Group {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: ResolveChild,
    ) -> Result<Option<NodeInfo>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(
            caller,
            crate::actors::GROUP,
            ResolveChild::NAME,
            async move {
                let (_, own) = self.identity(&ctx).await?;
                Ok(self
                    .child(&ctx, &own, &action.slug)
                    .await?
                    .and_then(|row| row.ready.then_some(row.info)))
            },
        )
        .await
    }
}

impl Handler<ListChildren> for Group {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        _action: ListChildren,
    ) -> Result<Vec<NodeInfo>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(
            caller,
            crate::actors::GROUP,
            ListChildren::NAME,
            async move {
                let (_, own) = self.identity(&ctx).await?;
                let result = ctx
                    .sql()
                    .query(
                        "SELECT kind, id, pool, git_location, slug FROM children
                     WHERE ready = 1 ORDER BY slug",
                        None,
                    )
                    .await?;
                let counts = rollup::children(ctx.sql()).await?;
                result
                    .rows
                    .iter()
                    .map(|row| {
                        let mut info = self.child_info(&own, text(row, 4)?.parse()?, row)?;
                        info.open_issues = counts.get(&info.id).copied().unwrap_or(0);
                        Ok(info)
                    })
                    .collect()
            },
        )
        .await
    }
}

impl Handler<GroupStatusQuery> for Group {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        _action: GroupStatusQuery,
    ) -> Result<GroupStatus> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(
            caller,
            crate::actors::GROUP,
            GroupStatusQuery::NAME,
            async move {
                let (parent_id, path) = self.identity(&ctx).await?;
                Ok(GroupStatus {
                    id: self.id.clone(),
                    parent_id,
                    path,
                    pool: ctx.inner().client_pool_name().map(str::to_owned),
                    open_issues: rollup::total(ctx.sql()).await?.count,
                })
            },
        )
        .await
    }
}

impl Handler<RecordLocation> for Group {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: RecordLocation) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(
            caller,
            crate::actors::GROUP,
            RecordLocation::NAME,
            async move { record_location(&ctx, &action.location).await },
        )
        .await
    }
}

impl Handler<ResolveLocation> for Group {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: ResolveLocation,
    ) -> Result<Option<GitLocation>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(
            caller,
            crate::actors::GROUP,
            ResolveLocation::NAME,
            async move {
                let result = ctx
                    .sql()
                    .query(
                        "SELECT repo_id, pool FROM git_locations WHERE location = ?",
                        Some(vec![param_text(action.location.as_str())]),
                    )
                    .await?;
                result
                    .rows
                    .first()
                    .map(|row| {
                        Ok(GitLocation {
                            location: action.location.clone(),
                            repo_id: text(row, 0)?,
                            pool: optional_text(row, 1)?,
                        })
                    })
                    .transpose()
            },
        )
        .await
    }
}

impl Handler<Adopt> for Group {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: Adopt) -> Result<Vec<GitLocation>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, crate::actors::GROUP, Adopt::NAME, async move {
            if action.id != self.id {
                bail!("adopt for group {} sent to group {}", action.id, self.id);
            }
            let path: NodePath = action.slug.as_str().parse()?;
            let source = self.source();
            let (id, root_id, recorded) = (action.id.clone(), action.root_id.clone(), path.clone());
            let legacy = table_exists(ctx.sql(), "repos").await?;
            crate::sql::run_tx(ctx.sql(), "adopt_group", move |tx| async move {
                let inserted = tx
                    .execute(
                        "INSERT OR IGNORE INTO grp (id, parent_id, path) VALUES (?, ?, ?)",
                        Some(vec![
                            param_text(id.as_str()),
                            param_text(root_id.as_str()),
                            param_text(recorded.to_string()),
                        ]),
                    )
                    .await?;
                if inserted.changes == 1 {
                    let data = json!({ "group_id": id, "parent_id": root_id, "path": recorded });
                    append(&tx, &source, "group.ready", data).await?;
                }
                // The org's repositories keep their ids, pools and Git host locations.
                if legacy {
                    tx.execute(
                        "INSERT OR IGNORE INTO children (slug, kind, id, pool, git_location, ready)
                         SELECT slug, 'repo', id, pool, ? || '/' || slug, ready FROM repos",
                        Some(vec![param_text(action.slug.as_str())]),
                    )
                    .await?;
                }
                Ok(())
            })
            .await?;

            let result = ctx
                .sql()
                .query(
                    "SELECT kind, id, pool, git_location, slug, ready FROM children
                     WHERE kind = 'repo' ORDER BY slug",
                    None,
                )
                .await?;
            let client = ctx.client()?;
            let mut locations = Vec::with_capacity(result.rows.len());
            for row in &result.rows {
                let info = self.child_info(&path, text(row, 4)?.parse()?, row)?;
                let location = info.git_location.clone().ok_or_else(|| {
                    anyhow::anyhow!("repository {} has no Git host location", info.id)
                })?;
                if integer(row, 5)? == 0 {
                    // A pending repository is finished as a retried create would finish it.
                    self.finish_child(&ctx, Some(&action.root_id), &info)
                        .await?;
                } else {
                    let Some((git_owner, git_name)) = location.split_once('/') else {
                        bail!("Git host location {location:?} is not owner/name");
                    };
                    repo_handle(&client, &info.id, info.pool.clone())?
                        .send(AdoptRepo {
                            id: info.id.clone(),
                            parent_id: self.id.clone(),
                            path: info.path.clone(),
                            git_owner: git_owner.to_owned(),
                            git_name: git_name.to_owned(),
                        })
                        .await?;
                }
                locations.push(GitLocation {
                    location,
                    repo_id: info.id,
                    pool: info.pool,
                });
            }
            self.outbox.flush_later(&ctx, SubscriberSource::Forge);
            self.push_open_issues_later(&ctx);
            Ok(locations)
        })
        .await
    }
}

impl Handler<AdoptChild> for Group {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: AdoptChild) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, crate::actors::GROUP, AdoptChild::NAME, async move {
            let (parent, own) = self.identity(&ctx).await?;
            if parent.is_some() {
                bail!("only the root group adopts migrated groups");
            }
            let info = NodeInfo {
                kind: NodeKind::Group,
                id: action.id.clone(),
                parent_id: self.id.clone(),
                path: own.child(&action.slug)?,
                pool: action.pool.clone(),
                clone_url: None,
                git_location: None,
                open_issues: 0,
            };
            let source = self.source();
            crate::sql::run_tx(ctx.sql(), "adopt_child", move |tx| async move {
                for entry in &action.locations {
                    tx.execute(
                        "INSERT OR IGNORE INTO git_locations (location, repo_id, pool)
                         VALUES (?, ?, ?)",
                        Some(vec![
                            param_text(entry.location.as_str()),
                            param_text(entry.repo_id.as_str()),
                            param_optional_text(entry.pool.clone()),
                        ]),
                    )
                    .await?;
                }
                let inserted = tx
                    .execute(
                        "INSERT OR IGNORE INTO children (slug, kind, id, pool, ready)
                         VALUES (?, 'group', ?, ?, 1)",
                        Some(vec![
                            param_text(action.slug.as_str()),
                            param_text(action.id.as_str()),
                            param_optional_text(action.pool.clone()),
                        ]),
                    )
                    .await?;
                if inserted.changes == 1 && action.announce {
                    let (kind, data) = created_event(&info);
                    append(&tx, &source, kind, data).await?;
                }
                Ok(())
            })
            .await?;
            self.outbox.flush_later(&ctx, SubscriberSource::Forge);
            Ok(())
        })
        .await
    }
}

/// Whether the group is closed for deletion.
async fn closed(ctx: &Ctx<Group>) -> Result<bool> {
    let result = ctx.sql().query("SELECT 1 FROM closed", None).await?;
    Ok(!result.rows.is_empty())
}

async fn forget_location<A: Actor>(ctx: &Ctx<A>, location: &str) -> Result<()> {
    ctx.sql()
        .execute(
            "DELETE FROM git_locations WHERE location = ?",
            Some(vec![param_text(location)]),
        )
        .await?;
    Ok(())
}

/// The event a parent records when a child is deleted: `group.deleted` or `repo.deleted`.
fn deleted_event(info: &NodeInfo) -> (&'static str, serde_json::Value) {
    match info.kind {
        NodeKind::Group => (
            "group.deleted",
            json!({
                "group_id": info.id,
                "parent_id": info.parent_id,
                "path": info.path,
                "slug": info.slug(),
            }),
        ),
        NodeKind::Repo => (
            "repo.deleted",
            json!({
                "repo_id": info.id,
                "parent_id": info.parent_id,
                "path": info.path,
                "slug": info.slug(),
            }),
        ),
    }
}

impl Handler<DeleteChild> for Group {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: DeleteChild,
    ) -> Result<DeleteChildReply> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(
            caller,
            crate::actors::GROUP,
            DeleteChild::NAME,
            async move {
                let (parent, own) = self.identity(&ctx).await?;
                let Some(row) = self.child(&ctx, &own, &action.slug).await? else {
                    return Ok(DeleteChildReply::NotFound);
                };
                let (info, ready) = (row.info, row.ready);
                let client = ctx.client()?;
                // What the child holds goes first, so a failure leaves it listed and a retry resumes.
                // Use `get_typed` rather than `get_or_create_typed` so deleting a stale or already
                // destroyed child never resurrects its actor.
                match info.kind {
                    NodeKind::Group => {
                        let closed = crate::clients::existing_group_handle(&client, &info.id)?
                            .send(CloseGroup::default())
                            .await?;
                        if !closed {
                            return Ok(DeleteChildReply::NotEmpty);
                        }
                    }
                    NodeKind::Repo => {
                        crate::clients::existing_repo_handle(&client, &info.id)?
                            .send(DeleteRepo {
                                git_location: info.git_location.clone(),
                            })
                            .await?;
                        if let Some(location) = &info.git_location {
                            let root_id = self.root_id(&ctx, parent.as_ref()).await?;
                            if root_id == self.id {
                                forget_location(&ctx, location).await?;
                            } else {
                                group_handle(&client, &root_id, None)?
                                    .send(ForgetLocation {
                                        location: location.clone(),
                                    })
                                    .await?;
                            }
                        }
                    }
                }

                let source = self.source();
                let event = info.clone();
                let changed = crate::sql::run_tx(ctx.sql(), "delete_child", move |tx| async move {
                    let slug = event
                        .slug()
                        .ok_or_else(|| anyhow::anyhow!("child path {} has no slug", event.path))?;
                    let removed = tx
                        .execute(
                            "DELETE FROM children WHERE slug = ? AND id = ?",
                            Some(vec![
                                param_text(slug.as_str()),
                                param_text(event.id.as_str()),
                            ]),
                        )
                        .await?;
                    if removed.changes == 1 && ready {
                        let (kind, data) = deleted_event(&event);
                        append(&tx, &source, kind, data).await?;
                    }
                    // The child no longer counts, and a late report from it cannot count again.
                    rollup::record_in(
                        &tx,
                        &[ChildCount {
                            child: event.id.clone(),
                            count: 0,
                            version: rollup::FINAL_VERSION,
                        }],
                    )
                    .await
                })
                .await?;
                self.outbox.flush_later(&ctx, SubscriberSource::Forge);
                if changed {
                    self.push_open_issues_later(&ctx);
                }
                let options = rivetkit::client::GetOptions::default();
                let id = [info.id.as_str()];
                match info.kind {
                    NodeKind::Group => {
                        let handle = client.get_typed::<Group>(crate::actors::GROUP, id, options);
                        destroy_quietly(handle, "group", &info.id).await;
                    }
                    NodeKind::Repo => {
                        let handle =
                            client.get_typed::<crate::Repo>(crate::actors::REPO, id, options);
                        destroy_quietly(handle, "repository", &info.id).await;
                    }
                }
                Ok(DeleteChildReply::Deleted(info))
            },
        )
        .await
    }
}

impl Handler<CloseGroup> for Group {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: CloseGroup) -> Result<bool> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, crate::actors::GROUP, CloseGroup::NAME, async move {
            let leaving = param_optional_text(action.leaving);
            ctx.sql()
                .execute(
                    "INSERT OR IGNORE INTO closed (id)
                     SELECT 1 WHERE NOT EXISTS (SELECT 1 FROM children WHERE id IS NOT ?)
                       AND NOT EXISTS (SELECT 1 FROM reserved)",
                    Some(vec![leaving.clone()]),
                )
                .await?;
            // One closed for a move may still hold the child that is leaving.
            let left = ctx
                .sql()
                .query(
                    "SELECT 1 FROM children WHERE id IS NOT ?",
                    Some(vec![leaving]),
                )
                .await?;
            Ok(left.rows.is_empty() && closed(&ctx).await?)
        })
        .await
    }
}

impl Handler<ForgetLocation> for Group {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: ForgetLocation) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(
            caller,
            crate::actors::GROUP,
            ForgetLocation::NAME,
            async move { forget_location(&ctx, &action.location).await },
        )
        .await
    }
}

impl Handler<Destroy> for Group {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, _action: Destroy) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, crate::actors::GROUP, Destroy::NAME, async move {
            ctx.destroy()
        })
        .await
    }
}

impl Handler<ReadEvents> for Group {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: ReadEvents) -> Result<Vec<Envelope>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, crate::actors::GROUP, ReadEvents::NAME, async move {
            read(ctx.sql(), &self.source(), action.after, action.limit).await
        })
        .await
    }
}

impl Handler<Flush> for Group {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, _action: Flush) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, crate::actors::GROUP, Flush::NAME, async move {
            self.outbox.flush(&ctx, SubscriberSource::Forge).await
        })
        .await
    }
}

impl Handler<ReportOpenIssues> for Group {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: ReportOpenIssues) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(
            caller,
            crate::actors::GROUP,
            ReportOpenIssues::NAME,
            async move {
                let count = ChildCount {
                    child: action.child,
                    count: action.count,
                    version: action.version,
                };
                let changed = moves::record_report(&ctx, count).await?;
                if changed {
                    self.push_open_issues_later(&ctx);
                }
                Ok(())
            },
        )
        .await
    }
}

impl Handler<PushOpenIssues> for Group {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, _action: PushOpenIssues) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(
            caller,
            crate::actors::GROUP,
            PushOpenIssues::NAME,
            async move {
                self.push_open_issues_later(&ctx);
                Ok(())
            },
        )
        .await
    }
}
