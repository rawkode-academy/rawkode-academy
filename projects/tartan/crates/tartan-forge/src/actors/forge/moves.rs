//! Renaming and moving groups and repositories (spec forge-tree, *Renaming and moving*).
//!
//! The forge actor runs one move at a time. It keeps the new address free, holds the builds of the
//! repositories that move and waits for the running ones. Then it gives everything its new address
//! step by step. Each step may be repeated and is recorded once it is done, so a move that stopped
//! part way goes on where it was. Every move stays recorded with both addresses.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use rivetkit::client::Client;
use rivetkit::prelude::*;
use rivetkit::{CronEveryOptions, Handler};
use serde::{Deserialize, Serialize};

use super::Forge;
use crate::actors::ci::HoldBuilds;
use crate::actors::group::moves::{
    AttachChild, DetachChild, ReleaseSlug, Relocate, ReopenGroup, ReserveReply, ReserveSlug,
};
use crate::actors::group::{
    CloseGroup, CreateChild, CreateChildReply, DeleteChild, DeleteChildReply, ListChildren,
    NodeInfo, NodeKind, ResolveChild,
};
use crate::actors::identity::tokens::MoveTokens;
use crate::actors::{CallerSpan, trace_actor_rpc};
use crate::clients::{existing_ci_ledger_handle, existing_group_handle, existing_repo_handle};
use crate::faults::reach;
use crate::services::services;
use crate::sql::{
    integer, now_ms, optional_integer, optional_text, param_integer, param_text, run_tx, text,
};
use crate::{NodePath, Slug, ci_ledger_handle, group_handle, identity_handle};

// `work` is the plan as JSON, and `step` how many of [`STEPS`] are done.
pub(super) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS moves (
        id TEXT PRIMARY KEY,
        node_id TEXT NOT NULL,
        kind TEXT NOT NULL,
        old_path TEXT NOT NULL,
        new_path TEXT NOT NULL,
        asked_by TEXT NOT NULL,
        state TEXT NOT NULL,
        step INTEGER NOT NULL DEFAULT 0,
        builds INTEGER NOT NULL DEFAULT 0,
        error TEXT,
        work TEXT NOT NULL,
        requested_at INTEGER NOT NULL,
        finished_at INTEGER
    );
    CREATE INDEX IF NOT EXISTS moves_by_old_path ON moves (old_path, finished_at);
";

const COLUMNS: &str = "id, node_id, kind, old_path, new_path, asked_by, state, builds, error, requested_at, finished_at";
/// The schedule that carries a move on: after a wait, a failure or a restart.
const SCHEDULE: &str = "moves";
const EVERY: Duration = Duration::from_secs(5);

/// The steps of a move once its builds have finished, in order.
const STEPS: [Step; 7] = [
    Step::Detach,
    Step::Dissolve,
    Step::Attach,
    Step::Relocate,
    Step::Tokens,
    Step::Placements,
    Step::Release,
];

#[derive(Clone, Copy, Debug)]
enum Step {
    /// The old parent gives up the node.
    Detach,
    /// Groups that held nothing else, and whose address the node takes, are deleted.
    Dissolve,
    /// Missing groups are created, and the new parent takes the node.
    Attach,
    /// The node and everything below it learn their addresses.
    Relocate,
    /// Access tokens follow.
    Tokens,
    /// Placements follow.
    Placements,
    /// Builds go on, and nothing is kept for the move any more.
    Release,
}

impl Step {
    fn name(self) -> &'static str {
        match self {
            Self::Detach => "detach",
            Self::Dissolve => "dissolve",
            Self::Attach => "attach",
            Self::Relocate => "relocate",
            Self::Tokens => "tokens",
            Self::Placements => "placements",
            Self::Release => "release",
        }
    }
}

/// Where a move is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MoveState {
    /// The new address is being reserved.
    Starting,
    /// It waits for running builds.
    Waiting,
    /// Addresses are changing. It can no longer be cancelled.
    Moving,
    /// It is being called off.
    Cancelling,
    /// Everything has its new address.
    Done,
    /// It was called off, and nothing changed.
    Cancelled,
}

impl MoveState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::Waiting => "waiting",
            Self::Moving => "moving",
            Self::Cancelling => "cancelling",
            Self::Done => "done",
            Self::Cancelled => "cancelled",
        }
    }

    fn parse(text: &str) -> Result<Self> {
        Ok(match text {
            "starting" => Self::Starting,
            "waiting" => Self::Waiting,
            "moving" => Self::Moving,
            "cancelling" => Self::Cancelling,
            "done" => Self::Done,
            "cancelled" => Self::Cancelled,
            other => bail!("unknown move state {other:?}"),
        })
    }

    /// Whether the move has ended.
    pub fn is_final(self) -> bool {
        matches!(self, Self::Done | Self::Cancelled)
    }
}

/// A group or repository on its way to another address, or one that got there.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeMove {
    /// The move's id.
    pub id: String,
    /// The node's id, which stays.
    pub node_id: String,
    /// Group or repository.
    pub kind: NodeKind,
    /// The old address.
    pub from: NodePath,
    /// The new address.
    pub to: NodePath,
    /// The account that asked for it.
    pub by: String,
    /// Where it is.
    pub state: MoveState,
    /// The running builds it waits for.
    pub builds: u32,
    /// Why the last attempt to go on failed. It is tried again every few seconds.
    pub error: Option<String>,
    /// When it was asked for, in milliseconds.
    pub requested_at: i64,
    /// When it ended, in milliseconds.
    pub finished_at: Option<i64>,
}

impl crate::sql::FromRow for NodeMove {
    fn from_row(row: &[rivetkit::ColumnValue]) -> Result<Self> {
        Ok(Self {
            id: text(row, 0)?,
            node_id: text(row, 1)?,
            kind: NodeKind::parse(&text(row, 2)?)?,
            from: text(row, 3)?.parse()?,
            to: text(row, 4)?.parse()?,
            by: text(row, 5)?,
            state: MoveState::parse(&text(row, 6)?)?,
            builds: u32::try_from(integer(row, 7)?)?,
            error: optional_text(row, 8)?,
            requested_at: integer(row, 9)?,
            finished_at: optional_integer(row, 10)?,
        })
    }
}

/// What moved: everything at `from`, and below it when it is a group.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Moved {
    /// Group or repository.
    pub kind: NodeKind,
    /// The old address.
    pub from: NodePath,
    /// The new address.
    pub to: NodePath,
}

impl Moved {
    /// The new address of what was at `path`, or `None` if that did not move.
    pub(crate) fn follow(&self, path: &str) -> Option<String> {
        let rest = path.strip_prefix(&self.from.to_string())?;
        let below = self.kind == NodeKind::Group && rest.starts_with('/');
        (rest.is_empty() || below).then(|| format!("{}{rest}", self.to))
    }
}

/// An address that changes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddressChange {
    /// Group or repository.
    pub kind: NodeKind,
    /// The old address.
    pub from: NodePath,
    /// The new address.
    pub to: NodePath,
}

/// What a move would do.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MovePreview {
    /// The node, then everything below it.
    pub changes: Vec<AddressChange>,
    /// The groups it creates.
    pub creates: Vec<NodePath>,
    /// The groups it deletes, because they hold nothing else and the node takes their address.
    pub removes: Vec<NodePath>,
    /// The running builds it would wait for.
    pub builds: u32,
}

/// Why a move is refused.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", content = "message", rename_all = "snake_case")]
pub enum MoveRefusal {
    /// There is nothing at the old address.
    NotFound,
    /// The new address can't be used at all.
    Invalid(String),
    /// Something is in the way.
    Conflict(String),
}

fn conflict<T>(message: impl Into<String>) -> Result<Result<T, MoveRefusal>> {
    Ok(Err(MoveRefusal::Conflict(message.into())))
}

fn invalid<T>(message: impl Into<String>) -> Result<Result<T, MoveRefusal>> {
    Ok(Err(MoveRefusal::Invalid(message.into())))
}

/// Says what moving the node at `from` to `to` would do, and changes nothing.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PreviewMove {
    /// The address it has.
    pub from: NodePath,
    /// The address it would get.
    pub to: NodePath,
}

impl Action for PreviewMove {
    type Output = Result<MovePreview, MoveRefusal>;

    const NAME: &'static str = "previewMove";
}

/// Starts moving the node at `from` to `to`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StartMove {
    /// The address it has.
    pub from: NodePath,
    /// The address it gets.
    pub to: NodePath,
    /// The account that asks for it.
    pub by: String,
}

impl Action for StartMove {
    type Output = Result<NodeMove, MoveRefusal>;

    const NAME: &'static str = "startMove";
}

/// Reads the move `id`, or without one the move that has not ended.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct MoveQuery {
    /// The move.
    pub id: Option<String>,
}

impl Action for MoveQuery {
    type Output = Option<NodeMove>;

    const NAME: &'static str = "move";
}

/// Calls off a move that still waits for builds. Answers the move as it is then; one whose
/// addresses are changing already goes on.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CancelMove {
    /// The move.
    pub id: String,
}

impl Action for CancelMove {
    type Output = Option<NodeMove>;

    const NAME: &'static str = "cancelMove";
}

/// Carries on the move that has not ended. The forge actor schedules it for itself.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ContinueMove {}

impl Action for ContinueMove {
    type Output = ();

    const NAME: &'static str = "continueMove";
}

/// What a move needs to know after a restart.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Work {
    /// The node as it was.
    node: NodeInfo,
    to: NodePath,
    /// The group, its pool and the slug in it that are kept for the move.
    reserved: (String, Option<String>, Slug),
    /// The child that has the slug until the move.
    occupant: Option<String>,
    /// The groups that go because the node takes the first one's address, outermost first.
    dissolve: Vec<NodeInfo>,
    creates: Vec<NodePath>,
}

impl Work {
    fn moved(&self) -> Moved {
        Moved {
            kind: self.node.kind,
            from: self.node.path.clone(),
            to: self.to.clone(),
        }
    }

    /// Each group that goes, with the child it still holds until the node has left.
    fn dissolving(&self) -> impl Iterator<Item = (&NodeInfo, &str)> {
        let held = self.dissolve.iter().skip(1).chain([&self.node]);
        self.dissolve
            .iter()
            .zip(held.map(|child| child.id.as_str()))
    }
}

/// A group on the way down the tree: its id and pool.
type GroupAt = (String, Option<String>);

async fn resolve_child(
    client: &Client,
    (id, pool): &GroupAt,
    slug: &Slug,
) -> Result<Option<NodeInfo>> {
    group_handle(client, id, pool.clone())?
        .send(ResolveChild { slug: slug.clone() })
        .await
}

/// `node` and everything below it, parents first.
async fn subtree(client: &Client, node: &NodeInfo) -> Result<Vec<NodeInfo>> {
    let mut found = vec![node.clone()];
    let mut next = 0;
    while let Some(group) = found.get(next) {
        next += 1;
        if group.kind == NodeKind::Group {
            let children = existing_group_handle(client, &group.id)?
                .send(ListChildren {})
                .await?;
            found.extend(children);
        }
    }
    Ok(found)
}

/// Holds, releases or only counts the builds of the repositories of `nodes`. Answers how many run.
async fn hold_builds(client: &Client, nodes: &[NodeInfo], hold: Option<bool>) -> Result<u32> {
    let mut running = 0;
    for repo in nodes.iter().filter(|node| node.kind == NodeKind::Repo) {
        let existing = existing_ci_ledger_handle(client, &repo.id)?;
        let ledger = if existing.exists().await? {
            existing
        } else if hold == Some(true) && services()?.ci_runner.availability().is_enabled() {
            // Its first build would start while the others are waited for.
            ci_ledger_handle(client, &repo.id, repo.pool.clone())?
        } else {
            continue;
        };
        running += ledger.send(HoldBuilds { hold }).await?;
    }
    Ok(running)
}

impl Forge {
    /// Works out a move, or why there can be none.
    async fn plan_move(
        ctx: &Ctx<Self>,
        from: &NodePath,
        to: &NodePath,
    ) -> Result<Result<(Work, MovePreview), MoveRefusal>> {
        if to.is_root() {
            return invalid("the new address is empty");
        }
        if from == to {
            return invalid("that is the address it already has");
        }
        if let Some(active) = active_move(ctx).await? {
            return conflict(format!(
                "{} is moving to {}; only one move runs at a time",
                active.from, active.to
            ));
        }
        let client = ctx.client()?;
        let root = Self::root(ctx).await?.id;
        let mut parent: GroupAt = (root.clone(), None);
        let mut above = Vec::new();
        let mut node = None;
        for slug in from.segments() {
            if let Some(group) = node.take() {
                let group: NodeInfo = group;
                if group.kind == NodeKind::Repo {
                    return Ok(Err(MoveRefusal::NotFound));
                }
                parent = (group.id.clone(), group.pool.clone());
                above.push(group);
            }
            node = resolve_child(&client, &parent, slug).await?;
            if node.is_none() {
                return Ok(Err(MoveRefusal::NotFound));
            }
        }
        let Some(node) = node else {
            return invalid("the top level has no address to change");
        };
        if node.kind == NodeKind::Group && to.segments().starts_with(from.segments()) {
            return invalid("a group can't move into itself");
        }

        // Where the new address leaves what exists.
        let mut group: GroupAt = (root, None);
        let last = to.segments().len() - 1;
        let mut occupant = None;
        let mut dissolve = Vec::new();
        let mut kept = last;
        for (depth, slug) in to.segments().iter().enumerate() {
            let child = resolve_child(&client, &group, slug).await?;
            let at = &to.segments()[..=depth];
            match child {
                None => {
                    kept = depth;
                    break;
                }
                // The repository moves into a group that takes its address.
                Some(child) if child.id == node.id => {
                    occupant = Some(child.id);
                    kept = depth;
                    break;
                }
                Some(child) if depth == last => {
                    if !from.segments().starts_with(at) {
                        return conflict(format!("{to} is already a {}", child.kind));
                    }
                    // It takes the address of a group it is in, which only works when that
                    // group holds nothing else.
                    dissolve = above.split_off(depth);
                    for group in &dissolve {
                        let handle = existing_group_handle(&client, &group.id)?;
                        if handle.send(ListChildren {}).await?.len() != 1 {
                            return conflict(format!(
                                "{} holds other groups or repositories, so nothing else can take \
                                 its address",
                                group.path
                            ));
                        }
                    }
                    occupant = Some(child.id);
                }
                Some(child) if child.kind == NodeKind::Repo => {
                    return invalid(format!(
                        "{} is a repository, and a repository holds nothing",
                        child.path
                    ));
                }
                Some(child) => group = (child.id, child.pool),
            }
        }
        let mut creates = Vec::new();
        let mut path = NodePath::root();
        for (depth, slug) in to.segments()[..last].iter().enumerate() {
            path = path.child(slug)?;
            if depth >= kept {
                creates.push(path.clone());
            }
        }

        let nodes = subtree(&client, &node).await?;
        let moved = Moved {
            kind: node.kind,
            from: from.clone(),
            to: to.clone(),
        };
        let mut changes = Vec::with_capacity(nodes.len());
        for node in &nodes {
            let old = node.path.to_string();
            let new = moved.follow(&old).context("a node outside what moves")?;
            let Ok(new) = new.parse() else {
                return invalid(format!("the new address of {old} would be too long"));
            };
            changes.push(AddressChange {
                kind: node.kind,
                from: node.path.clone(),
                to: new,
            });
        }
        let preview = MovePreview {
            changes,
            creates: creates.clone(),
            removes: dissolve.iter().map(|group| group.path.clone()).collect(),
            builds: hold_builds(&client, &nodes, None).await?,
        };
        let work = Work {
            node,
            to: to.clone(),
            reserved: (group.0, group.1, to.segments()[kept].clone()),
            occupant,
            dissolve,
            creates,
        };
        Ok(Ok((work, preview)))
    }

    async fn start_move(
        self: &Arc<Self>,
        ctx: &Ctx<Self>,
        action: StartMove,
    ) -> Result<Result<NodeMove, MoveRefusal>> {
        let _moving = self.moving.lock().await;
        let (work, _) = match Self::plan_move(ctx, &action.from, &action.to).await? {
            Ok(planned) => planned,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let id = ulid::Ulid::new().to_string().to_lowercase();
        // First, so that a start that stops part way is cleaned up.
        carry_on_every(ctx).await?;
        ctx.sql()
            .execute(
                "INSERT INTO moves
                 (id, node_id, kind, old_path, new_path, asked_by, state, work, requested_at)
                 VALUES (?, ?, ?, ?, ?, ?, 'starting', ?, ?)",
                Some(vec![
                    param_text(id.as_str()),
                    param_text(work.node.id.as_str()),
                    param_text(work.node.kind.as_str()),
                    param_text(action.from.to_string()),
                    param_text(action.to.to_string()),
                    param_text(action.by),
                    param_text(serde_json::to_string(&work)?),
                    param_integer(now_ms()),
                ]),
            )
            .await?;
        if let Some(refusal) = Self::reserve(ctx, &id, &work).await? {
            Self::call_off(ctx, &id, &work).await?;
            return Ok(Err(refusal));
        }
        set_state(ctx, &id, MoveState::Starting, MoveState::Waiting).await?;
        let started = find_move(ctx, &id).await?.context("the move vanished")?;
        self.carry_on_later(ctx);
        Ok(Ok(started))
    }

    /// Keeps the new address free, and the groups that will go as they are.
    async fn reserve(ctx: &Ctx<Self>, id: &str, work: &Work) -> Result<Option<MoveRefusal>> {
        let client = ctx.client()?;
        let (group, pool, slug) = &work.reserved;
        let reply = group_handle(&client, group, pool.clone())?
            .send(ReserveSlug {
                slug: slug.clone(),
                move_id: id.to_owned(),
                occupant: work.occupant.clone(),
            })
            .await?;
        match reply {
            ReserveReply::Reserved => {}
            ReserveReply::Taken => {
                let message = format!("something else was just created at {}", work.to);
                return Ok(Some(MoveRefusal::Conflict(message)));
            }
            ReserveReply::Closed => {
                let message = "the group it would move into is being deleted".to_owned();
                return Ok(Some(MoveRefusal::Conflict(message)));
            }
        }
        for (group, child) in work.dissolving() {
            let closed = existing_group_handle(&client, &group.id)?
                .send(CloseGroup {
                    leaving: Some(child.to_owned()),
                })
                .await?;
            // It answers whether nothing but the leaving child is left.
            if !closed {
                let message = format!("{} holds other groups or repositories", group.path);
                return Ok(Some(MoveRefusal::Conflict(message)));
            }
        }
        Ok(None)
    }

    /// Undoes what [`Self::reserve`] and the wait did, and ends the move.
    async fn call_off(ctx: &Ctx<Self>, id: &str, work: &Work) -> Result<()> {
        let client = ctx.client()?;
        let nodes = subtree(&client, &work.node).await?;
        hold_builds(&client, &nodes, Some(false)).await?;
        for (group, _) in work.dissolving() {
            existing_group_handle(&client, &group.id)?
                .send(ReopenGroup {})
                .await?;
        }
        release_slug(&client, id, work).await?;
        finish(ctx, id, MoveState::Cancelled).await
    }

    /// Carries the move on in the background.
    pub(super) fn carry_on_later(self: &Arc<Self>, ctx: &Ctx<Self>) {
        let (forge, ctx) = (Arc::clone(self), ctx.clone());
        ctx.clone().wait_until(async move {
            ctx.keep_awake(forge.carry_on(&ctx)).await;
        });
    }

    /// Takes the move as far as it can go now. The schedule comes back for the rest.
    async fn carry_on(&self, ctx: &Ctx<Self>) {
        let _moving = self.moving.lock().await;
        let active = match active_move(ctx).await {
            Ok(Some(active)) => active,
            Ok(None) => {
                if let Err(error) = ctx.cron().delete(SCHEDULE).await {
                    tracing::warn!(%error, "could not stop the schedule of a finished move");
                }
                return;
            }
            Err(error) => {
                tracing::warn!(%error, "could not read the move that runs");
                return;
            }
        };
        let failed = match self.advance(ctx, &active).await {
            Ok(()) => None,
            Err(error) => {
                tracing::warn!(id = %active.id, from = %active.from, to = %active.to,
                    error = %format!("{error:#}"), "a move stopped; it goes on in a few seconds");
                Some(format!("{error:#}"))
            }
        };
        let noted = ctx
            .sql()
            .execute(
                "UPDATE moves SET error = ? WHERE id = ?",
                Some(vec![
                    crate::sql::param_optional_text(failed),
                    param_text(active.id),
                ]),
            )
            .await;
        if let Err(error) = noted {
            tracing::warn!(%error, "could not note how a move goes");
        }
    }

    async fn advance(&self, ctx: &Ctx<Self>, active: &NodeMove) -> Result<()> {
        let id = active.id.as_str();
        let (work, done) = load_work(ctx, id).await?;
        let client = ctx.client()?;
        match active.state {
            MoveState::Starting | MoveState::Cancelling => {
                return Self::call_off(ctx, id, &work).await;
            }
            MoveState::Waiting => {
                // Again each time: a repository may have been created below the group.
                let nodes = subtree(&client, &work.node).await?;
                let builds = hold_builds(&client, &nodes, Some(true)).await?;
                ctx.sql()
                    .execute(
                        "UPDATE moves SET builds = ? WHERE id = ?",
                        Some(vec![param_integer(i64::from(builds)), param_text(id)]),
                    )
                    .await?;
                if builds > 0 {
                    return Ok(());
                }
                reach(ctx, "forge", "waited")?;
                // Unless it was cancelled meanwhile.
                if !set_state(ctx, id, MoveState::Waiting, MoveState::Moving).await? {
                    return Ok(());
                }
            }
            MoveState::Moving => {}
            MoveState::Done | MoveState::Cancelled => return Ok(()),
        }
        for (index, step) in STEPS.iter().enumerate().skip(done) {
            self.take_step(ctx, *step, active, &work)
                .await
                .with_context(|| format!("step {}", step.name()))?;
            reach(ctx, "forge", step.name())?;
            ctx.sql()
                .execute(
                    "UPDATE moves SET step = ? WHERE id = ?",
                    Some(vec![
                        param_integer(i64::try_from(index + 1)?),
                        param_text(id),
                    ]),
                )
                .await?;
        }
        finish(ctx, id, MoveState::Done).await?;
        tracing::info!(from = %active.from, to = %active.to, by = %active.by, "moved");
        Ok(())
    }

    async fn take_step(
        &self,
        ctx: &Ctx<Self>,
        step: Step,
        active: &NodeMove,
        work: &Work,
    ) -> Result<()> {
        let client = ctx.client()?;
        match step {
            Step::Detach => {
                let slug = work.node.slug().context("the top level can't move")?;
                existing_group_handle(&client, &work.node.parent_id)?
                    .send(DetachChild {
                        slug: slug.clone(),
                        id: work.node.id.clone(),
                    })
                    .await?;
            }
            Step::Dissolve => {
                for group in work.dissolve.iter().rev() {
                    let slug = group.slug().context("the top level can't go")?.clone();
                    let parent = existing_group_handle(&client, &group.parent_id)?;
                    // It went already, before the move stopped and went on.
                    if !parent.exists().await? {
                        continue;
                    }
                    let reply = parent.send(DeleteChild { slug }).await?;
                    if reply == DeleteChildReply::NotEmpty {
                        bail!("{} holds something else now", group.path);
                    }
                }
            }
            Step::Attach => {
                let (parent, slug) = new_parent(ctx, &active.id, &work.to).await?;
                group_handle(&client, &parent.0, parent.1)?
                    .send(AttachChild {
                        slug,
                        child: work.node.clone(),
                    })
                    .await?;
            }
            Step::Relocate => {
                let (parent, _) = new_parent(ctx, &active.id, &work.to).await?;
                relocate_all(&client, work, parent.0, &active.by).await?;
            }
            Step::Tokens => {
                identity_handle(&client)?
                    .send(MoveTokens {
                        move_id: active.id.clone(),
                        moved: work.moved(),
                    })
                    .await?;
            }
            Step::Placements => move_placements(ctx, work.moved()).await?,
            Step::Release => {
                let nodes = subtree(&client, &work.node).await?;
                hold_builds(&client, &nodes, Some(false)).await?;
                release_slug(&client, &active.id, work).await?;
            }
        }
        Ok(())
    }
}

/// The group that the node at `to` goes into, created with those above it as needed, and the
/// node's slug there.
async fn new_parent(ctx: &Ctx<Forge>, move_id: &str, to: &NodePath) -> Result<(GroupAt, Slug)> {
    let client = ctx.client()?;
    let (slug, above) = to.segments().split_last().context("an empty address")?;
    let mut group: GroupAt = (Forge::root(ctx).await?.id, None);
    for name in above {
        let reply = group_handle(&client, &group.0, group.1)?
            .send(CreateChild {
                kind: NodeKind::Group,
                slug: name.clone(),
                for_move: Some(move_id.to_owned()),
            })
            .await?;
        group = match reply {
            CreateChildReply::Created(child) => (child.id, child.pool),
            other => bail!("could not create the group {name}: {other:?}"),
        };
    }
    Ok((group, slug.clone()))
}

/// Tells the node its address, and then everything below it. A child whose creation is not
/// finished has no actor yet; its group gives it the new address when it finishes.
async fn relocate_all(client: &Client, work: &Work, parent_id: String, by: &str) -> Result<()> {
    let mut left = vec![(
        work.node.kind,
        work.node.id.clone(),
        parent_id,
        work.to.clone(),
    )];
    while let Some((kind, id, parent_id, path)) = left.pop() {
        let to = Relocate {
            parent_id,
            path,
            by: Some(by.to_owned()),
        };
        let children = match kind {
            NodeKind::Group => {
                let group = existing_group_handle(client, &id)?;
                if !group.exists().await? {
                    continue;
                }
                group.send(to).await?
            }
            NodeKind::Repo => {
                let repo = existing_repo_handle(client, &id)?;
                if !repo.exists().await? {
                    continue;
                }
                repo.send(to).await?
            }
        };
        left.extend(
            children
                .into_iter()
                .map(|child| (child.kind, child.id, child.parent_id, child.path)),
        );
    }
    Ok(())
}

/// Has the pools set for what moved apply at the new address. A pool set there already stays.
async fn move_placements(ctx: &Ctx<Forge>, moved: Moved) -> Result<()> {
    run_tx(ctx.sql(), "move_placements", move |tx| async move {
        let placed = tx
            .execute("SELECT target, pool FROM placements", None)
            .await?;
        for row in &placed.rows {
            let target = text(row, 0)?;
            let Some((kind, path)) = target.split_once('/') else {
                continue;
            };
            if moved.kind == NodeKind::Repo && kind != "repo" {
                continue;
            }
            let Some(path) = moved.follow(path) else {
                continue;
            };
            tx.execute(
                "INSERT OR IGNORE INTO placements (target, pool) VALUES (?, ?)",
                Some(vec![
                    param_text(format!("{kind}/{path}")),
                    param_text(text(row, 1)?),
                ]),
            )
            .await?;
            tx.execute(
                "DELETE FROM placements WHERE target = ?",
                Some(vec![param_text(target)]),
            )
            .await?;
        }
        Ok(())
    })
    .await
}

async fn release_slug(client: &Client, id: &str, work: &Work) -> Result<()> {
    let (group, pool, _) = &work.reserved;
    group_handle(client, group, pool.clone())?
        .send(ReleaseSlug {
            move_id: id.to_owned(),
        })
        .await
}

async fn carry_on_every(ctx: &Ctx<Forge>) -> Result<()> {
    let args = rivetkit::action::encode_positional(&ContinueMove {})?;
    ctx.cron()
        .every(CronEveryOptions {
            name: SCHEDULE,
            interval: EVERY,
            action: ContinueMove::NAME,
            args: &args,
            max_history: None,
        })
        .await
}

pub(super) async fn active_move(ctx: &Ctx<Forge>) -> Result<Option<NodeMove>> {
    let result = ctx
        .sql()
        .query(
            format!("SELECT {COLUMNS} FROM moves WHERE state NOT IN ('done', 'cancelled')"),
            None,
        )
        .await?;
    crate::sql::decode_first(&result.rows)
}

async fn find_move(ctx: &Ctx<Forge>, id: &str) -> Result<Option<NodeMove>> {
    let result = ctx
        .sql()
        .query(
            format!("SELECT {COLUMNS} FROM moves WHERE id = ?"),
            Some(vec![param_text(id)]),
        )
        .await?;
    crate::sql::decode_first(&result.rows)
}

async fn load_work(ctx: &Ctx<Forge>, id: &str) -> Result<(Work, usize)> {
    let result = ctx
        .sql()
        .query(
            "SELECT work, step FROM moves WHERE id = ?",
            Some(vec![param_text(id)]),
        )
        .await?;
    let row = result.rows.first().context("the move vanished")?;
    Ok((
        serde_json::from_str(&text(row, 0)?)?,
        usize::try_from(integer(row, 1)?)?,
    ))
}

/// Takes a move from one state to the next, if it is still in the first.
async fn set_state(ctx: &Ctx<Forge>, id: &str, from: MoveState, to: MoveState) -> Result<bool> {
    let changed = ctx
        .sql()
        .execute(
            "UPDATE moves SET state = ? WHERE id = ? AND state = ?",
            Some(vec![
                param_text(to.as_str()),
                param_text(id),
                param_text(from.as_str()),
            ]),
        )
        .await?;
    Ok(changed.changes == 1)
}

async fn finish(ctx: &Ctx<Forge>, id: &str, state: MoveState) -> Result<()> {
    ctx.sql()
        .execute(
            "UPDATE moves SET state = ?, finished_at = ?, builds = 0 WHERE id = ?",
            Some(vec![
                param_text(state.as_str()),
                param_integer(now_ms()),
                param_text(id),
            ]),
        )
        .await?;
    Ok(())
}

impl Handler<PreviewMove> for Forge {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: PreviewMove,
    ) -> Result<Result<MovePreview, MoveRefusal>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "forge", PreviewMove::NAME, async move {
            let planned = Self::plan_move(&ctx, &action.from, &action.to).await?;
            Ok(planned.map(|(_, preview)| preview))
        })
        .await
    }
}

impl Handler<StartMove> for Forge {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: StartMove,
    ) -> Result<Result<NodeMove, MoveRefusal>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "forge", StartMove::NAME, async move {
            self.start_move(&ctx, action).await
        })
        .await
    }
}

impl Handler<MoveQuery> for Forge {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: MoveQuery,
    ) -> Result<Option<NodeMove>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "forge", MoveQuery::NAME, async move {
            match action.id {
                Some(id) => find_move(&ctx, &id).await,
                None => active_move(&ctx).await,
            }
        })
        .await
    }
}

impl Handler<CancelMove> for Forge {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: CancelMove,
    ) -> Result<Option<NodeMove>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "forge", CancelMove::NAME, async move {
            if set_state(&ctx, &action.id, MoveState::Waiting, MoveState::Cancelling).await? {
                self.carry_on_later(&ctx);
            }
            find_move(&ctx, &action.id).await
        })
        .await
    }
}

impl Handler<ContinueMove> for Forge {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, _action: ContinueMove) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "forge", ContinueMove::NAME, async move {
            // One that is running takes the move as far as this would.
            if self.moving.try_lock().is_ok() {
                self.carry_on_later(&ctx);
            }
            Ok(())
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::{Moved, NodeKind};

    #[test]
    fn what_is_below_a_group_follows_it() {
        let moved = |kind| Moved {
            kind,
            from: "acme/web".parse().expect("a path"),
            to: "globex/site".parse().expect("a path"),
        };
        let group = moved(NodeKind::Group);
        assert_eq!(group.follow("acme/web").as_deref(), Some("globex/site"));
        assert_eq!(
            group.follow("acme/web/api").as_deref(),
            Some("globex/site/api")
        );
        assert_eq!(group.follow("acme/website"), None);
        assert_eq!(group.follow("acme"), None);
        let repo = moved(NodeKind::Repo);
        assert_eq!(repo.follow("acme/web").as_deref(), Some("globex/site"));
        assert_eq!(repo.follow("acme/web/api"), None);
    }
}
