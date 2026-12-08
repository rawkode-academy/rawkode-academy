//! Ports: the traits through which the core reaches the outside world.
//!
//! Adapter crates implement these; [`crate::engine`] only ever talks to them.
//! In-memory implementations for tests live in [`memory`].

use std::collections::{BTreeMap, BTreeSet};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::Result;
use crate::cert::AccountRecords;
use crate::crypto::VerifyingKey;
use crate::keys::DeviceId;
use crate::membership::Role;
use crate::pairing::PairingPost;
use crate::records::{DeviceRecord, RawRecord, RevocationRecord, RootRecord, RootRotationRecord};
use crate::rotation::Rotation;
use crate::vault::VaultRef;

pub mod memory;

/// Wall-clock time in Unix seconds.
pub trait Clock: Send + Sync {
    /// The current time.
    fn now(&self) -> u64;
}

/// The system clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs())
    }
}

/// Looks up other accounts' published key material.
#[async_trait]
pub trait Directory: Send + Sync {
    /// Resolves a handle such as `alice.example.com` to a DID.
    async fn resolve_handle(&self, handle: &str) -> Result<String>;
    /// Fetches an account's Dern records from its public repo.
    async fn account_records(&self, did: &str) -> Result<AccountRecords>;
}

/// Writes to the signed-in account's public repo.
#[async_trait]
pub trait Publisher: Send + Sync {
    /// The signed-in account.
    fn did(&self) -> &str;
    /// Publishes the root record.
    async fn publish_root(&self, record: &RootRecord) -> Result<()>;
    /// Publishes a signed root and account key rotation record.
    async fn publish_root_rotation(&self, record: &RootRotationRecord) -> Result<()>;
    /// Publishes a device certificate.
    async fn publish_device(&self, record: &DeviceRecord) -> Result<()>;
    /// Publishes a revocation.
    async fn publish_revocation(&self, record: &RevocationRecord) -> Result<()>;
}

/// How a new vault's space is gated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SpacePolicy {
    /// Only the authority (a personal space).
    Personal,
    /// A member list managed by the authority.
    Members,
}

/// Every record one repo holds in a vault.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RepoSnapshot {
    /// The repo's account.
    pub did: String,
    /// Its records in the vault.
    pub records: Vec<RawRecord>,
    /// The repo's revision as its host reported it, if known. Only used to
    /// skip listing a repo that has not changed since the last snapshot;
    /// never trusted for anything else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rev: Option<String>,
}

/// Every record of a vault, across all writers' repos.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VaultSnapshot {
    /// The vault.
    pub vault: VaultRef,
    /// One entry per writer.
    pub repos: Vec<RepoSnapshot>,
}

/// Moves vault records between this device and the network.
#[async_trait]
pub trait VaultTransport: Send + Sync {
    /// Creates a space for a new vault with the signed-in account as authority.
    async fn create_vault(&self, skey: Option<&str>, policy: SpacePolicy) -> Result<VaultRef>;
    /// Lists Dern vaults the account is authority of or has written to.
    async fn list_vaults(&self) -> Result<Vec<VaultRef>>;
    /// Grants space access matching members' roles. Authority only.
    async fn put_members(&self, vault: &VaultRef, members: &BTreeMap<String, Role>) -> Result<()>;
    /// Revokes space access. Authority only.
    async fn remove_members(&self, vault: &VaultRef, dids: &[String]) -> Result<()>;
    /// Writes a record into the signed-in account's repo in the vault.
    async fn put_record(&self, vault: &VaultRef, record: &RawRecord) -> Result<()>;
    /// Fetches every writer's records. A repo whose host reports the same
    /// revision as in `previous` may be served from `previous` instead of
    /// being listed again. That trusts the host no further than a full
    /// listing does: it could serve stale records either way, and the
    /// snapshot is verified in full whichever way it was put together.
    async fn snapshot(
        &self,
        vault: &VaultRef,
        previous: Option<&VaultSnapshot>,
    ) -> Result<VaultSnapshot>;
}

/// A private mailbox on the signed-in account's PDS through which two of its
/// devices pair. Each session has its own, named by
/// [`crate::pairing::PairingSecret::session_id`]. The PDS is untrusted here
/// as everywhere: it can drop, delay, replay or reorder posts, and only the
/// messages' MACs are trusted.
#[async_trait]
pub trait PairingMailbox: Send + Sync {
    /// Creates the session's mailbox, or opens it if the other device
    /// already did.
    async fn open_session(&self, session: &str) -> Result<()>;
    /// Leaves a message in the mailbox.
    async fn post(&self, session: &str, post: &PairingPost) -> Result<()>;
    /// Every message in the mailbox, in no particular order. Posts that do
    /// not parse are left out.
    async fn posts(&self, session: &str) -> Result<Vec<PairingPost>>;
    /// Deletes the mailbox and everything in it. Deleting one that is gone
    /// succeeds.
    async fn close_session(&self, session: &str) -> Result<()>;
}

/// The newest version of an item this device has accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemMark {
    /// Version number.
    pub version: u64,
    /// Epoch it was encrypted under.
    pub epoch: u64,
    /// Record digest.
    pub digest: [u8; 32],
}

/// Local, encrypted-at-rest state that protects against a lying network.
#[async_trait]
pub trait TrustStore: Send + Sync {
    /// The root key pinned for an account, if any.
    async fn pinned_root(&self, did: &str) -> Result<Option<VerifyingKey>>;
    /// Pins an account's root key on first use.
    async fn pin_root(&self, did: &str, key: &VerifyingKey) -> Result<()>;
    /// Atomically updates an already-pinned account root key once a verified
    /// [`RootRotationRecord`] chain from `expected_old` to `new_key` checks
    /// out. Succeeds idempotently if `new_key` is already pinned; fails with
    /// [`crate::Error::RootKeyChanged`] if the currently pinned key is neither.
    async fn set_pinned_root(
        &self,
        did: &str,
        expected_old: &VerifyingKey,
        new_key: &VerifyingKey,
    ) -> Result<()>;
    /// Newest accepted version of each item of a vault.
    async fn item_high_water(&self, vault: &VaultRef) -> Result<BTreeMap<String, ItemMark>>;
    /// Records the newest accepted versions of a vault's items.
    async fn set_item_high_water(
        &self,
        vault: &VaultRef,
        marks: &BTreeMap<String, ItemMark>,
    ) -> Result<()>;
    /// Head of the membership log last accepted: position and digest.
    async fn meta_high_water(&self, vault: &VaultRef) -> Result<Option<(u64, [u8; 32])>>;
    /// Records the accepted membership log head.
    async fn set_meta_high_water(&self, vault: &VaultRef, head: (u64, [u8; 32])) -> Result<()>;
    /// Device revocations seen for an account, kept even if the PDS later
    /// hides them.
    async fn revocations(&self, did: &str) -> Result<BTreeSet<DeviceId>>;
    /// Remembers device revocations for an account.
    async fn remember_revocations(&self, did: &str, devices: &BTreeSet<DeviceId>) -> Result<()>;
    /// Stores a vault snapshot for offline use.
    async fn cache_snapshot(&self, snapshot: &VaultSnapshot) -> Result<()>;
    /// Loads the cached snapshot of a vault.
    async fn cached_snapshot(&self, vault: &VaultRef) -> Result<Option<VaultSnapshot>>;
    /// Stores an account's published records, once verified, so a vault can
    /// be opened from the cache without the network. They are verified
    /// again, against the pinned root, each time they are used.
    async fn cache_account(&self, did: &str, records: &AccountRecords) -> Result<()>;
    /// Loads an account's cached records.
    async fn cached_account(&self, did: &str) -> Result<Option<AccountRecords>>;
    /// Remembers a vault this device has opened, for vaults shared by others
    /// that the network will not list until this account writes to them.
    async fn remember_vault(&self, vault: &VaultRef) -> Result<()>;
    /// Vaults this device has opened.
    async fn known_vaults(&self) -> Result<Vec<VaultRef>>;
    /// Persists the current state of an in-progress key rotation for `vault`.
    async fn save_rotation(&self, vault: &VaultRef, rotation: &Rotation) -> Result<()>;
    /// Loads an interrupted key rotation for `vault`, if any.
    async fn pending_rotation(&self, vault: &VaultRef) -> Result<Option<Rotation>>;
    /// Clears any persisted rotation state for `vault` once complete.
    async fn clear_rotation(&self, vault: &VaultRef) -> Result<()>;
}

/// Everything the engine needs from the network, as one bound.
pub trait Network: Directory + Publisher + VaultTransport {}

impl<T: Directory + Publisher + VaultTransport> Network for T {}
