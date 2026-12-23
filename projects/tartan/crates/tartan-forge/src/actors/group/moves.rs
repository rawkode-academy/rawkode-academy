//! What a group does when a child of it, or the group itself, gets another address (spec
//! forge-tree, *Renaming and moving*). The forge actor decides on the steps and their order; each
//! action here may be repeated, so a move that stopped part way goes on.

use std::sync::Arc;

use anyhow::{Result, bail};
use rivetkit::Handler;
use rivetkit::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{ChildCount, ChildRow, Group, NodeInfo, closed};
use crate::actors::{CallerSpan, trace_actor_rpc};
use crate::event_log::append;
use crate::outbox::SubscriberSource;
use crate::rollup;
use crate::sql::{integer, param_optional_text, param_text, run_tx, text};
use crate::{NodePath, Slug};

// `reserved` keeps a slug free for a move, and `moved_away` has the children that left, whose late
// reports must not count here again.
pub(super) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS reserved (
        slug TEXT PRIMARY KEY,
        move_id TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS moved_away (
        id TEXT PRIMARY KEY
    );
";

/// Keeps `slug` free in the group for a move: only that move creates or attaches a child there.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ReserveSlug {
    /// The slug.
    pub slug: Slug,
    /// The move.
    pub move_id: String,
    /// The child that has the slug now and gives it up during the move.
    pub occupant: Option<String>,
}

/// What a [`ReserveSlug`] came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReserveReply {
    /// The slug is kept for the move.
    Reserved,
    /// A child has it.
    Taken,
    /// The group is being deleted.
    Closed,
}

impl Action for ReserveSlug {
    type Output = ReserveReply;

    const NAME: &'static str = "reserveSlug";
}

/// Gives up what the group kept for a move.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ReleaseSlug {
    /// The move.
    pub move_id: String,
}

impl Action for ReleaseSlug {
    type Output = ();

    const NAME: &'static str = "releaseSlug";
}

/// Lets a group that [`CloseGroup`](super::CloseGroup) closed for a move take children again.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ReopenGroup {}

impl Action for ReopenGroup {
    type Output = ();

    const NAME: &'static str = "reopenGroup";
}

/// Removes a child that moves somewhere else, without deleting anything of it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DetachChild {
    /// The child's slug.
    pub slug: Slug,
    /// The child's id.
    pub id: String,
}

impl Action for DetachChild {
    type Output = ();

    const NAME: &'static str = "detachChild";
}

/// Adds a child that [`DetachChild`] removed elsewhere, with everything it has.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AttachChild {
    /// The child's slug here.
    pub slug: Slug,
    /// The child as its old parent knew it.
    pub child: NodeInfo,
}

impl Action for AttachChild {
    type Output = ();

    const NAME: &'static str = "attachChild";
}

/// Tells a group or repository its parent and address. Answers with a group's children, the
/// pending ones included, whose addresses change with it. A node that was never initialized
/// ignores it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Relocate {
    /// The parent group's id.
    pub parent_id: String,
    /// The node's address.
    pub path: NodePath,
    /// The account that asked for the move.
    pub by: Option<String>,
}

impl Action for Relocate {
    type Output = Vec<NodeInfo>;

    const NAME: &'static str = "relocate";
}

impl Group {
    /// Every child, also those whose creation has not finished.
    async fn all_children(&self, ctx: &Ctx<Self>) -> Result<Vec<ChildRow>> {
        let (_, own) = self.identity(ctx).await?;
        let result = ctx
            .sql()
            .query(
                "SELECT kind, id, pool, git_location, slug, ready FROM children ORDER BY slug",
                None,
            )
            .await?;
        result
            .rows
            .iter()
            .map(|row| {
                Ok(ChildRow {
                    info: self.child_info(&own, text(row, 4)?.parse()?, row)?,
                    ready: integer(row, 5)? != 0,
                })
            })
            .collect()
    }

    async fn relocate(self: &Arc<Self>, ctx: &Ctx<Self>, to: Relocate) -> Result<Vec<NodeInfo>> {
        let (id, source) = (self.id.clone(), self.source());
        let known = run_tx(ctx.sql(), "relocate_group", move |tx| async move {
            let result = tx.execute("SELECT parent_id, path FROM grp", None).await?;
            let Some(row) = result.rows.first() else {
                return Ok(false);
            };
            let (parent, from) = (crate::sql::optional_text(row, 0)?, text(row, 1)?);
            let path = to.path.to_string();
            if parent.as_deref() != Some(to.parent_id.as_str()) {
                rollup::report_again(&tx).await?;
            }
            tx.execute(
                "UPDATE grp SET parent_id = ?, path = ?",
                Some(vec![
                    param_text(to.parent_id.as_str()),
                    param_text(path.as_str()),
                ]),
            )
            .await?;
            if from != path {
                let data = json!({
                    "group_id": id,
                    "parent_id": to.parent_id,
                    "from": from,
                    "path": path,
                    "by": to.by,
                });
                append(&tx, &source, "group.moved", data).await?;
            }
            Ok(true)
        })
        .await?;
        if !known {
            return Ok(Vec::new());
        }
        self.outbox.flush_later(ctx, SubscriberSource::Forge);
        self.push_open_issues_later(ctx);
        let children = self.all_children(ctx).await?;
        Ok(children.into_iter().map(|child| child.info).collect())
    }

    async fn attach(&self, ctx: &Ctx<Self>, action: AttachChild) -> Result<()> {
        if closed(ctx).await? {
            bail!("the group it moves into is being deleted");
        }
        let (slug, child) = (action.slug, action.child);
        run_tx(ctx.sql(), "attach_child", move |tx| async move {
            tx.execute(
                "DELETE FROM moved_away WHERE id = ?",
                Some(vec![param_text(child.id.as_str())]),
            )
            .await?;
            tx.execute(
                "INSERT OR IGNORE INTO children (slug, kind, id, pool, git_location, ready)
                 VALUES (?, ?, ?, ?, ?, 1)",
                Some(vec![
                    param_text(slug.as_str()),
                    param_text(child.kind.as_str()),
                    param_text(child.id.as_str()),
                    param_optional_text(child.pool),
                    param_optional_text(child.git_location),
                ]),
            )
            .await?;
            let there = tx
                .execute(
                    "SELECT 1 FROM children WHERE slug = ? AND id = ?",
                    Some(vec![param_text(slug.as_str()), param_text(child.id)]),
                )
                .await?;
            if there.rows.is_empty() {
                bail!("something else has the name {slug} in the group it moves into");
            }
            Ok(())
        })
        .await
    }
}

impl Handler<ReserveSlug> for Group {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: ReserveSlug) -> Result<ReserveReply> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(
            caller,
            crate::actors::GROUP,
            ReserveSlug::NAME,
            async move {
                run_tx(ctx.sql(), "reserve_slug", move |tx| async move {
                    let closed = tx.execute("SELECT 1 FROM closed", None).await?;
                    if !closed.rows.is_empty() {
                        return Ok(ReserveReply::Closed);
                    }
                    let slug = param_text(action.slug.as_str());
                    let child = tx
                        .execute(
                            "SELECT id FROM children WHERE slug = ?",
                            Some(vec![slug.clone()]),
                        )
                        .await?;
                    if let Some(row) = child.rows.first()
                        && Some(text(row, 0)?) != action.occupant
                    {
                        return Ok(ReserveReply::Taken);
                    }
                    tx.execute(
                        "INSERT OR REPLACE INTO reserved (slug, move_id) VALUES (?, ?)",
                        Some(vec![slug, param_text(action.move_id)]),
                    )
                    .await?;
                    Ok(ReserveReply::Reserved)
                })
                .await
            },
        )
        .await
    }
}

impl Handler<ReleaseSlug> for Group {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: ReleaseSlug) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(
            caller,
            crate::actors::GROUP,
            ReleaseSlug::NAME,
            async move {
                ctx.sql()
                    .execute(
                        "DELETE FROM reserved WHERE move_id = ?",
                        Some(vec![param_text(action.move_id)]),
                    )
                    .await?;
                Ok(())
            },
        )
        .await
    }
}

impl Handler<ReopenGroup> for Group {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, _action: ReopenGroup) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(
            caller,
            crate::actors::GROUP,
            ReopenGroup::NAME,
            async move {
                ctx.sql().execute("DELETE FROM closed", None).await?;
                Ok(())
            },
        )
        .await
    }
}

impl Handler<DetachChild> for Group {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: DetachChild) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(
            caller,
            crate::actors::GROUP,
            DetachChild::NAME,
            async move {
                let changed = run_tx(ctx.sql(), "detach_child", move |tx| async move {
                    let id = param_text(action.id.as_str());
                    let removed = tx
                        .execute(
                            "DELETE FROM children WHERE slug = ? AND id = ?",
                            Some(vec![param_text(action.slug.as_str()), id.clone()]),
                        )
                        .await?;
                    if removed.changes == 0 {
                        return Ok(false);
                    }
                    tx.execute(
                        "INSERT OR IGNORE INTO moved_away (id) VALUES (?)",
                        Some(vec![id]),
                    )
                    .await?;
                    rollup::remove_in(&tx, &action.id).await
                })
                .await?;
                if changed {
                    self.push_open_issues_later(&ctx);
                }
                Ok(())
            },
        )
        .await
    }
}

impl Handler<AttachChild> for Group {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: AttachChild) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(
            caller,
            crate::actors::GROUP,
            AttachChild::NAME,
            async move { self.attach(&ctx, action).await },
        )
        .await
    }
}

impl Handler<Relocate> for Group {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: Relocate) -> Result<Vec<NodeInfo>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, crate::actors::GROUP, Relocate::NAME, async move {
            self.relocate(&ctx, action).await
        })
        .await
    }
}

/// Records what a child reported, unless it has moved away. Returns whether the total changed.
pub(super) async fn record_report(ctx: &Ctx<Group>, count: ChildCount) -> Result<bool> {
    run_tx(ctx.sql(), "open_issues", move |tx| async move {
        let away = tx
            .execute(
                "SELECT 1 FROM moved_away WHERE id = ?",
                Some(vec![param_text(count.child.as_str())]),
            )
            .await?;
        if !away.rows.is_empty() {
            return Ok(false);
        }
        rollup::record_in(&tx, &[count]).await
    })
    .await
}
