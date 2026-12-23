//! Ports: the traits through which the core reaches the outside world.
//!
//! Adapter crates implement these; [`crate::engine`] only ever talks to them.
//! In-memory implementations for tests live in [`memory`].

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::audit_log::AuditEntry;
use crate::cert::AccountRecords;
use crate::crypto::VerifyingKey;
use crate::generate::GeneratedKind;
use crate::introduction::IntroductionPost;
use crate::item::{ItemPlaintext, ItemType};
use crate::keys::DeviceId;
use crate::membership::Role;
use crate::nsid;
use crate::pairing::PairingPost;
use crate::records::{RawRecord, to_value};
use crate::rotation::Rotation;
use crate::shamir::RecoveryShareRecord;
use crate::travel::TravelModeState;
use crate::vault::VaultRef;
use crate::{Error, Result};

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

/// Reads other accounts' identity spaces ([`crate::identity`]).
#[async_trait]
pub trait Directory: Send + Sync {
    /// Resolves a handle such as `alice.example.com` to a DID.
    async fn resolve_handle(&self, handle: &str) -> Result<String>;
    /// Every record `did`'s identity space serves to this account. Fails
    /// when the space cannot be read for any reason: it does not exist,
    /// this account was not granted, or the host is unreachable. The caller
    /// never asks why: every failure leaves the account unverifiable.
    async fn identity_records(&self, did: &str) -> Result<Vec<RawRecord>>;
}

/// Writes the signed-in account's own identity space and decides who may
/// read it. Only the engine's identity publication calls the writes: every
/// change ends with a new head ([`crate::identity::IdentityHead`]).
#[async_trait]
pub trait Publisher: Send + Sync {
    /// The signed-in account.
    fn did(&self) -> &str;
    /// Creates this account's identity space. Creating one that exists
    /// succeeds.
    async fn create_identity_space(&self) -> Result<()>;
    /// Writes a record into this account's identity space, replacing any
    /// record at its key.
    async fn put_identity_record(&self, record: &RawRecord) -> Result<()>;
    /// Writes a record into this account's identity space only if its key is
    /// free. Fails with a `conflict` [`Error::Port`] if it is taken.
    async fn create_identity_record(&self, record: &RawRecord) -> Result<()>;
    /// Deletes a record from this account's identity space. Deleting one
    /// that is gone succeeds.
    async fn delete_identity_record(&self, collection: &str, rkey: &str) -> Result<()>;
    /// The accounts that may read this account's identity space.
    async fn identity_readers(&self) -> Result<BTreeSet<String>>;
    /// Lets `dids` read this account's identity space, never write it.
    async fn grant_identity_readers(&self, dids: &BTreeSet<String>) -> Result<()>;
    /// Stops `dids` reading this account's identity space.
    async fn revoke_identity_readers(&self, dids: &BTreeSet<String>) -> Result<()>;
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

/// Reference to an encrypted blob uploaded to a PDS or test network.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadedBlob {
    /// Content identifier (`$link` CID on `ATProto`, or deterministic hash ID in memory).
    pub cid: String,
    /// Raw `ATProto` blob reference object, if returned by the PDS.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blob_ref: Option<serde_json::Value>,
    /// Ciphertext size in bytes.
    pub size_bytes: u64,
    /// SHA-256 of the uploaded ciphertext bytes.
    pub sha256: [u8; 32],
}

/// Optimistic concurrency precondition for [`VaultTransport::put_record_if_match`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordPrecondition<'a> {
    /// Record must not exist yet (`swapRecord: null`).
    MustNotExist,
    /// Existing record must match this CID / digest (`swapRecord: "<cid>"`).
    Cid(&'a str),
}

/// Per-repo delta sync cursor persisted in [`TrustStore`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncCursor {
    /// Target vault.
    pub vault: VaultRef,
    /// Repo owner DID.
    pub repo_did: String,
    /// Last accepted host revision (`repoRev`), if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rev: Option<String>,
    /// Highest seen record keys or pagination cursors per collection.
    #[serde(default)]
    pub last_rkeys: BTreeMap<String, String>,
    /// Unix seconds when this cursor was saved.
    pub updated_at: u64,
}

/// Result of an incremental delta sync for one writer repo in a vault.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum RepoDelta {
    /// Repo revision matched the cursor; nothing changed.
    Unchanged {
        /// Repo revision.
        rev: Option<String>,
    },
    /// Only records added, updated, or deleted since `cursor`.
    Incremental {
        /// New or updated records.
        upserted: Vec<RawRecord>,
        /// Deleted `(collection, rkey)` pairs.
        deleted: Vec<(String, String)>,
        /// New repo revision.
        rev: Option<String>,
        /// Updated cursor for the next sync.
        cursor: SyncCursor,
    },
    /// Full listing of the repo (initial sync, or cursor invalid/reset).
    Full {
        /// All records currently in the repo.
        records: Vec<RawRecord>,
        /// New repo revision.
        rev: Option<String>,
        /// Updated cursor for the next sync.
        cursor: SyncCursor,
    },
}

/// Most records one [`VaultTransport::create_records`] call may carry, which
/// is what `com.atproto.space.applyWrites` accepts.
pub const MAX_BATCH_WRITES: usize = 200;

/// Moves vault records between this device and the network.
#[async_trait]
pub trait VaultTransport: Send + Sync {
    /// Creates a space for a new vault with the signed-in account as authority.
    async fn create_vault(&self, skey: Option<&str>, policy: SpacePolicy) -> Result<VaultRef>;
    /// Lists Dern vaults the account is authority of or has written to.
    async fn list_vaults(&self) -> Result<Vec<VaultRef>>;
    /// Discovers spaces this account has access to (including shared vaults not
    /// yet opened or written to, where supported by the transport).
    async fn discover_spaces(&self) -> Result<Vec<VaultRef>> {
        self.list_vaults().await
    }
    /// Grants space access matching members' roles. Authority only.
    async fn put_members(&self, vault: &VaultRef, members: &BTreeMap<String, Role>) -> Result<()>;
    /// Revokes space access. Authority only.
    async fn remove_members(&self, vault: &VaultRef, dids: &[String]) -> Result<()>;
    /// Writes a record into the signed-in account's repo in the vault.
    async fn put_record(&self, vault: &VaultRef, record: &RawRecord) -> Result<()>;
    /// Writes a record with an optimistic concurrency precondition (`swapRecord`),
    /// returning the new CID if reported by the host.
    async fn put_record_if_match(
        &self,
        vault: &VaultRef,
        record: &RawRecord,
        precondition: RecordPrecondition<'_>,
    ) -> Result<Option<String>>;
    /// Creates every record in one transaction: all of them or none. A key
    /// that is already taken fails the whole call with a `conflict` port
    /// error. At most [`MAX_BATCH_WRITES`] records.
    async fn create_records(&self, vault: &VaultRef, records: &[RawRecord]) -> Result<()>;
    /// Deletes a record from the signed-in account's repo in `vault`.
    async fn delete_record(&self, vault: &VaultRef, collection: &str, rkey: &str) -> Result<()>;
    /// Uploads encrypted blob ciphertext for `vault`, returning its CID and SHA-256.
    async fn upload_blob(&self, vault: &VaultRef, data: &[u8]) -> Result<UploadedBlob>;
    /// Downloads encrypted blob ciphertext for `cid` from `repo_did`, enforcing
    /// size caps and optionally verifying `expected_sha256`.
    async fn get_blob(
        &self,
        vault: &VaultRef,
        repo_did: &str,
        cid: &str,
        expected_sha256: Option<[u8; 32]>,
    ) -> Result<Vec<u8>>;
    /// Lists the active writer DIDs of `vault` and each repo's current host revision.
    async fn space_writers(&self, vault: &VaultRef) -> Result<BTreeMap<String, Option<String>>>;
    /// Fetches records changed in `repo_did` since `cursor`.
    async fn list_space_records_since(
        &self,
        vault: &VaultRef,
        repo_did: &str,
        remote_rev: Option<&str>,
        cursor: Option<&SyncCursor>,
    ) -> Result<RepoDelta>;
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
    /// Appends a signed audit log entry (`academy.rawkode.dern.audit`) to `vault`
    /// using an optimistic non-existence precondition (`swapRecord: null`).
    async fn put_audit_entry(&self, vault: &VaultRef, entry: &AuditEntry) -> Result<()> {
        let raw = RawRecord {
            collection: nsid::AUDIT_LOG.into(),
            rkey: AuditEntry::rkey_for(entry.seq),
            value: to_value(entry),
        };
        self.put_record_if_match(vault, &raw, RecordPrecondition::MustNotExist)
            .await?;
        Ok(())
    }
    /// Lists parsed `(repo_did, AuditEntry)` pairs from `vault`. Returned entries
    /// are untrusted until verified by [`crate::audit_log::AuditChain::verify`].
    async fn list_audit_entries(&self, vault: &VaultRef) -> Result<Vec<(String, AuditEntry)>> {
        let snap = self.snapshot(vault, None).await?;
        let mut out = Vec::new();
        for repo in snap.repos {
            for raw in repo.records {
                if raw.collection == nsid::AUDIT_LOG {
                    let entry: AuditEntry = raw.parse()?;
                    if raw.rkey != AuditEntry::rkey_for(entry.seq) {
                        return Err(Error::Protocol(format!(
                            "audit entry rkey {} does not match seq {}",
                            raw.rkey, entry.seq
                        )));
                    }
                    out.push((repo.did.clone(), entry));
                }
            }
        }
        Ok(out)
    }
    /// Publishes a sealed Shamir recovery share record (`academy.rawkode.dern.recoveryShare`)
    /// into `vault`.
    async fn put_recovery_share(
        &self,
        vault: &VaultRef,
        record: &RecoveryShareRecord,
    ) -> Result<()> {
        let raw = RawRecord {
            collection: nsid::RECOVERY_SHARE.into(),
            rkey: RecoveryShareRecord::rkey_for(
                &record.recipient_did,
                record.generation,
                record.share_index,
            ),
            value: to_value(record),
        };
        self.put_record(vault, &raw).await
    }
    /// Lists parsed `(repo_did, RecoveryShareRecord)` pairs from `vault`.
    /// Returned records are untrusted until verified by [`crate::shamir::open_recovery_share`].
    async fn list_recovery_shares(
        &self,
        vault: &VaultRef,
    ) -> Result<Vec<(String, RecoveryShareRecord)>> {
        let snap = self.snapshot(vault, None).await?;
        let mut out = Vec::new();
        for repo in snap.repos {
            for raw in repo.records {
                if raw.collection == nsid::RECOVERY_SHARE {
                    let rec: RecoveryShareRecord = raw.parse()?;
                    out.push((repo.did.clone(), rec));
                }
            }
        }
        Ok(out)
    }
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

/// A short-lived mailbox on the host account's PDS through which two
/// accounts exchange the nonces behind a short matching code
/// ([`crate::introduction`]). The host creates it and lets the guest write
/// to it. The PDS is untrusted: it can drop, forge or reorder posts, which
/// can only make the exchange fail.
#[async_trait]
pub trait IntroductionMailbox: Send + Sync {
    /// Host only: creates the session's mailbox and lets `guest` write to
    /// it. Opening one that exists succeeds.
    async fn open_introduction(&self, guest: &str, session: &str) -> Result<()>;
    /// Leaves a message in `host`'s mailbox, in this account's repo there.
    /// [`crate::Error::NotFound`] until the host has opened it.
    async fn post_introduction(
        &self,
        host: &str,
        session: &str,
        post: &IntroductionPost,
    ) -> Result<()>;
    /// Every message in `host`'s mailbox from `host` or `guest`, in no
    /// particular order. A post counts only from the repo of the role it
    /// claims, and posts that do not parse are left out.
    async fn introduction_posts(
        &self,
        host: &str,
        guest: &str,
        session: &str,
    ) -> Result<Vec<IntroductionPost>>;
    /// Cleans up: the host deletes the mailbox, and the guest deletes its own
    /// posts there. Cleaning up what is gone succeeds.
    async fn close_introduction(&self, host: &str, session: &str) -> Result<()>;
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

/// Normalized, non-secret search/autofill metadata for one indexed item, stored
/// column-AEAD-encrypted in [`TrustStore`].
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexedItemMeta {
    /// Vault holding this item.
    pub vault: VaultRef,
    /// Stable item identifier.
    pub item_id: String,
    /// Display name.
    pub name: String,
    /// Item type (such as `#Login`).
    pub kind: ItemType,
    /// User tags.
    #[serde(default)]
    pub tags: Vec<String>,
    /// Associated URLs / `androidapp://` identifiers.
    #[serde(default)]
    pub urls: Vec<String>,
    /// Pinned as a favourite.
    #[serde(default)]
    pub favorite: bool,
    /// Archived (hidden from default active views).
    #[serde(default)]
    pub archived: bool,
    /// Soft-deleted into Trash.
    #[serde(default)]
    pub trashed: bool,
    /// Whether the item carries a TOTP seed or field.
    #[serde(default)]
    pub has_totp: bool,
    /// The name the item signs in with, when its type has one that is not
    /// secret: see [`crate::item::ItemPlaintext::username`].
    #[serde(default)]
    pub username: Option<String>,
    /// How a payment card's number ends: see
    /// [`crate::item::ItemPlaintext::card_ending`].
    #[serde(default)]
    pub card_ending: Option<String>,
    /// Last modification timestamp in Unix seconds.
    #[serde(default)]
    pub updated_at: u64,
}

impl Zeroize for IndexedItemMeta {
    fn zeroize(&mut self) {
        self.item_id.zeroize();
        self.name.zeroize();
        self.kind.zeroize();
        for t in &mut self.tags {
            t.zeroize();
        }
        self.tags.clear();
        for u in &mut self.urls {
            u.zeroize();
        }
        self.urls.clear();
        self.favorite.zeroize();
        self.archived.zeroize();
        self.trashed.zeroize();
        self.has_totp.zeroize();
        self.username.zeroize();
        self.card_ending.zeroize();
        self.updated_at.zeroize();
    }
}

impl Drop for IndexedItemMeta {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for IndexedItemMeta {}

/// Filter criteria for [`VaultCacheStore::query_item_index`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ItemIndexFilter {
    /// Restrict to one vault when `Some`.
    pub vault: Option<VaultRef>,
    /// Restrict to one `ItemType` string (e.g. `#Login`).
    pub kind: Option<String>,
    /// Restrict to items containing this tag.
    pub tag: Option<String>,
    /// Restrict to items whose indexed URLs match this host/origin fragment.
    pub url_host: Option<String>,
    /// Restrict by favourite status when `Some`.
    pub favorite: Option<bool>,
    /// Include archived items.
    pub include_archived: bool,
    /// Include trashed items.
    pub include_trashed: bool,
    /// Restrict by presence of TOTP when `Some`.
    pub has_totp: Option<bool>,
}

/// Operation queued in the encrypted offline outbox.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OfflineWriteOp {
    /// Create or update an item with `ItemPlaintext`.
    Upsert(ItemPlaintext),
    /// Move item to Trash (`deleted = true`, `deleted_at = Some(...)`).
    Trash,
    /// Restore item from Trash (`deleted = false`, `deleted_at = None`).
    Restore,
    /// Legacy tombstone deletion.
    Delete,
    /// Permanently purge a trashed item.
    Purge,
}

impl Zeroize for OfflineWriteOp {
    fn zeroize(&mut self) {
        if let Self::Upsert(pt) = self {
            pt.zeroize();
        }
    }
}

/// One queued offline item mutation stored encrypted in [`TrustStore`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingWrite {
    /// Unique write identifier.
    pub id: String,
    /// Target vault.
    pub vault: VaultRef,
    /// Target item identifier.
    pub item_id: String,
    /// Queued mutation.
    pub op: OfflineWriteOp,
    /// Item version observed locally when queued (`None` for a brand-new item).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_version: Option<u64>,
    /// Record digest observed locally when queued.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_digest: Option<[u8; 32]>,
    /// Creation timestamp in Unix seconds.
    pub created_at: u64,
    /// Whether this entry has been synced to the PDS.
    #[serde(default)]
    pub synced: bool,
    /// Optimistic concurrency conflict description if flush hit a conflict.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflict: Option<String>,
}

impl Zeroize for PendingWrite {
    fn zeroize(&mut self) {
        self.id.zeroize();
        self.item_id.zeroize();
        self.op.zeroize();
        self.base_version.zeroize();
        self.base_digest.zeroize();
        self.created_at.zeroize();
        self.synced.zeroize();
        self.conflict.zeroize();
    }
}

impl Drop for PendingWrite {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for PendingWrite {}

/// Retention window for locally stored generator history (30 days in Unix seconds).
pub const GENERATOR_HISTORY_TTL_SECS: u64 = 30 * 24 * 60 * 60;

/// One generated secret recorded locally in the encrypted [`TrustStore`].
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GeneratorHistoryEntry {
    /// Unique history entry identifier.
    pub id: String,
    /// Kind of generated secret.
    pub kind: GeneratedKind,
    /// Generated secret value, zeroized on drop and redacted in `Debug`.
    pub value: String,
    /// Optional target domain or label associated with the secret.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    /// Creation timestamp in Unix seconds.
    pub created_at: u64,
}

impl GeneratorHistoryEntry {
    /// Creates a history entry by moving `value` out of a [`Zeroizing`] buffer.
    #[must_use]
    pub fn new(
        id: impl Into<String>,
        kind: GeneratedKind,
        mut value: Zeroizing<String>,
        domain: Option<String>,
        created_at: u64,
    ) -> Self {
        Self {
            id: id.into(),
            kind,
            value: std::mem::take(&mut *value),
            domain,
            created_at,
        }
    }
}

impl fmt::Debug for GeneratorHistoryEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GeneratorHistoryEntry")
            .field("id", &self.id)
            .field("kind", &self.kind)
            .field("value", &"<redacted>")
            .field("domain", &self.domain)
            .field("created_at", &self.created_at)
            .finish()
    }
}

impl Zeroize for GeneratorHistoryEntry {
    fn zeroize(&mut self) {
        self.id.zeroize();
        self.kind.zeroize();
        self.value.zeroize();
        self.domain.zeroize();
        self.created_at.zeroize();
    }
}

impl Drop for GeneratorHistoryEntry {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for GeneratorHistoryEntry {}

/// Trust-anchor root key pinning for accounts.
#[async_trait]
pub trait PinStore: Send + Sync {
    /// The root key pinned for an account, if any.
    async fn pinned_root(&self, did: &str) -> Result<Option<VerifyingKey>>;
    /// Pins an account's root key on first use.
    async fn pin_root(&self, did: &str, key: &VerifyingKey) -> Result<()>;
    /// Atomically updates an already-pinned account root key once a verified
    /// [`crate::records::RootRotationRecord`] chain from `expected_old` to
    /// `new_key` checks out. Succeeds idempotently if `new_key` is already
    /// pinned; fails with [`crate::Error::RootKeyChanged`] if the currently
    /// pinned key is neither.
    async fn set_pinned_root(
        &self,
        did: &str,
        expected_old: &VerifyingKey,
        new_key: &VerifyingKey,
    ) -> Result<()>;
    /// The newest identity head this device accepted for `did`
    /// ([`crate::identity::Marker`]), pinned or not.
    async fn identity_head(&self, did: &str) -> Result<Option<crate::identity::Marker>>;
    /// Commits a verified identity ([`crate::identity::check`]) in one
    /// transaction: the new pin (for a verified rotation only), the
    /// revocations to remember, the head marker and the cached records.
    /// Writes nothing and fails with [`Error::Rollback`] if the stored
    /// marker is newer than the commit's, or at the same position with
    /// another digest; with [`Error::RootKeyChanged`] if the pin moved.
    async fn commit_identity(
        &self,
        did: &str,
        commit: &crate::identity::IdentityCommit,
    ) -> Result<()>;
}

/// Anti-rollback high-water marks and remembered device revocations.
#[async_trait]
pub trait RollbackStore: Send + Sync {
    /// Accept only extensions of the last signed recovery set seen for this root.
    /// Each digest covers an ordered prefix, including the new head.
    async fn observe_recovery(&self, root: &str, prefixes: &[[u8; 32]]) -> Result<()>;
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
    /// Head of the audit log last verified for a vault: `seq` and entry hash.
    async fn audit_high_water(&self, vault: &VaultRef) -> Result<Option<(u64, [u8; 32])>>;
    /// All verified audit-log branch tips for a vault: `(seq, entry hash)`.
    async fn audit_high_waters(&self, vault: &VaultRef) -> Result<Vec<(u64, [u8; 32])>> {
        Ok(self.audit_high_water(vault).await?.into_iter().collect())
    }
    /// Records a verified audit log head. A lower or equal `seq` than the one
    /// stored is ignored so forks cannot overwrite an existing branch tip.
    async fn set_audit_high_water(&self, vault: &VaultRef, head: (u64, [u8; 32])) -> Result<()>;
    /// Stores the merged set of verified audit-log branch tips for a vault.
    async fn set_audit_high_waters(
        &self,
        vault: &VaultRef,
        tips: &[(u64, [u8; 32])],
    ) -> Result<()> {
        if let Some(max) = tips.iter().max_by_key(|(seq, _)| *seq).copied() {
            self.set_audit_high_water(vault, max).await?;
        }
        Ok(())
    }
    /// Replaces the stored audit head, even with a lower `seq`, or forgets
    /// it with `None`. Only for an operator accepting a reported deletion.
    async fn replace_audit_high_water(
        &self,
        vault: &VaultRef,
        head: Option<(u64, [u8; 32])>,
    ) -> Result<()>;
    /// Device revocations seen for an account, kept even if the PDS later
    /// hides them.
    async fn revocations(&self, did: &str) -> Result<BTreeSet<DeviceId>>;
    /// Remembers device revocations for an account.
    async fn remember_revocations(&self, did: &str, devices: &BTreeSet<DeviceId>) -> Result<()>;
}

/// Cached snapshots, account records, known vaults, delta sync cursors, and
/// the encrypted local search/autofill item index.
#[async_trait]
pub trait VaultCacheStore: Send + Sync {
    /// Stores a vault snapshot for offline use. Fails with
    /// [`crate::Error::TravelModeActive`], writing nothing, when Travel Mode
    /// as stored at the time of the write excludes the vault.
    async fn cache_snapshot(&self, snapshot: &VaultSnapshot) -> Result<()>;
    /// Loads the cached snapshot of a vault.
    async fn cached_snapshot(&self, vault: &VaultRef) -> Result<Option<VaultSnapshot>>;
    /// Loads an account's identity records as last committed by
    /// [`PinStore::commit_identity`], so a vault can be opened without the
    /// network. They are verified again, against the pinned root, each time
    /// they are used.
    async fn cached_account(&self, did: &str) -> Result<Option<AccountRecords>>;
    /// Remembers a vault this device has opened, for vaults shared by others
    /// that the network will not list until this account writes to them.
    async fn remember_vault(&self, vault: &VaultRef) -> Result<()>;
    /// Vaults this device has opened.
    async fn known_vaults(&self) -> Result<Vec<VaultRef>>;
    /// Reconciles the normalized search/autofill index for `vault`: upserts
    /// `items` and removes entries for `vault` that are no longer in `items`.
    /// Fails, writing nothing, when Travel Mode excludes `vault`.
    async fn upsert_item_index(&self, vault: &VaultRef, items: &[IndexedItemMeta]) -> Result<()>;
    /// Removes a single item from `vault`'s normalized index.
    async fn remove_item_index(&self, vault: &VaultRef, item_id: &str) -> Result<()>;
    /// Queries indexed items matching structured `filter` criteria.
    async fn query_item_index(&self, filter: &ItemIndexFilter) -> Result<Vec<IndexedItemMeta>>;
    /// Performs a fast case-insensitive search across indexed items.
    async fn search_item_index(
        &self,
        vault: Option<&VaultRef>,
        query: &str,
        include_archived: bool,
        include_trashed: bool,
    ) -> Result<Vec<IndexedItemMeta>>;
    /// Saves the incremental delta sync cursor for `(cursor.vault, cursor.repo_did)`.
    /// Fails, writing nothing, when Travel Mode excludes the vault.
    async fn save_sync_cursor(&self, cursor: &SyncCursor) -> Result<()>;
    /// Loads the saved incremental delta sync cursor for `(vault, repo_did)`.
    async fn sync_cursor(&self, vault: &VaultRef, repo_did: &str) -> Result<Option<SyncCursor>>;
}

/// Encrypted offline item mutation outbox.
#[async_trait]
pub trait OutboxStore: Send + Sync {
    /// Enqueues (or updates by `entry.id`) an offline item write in the outbox.
    /// Fails, writing nothing, when Travel Mode excludes `entry.vault`.
    async fn enqueue_write(&self, entry: &PendingWrite) -> Result<()>;
    /// Lists unsynced pending writes in FIFO order, optionally filtered by `vault`.
    async fn pending_writes(&self, vault: Option<&VaultRef>) -> Result<Vec<PendingWrite>>;
    /// Marks a queued offline write as synced so [`Self::pending_writes`] omits it.
    async fn mark_write_synced(&self, id: &str) -> Result<()>;
    /// Permanently removes a queued write from the outbox.
    async fn drop_pending_write(&self, id: &str) -> Result<()>;
}

/// Persisted crash-safe key rotation state per vault.
#[async_trait]
pub trait RotationStore: Send + Sync {
    /// Persists the current state of an in-progress key rotation for `vault`.
    /// Fails, writing nothing, when Travel Mode excludes `vault`.
    async fn save_rotation(&self, vault: &VaultRef, rotation: &Rotation) -> Result<()>;
    /// Loads an interrupted key rotation for `vault`, if any.
    async fn pending_rotation(&self, vault: &VaultRef) -> Result<Option<Rotation>>;
    /// Clears any persisted rotation state for `vault` once complete.
    async fn clear_rotation(&self, vault: &VaultRef) -> Result<()>;
}

/// Local encrypted secret-generator history with TTL pruning.
#[async_trait]
pub trait GeneratorHistoryStore: Send + Sync {
    /// Records a generated secret in encrypted local history, auto-pruning
    /// entries older than [`GENERATOR_HISTORY_TTL_SECS`] relative to `entry.created_at`.
    async fn record_generated(&self, entry: &GeneratorHistoryEntry) -> Result<()>;
    /// Lists encrypted generator history entries (newest first), auto-pruning
    /// entries older than [`GENERATOR_HISTORY_TTL_SECS`] relative to `now` when `now > 0`.
    async fn generated_history(
        &self,
        now: u64,
        limit: Option<usize>,
    ) -> Result<Vec<GeneratorHistoryEntry>>;
    /// Deletes generator history entries strictly older than `cutoff_unix_secs`,
    /// returning the count of removed entries.
    async fn prune_generated_history(&self, cutoff_unix_secs: u64) -> Result<usize>;
    /// Permanently clears all generator history entries.
    async fn clear_generated_history(&self) -> Result<()>;
}

/// Per-device Travel Mode state and atomic excluded-vault cache purging.
#[async_trait]
pub trait TravelStore: Send + Sync {
    /// Loads the per-device Travel Mode state persisted in this store.
    async fn travel_state(&self) -> Result<TravelModeState>;
    /// Persists the per-device Travel Mode state encrypted at rest.
    async fn save_travel_state(&self, state: &TravelModeState) -> Result<()>;
    /// Purges all cached keys, snapshots, index rows, outbox writes, sync
    /// cursors, and pending rotation plans for `vault` while keeping anti-rollback
    /// high-water marks and trust pins intact.
    async fn purge_vault_data(&self, vault: &VaultRef) -> Result<()>;
    /// Atomically persists `state` (`enabled = true`) and purges cached
    /// snapshots, item index rows, outbox writes, sync cursors, and pending
    /// rotation plans for every vault not marked safe in `state.policy`.
    /// Returns the list of purged vault references.
    async fn enable_travel_mode_and_purge(&self, state: &TravelModeState) -> Result<Vec<VaultRef>>;
}

/// Local, encrypted-at-rest state that protects against a lying network,
/// composed from all seven narrow trust-store capabilities.
pub trait TrustStore:
    PinStore
    + RollbackStore
    + VaultCacheStore
    + OutboxStore
    + RotationStore
    + GeneratorHistoryStore
    + TravelStore
{
}

impl<T> TrustStore for T where
    T: PinStore
        + RollbackStore
        + VaultCacheStore
        + OutboxStore
        + RotationStore
        + GeneratorHistoryStore
        + TravelStore
        + Send
        + Sync
{
}

/// Everything the engine needs from the network, as one bound.
pub trait Network: Directory + Publisher + VaultTransport {}

impl<T: Directory + Publisher + VaultTransport> Network for T {}
