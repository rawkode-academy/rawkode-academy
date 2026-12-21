//! Dry validation of items an import is about to write, so a vault's CUE
//! types can reject them before anything is written.

use std::collections::{BTreeMap, BTreeSet};

use super::Engine;
use crate::ports::{Clock, Network, TrustStore};
use crate::schema::{self, ConfigModule, ItemData};
use crate::view::VaultView;
use crate::{Error, Result};

impl<N: Network, T: TrustStore, C: Clock> Engine<N, T, C> {
    /// Names of the `candidates` the vault's config would reject, without
    /// writing anything.
    ///
    /// `view` is the destination vault (`None` for one not created yet) and
    /// `module` the config the import will install when the vault has none.
    /// Candidates are checked together with the vault's current items, a
    /// candidate replacing an existing item of the same name. A vault with no
    /// config accepts everything. The rejection reasons are not returned:
    /// evaluator errors can quote field values, which may be secrets.
    ///
    /// Every refused candidate is found, however many there are. The caller
    /// supplied them, so unlike [`schema::MAX_ISOLATION_EVALUATIONS`], which
    /// bounds what another writer's items can cost, there is no cap after
    /// which good candidates are refused unchecked. If the vault's current
    /// items cannot be evaluated even without the candidates, that is an
    /// error rather than a rejection.
    pub fn import_rejections(
        &self,
        view: Option<&VaultView>,
        module: Option<&ConfigModule>,
        candidates: &BTreeMap<String, ItemData>,
    ) -> Result<BTreeSet<String>> {
        let config = view.and_then(Self::config_of).map(|c| c.module);
        let Some(module) = config.as_ref().or(module) else {
            return Ok(BTreeSet::new());
        };
        schema::validate_module(module)?;
        let mut existing = view.map_or_default(Self::item_data);
        existing.retain(|name, _| !candidates.contains_key(name));
        let mut all = existing.clone();
        all.extend(candidates.iter().map(|(n, d)| (n.clone(), d.clone())));
        if self.evaluator.evaluate(module, &all).is_ok() {
            return Ok(BTreeSet::new());
        }
        drop(all);

        // Something fails, perhaps an item already in the vault: leave those
        // out so that they do not count against the candidates.
        let protected: BTreeSet<String> = view.map_or_default(|v| {
            v.items()
                .into_iter()
                .filter(|(name, i)| {
                    existing.contains_key(*name)
                        && !i.plaintext.kind.is_internal()
                        && v.is_owner_authored(i)
                })
                .map(|(name, _)| name.to_owned())
                .collect()
        });
        let (sound, _) = self
            .evaluator
            .evaluate_isolated(module, &existing, &protected)
            .map_err(|e| match e {
                Error::Port { .. } => e,
                _ => Error::Protocol(
                    "CUE: the vault's current items do not match its types; fix them first".into(),
                ),
            })?;
        existing.retain(|name, _| sound.items.contains_key(name));

        Ok(refused_candidates(existing, candidates, |trial| {
            self.evaluator.evaluate(module, trial).is_ok()
        }))
    }
}

/// The `candidates` that `accepts` refuses on top of `base`.
fn refused_candidates(
    base: BTreeMap<String, ItemData>,
    candidates: &BTreeMap<String, ItemData>,
    accepts: impl FnMut(&BTreeMap<String, ItemData>) -> bool,
) -> BTreeSet<String> {
    let names: Vec<&String> = candidates.keys().collect();
    let mut check = CandidateCheck {
        accepts,
        base,
        candidates,
        rejected: BTreeSet::new(),
    };
    // Small trials against the vault's own items find nearly everything.
    check.search(&names, false);
    let left: Vec<&String> = names
        .into_iter()
        .filter(|n| !check.rejected.contains(*n))
        .collect();
    // Candidates that pass alone can still clash with each other, so the
    // survivors must also pass together.
    check.search(&left, true);
    check.rejected
}

/// Bisects import candidates to find the ones a vault's types refuse.
struct CandidateCheck<'a, F> {
    accepts: F,
    base: BTreeMap<String, ItemData>,
    candidates: &'a BTreeMap<String, ItemData>,
    rejected: BTreeSet<String>,
}

impl<F: FnMut(&BTreeMap<String, ItemData>) -> bool> CandidateCheck<'_, F> {
    /// Evaluates `names` on top of the base, halving on failure until the
    /// refused ones stand alone. With `accumulate`, accepted candidates join
    /// the base, so later ones are checked together with them.
    fn search(&mut self, names: &[&String], accumulate: bool) {
        if names.is_empty() {
            return;
        }
        let mut trial = self.base.clone();
        for name in names {
            trial.insert((*name).clone(), self.candidates[*name].clone());
        }
        if (self.accepts)(&trial) {
            if accumulate {
                self.base = trial;
            }
        } else if let [name] = names {
            self.rejected.insert((*name).clone());
        } else {
            let (left, right) = names.split_at(names.len() / 2);
            self.search(left, accumulate);
            self.search(right, accumulate);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item::ItemType;

    fn candidates(count: usize) -> BTreeMap<String, ItemData> {
        (0..count)
            .map(|i| {
                let data = ItemData {
                    kind: ItemType::parse("#Login").unwrap(),
                    fields: BTreeMap::new(),
                };
                (format!("item-{i:04}"), data)
            })
            .collect()
    }

    fn rejected(
        candidates: &BTreeMap<String, ItemData>,
        accepts: impl Fn(&BTreeMap<String, ItemData>) -> bool,
    ) -> (BTreeSet<String>, usize) {
        let mut evaluations = 0;
        let found = refused_candidates(BTreeMap::new(), candidates, |trial| {
            evaluations += 1;
            accepts(trial)
        });
        (found, evaluations)
    }

    #[test]
    fn every_bad_candidate_is_found_and_no_good_one_is_refused() {
        let all = candidates(1500);
        // Far more than the quarantine pass would look for before giving up.
        let bad: BTreeSet<String> = all.keys().step_by(7).cloned().collect();
        assert!(bad.len() > schema::MAX_ISOLATION_EVALUATIONS);
        let (found, evaluations) = rejected(&all, |t| t.keys().all(|n| !bad.contains(n)));
        assert_eq!(found, bad);
        assert!(evaluations < 2 * all.len(), "{evaluations} evaluations");
    }

    #[test]
    fn candidates_that_only_fail_together_lose_one_of_the_two() {
        let all = candidates(10);
        let (found, _) = rejected(&all, |t| {
            !(t.contains_key("item-0002") && t.contains_key("item-0008"))
        });
        assert_eq!(found, BTreeSet::from(["item-0008".to_owned()]));
    }
}
