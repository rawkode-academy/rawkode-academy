//! Dry validation of items an import is about to write, so a vault's CUE
//! types can reject them before anything is written.

use std::collections::{BTreeMap, BTreeSet};

use super::Engine;
use crate::membership::Role;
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
        let mut items = view.map_or_default(Self::item_data);
        let mut protected: BTreeSet<String> = view.map_or_default(|v| {
            v.items()
                .into_iter()
                .filter(|(_, i)| {
                    !i.plaintext.kind.is_internal()
                        && v.log.role_during(&i.record.author.did, i.record.epoch)
                            == Some(Role::Owner)
                })
                .map(|(name, _)| name.to_owned())
                .collect()
        });
        for (name, data) in candidates {
            protected.remove(name);
            items.insert(name.clone(), data.clone());
        }
        let evaluated = match self.evaluator.evaluate_isolated(module, &items, &protected) {
            Ok((evaluated, _)) => evaluated,
            Err(e @ Error::Port { .. }) => return Err(e),
            // Nothing could be isolated: every candidate fails together.
            Err(_) => return Ok(candidates.keys().cloned().collect()),
        };
        Ok(candidates
            .keys()
            .filter(|name| !evaluated.items.contains_key(*name))
            .cloned()
            .collect())
    }
}
