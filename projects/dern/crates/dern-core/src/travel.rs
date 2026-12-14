//! Travel Mode and per-device vault scoping.
//!
//! When Travel Mode is enabled on a device, only vaults explicitly marked
//! `safe_for_travel = true` remain accessible and cached locally. Every
//! excluded vault's cached snapshots, wrapped keys, item index entries,
//! offline outbox writes, sync cursors, and pending rotation plans are purged
//! immediately from [`crate::ports::TrustStore`] and in-memory views, and
//! any open, sync, or read operation targeting an excluded vault fails with
//! [`Error::TravelModeActive`] until Travel Mode is disabled.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::engine::AccountIndex;
use crate::vault::VaultRef;
use crate::{Error, Result};

/// Per-vault Travel Mode policy tracking which vaults are marked safe for travel.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TravelModePolicy {
    /// Vault references explicitly marked `safe_for_travel = true`.
    #[serde(default)]
    pub safe_vaults: BTreeSet<VaultRef>,
}

impl TravelModePolicy {
    /// Creates an empty policy in which no vaults are safe for travel.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a policy from an iterator of safe vault references.
    #[must_use]
    pub fn from_safe_vaults(vaults: impl IntoIterator<Item = VaultRef>) -> Self {
        Self {
            safe_vaults: vaults.into_iter().collect(),
        }
    }

    /// Extracts the Travel Mode policy from a synced [`AccountIndex`].
    #[must_use]
    pub fn from_account_index(index: &AccountIndex) -> Self {
        let mut safe_vaults = BTreeSet::new();
        for (raw_ref, meta) in &index.vault_meta {
            if meta.safe_for_travel
                && let Ok(vault) = VaultRef::parse(raw_ref)
            {
                safe_vaults.insert(vault);
            }
        }
        Self { safe_vaults }
    }

    /// Returns whether `vault` is marked safe for travel.
    #[must_use]
    pub fn is_safe(&self, vault: &VaultRef) -> bool {
        self.safe_vaults.contains(vault)
    }

    /// Marks `vault` as safe or unsafe for travel.
    pub fn set_safe(&mut self, vault: &VaultRef, safe: bool) {
        if safe {
            self.safe_vaults.insert(vault.clone());
        } else {
            self.safe_vaults.remove(vault);
        }
    }

    /// Returns all safe vault references.
    #[must_use]
    pub fn safe_vaults(&self) -> &BTreeSet<VaultRef> {
        &self.safe_vaults
    }

    /// Returns all vaults from `vaults` that are excluded when Travel Mode is enabled.
    #[must_use]
    pub fn excluded_from<'a>(
        &self,
        vaults: impl IntoIterator<Item = &'a VaultRef>,
    ) -> Vec<VaultRef> {
        let mut out: Vec<VaultRef> = vaults
            .into_iter()
            .filter(|v| !self.is_safe(v))
            .cloned()
            .collect();
        out.sort();
        out.dedup();
        out
    }
}

/// Persisted per-device Travel Mode state stored encrypted in
/// [`crate::ports::TrustStore`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TravelModeState {
    /// Whether Travel Mode is currently enabled on this device.
    #[serde(default)]
    pub enabled: bool,
    /// Per-vault `safe_for_travel` policy cached on this device.
    #[serde(default)]
    pub policy: TravelModePolicy,
    /// Unix timestamp in seconds when this state was last updated.
    #[serde(default)]
    pub updated_at: u64,
    /// Unix timestamp in seconds when Travel Mode was enabled, if active.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled_at: Option<u64>,
    /// Vaults marked unsafe on this device whose mark has not reached the
    /// account index yet (for example, marked offline). Syncing the index
    /// keeps them unsafe here, so the mark is not silently undone.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub unsynced_unsafe: BTreeSet<VaultRef>,
}

impl TravelModeState {
    /// Replaces the policy with one synced from the account index, keeping
    /// unsafe every vault in [`Self::unsynced_unsafe`].
    pub fn adopt_synced_policy(&mut self, synced: TravelModePolicy) {
        self.policy = synced;
        for vault in &self.unsynced_unsafe {
            self.policy.set_safe(vault, false);
        }
    }

    /// Marks `vault` safe or unsafe on this device. An unsafe mark is kept in
    /// [`Self::unsynced_unsafe`] until [`Self::mark_synced`] clears it.
    pub fn mark(&mut self, vault: &VaultRef, safe: bool) {
        self.policy.set_safe(vault, safe);
        if safe {
            self.unsynced_unsafe.remove(vault);
        } else {
            self.unsynced_unsafe.insert(vault.clone());
        }
    }

    /// Clears unsafe marks that `index` now records.
    pub fn mark_synced(&mut self, index: &AccountIndex) {
        self.unsynced_unsafe.retain(|vault| {
            index
                .vault_meta
                .get(vault.as_str())
                .is_none_or(|meta| meta.safe_for_travel)
        });
    }

    /// Returns whether Travel Mode is currently enabled on this device.
    #[must_use]
    pub const fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Returns whether `vault` may be opened, synced, or read on this device.
    #[must_use]
    pub fn is_vault_accessible(&self, vault: &VaultRef) -> bool {
        !self.enabled || self.policy.is_safe(vault)
    }

    /// Fails with [`Error::TravelModeActive`] when Travel Mode is active and
    /// `vault` is not marked safe for travel.
    pub fn require_vault_accessible(&self, vault: &VaultRef) -> Result<()> {
        if !self.is_vault_accessible(vault) {
            return Err(Error::TravelModeActive {
                vault: vault.to_string(),
            });
        }
        Ok(())
    }

    /// Returns the vaults in `known` that are excluded under the current policy.
    #[must_use]
    pub fn excluded_vaults(&self, known: &[VaultRef]) -> Vec<VaultRef> {
        self.policy.excluded_from(known)
    }
}

/// Summary of local state purged when enabling Travel Mode.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TravelPurgeReport {
    /// Updated Travel Mode state persisted on this device.
    pub state: TravelModeState,
    /// Excluded vaults whose cached keys, snapshots, index rows, outbox writes,
    /// sync cursors, and rotation plans were purged.
    pub purged_vaults: Vec<VaultRef>,
    /// Travel-safe vaults retained on this device.
    pub retained_vaults: Vec<VaultRef>,
}

/// Summary of vault re-syncing performed when disabling Travel Mode.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TravelDisableReport {
    /// Updated Travel Mode state (`enabled == false`).
    pub state: TravelModeState,
    /// Vaults successfully re-synced from the network.
    pub synced_vaults: Vec<VaultRef>,
    /// Vaults that could not be re-synced immediately, with the reason.
    pub failed_vaults: Vec<(VaultRef, String)>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::VaultMetaEntry;
    use std::collections::BTreeMap;

    fn vault(skey: &str) -> VaultRef {
        VaultRef::parse(&format!(
            "at:space/did:plc:alice/academy.rawkode.dern.vault/{skey}"
        ))
        .unwrap()
    }

    #[test]
    fn policy_defaults_unsafe_and_parses_from_account_index() {
        let safe_v = vault("travel");
        let secret_v = vault("personal");
        let index = AccountIndex {
            known_vaults: vec![safe_v.clone(), secret_v.clone()],
            vault_meta: BTreeMap::from([
                (
                    safe_v.to_string(),
                    VaultMetaEntry {
                        safe_for_travel: true,
                        ..Default::default()
                    },
                ),
                (secret_v.to_string(), VaultMetaEntry::default()),
                (
                    "not-a-vault".into(),
                    VaultMetaEntry {
                        safe_for_travel: true,
                        ..Default::default()
                    },
                ),
            ]),
            ..Default::default()
        };

        let policy = TravelModePolicy::from_account_index(&index);
        assert!(policy.is_safe(&safe_v));
        assert!(!policy.is_safe(&secret_v));
        assert_eq!(policy.excluded_from([&safe_v, &secret_v]), vec![secret_v]);
    }

    #[test]
    fn state_blocks_excluded_vaults_only_while_enabled() {
        let safe_v = vault("travel");
        let work_v = vault("work");
        let mut state = TravelModeState {
            enabled: true,
            policy: TravelModePolicy::from_safe_vaults([safe_v.clone()]),
            updated_at: 100,
            enabled_at: Some(100),
            unsynced_unsafe: BTreeSet::new(),
        };
        assert!(state.require_vault_accessible(&safe_v).is_ok());
        let err = state.require_vault_accessible(&work_v).unwrap_err();
        assert!(matches!(err, Error::TravelModeActive { ref vault } if vault == work_v.as_str()));

        state.enabled = false;
        assert!(state.require_vault_accessible(&work_v).is_ok());
    }
}
