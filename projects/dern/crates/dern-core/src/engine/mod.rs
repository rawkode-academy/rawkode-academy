//! The application service: Dern's use cases, written against the [`ports`].
//!
//! The engine owns no IO of its own. It reads untrusted records through
//! [`VaultTransport`] and [`Directory`], turns them into verified state with
//! [`crate::view::build`], and writes new records through [`VaultTransport`] and
//! [`Publisher`]. Multi-step changes are driven through state machines
//! ([`Rotation`]).
//!
//! [`ports`]: crate::ports
//! [`Directory`]: crate::ports::Directory
//! [`Publisher`]: crate::ports::Publisher
//! [`VaultTransport`]: crate::ports::VaultTransport
//! [`Rotation`]: crate::rotation::Rotation

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use crate::keys::LocalIdentity;
use crate::ports::{Clock, Network, TrustStore};
use crate::records::{AuthorRef, RawRecord, to_value};
use crate::schema::{Evaluator, PassThrough};
use crate::travel::TravelModePolicy;
use crate::vault::VaultRef;
use crate::view::VaultView;

mod account;
mod enterprise;
mod identity;
mod import_check;
mod items;
mod passkeys;
mod recovery;
pub use recovery::RecoveryEdit;
mod sync;

#[cfg(test)]
mod tests;

pub use account::{RecoveryRotation, RevokeOutcome};
pub use enterprise::{AccountIndex, VaultMetaEntry};
pub use identity::ReaderReconciliation;
pub use items::{
    BatchAttachment, BatchItem, BatchWrite, CompactionReport, ItemConflict, ItemInput,
    OutboxConflict, OutboxFlushReport, ResolvedItem, RichItemInput, VaultConfig,
};
pub use passkeys::{PasskeyEntry, PasskeyImportOutcome, PasskeyPlacement, StoredPasskey};
pub use sync::{
    DiscoveredInvite, SweepOutcome, UnopenedVaults, VaultInvitation, format_invite_link,
    parse_invite_link,
};

/// Space key of every account's personal vault.
pub const PERSONAL_SKEY: &str = "personal";
/// Name of the hidden item holding a vault's config module.
pub const CONFIG_ITEM: &str = ".dern/config";
/// Name of the hidden item holding synced verified contacts in the personal vault.
pub const CONTACTS_ITEM: &str = ".dern/contacts";
/// Name of the hidden item holding the encrypted personal account index.
pub const INDEX_ITEM: &str = ".dern/index";

/// Dern's use cases for one signed-in device.
pub struct Engine<N, T, C> {
    pub(super) net: N,
    pub(super) trust: T,
    pub(super) clock: C,
    pub(super) me: LocalIdentity,
    pub(super) evaluator: Arc<dyn Evaluator>,
    pub(super) views: Mutex<ViewCache>,
    /// Accounts this engine already let read the account's identity.
    pub(super) granted: Mutex<BTreeSet<String>>,
}

/// Verified views kept in memory while the engine lives, so reads need not
/// sync. Every write through the engine forgets the vault's view first.
#[derive(Default)]
pub(super) struct ViewCache {
    /// Bumped by every forget, so a sync that started before a write
    /// cannot store the view it built from the older snapshot.
    pub(super) generation: u64,
    pub(super) views: BTreeMap<VaultRef, VaultView>,
    /// Vaults written to since they were last synced, whose cached
    /// snapshots lack the write.
    pub(super) written: BTreeSet<VaultRef>,
}

impl<N: Network, T: TrustStore, C: Clock> Engine<N, T, C> {
    /// Creates an engine for an enrolled device.
    pub fn new(net: N, trust: T, clock: C, me: LocalIdentity) -> Self {
        Self {
            net,
            trust,
            clock,
            me,
            evaluator: Arc::new(PassThrough),
            views: Mutex::default(),
            granted: Mutex::default(),
        }
    }

    /// Uses `evaluator` to validate and evaluate vaults that have a config.
    #[must_use]
    pub fn with_evaluator(mut self, evaluator: Arc<dyn Evaluator>) -> Self {
        self.evaluator = evaluator;
        self
    }

    /// This device's identity.
    pub fn identity(&self) -> &LocalIdentity {
        &self.me
    }

    /// The network adapter.
    pub fn network(&self) -> &N {
        &self.net
    }

    /// The trust store.
    pub fn trust(&self) -> &T {
        &self.trust
    }

    pub(super) fn author(&self) -> AuthorRef {
        AuthorRef {
            did: self.me.did.clone(),
            device: self.me.device.id(),
        }
    }

    pub(super) fn record<R: serde::Serialize>(
        collection: &str,
        rkey: String,
        value: &R,
    ) -> RawRecord {
        RawRecord {
            collection: collection.into(),
            rkey,
            value: to_value(value),
        }
    }

    pub(super) fn forget_all_excluded(&self, policy: &TravelModePolicy) {
        let mut cache = self.views.lock().expect("lock");
        cache.generation += 1;
        cache.views.retain(|v, _| policy.is_safe(v));
        cache.written.retain(|v| policy.is_safe(v));
    }
}

#[cfg(test)]
mod subtrait_checks {
    use super::*;
    use crate::ports::memory::{MemoryClient, MemoryTrust};
    use crate::ports::{
        GeneratorHistoryStore, OutboxStore, PinStore, RollbackStore, RotationStore, TravelStore,
        VaultCacheStore,
    };

    #[test]
    fn engine_accepts_subtrait_bounded_helpers_without_breaking_trust_store_api() {
        fn requires_engine_bounds<N: Network, T: TrustStore, C: Clock>(_e: &Engine<N, T, C>) {}
        fn requires_pin<S: PinStore>(_s: &S) {}
        fn requires_rollback<S: RollbackStore>(_s: &S) {}
        fn requires_cache<S: VaultCacheStore>(_s: &S) {}
        fn requires_outbox<S: OutboxStore>(_s: &S) {}
        fn requires_rotation<S: RotationStore>(_s: &S) {}
        fn requires_history<S: GeneratorHistoryStore>(_s: &S) {}
        fn requires_travel<S: TravelStore>(_s: &S) {}

        let assert_all = |e: &Engine<MemoryClient, MemoryTrust, crate::ports::SystemClock>| {
            requires_engine_bounds(e);
            requires_pin(e.trust());
            requires_rollback(e.trust());
            requires_cache(e.trust());
            requires_outbox(e.trust());
            requires_rotation(e.trust());
            requires_history(e.trust());
            requires_travel(e.trust());
        };
        let _ = assert_all;
    }
}
