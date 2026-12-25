//! Validate the complete change before issuing any effect. A plan cannot delete a node.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result, ensure};
use serde::Serialize;
use tartan_config::Inventory;

use super::{MAX_NODES, Snapshot};
use crate::actors::forge::parse_placement_target;
use crate::{NodeKind, NodePath, Slug, SubscriberSpec};

/// The preview and the executor use this same diff. Keys in `create` use segment
/// order, putting every parent before its children.
#[derive(Debug, Default, Serialize)]
pub struct Plan {
    pub(super) create: BTreeMap<NodePath, NodeKind>,
    pub(super) placements: BTreeMap<String, Option<String>>,
    pub(super) subscribers: Vec<SubscriberSpec>,
    pub(super) stop_subscribers: BTreeSet<Slug>,
    preserved: Vec<NodePath>,
    fixed_pools: BTreeMap<NodePath, PoolDifference>,
}

#[derive(Debug, Serialize)]
struct PoolDifference {
    running: Option<String>,
    for_new_actors: Option<String>,
}

impl Snapshot {
    /// Diff a proposed inventory against the running forge, without changing either.
    pub fn plan(&self, requested: &Inventory) -> Result<Plan> {
        let mut plan = Plan::default();
        self.plan_tree(requested, &mut plan)?;
        self.plan_placements(requested, &mut plan)?;
        self.plan_subscribers(requested, &mut plan)?;
        Ok(plan)
    }

    fn plan_tree(&self, requested: &Inventory, plan: &mut Plan) -> Result<()> {
        let mut declared = BTreeMap::new();
        for (kind, paths) in [
            (NodeKind::Group, &requested.groups),
            (NodeKind::Repo, &requested.repositories),
        ] {
            for path in paths {
                let path: NodePath = path.parse()?;
                ensure!(
                    declared.insert(path.clone(), kind).is_none(),
                    "duplicate inventory path {path}"
                );
                if let Some(existing) = self.nodes.get(&path) {
                    ensure!(
                        existing.kind == kind,
                        "{path} is already a {}",
                        existing.kind
                    );
                }
            }
        }

        let kind = |path: &NodePath| {
            declared
                .get(path)
                .copied()
                .or_else(|| self.nodes.get(path).map(|node| node.kind))
        };
        for path in declared.keys() {
            if let Some(parent) = path.parent().filter(|p| !p.is_root()) {
                ensure!(
                    kind(&parent) == Some(NodeKind::Group),
                    "{path} needs a group at {parent}"
                );
            }
        }
        plan.create = declared
            .iter()
            .filter(|(path, _)| !self.nodes.contains_key(*path))
            .map(|(path, kind)| (path.clone(), *kind))
            .collect();
        ensure!(
            self.nodes.len() + plan.create.len() <= MAX_NODES,
            "inventory would exceed {MAX_NODES} nodes"
        );
        plan.preserved = self
            .nodes
            .keys()
            .filter(|p| !declared.contains_key(*p))
            .cloned()
            .collect();

        Ok(())
    }

    fn plan_placements(&self, requested: &Inventory, plan: &mut Plan) -> Result<()> {
        let kind = |path: &NodePath| {
            plan.create
                .get(path)
                .copied()
                .or_else(|| self.nodes.get(path).map(|node| node.kind))
        };
        let current = &self.inventory.placements;
        let mut effective = current.clone();
        for (target, pool) in &requested.placements {
            let (expected, path) = parse_placement_target(target)
                .with_context(|| format!("invalid placement target {target:?}"))?;
            // The API permits reservations for future nodes. Preserve an exported
            // reservation, but require an existing or declared target for changes.
            if current.get(target) == Some(pool) {
                if let Some(found) = kind(&path) {
                    ensure!(
                        found.as_str() == expected,
                        "wrong kind for placement {target}"
                    );
                }
                continue;
            }
            ensure!(
                kind(&path).map(NodeKind::as_str) == Some(expected),
                "no existing or declared target for placement {target}"
            );
            ensure!(
                pool.len() <= 63 && pool.parse::<Slug>().is_ok(),
                "invalid pool for {target}"
            );
            plan.placements.insert(target.clone(), Some(pool.clone()));
            effective.insert(target.clone(), pool.clone());
        }
        let mut resets = BTreeSet::new();
        for target in &requested.reset_placements {
            ensure!(
                parse_placement_target(target).is_some(),
                "invalid placement target {target:?}"
            );
            ensure!(
                !requested.placements.contains_key(target) && resets.insert(target),
                "ambiguous placement for {target}"
            );
            if effective.remove(target).is_some() {
                plan.placements.insert(target.clone(), None);
            }
        }
        plan.fixed_pools = self
            .nodes
            .iter()
            .filter_map(|(path, node)| {
                let for_new_actors = std::iter::once(format!("{}/{path}", node.kind))
                    .chain(path.ancestors().map(|ancestor| format!("group/{ancestor}")))
                    .find_map(|key| effective.get(&key).cloned());
                (node.pool != for_new_actors).then(|| {
                    (
                        path.clone(),
                        PoolDifference {
                            running: node.pool.clone(),
                            for_new_actors,
                        },
                    )
                })
            })
            .collect();

        Ok(())
    }

    fn plan_subscribers(&self, requested: &Inventory, plan: &mut Plan) -> Result<()> {
        for (name, pattern) in &requested.subscribers {
            let subscriber = SubscriberSpec {
                name: name.parse()?,
                pattern: pattern.parse()?,
            };
            if self.inventory.subscribers.get(name) != Some(pattern) {
                plan.subscribers.push(subscriber);
            }
        }
        for name in &requested.stop_subscribers {
            ensure!(
                !requested.subscribers.contains_key(name)
                    && plan.stop_subscribers.insert(name.parse()?),
                "ambiguous subscription for {name:?}"
            );
        }
        plan.stop_subscribers
            .retain(|name| self.inventory.subscribers.contains_key(name.as_str()));

        Ok(())
    }
}
