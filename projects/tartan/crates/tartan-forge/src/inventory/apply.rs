//! Effects run under the source repository's reconciliation lock. No self-call
//! to Forge while the actor creates children (placement resolution calls Forge).

use anyhow::{Context, Result, bail, ensure};
use rivetkit::client::Client;
use tartan_config::Inventory;

use super::{Node, Plan, Snapshot, check_moves, snapshot};
use crate::actors::forge::StopSubscriber;
use crate::actors::repo::RepoNode;
use crate::actors::signing::CONFIG_BRANCH;
use crate::services::services;
use crate::{
    CreateChild, CreateChildReply, NodeKind, RegisterSubscriber, RootGroup, SetPlacement,
    forge_handle, group_handle,
};

fn authorized(configured: Option<&str>, id: &str) -> bool {
    configured.is_some_and(|source| source == id)
}

/// Rejections flow through the existing configuration refusal event. Transient
/// actor or Git failures use the repository's durable reconciliation retries.
pub(crate) async fn reconcile(
    client: &Client,
    id: &str,
    source: &RepoNode,
    sha: &str,
    requested: &Inventory,
) -> Result<Result<(), Vec<String>>> {
    if !authorized(services()?.inventory_repository.as_deref(), id) {
        return Ok(Err(vec![
            "inventory: this repository is not the deployment's inventory_repository".into(),
        ]));
    }
    let state = snapshot(client).await?;
    let plan = match state.plan(requested) {
        Ok(plan) => plan,
        Err(problem) => return Ok(Err(vec![format!("inventory: {problem}")])),
    };
    let run = Run {
        client,
        source,
        sha,
    };
    run.apply(state, plan).await?;
    Ok(Ok(()))
}

struct Run<'a> {
    client: &'a Client,
    source: &'a RepoNode,
    sha: &'a str,
}

impl Run<'_> {
    // A delayed retry must not apply a superseded push. Recheck each phase and
    // between node creations, which can take time on another pool.
    async fn current(&self) -> Result<()> {
        check_moves(self.client).await?;
        let tip = services()?
            .resolve_ref(&self.source.git_owner, &self.source.git_name, CONFIG_BRANCH)
            .await?;
        ensure!(
            tip.as_deref() == Some(self.sha),
            "main moved during inventory reconciliation"
        );
        Ok(())
    }

    async fn apply(&self, mut state: Snapshot, plan: Plan) -> Result<()> {
        let forge = forge_handle(self.client)?;
        // A group chooses its new child's pool at creation. The planner has
        // already established every target's kind and place in the hierarchy.
        self.current().await?;
        for (target, pool) in plan.placements {
            forge.send(SetPlacement { target, pool }).await?;
        }
        let root = forge.send(RootGroup {}).await?;
        for (path, kind) in plan.create {
            self.current().await?;
            let parent = path.parent().context("root cannot be created")?;
            let (id, pool) = if parent.is_root() {
                (&root.id, None)
            } else {
                let group = state
                    .nodes
                    .get(&parent)
                    .context("inventory parent disappeared")?;
                ensure!(
                    group.kind == NodeKind::Group,
                    "inventory parent became a repository"
                );
                (&group.id, group.pool.clone())
            };
            let slug = path.slug().context("missing child name")?.clone();
            let reply = group_handle(self.client, id, pool)?
                .send(CreateChild {
                    kind,
                    slug,
                    for_move: None,
                })
                .await?;
            let CreateChildReply::Created(node) = reply else {
                bail!("could not create {path} during inventory reconciliation: {reply:?}");
            };
            ensure!(
                node.path == path && node.kind == kind,
                "inventory parent moved during creation"
            );
            state.nodes.insert(
                path,
                Node {
                    kind,
                    id: node.id,
                    pool: node.pool,
                },
            );
        }
        self.current().await?;
        for subscriber in plan.subscribers {
            forge.send(RegisterSubscriber { subscriber }).await?;
        }
        for name in plan.stop_subscribers {
            forge.send(StopSubscriber { name }).await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trust_is_disabled_by_default_and_bound_to_an_immutable_repository() {
        assert!(!authorized(None, "a"));
        assert!(!authorized(Some("a"), "b"));
        assert!(authorized(Some("a"), "a"));
    }
}
