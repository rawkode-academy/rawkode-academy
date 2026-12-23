//! In-memory port implementations that model the PDS's access rules, for
//! tests and for exercising the engine without a network.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;

use super::{
    Directory, GENERATOR_HISTORY_TTL_SECS, GeneratorHistoryEntry, GeneratorHistoryStore,
    IndexedItemMeta, IntroductionMailbox, ItemIndexFilter, ItemMark, MAX_BATCH_WRITES, OutboxStore,
    PairingMailbox, PendingWrite, PinStore, Publisher, RecordPrecondition, RepoDelta, RepoSnapshot,
    RollbackStore, RotationStore, SpacePolicy, SyncCursor, TravelStore, UploadedBlob,
    VaultCacheStore, VaultSnapshot, VaultTransport,
};
use crate::cert::AccountRecords;
use crate::crypto::VerifyingKey;
use crate::encoding::{hex, sha256};
use crate::introduction::{IntroductionPost, IntroductionRole};
use crate::membership::Role;
use crate::nsid;
use crate::pairing::PairingPost;
use crate::records::RawRecord;
use crate::rotation::Rotation;
use crate::travel::TravelModeState;
use crate::vault::VaultRef;
use crate::{Error, Result};

const MAX_MEMORY_BLOB_BYTES: usize = 64 * 1024 * 1024;

/// An introduction mailbox: the guest let in, and each post with the
/// account that wrote it.
type IntroductionBox = (String, Vec<(String, IntroductionPost)>);

type RepoChangelog = Vec<(u64, String, String, Option<serde_json::Value>)>;

#[derive(Default)]
struct Space {
    policy: Option<SpacePolicy>,
    members: BTreeMap<String, Role>,
    repos: BTreeMap<String, BTreeMap<(String, String), serde_json::Value>>,
    /// Each repo's revision, bumped on every change.
    revs: BTreeMap<String, u64>,
    /// Ordered per-repo change log `(rev_after, collection, rkey, Some(value) | None)`.
    changelog: BTreeMap<String, RepoChangelog>,
    removed: BTreeSet<String>,
}

impl Space {
    fn bump(&mut self, repo: &str) -> u64 {
        let rev = self.revs.entry(repo.to_owned()).or_default();
        *rev += 1;
        *rev
    }

    fn record_change(
        &mut self,
        repo: &str,
        collection: String,
        rkey: String,
        value: Option<serde_json::Value>,
    ) -> u64 {
        let rev = self.bump(repo);
        self.changelog
            .entry(repo.to_owned())
            .or_default()
            .push((rev, collection, rkey, value));
        rev
    }
}

/// One account's identity space: its records and who may read it.
#[derive(Default, Clone)]
struct IdentitySpace {
    records: BTreeMap<(String, String), serde_json::Value>,
    readers: BTreeSet<String>,
}

#[derive(Default)]
struct World {
    handles: BTreeMap<String, String>,
    /// Identity spaces by owner.
    identities: BTreeMap<String, IdentitySpace>,
    spaces: BTreeMap<VaultRef, Space>,
    blobs: BTreeMap<(String, String), Vec<u8>>,
    next_skey: u64,
    leaky: bool,
    /// Repo sync fetches performed so far (full or incremental).
    listings: u64,
    /// Requests that created records so far: a batch counts once.
    create_calls: u64,
    /// Full repo scans performed so far (excluding incremental deltas).
    full_listings: u64,
    /// Incremental delta fetches performed so far.
    delta_fetches: u64,
    /// Accounts whose records are refused, as if their host were down.
    unreachable: bool,
    /// Pairing mailboxes by (account, session).
    pairing: BTreeMap<(String, String), Vec<PairingPost>>,
    /// Introduction mailboxes by (host, session): the guest let in, and each
    /// post with the account that wrote it.
    introductions: BTreeMap<(String, String), IntroductionBox>,
    /// Accounts whose own host answers every request for their repos and
    /// records with an error.
    failing: BTreeSet<String>,
    /// Collections whose space record writes are refused.
    refused: BTreeSet<String>,
}

/// A shared in-memory network of accounts and spaces.
#[derive(Clone, Default)]
pub struct MemoryNetwork {
    world: Arc<Mutex<World>>,
}

impl MemoryNetwork {
    /// Creates an empty network.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers an account and returns a client signed in as it.
    #[must_use]
    pub fn client(&self, did: &str, handle: &str) -> MemoryClient {
        self.world
            .lock()
            .expect("lock")
            .handles
            .insert(handle.into(), did.into());
        MemoryClient {
            did: did.into(),
            net: self.clone(),
        }
    }

    /// Makes every host ignore access control and serve every repo, removed
    /// members' included, as a compromised PDS might. Only cryptography then
    /// protects the vault.
    pub fn set_leaky(&self, leaky: bool) {
        self.world.lock().expect("lock").leaky = leaky;
    }

    /// Mutates a record in place, as a malicious PDS might, and reports a
    /// new revision for the repo.
    pub fn tamper(
        &self,
        vault: &VaultRef,
        repo: &str,
        f: impl FnOnce(&mut BTreeMap<(String, String), serde_json::Value>),
    ) {
        let mut w = self.world.lock().expect("lock");
        if let Some(space) = w.spaces.get_mut(vault)
            && let Some(r) = space.repos.get_mut(repo)
        {
            let before = r.clone();
            f(r);
            let after = r.clone();
            let mut changed = false;
            for (k, v) in &after {
                if before.get(k) != Some(v) {
                    space.record_change(repo, k.0.clone(), k.1.clone(), Some(v.clone()));
                    changed = true;
                }
            }
            for k in before.keys() {
                if !after.contains_key(k) {
                    space.record_change(repo, k.0.clone(), k.1.clone(), None);
                    changed = true;
                }
            }
            if !changed {
                space.changelog.remove(repo);
                space.bump(repo);
            }
        }
    }

    /// Mutates a record in place but keeps reporting the old revision, as a
    /// PDS hiding a change from clients that skip unchanged repos might.
    pub fn tamper_quietly(
        &self,
        vault: &VaultRef,
        repo: &str,
        f: impl FnOnce(&mut BTreeMap<(String, String), serde_json::Value>),
    ) {
        let mut w = self.world.lock().expect("lock");
        if let Some(space) = w.spaces.get_mut(vault)
            && let Some(r) = space.repos.get_mut(repo)
        {
            f(r);
            space.changelog.remove(repo);
        }
    }

    /// Mutates an uploaded blob in place, as a malicious PDS might.
    pub fn tamper_blob(&self, did: &str, cid: &str, f: impl FnOnce(&mut Vec<u8>)) {
        let mut w = self.world.lock().expect("lock");
        if let Some(bytes) = w.blobs.get_mut(&(did.to_owned(), cid.to_owned())) {
            f(bytes);
        }
    }

    /// Whether a blob exists on the network for `(did, cid)`.
    #[must_use]
    pub fn has_blob(&self, did: &str, cid: &str) -> bool {
        self.world
            .lock()
            .expect("lock")
            .blobs
            .contains_key(&(did.to_owned(), cid.to_owned()))
    }

    /// How many repos syncs have fetched rather than reused unchanged revisions.
    #[must_use]
    pub fn listings(&self) -> u64 {
        self.world.lock().expect("lock").listings
    }

    /// How many requests have created records, a whole batch counting once.
    #[must_use]
    pub fn create_calls(&self) -> u64 {
        self.world.lock().expect("lock").create_calls
    }

    /// How many full repo listings have occurred (excluding incremental deltas).
    #[must_use]
    pub fn full_listings(&self) -> u64 {
        self.world.lock().expect("lock").full_listings
    }

    /// How many incremental delta sync fetches have occurred.
    #[must_use]
    pub fn delta_fetches(&self) -> u64 {
        self.world.lock().expect("lock").delta_fetches
    }

    /// Makes every request fail as if the network were down.
    pub fn set_unreachable(&self, unreachable: bool) {
        self.world.lock().expect("lock").unreachable = unreachable;
    }

    /// Makes the host of `did` answer every request for its repos and
    /// account records with an error, as a member who runs their own PDS
    /// might.
    pub fn set_failing(&self, did: &str, failing: bool) {
        let mut w = self.world.lock().expect("lock");
        if failing {
            w.failing.insert(did.to_owned());
        } else {
            w.failing.remove(did);
        }
    }

    /// Makes every write of a `collection` record into a space fail, as a
    /// host that errors partway through a multi-step change might.
    pub fn set_refused_collection(&self, collection: &str, refused: bool) {
        let mut w = self.world.lock().expect("lock");
        if refused {
            w.refused.insert(collection.to_owned());
        } else {
            w.refused.remove(collection);
        }
    }

    /// Mutates a pairing mailbox in place, as a malicious PDS might.
    pub fn tamper_pairing(&self, did: &str, session: &str, f: impl FnOnce(&mut Vec<PairingPost>)) {
        let mut w = self.world.lock().expect("lock");
        if let Some(posts) = w.pairing.get_mut(&(did.to_owned(), session.to_owned())) {
            f(posts);
        }
    }

    /// Whether a pairing mailbox still exists.
    #[must_use]
    pub fn has_pairing_session(&self, did: &str, session: &str) -> bool {
        let w = self.world.lock().expect("lock");
        w.pairing
            .contains_key(&(did.to_owned(), session.to_owned()))
    }

    /// Mutates an introduction mailbox in place, as a malicious PDS might:
    /// each post sits with the account that wrote it.
    pub fn tamper_introduction(
        &self,
        host: &str,
        session: &str,
        f: impl FnOnce(&mut Vec<(String, IntroductionPost)>),
    ) {
        let mut w = self.world.lock().expect("lock");
        if let Some((_, posts)) = w
            .introductions
            .get_mut(&(host.to_owned(), session.to_owned()))
        {
            f(posts);
        }
    }

    /// Whether an introduction mailbox still exists.
    #[must_use]
    pub fn has_introduction(&self, host: &str, session: &str) -> bool {
        let w = self.world.lock().expect("lock");
        w.introductions
            .contains_key(&(host.to_owned(), session.to_owned()))
    }

    /// Mutates the records an account's identity space serves, as a
    /// malicious PDS might. Creates the space if there is none.
    pub fn tamper_identity(&self, did: &str, f: impl FnOnce(&mut Vec<RawRecord>)) {
        let mut w = self.world.lock().expect("lock");
        let space = w.identities.entry(did.into()).or_default();
        let mut records: Vec<RawRecord> = space
            .records
            .iter()
            .map(|((collection, rkey), value)| RawRecord {
                collection: collection.clone(),
                rkey: rkey.clone(),
                value: value.clone(),
            })
            .collect();
        f(&mut records);
        space.records = records
            .into_iter()
            .map(|r| ((r.collection, r.rkey), r.value))
            .collect();
    }

    /// Writes `records` into `did`'s identity space, as they are, with the
    /// next head signed by `signer`, as a client would but without
    /// checking anything: for tests that build accounts by hand. Nobody
    /// else may read the space until granted.
    ///
    /// # Panics
    ///
    /// If the heads already there do not form a chain.
    pub fn publish_identity(
        &self,
        did: &str,
        records: &crate::cert::AccountRecords,
        signer: &crate::keys::DeviceKeys,
    ) {
        let served = self.identity_of(did);
        let prev = if served.is_empty() {
            None
        } else {
            crate::identity::writer_state(did, &served, None)
                .expect("identity heads chain")
                .head
        };
        let head = crate::identity::sign_head(
            did,
            prev,
            records,
            &signer.id(),
            signer.signer(),
            1_700_000_000,
        );
        let mut w = self.world.lock().expect("lock");
        let space = w.identities.entry(did.to_owned()).or_default();
        for raw in crate::identity::raws(did, records)
            .into_iter()
            .chain([head.raw()])
        {
            space.records.insert((raw.collection, raw.rkey), raw.value);
        }
    }

    /// An account's identity as its space shows it now, verified from
    /// scratch with nothing pinned, for seeding a trust store in tests.
    ///
    /// # Panics
    ///
    /// If the identity space does not verify.
    #[must_use]
    pub fn identity_commit(&self, did: &str) -> crate::identity::IdentityCommit {
        crate::identity::check(
            did,
            &self.identity_of(did),
            None,
            None,
            &std::collections::BTreeSet::new(),
        )
        .expect("identity verifies")
    }

    /// Every record in an account's identity space, whoever may read it.
    #[must_use]
    pub fn identity_of(&self, did: &str) -> Vec<RawRecord> {
        let w = self.world.lock().expect("lock");
        w.identities.get(did).map_or_else(Vec::new, |space| {
            space
                .records
                .iter()
                .map(|((collection, rkey), value)| RawRecord {
                    collection: collection.clone(),
                    rkey: rkey.clone(),
                    value: value.clone(),
                })
                .collect()
        })
    }

    /// Deletes an account's identity space, as a host might.
    pub fn delete_identity(&self, did: &str) {
        self.world.lock().expect("lock").identities.remove(did);
    }

    /// Lets `reader` read `did`'s identity space, as a host might without
    /// the owner asking.
    pub fn grant_identity_behind_owners_back(&self, did: &str, reader: &str) {
        if let Some(space) = self.world.lock().expect("lock").identities.get_mut(did) {
            space.readers.insert(reader.into());
        }
    }

    /// Whether `reader` may read `did`'s identity space.
    #[must_use]
    pub fn identity_readers(&self, did: &str) -> BTreeSet<String> {
        let w = self.world.lock().expect("lock");
        w.identities
            .get(did)
            .map_or_else(BTreeSet::new, |s| s.readers.clone())
    }
}

/// A client of a [`MemoryNetwork`] signed in as one account.
#[derive(Clone)]
pub struct MemoryClient {
    did: String,
    net: MemoryNetwork,
}

impl MemoryClient {
    fn with<T>(&self, f: impl FnOnce(&mut World) -> T) -> T {
        f(&mut self.net.world.lock().expect("lock"))
    }

    fn reachable(&self) -> Result<()> {
        if self.with(|w| w.unreachable) {
            return Err(Error::port("network", "unreachable"));
        }
        Ok(())
    }
}

#[async_trait]
impl PairingMailbox for MemoryClient {
    async fn open_session(&self, session: &str) -> Result<()> {
        self.with(|w| {
            w.pairing
                .entry((self.did.clone(), session.to_owned()))
                .or_default();
        });
        Ok(())
    }

    async fn post(&self, session: &str, post: &PairingPost) -> Result<()> {
        self.with(|w| {
            w.pairing
                .get_mut(&(self.did.clone(), session.to_owned()))
                .ok_or_else(|| Error::NotFound(format!("pairing session {session}")))?
                .push(post.clone());
            Ok(())
        })
    }

    async fn posts(&self, session: &str) -> Result<Vec<PairingPost>> {
        self.with(|w| {
            w.pairing
                .get(&(self.did.clone(), session.to_owned()))
                .cloned()
                .ok_or_else(|| Error::NotFound(format!("pairing session {session}")))
        })
    }

    async fn close_session(&self, session: &str) -> Result<()> {
        self.with(|w| w.pairing.remove(&(self.did.clone(), session.to_owned())));
        Ok(())
    }
}

#[async_trait]
impl IntroductionMailbox for MemoryClient {
    async fn open_introduction(&self, guest: &str, session: &str) -> Result<()> {
        self.with(|w| {
            w.introductions
                .entry((self.did.clone(), session.to_owned()))
                .or_insert_with(|| (guest.to_owned(), Vec::new()));
        });
        Ok(())
    }

    async fn post_introduction(
        &self,
        host: &str,
        session: &str,
        post: &IntroductionPost,
    ) -> Result<()> {
        self.with(|w| {
            let (guest, posts) = w
                .introductions
                .get_mut(&(host.to_owned(), session.to_owned()))
                .ok_or_else(|| Error::NotFound(format!("introduction {session}")))?;
            if self.did != host && self.did != *guest {
                return Err(Error::NotAuthorized(format!("introduction {session}")));
            }
            posts.retain(|(did, p)| !(*did == self.did && p.rkey() == post.rkey()));
            posts.push((self.did.clone(), post.clone()));
            Ok(())
        })
    }

    async fn introduction_posts(
        &self,
        host: &str,
        _guest: &str,
        session: &str,
    ) -> Result<Vec<IntroductionPost>> {
        self.with(|w| {
            let (guest, posts) = w
                .introductions
                .get(&(host.to_owned(), session.to_owned()))
                .ok_or_else(|| Error::NotFound(format!("introduction {session}")))?;
            Ok(posts
                .iter()
                .filter(|(did, p)| match p.from {
                    IntroductionRole::Host => did == host,
                    IntroductionRole::Guest => did == guest,
                })
                .map(|(_, p)| p.clone())
                .collect())
        })
    }

    async fn close_introduction(&self, host: &str, session: &str) -> Result<()> {
        self.with(|w| {
            let key = (host.to_owned(), session.to_owned());
            if self.did == host {
                w.introductions.remove(&key);
            } else if let Some((_, posts)) = w.introductions.get_mut(&key) {
                posts.retain(|(did, _)| *did != self.did);
            }
        });
        Ok(())
    }
}

fn can_read(space: &Space, vault: &VaultRef, did: &str, leaky: bool) -> bool {
    leaky || vault.authority() == did || space.members.contains_key(did)
}

fn can_write(space: &Space, vault: &VaultRef, did: &str, leaky: bool) -> bool {
    leaky || vault.authority() == did || space.members.get(did).is_some_and(|r| r.can_write())
}

fn record_cid(value: &serde_json::Value) -> String {
    let bytes = serde_json::to_vec(value).expect("json serializes");
    format!("cid-{}", hex(&sha256(&bytes)))
}

fn build_cursor(
    vault: &VaultRef,
    repo_did: &str,
    rev: Option<String>,
    records: &[RawRecord],
) -> SyncCursor {
    let mut last_rkeys = BTreeMap::new();
    for rec in records {
        let replace = last_rkeys
            .get(&rec.collection)
            .is_none_or(|cur: &String| rec.rkey > *cur);
        if replace {
            last_rkeys.insert(rec.collection.clone(), rec.rkey.clone());
        }
    }
    SyncCursor {
        vault: vault.clone(),
        repo_did: repo_did.to_owned(),
        rev,
        last_rkeys,
        updated_at: 0,
    }
}

#[async_trait]
impl Directory for MemoryClient {
    async fn resolve_handle(&self, handle: &str) -> Result<String> {
        self.with(|w| w.handles.get(handle).cloned())
            .ok_or_else(|| Error::NotFound(format!("handle {handle}")))
    }

    async fn identity_records(&self, did: &str) -> Result<Vec<RawRecord>> {
        self.reachable()?;
        if self.with(|w| w.failing.contains(did)) {
            return Err(Error::port("network", format!("{did}'s host failed")));
        }
        let space = self.with(|w| {
            w.identities
                .get(did)
                .filter(|s| w.leaky || did == self.did || s.readers.contains(&self.did))
                .cloned()
        });
        // A space this account may not read looks exactly like one that
        // does not exist, as `SpaceNotFound` does on a PDS.
        let space = space.ok_or_else(|| Error::NotFound(format!("identity space of {did}")))?;
        Ok(space
            .records
            .into_iter()
            .map(|((collection, rkey), value)| RawRecord {
                collection,
                rkey,
                value,
            })
            .collect())
    }
}

impl MemoryClient {
    fn with_identity<T>(&self, f: impl FnOnce(&mut IdentitySpace) -> Result<T>) -> Result<T> {
        self.reachable()?;
        self.with(|w| {
            let space = w
                .identities
                .get_mut(&self.did)
                .ok_or_else(|| Error::NotFound(format!("identity space of {}", self.did)))?;
            f(space)
        })
    }
}

#[async_trait]
impl Publisher for MemoryClient {
    fn did(&self) -> &str {
        &self.did
    }

    async fn create_identity_space(&self) -> Result<()> {
        self.reachable()?;
        self.with(|w| {
            w.identities.entry(self.did.clone()).or_default();
        });
        Ok(())
    }

    async fn put_identity_record(&self, record: &RawRecord) -> Result<()> {
        let refused = self.with(|w| w.refused.contains(&record.collection));
        if refused {
            return Err(Error::port("network", "write refused"));
        }
        self.with_identity(|space| {
            space.records.insert(
                (record.collection.clone(), record.rkey.clone()),
                record.value.clone(),
            );
            Ok(())
        })
    }

    async fn create_identity_record(&self, record: &RawRecord) -> Result<()> {
        let refused = self.with(|w| w.refused.contains(&record.collection));
        if refused {
            return Err(Error::port("network", "write refused"));
        }
        self.with_identity(|space| {
            let key = (record.collection.clone(), record.rkey.clone());
            if space.records.contains_key(&key) {
                return Err(Error::port("conflict", "identity record exists"));
            }
            space.records.insert(key, record.value.clone());
            Ok(())
        })
    }

    async fn delete_identity_record(&self, collection: &str, rkey: &str) -> Result<()> {
        self.with_identity(|space| {
            space
                .records
                .remove(&(collection.to_owned(), rkey.to_owned()));
            Ok(())
        })
    }

    async fn identity_readers(&self) -> Result<BTreeSet<String>> {
        self.with_identity(|space| Ok(space.readers.clone()))
    }

    async fn grant_identity_readers(&self, dids: &BTreeSet<String>) -> Result<()> {
        self.with_identity(|space| {
            space
                .readers
                .extend(dids.iter().filter(|d| **d != self.did).cloned());
            Ok(())
        })
    }

    async fn revoke_identity_readers(&self, dids: &BTreeSet<String>) -> Result<()> {
        self.with_identity(|space| {
            space.readers.retain(|d| !dids.contains(d));
            Ok(())
        })
    }
}

#[async_trait]
impl VaultTransport for MemoryClient {
    async fn create_vault(&self, skey: Option<&str>, policy: SpacePolicy) -> Result<VaultRef> {
        self.reachable()?;
        self.with(|w| {
            w.next_skey += 1;
            let skey = skey.map_or_else(|| format!("v{}", w.next_skey), str::to_owned);
            let vault = VaultRef::parse(&format!(
                "at:space/{}/{}/{skey}",
                self.did,
                nsid::VAULT_SPACE
            ))?;
            if w.spaces.contains_key(&vault) {
                return Err(Error::Protocol(format!("space {vault} already exists")));
            }
            w.spaces.insert(
                vault.clone(),
                Space {
                    policy: Some(policy),
                    ..Space::default()
                },
            );
            Ok(vault)
        })
    }

    async fn list_vaults(&self) -> Result<Vec<VaultRef>> {
        self.reachable()?;
        Ok(self.with(|w| {
            w.spaces
                .iter()
                .filter(|(v, s)| v.authority() == self.did || s.repos.contains_key(&self.did))
                .map(|(v, _)| v.clone())
                .collect()
        }))
    }

    async fn discover_spaces(&self) -> Result<Vec<VaultRef>> {
        self.reachable()?;
        Ok(self.with(|w| {
            w.spaces
                .iter()
                .filter(|(v, s)| {
                    v.authority() == self.did
                        || s.repos.contains_key(&self.did)
                        || (s.members.contains_key(&self.did) && !s.removed.contains(&self.did))
                })
                .map(|(v, _)| v.clone())
                .collect()
        }))
    }

    async fn put_members(&self, vault: &VaultRef, members: &BTreeMap<String, Role>) -> Result<()> {
        self.reachable()?;
        self.with(|w| {
            let space = w
                .spaces
                .get_mut(vault)
                .ok_or_else(|| Error::NotFound(vault.to_string()))?;
            if vault.authority() != self.did || space.policy != Some(SpacePolicy::Members) {
                return Err(Error::NotAuthorized("putMembers".into()));
            }
            for (d, r) in members {
                space.removed.remove(d);
                space.members.insert(d.clone(), *r);
            }
            Ok(())
        })
    }

    async fn remove_members(&self, vault: &VaultRef, dids: &[String]) -> Result<()> {
        self.reachable()?;
        self.with(|w| {
            let space = w
                .spaces
                .get_mut(vault)
                .ok_or_else(|| Error::NotFound(vault.to_string()))?;
            if vault.authority() != self.did {
                return Err(Error::NotAuthorized("removeMembers".into()));
            }
            for did in dids {
                space.members.remove(did);
                space.removed.insert(did.clone());
            }
            Ok(())
        })
    }

    async fn put_record(&self, vault: &VaultRef, record: &RawRecord) -> Result<()> {
        self.reachable()?;
        self.with(|w| {
            if w.refused.contains(&record.collection) {
                return Err(Error::port("network", "the host refused the write"));
            }
            let leaky = w.leaky;
            let space = w
                .spaces
                .get_mut(vault)
                .ok_or_else(|| Error::NotFound(vault.to_string()))?;
            if !can_write(space, vault, &self.did, leaky) {
                return Err(Error::NotAuthorized(format!(
                    "{} may not write to {vault}",
                    self.did
                )));
            }
            space.repos.entry(self.did.clone()).or_default().insert(
                (record.collection.clone(), record.rkey.clone()),
                record.value.clone(),
            );
            space.record_change(
                &self.did,
                record.collection.clone(),
                record.rkey.clone(),
                Some(record.value.clone()),
            );
            Ok(())
        })
    }

    async fn put_record_if_match(
        &self,
        vault: &VaultRef,
        record: &RawRecord,
        precondition: RecordPrecondition<'_>,
    ) -> Result<Option<String>> {
        self.reachable()?;
        self.with(|w| {
            if precondition == RecordPrecondition::MustNotExist {
                w.create_calls += 1;
            }
            let leaky = w.leaky;
            let space = w
                .spaces
                .get_mut(vault)
                .ok_or_else(|| Error::NotFound(vault.to_string()))?;
            if !can_write(space, vault, &self.did, leaky) {
                return Err(Error::NotAuthorized(format!(
                    "{} may not write to {vault}",
                    self.did
                )));
            }
            let repo = space.repos.entry(self.did.clone()).or_default();
            let key = (record.collection.clone(), record.rkey.clone());
            let existing = repo.get(&key);
            match precondition {
                RecordPrecondition::MustNotExist => {
                    if existing.is_some() {
                        return Err(Error::port(
                            "conflict",
                            format!(
                                "record {}/{} already exists",
                                record.collection, record.rkey
                            ),
                        ));
                    }
                }
                RecordPrecondition::Cid(expected) => {
                    let cur = existing.map(record_cid);
                    if cur.as_deref() != Some(expected) {
                        return Err(Error::port(
                            "conflict",
                            format!(
                                "swapRecord mismatch for {}/{}",
                                record.collection, record.rkey
                            ),
                        ));
                    }
                }
            }
            let new_cid = record_cid(&record.value);
            repo.insert(key, record.value.clone());
            space.record_change(
                &self.did,
                record.collection.clone(),
                record.rkey.clone(),
                Some(record.value.clone()),
            );
            Ok(Some(new_cid))
        })
    }

    async fn create_records(&self, vault: &VaultRef, records: &[RawRecord]) -> Result<()> {
        self.reachable()?;
        if records.len() > MAX_BATCH_WRITES {
            return Err(Error::Protocol("too many writes in one batch".into()));
        }
        self.with(|w| {
            w.create_calls += 1;
            if records.iter().any(|r| w.refused.contains(&r.collection)) {
                return Err(Error::port("network", "the host refused the write"));
            }
            let leaky = w.leaky;
            let space = w
                .spaces
                .get_mut(vault)
                .ok_or_else(|| Error::NotFound(vault.to_string()))?;
            if !can_write(space, vault, &self.did, leaky) {
                return Err(Error::NotAuthorized(format!(
                    "{} may not write to {vault}",
                    self.did
                )));
            }
            let repo = space.repos.entry(self.did.clone()).or_default();
            let mut taken = BTreeSet::new();
            for r in records {
                let key = (r.collection.clone(), r.rkey.clone());
                if repo.contains_key(&key) || !taken.insert(key) {
                    return Err(Error::port(
                        "conflict",
                        format!("record {}/{} already exists", r.collection, r.rkey),
                    ));
                }
            }
            for r in records {
                repo.insert((r.collection.clone(), r.rkey.clone()), r.value.clone());
            }
            for r in records {
                space.record_change(
                    &self.did,
                    r.collection.clone(),
                    r.rkey.clone(),
                    Some(r.value.clone()),
                );
            }
            Ok(())
        })
    }

    async fn delete_record(&self, vault: &VaultRef, collection: &str, rkey: &str) -> Result<()> {
        self.reachable()?;
        self.with(|w| {
            let leaky = w.leaky;
            let space = w
                .spaces
                .get_mut(vault)
                .ok_or_else(|| Error::NotFound(vault.to_string()))?;
            if !can_write(space, vault, &self.did, leaky) {
                return Err(Error::NotAuthorized(format!(
                    "{} may not delete in {vault}",
                    self.did
                )));
            }
            if let Some(repo) = space.repos.get_mut(&self.did)
                && repo
                    .remove(&(collection.to_owned(), rkey.to_owned()))
                    .is_some()
            {
                space.record_change(&self.did, collection.to_owned(), rkey.to_owned(), None);
            }
            Ok(())
        })
    }

    async fn upload_blob(&self, vault: &VaultRef, data: &[u8]) -> Result<UploadedBlob> {
        self.reachable()?;
        if data.len() > MAX_MEMORY_BLOB_BYTES {
            return Err(Error::Protocol(format!(
                "blob exceeds maximum size of {MAX_MEMORY_BLOB_BYTES} bytes"
            )));
        }
        self.with(|w| {
            let leaky = w.leaky;
            let space = w
                .spaces
                .get(vault)
                .ok_or_else(|| Error::NotFound(vault.to_string()))?;
            if !can_write(space, vault, &self.did, leaky) {
                return Err(Error::NotAuthorized(format!(
                    "{} may not upload blobs to {vault}",
                    self.did
                )));
            }
            let digest = sha256(data);
            let cid = format!("bafk-{}", hex(&digest));
            w.blobs
                .insert((self.did.clone(), cid.clone()), data.to_vec());
            Ok(UploadedBlob {
                blob_ref: Some(serde_json::json!({
                    "$type": "blob",
                    "ref": { "$link": cid },
                    "mimeType": "application/octet-stream",
                    "size": data.len(),
                })),
                cid,
                size_bytes: data.len() as u64,
                sha256: digest,
            })
        })
    }

    async fn get_blob(
        &self,
        vault: &VaultRef,
        repo_did: &str,
        cid: &str,
        expected_sha256: Option<[u8; 32]>,
    ) -> Result<Vec<u8>> {
        self.reachable()?;
        let data = self.with(|w| {
            let space = w
                .spaces
                .get(vault)
                .ok_or_else(|| Error::NotFound(vault.to_string()))?;
            if !can_read(space, vault, &self.did, w.leaky)
                || (!w.leaky && space.removed.contains(repo_did))
            {
                return Err(Error::NotAuthorized(format!(
                    "{} may not read blob from {vault}",
                    self.did
                )));
            }
            w.blobs
                .get(&(repo_did.to_owned(), cid.to_owned()))
                .cloned()
                .ok_or_else(|| Error::NotFound(format!("blob {cid}")))
        })?;
        if data.len() > MAX_MEMORY_BLOB_BYTES {
            return Err(Error::Protocol(format!(
                "blob {cid} exceeds maximum size of {MAX_MEMORY_BLOB_BYTES} bytes"
            )));
        }
        if let Some(expected) = expected_sha256
            && sha256(&data) != expected
        {
            return Err(Error::Decrypt("blob sha256 mismatch"));
        }
        Ok(data)
    }

    async fn space_writers(&self, vault: &VaultRef) -> Result<BTreeMap<String, Option<String>>> {
        self.reachable()?;
        self.with(|w| {
            let space = w
                .spaces
                .get(vault)
                .ok_or_else(|| Error::NotFound(vault.to_string()))?;
            if !can_read(space, vault, &self.did, w.leaky) {
                return Err(Error::NotAuthorized(format!(
                    "{} may not read {vault}",
                    self.did
                )));
            }
            let leaky = w.leaky;
            Ok(space
                .repos
                .keys()
                .filter(|did| leaky || !space.removed.contains(*did))
                .map(|did| {
                    let rev = Some(space.revs.get(did).copied().unwrap_or_default().to_string());
                    (did.clone(), rev)
                })
                .collect())
        })
    }

    async fn list_space_records_since(
        &self,
        vault: &VaultRef,
        repo_did: &str,
        _remote_rev: Option<&str>,
        cursor: Option<&SyncCursor>,
    ) -> Result<RepoDelta> {
        self.reachable()?;
        if self.with(|w| w.failing.contains(repo_did)) {
            return Err(Error::Protocol(format!("{repo_did}'s host failed")));
        }
        self.with(|w| {
            let leaky = w.leaky;
            let space = w
                .spaces
                .get(vault)
                .ok_or_else(|| Error::NotFound(vault.to_string()))?;
            if !can_read(space, vault, &self.did, leaky)
                || (!leaky && space.removed.contains(repo_did))
            {
                return Err(Error::NotAuthorized(format!(
                    "{} may not read {vault}",
                    self.did
                )));
            }
            let cur_rev = space.revs.get(repo_did).copied().unwrap_or_default();
            let rev_str = Some(cur_rev.to_string());
            let since_rev = cursor
                .and_then(|c| c.rev.as_deref())
                .and_then(|s| s.parse::<u64>().ok());
            if since_rev == Some(cur_rev) && cursor.is_some() {
                return Ok(RepoDelta::Unchanged { rev: rev_str });
            }
            if let Some(prev) = since_rev
                && prev < cur_rev
                && let Some(log) = space.changelog.get(repo_did)
                && log
                    .first()
                    .is_some_and(|(first_rev, _, _, _)| *first_rev <= prev + 1)
            {
                let mut latest_changes: BTreeMap<(String, String), Option<serde_json::Value>> =
                    BTreeMap::new();
                for (entry_rev, col, rkey, val) in log {
                    if *entry_rev > prev {
                        latest_changes.insert((col.clone(), rkey.clone()), val.clone());
                    }
                }
                let mut upserted = Vec::new();
                let mut deleted = Vec::new();
                for ((collection, rkey), val) in latest_changes {
                    match val {
                        Some(value) => upserted.push(RawRecord {
                            collection,
                            rkey,
                            value,
                        }),
                        None => deleted.push((collection, rkey)),
                    }
                }
                let mut next_cursor = cursor.cloned().unwrap_or_else(|| SyncCursor {
                    vault: vault.clone(),
                    repo_did: repo_did.to_owned(),
                    rev: rev_str.clone(),
                    last_rkeys: BTreeMap::new(),
                    updated_at: 0,
                });
                next_cursor.rev.clone_from(&rev_str);
                for rec in &upserted {
                    let replace = next_cursor
                        .last_rkeys
                        .get(&rec.collection)
                        .is_none_or(|cur| rec.rkey > *cur);
                    if replace {
                        next_cursor
                            .last_rkeys
                            .insert(rec.collection.clone(), rec.rkey.clone());
                    }
                }
                w.listings += 1;
                w.delta_fetches += 1;
                return Ok(RepoDelta::Incremental {
                    upserted,
                    deleted,
                    rev: rev_str,
                    cursor: next_cursor,
                });
            }

            let records: Vec<RawRecord> = space.repos.get(repo_did).map_or_default(|recs| {
                recs.iter()
                    .map(|((collection, rkey), value)| RawRecord {
                        collection: collection.clone(),
                        rkey: rkey.clone(),
                        value: value.clone(),
                    })
                    .collect()
            });
            let next_cursor = build_cursor(vault, repo_did, rev_str.clone(), &records);
            w.listings += 1;
            w.full_listings += 1;
            Ok(RepoDelta::Full {
                records,
                rev: rev_str,
                cursor: next_cursor,
            })
        })
    }

    async fn snapshot(
        &self,
        vault: &VaultRef,
        previous: Option<&VaultSnapshot>,
    ) -> Result<VaultSnapshot> {
        self.reachable()?;
        self.with(|w| {
            let space = w
                .spaces
                .get(vault)
                .ok_or_else(|| Error::NotFound(vault.to_string()))?;
            if !can_read(space, vault, &self.did, w.leaky) {
                return Err(Error::NotAuthorized(format!(
                    "{} may not read {vault}",
                    self.did
                )));
            }
            let leaky = w.leaky;
            let mut listings = 0;
            let repos = space
                .repos
                .iter()
                .filter(|(did, _)| leaky || !space.removed.contains(*did))
                .map(|(did, recs)| {
                    let rev = Some(space.revs.get(did).copied().unwrap_or_default().to_string());
                    let unchanged = previous
                        .and_then(|p| p.repos.iter().find(|r| r.did == *did))
                        .filter(|r| r.rev.is_some() && r.rev == rev);
                    if let Some(r) = unchanged {
                        return r.clone();
                    }
                    listings += 1;
                    RepoSnapshot {
                        did: did.clone(),
                        records: recs
                            .iter()
                            .map(|((collection, rkey), value)| RawRecord {
                                collection: collection.clone(),
                                rkey: rkey.clone(),
                                value: value.clone(),
                            })
                            .collect(),
                        rev,
                    }
                })
                .collect();
            w.listings += listings;
            w.full_listings += listings;
            Ok(VaultSnapshot {
                vault: vault.clone(),
                repos,
            })
        })
    }
}

#[derive(Default)]
struct TrustState {
    recovery: BTreeMap<String, [u8; 32]>,
    pins: BTreeMap<String, VerifyingKey>,
    items: BTreeMap<VaultRef, BTreeMap<String, ItemMark>>,
    metas: BTreeMap<VaultRef, (u64, [u8; 32])>,
    audits: BTreeMap<VaultRef, Vec<(u64, [u8; 32])>>,
    revoked: BTreeMap<String, BTreeSet<crate::keys::DeviceId>>,
    cache: BTreeMap<VaultRef, VaultSnapshot>,
    accounts: BTreeMap<String, AccountRecords>,
    identity_heads: BTreeMap<String, crate::identity::Marker>,
    known: BTreeSet<VaultRef>,
    rotations: BTreeMap<VaultRef, Rotation>,
    item_index: BTreeMap<(VaultRef, String), IndexedItemMeta>,
    outbox: Vec<PendingWrite>,
    sync_cursors: BTreeMap<(VaultRef, String), SyncCursor>,
    generator_history: Vec<(u64, GeneratorHistoryEntry)>,
    gen_seq: u64,
    travel_state: TravelModeState,
    fail_travel_purge_after_commit: bool,
}

/// An in-memory [`super::TrustStore`].
#[derive(Clone, Default)]
pub struct MemoryTrust {
    state: Arc<Mutex<TrustState>>,
}

fn url_matches_host_fragment(url: &str, filter: &str) -> bool {
    let needle = filter.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return true;
    }
    url.to_ascii_lowercase().contains(&needle)
}

impl MemoryTrust {
    /// Makes Travel Mode purges commit and then fail, as the on-disk store
    /// does when scrubbing the deleted rows from its files fails.
    pub fn set_travel_purge_fails_after_commit(&self, fails: bool) {
        self.state
            .lock()
            .expect("lock")
            .fail_travel_purge_after_commit = fails;
    }

    fn pinned_root_inner(&self, did: &str) -> Option<VerifyingKey> {
        self.state.lock().expect("lock").pins.get(did).cloned()
    }

    fn pin_root_inner(&self, did: &str, key: &VerifyingKey) -> Result<()> {
        let mut guard = self.state.lock().expect("lock");
        if let Some(existing) = guard.pins.get(did) {
            if existing != key {
                return Err(Error::RootKeyChanged {
                    did: did.to_owned(),
                });
            }
            return Ok(());
        }
        guard.pins.insert(did.into(), key.clone());
        Ok(())
    }

    fn set_pinned_root_inner(
        &self,
        did: &str,
        expected_old: &VerifyingKey,
        new_key: &VerifyingKey,
    ) -> Result<()> {
        let mut guard = self.state.lock().expect("lock");
        match guard.pins.get(did) {
            Some(existing) if existing == expected_old || existing == new_key => {
                guard.pins.insert(did.into(), new_key.clone());
                Ok(())
            }
            _ => Err(Error::RootKeyChanged {
                did: did.to_owned(),
            }),
        }
    }

    fn item_high_water_inner(&self, vault: &VaultRef) -> BTreeMap<String, ItemMark> {
        self.state
            .lock()
            .expect("lock")
            .items
            .get(vault)
            .cloned()
            .unwrap_or_default()
    }

    fn set_item_high_water_inner(&self, vault: &VaultRef, marks: &BTreeMap<String, ItemMark>) {
        self.state
            .lock()
            .expect("lock")
            .items
            .insert(vault.clone(), marks.clone());
    }

    fn meta_high_water_inner(&self, vault: &VaultRef) -> Option<(u64, [u8; 32])> {
        self.state.lock().expect("lock").metas.get(vault).copied()
    }

    fn set_meta_high_water_inner(&self, vault: &VaultRef, head: (u64, [u8; 32])) {
        self.state
            .lock()
            .expect("lock")
            .metas
            .insert(vault.clone(), head);
    }

    fn revocations_inner(&self, did: &str) -> BTreeSet<crate::keys::DeviceId> {
        self.state
            .lock()
            .expect("lock")
            .revoked
            .get(did)
            .cloned()
            .unwrap_or_default()
    }

    fn remember_revocations_inner(&self, did: &str, devices: &BTreeSet<crate::keys::DeviceId>) {
        self.state
            .lock()
            .expect("lock")
            .revoked
            .entry(did.into())
            .or_default()
            .extend(devices.iter().cloned());
    }

    // Each write to a vault's local copy checks Travel Mode under the same
    // lock, so a sync in flight cannot write back a purged vault.
    fn cache_snapshot_inner(&self, snapshot: &VaultSnapshot) -> Result<()> {
        let mut guard = self.state.lock().expect("lock");
        guard
            .travel_state
            .require_vault_accessible(&snapshot.vault)?;
        guard.cache.insert(snapshot.vault.clone(), snapshot.clone());
        Ok(())
    }

    fn cached_snapshot_inner(&self, vault: &VaultRef) -> Option<VaultSnapshot> {
        self.state.lock().expect("lock").cache.get(vault).cloned()
    }

    fn commit_identity_inner(
        &self,
        did: &str,
        commit: &crate::identity::IdentityCommit,
    ) -> Result<()> {
        let mut guard = self.state.lock().expect("lock");
        if let (Some((seq, digest)), Some((new_seq, new_digest))) =
            (guard.identity_heads.get(did), commit.head)
            && (*seq > new_seq || (*seq == new_seq && *digest != new_digest))
        {
            return Err(Error::Rollback(format!("identity of {did}")));
        }
        if let Some((old, new)) = &commit.pin {
            match guard.pins.get(did) {
                Some(existing) if existing == old || existing == new => {}
                _ => {
                    return Err(Error::RootKeyChanged {
                        did: did.to_owned(),
                    });
                }
            }
            guard.pins.insert(did.into(), new.clone());
        }
        if let Some(revoked) = &commit.revocations {
            guard
                .revoked
                .entry(did.into())
                .or_default()
                .extend(revoked.iter().cloned());
        }
        if let Some(head) = commit.head {
            guard.identity_heads.insert(did.into(), head);
        }
        guard.accounts.insert(did.into(), commit.records.clone());
        Ok(())
    }

    fn cached_account_inner(&self, did: &str) -> Option<AccountRecords> {
        self.state.lock().expect("lock").accounts.get(did).cloned()
    }

    fn remember_vault_inner(&self, vault: &VaultRef) {
        self.state.lock().expect("lock").known.insert(vault.clone());
    }

    fn known_vaults_inner(&self) -> Vec<VaultRef> {
        self.state
            .lock()
            .expect("lock")
            .known
            .iter()
            .cloned()
            .collect()
    }

    fn save_rotation_inner(&self, vault: &VaultRef, rotation: &Rotation) -> Result<()> {
        let mut guard = self.state.lock().expect("lock");
        if rotation.plan_ref().is_none() {
            guard.rotations.remove(vault);
        } else {
            guard.travel_state.require_vault_accessible(vault)?;
            guard.rotations.insert(vault.clone(), rotation.clone());
        }
        Ok(())
    }

    fn pending_rotation_inner(&self, vault: &VaultRef) -> Option<Rotation> {
        self.state
            .lock()
            .expect("lock")
            .rotations
            .get(vault)
            .cloned()
    }

    fn clear_rotation_inner(&self, vault: &VaultRef) {
        self.state.lock().expect("lock").rotations.remove(vault);
    }

    fn upsert_item_index_inner(&self, vault: &VaultRef, items: &[IndexedItemMeta]) -> Result<()> {
        let mut guard = self.state.lock().expect("lock");
        guard.travel_state.require_vault_accessible(vault)?;
        guard.item_index.retain(|(v, _), _| v != vault);
        for item in items {
            if &item.vault == vault {
                guard
                    .item_index
                    .insert((vault.clone(), item.item_id.clone()), item.clone());
            }
        }
        Ok(())
    }

    fn remove_item_index_inner(&self, vault: &VaultRef, item_id: &str) {
        self.state
            .lock()
            .expect("lock")
            .item_index
            .remove(&(vault.clone(), item_id.to_owned()));
    }

    fn query_item_index_inner(&self, filter: &ItemIndexFilter) -> Vec<IndexedItemMeta> {
        let guard = self.state.lock().expect("lock");
        let mut out: Vec<IndexedItemMeta> = guard
            .item_index
            .values()
            .filter(|m| {
                filter.vault.as_ref().is_none_or(|v| &m.vault == v)
                    && filter
                        .kind
                        .as_ref()
                        .is_none_or(|k| m.kind.as_str() == k.as_str())
                    && filter
                        .tag
                        .as_ref()
                        .is_none_or(|t| m.tags.iter().any(|mt| mt.eq_ignore_ascii_case(t)))
                    && filter
                        .url_host
                        .as_ref()
                        .is_none_or(|h| m.urls.iter().any(|u| url_matches_host_fragment(u, h)))
                    && filter.favorite.is_none_or(|f| m.favorite == f)
                    && (filter.include_archived || !m.archived)
                    && (filter.include_trashed || !m.trashed)
                    && filter.has_totp.is_none_or(|t| m.has_totp == t)
            })
            .cloned()
            .collect();
        out.sort_by(|a, b| {
            (Reverse(a.favorite), a.name.to_lowercase(), &a.item_id).cmp(&(
                Reverse(b.favorite),
                b.name.to_lowercase(),
                &b.item_id,
            ))
        });
        out
    }

    fn search_item_index_inner(
        &self,
        vault: Option<&VaultRef>,
        query: &str,
        include_archived: bool,
        include_trashed: bool,
    ) -> Vec<IndexedItemMeta> {
        let needle = query.trim().to_ascii_lowercase();
        let guard = self.state.lock().expect("lock");
        let mut out: Vec<IndexedItemMeta> = guard
            .item_index
            .values()
            .filter(|m| {
                vault.is_none_or(|v| &m.vault == v)
                    && (include_archived || !m.archived)
                    && (include_trashed || !m.trashed)
                    && (needle.is_empty()
                        || m.name.to_ascii_lowercase().contains(&needle)
                        || m.kind.as_str().to_ascii_lowercase().contains(&needle)
                        || m.tags
                            .iter()
                            .any(|t| t.to_ascii_lowercase().contains(&needle))
                        || m.urls
                            .iter()
                            .any(|u| u.to_ascii_lowercase().contains(&needle)))
            })
            .cloned()
            .collect();
        out.sort_by(|a, b| {
            (Reverse(a.favorite), a.name.to_lowercase(), &a.item_id).cmp(&(
                Reverse(b.favorite),
                b.name.to_lowercase(),
                &b.item_id,
            ))
        });
        out
    }

    fn enqueue_write_inner(&self, entry: &PendingWrite) -> Result<()> {
        let mut guard = self.state.lock().expect("lock");
        guard.travel_state.require_vault_accessible(&entry.vault)?;
        if let Some(pos) = guard.outbox.iter().position(|w| w.id == entry.id) {
            guard.outbox[pos] = entry.clone();
        } else {
            guard.outbox.push(entry.clone());
        }
        Ok(())
    }

    fn pending_writes_inner(&self, vault: Option<&VaultRef>) -> Vec<PendingWrite> {
        let guard = self.state.lock().expect("lock");
        guard
            .outbox
            .iter()
            .filter(|w| !w.synced && vault.is_none_or(|v| &w.vault == v))
            .cloned()
            .collect()
    }

    fn mark_write_synced_inner(&self, id: &str) {
        let mut guard = self.state.lock().expect("lock");
        if let Some(w) = guard.outbox.iter_mut().find(|w| w.id == id) {
            w.synced = true;
            w.conflict = None;
        }
    }

    fn drop_pending_write_inner(&self, id: &str) {
        self.state
            .lock()
            .expect("lock")
            .outbox
            .retain(|w| w.id != id);
    }

    fn save_sync_cursor_inner(&self, cursor: &SyncCursor) -> Result<()> {
        let mut guard = self.state.lock().expect("lock");
        guard.travel_state.require_vault_accessible(&cursor.vault)?;
        guard.sync_cursors.insert(
            (cursor.vault.clone(), cursor.repo_did.clone()),
            cursor.clone(),
        );
        Ok(())
    }

    fn sync_cursor_inner(&self, vault: &VaultRef, repo_did: &str) -> Option<SyncCursor> {
        self.state
            .lock()
            .expect("lock")
            .sync_cursors
            .get(&(vault.clone(), repo_did.to_owned()))
            .cloned()
    }

    fn record_generated_inner(&self, entry: &GeneratorHistoryEntry) {
        let mut guard = self.state.lock().expect("lock");
        guard.gen_seq = guard.gen_seq.saturating_add(1);
        let seq = guard.gen_seq;
        if let Some(pos) = guard
            .generator_history
            .iter()
            .position(|(_, e)| e.id == entry.id)
        {
            guard.generator_history[pos] = (seq, entry.clone());
        } else {
            guard.generator_history.push((seq, entry.clone()));
        }
        let cutoff = entry.created_at.saturating_sub(GENERATOR_HISTORY_TTL_SECS);
        guard
            .generator_history
            .retain(|(_, e)| e.created_at >= cutoff);
    }

    fn generated_history_inner(
        &self,
        now: u64,
        limit: Option<usize>,
    ) -> Vec<GeneratorHistoryEntry> {
        let mut guard = self.state.lock().expect("lock");
        if now > 0 {
            let cutoff = now.saturating_sub(GENERATOR_HISTORY_TTL_SECS);
            guard
                .generator_history
                .retain(|(_, e)| e.created_at >= cutoff);
        }
        let mut sorted: Vec<(u64, GeneratorHistoryEntry)> = guard.generator_history.clone();
        sorted.sort_by_key(|(seq, e)| (Reverse(e.created_at), Reverse(*seq)));
        if let Some(max) = limit {
            sorted.truncate(max);
        }
        sorted.into_iter().map(|(_, e)| e).collect()
    }

    fn prune_generated_history_inner(&self, cutoff_unix_secs: u64) -> usize {
        let mut guard = self.state.lock().expect("lock");
        let before = guard.generator_history.len();
        guard
            .generator_history
            .retain(|(_, e)| e.created_at >= cutoff_unix_secs);
        before - guard.generator_history.len()
    }

    fn clear_generated_history_inner(&self) {
        self.state.lock().expect("lock").generator_history.clear();
    }

    fn travel_state_inner(&self) -> TravelModeState {
        self.state.lock().expect("lock").travel_state.clone()
    }

    fn save_travel_state_inner(&self, state: &TravelModeState) {
        self.state.lock().expect("lock").travel_state = state.clone();
    }

    fn purge_vault_data_inner(&self, vault: &VaultRef) {
        let mut guard = self.state.lock().expect("lock");
        guard.cache.remove(vault);
        guard.rotations.remove(vault);
        guard.item_index.retain(|(v, _), _| v != vault);
        guard.outbox.retain(|w| &w.vault != vault);
        guard.sync_cursors.retain(|(v, _), _| v != vault);
    }

    fn enable_travel_mode_and_purge_inner(&self, state: &TravelModeState) -> Vec<VaultRef> {
        let mut guard = self.state.lock().expect("lock");
        let safe = &state.policy.safe_vaults;
        let mut purged = BTreeSet::new();
        for v in guard.cache.keys() {
            if !safe.contains(v) {
                purged.insert(v.clone());
            }
        }
        for v in guard.rotations.keys() {
            if !safe.contains(v) {
                purged.insert(v.clone());
            }
        }
        for (v, _) in guard.item_index.keys() {
            if !safe.contains(v) {
                purged.insert(v.clone());
            }
        }
        for w in &guard.outbox {
            if !safe.contains(&w.vault) {
                purged.insert(w.vault.clone());
            }
        }
        for (v, _) in guard.sync_cursors.keys() {
            if !safe.contains(v) {
                purged.insert(v.clone());
            }
        }

        guard.travel_state = state.clone();
        guard.cache.retain(|v, _| safe.contains(v));
        guard.rotations.retain(|v, _| safe.contains(v));
        guard.item_index.retain(|(v, _), _| safe.contains(v));
        guard.outbox.retain(|w| safe.contains(&w.vault));
        guard.sync_cursors.retain(|(v, _), _| safe.contains(v));
        purged.into_iter().collect()
    }

    /// Returns the root key pinned for `did`, if any.
    pub fn pinned_root(
        &self,
        did: &str,
    ) -> impl std::future::Future<Output = Result<Option<VerifyingKey>>> {
        std::future::ready(Ok(self.pinned_root_inner(did)))
    }

    /// Pins `did`'s root key on first use.
    pub fn pin_root(
        &self,
        did: &str,
        key: &VerifyingKey,
    ) -> impl std::future::Future<Output = Result<()>> {
        std::future::ready(self.pin_root_inner(did, key))
    }

    /// Atomically updates a pinned root key from `expected_old` to `new_key`.
    pub fn set_pinned_root(
        &self,
        did: &str,
        expected_old: &VerifyingKey,
        new_key: &VerifyingKey,
    ) -> impl std::future::Future<Output = Result<()>> {
        std::future::ready(self.set_pinned_root_inner(did, expected_old, new_key))
    }

    /// Newest accepted version of each item of `vault`.
    pub fn item_high_water(
        &self,
        vault: &VaultRef,
    ) -> impl std::future::Future<Output = Result<BTreeMap<String, ItemMark>>> {
        std::future::ready(Ok(self.item_high_water_inner(vault)))
    }

    /// Records the newest accepted versions of `vault`'s items.
    pub fn set_item_high_water(
        &self,
        vault: &VaultRef,
        marks: &BTreeMap<String, ItemMark>,
    ) -> impl std::future::Future<Output = Result<()>> {
        self.set_item_high_water_inner(vault, marks);
        std::future::ready(Ok(()))
    }

    /// Head of the membership log last accepted: position and digest.
    pub fn meta_high_water(
        &self,
        vault: &VaultRef,
    ) -> impl std::future::Future<Output = Result<Option<(u64, [u8; 32])>>> {
        std::future::ready(Ok(self.meta_high_water_inner(vault)))
    }

    /// Records the accepted membership log head.
    pub fn set_meta_high_water(
        &self,
        vault: &VaultRef,
        head: (u64, [u8; 32]),
    ) -> impl std::future::Future<Output = Result<()>> {
        self.set_meta_high_water_inner(vault, head);
        std::future::ready(Ok(()))
    }

    /// Device revocations remembered for `did`.
    pub fn revocations(
        &self,
        did: &str,
    ) -> impl std::future::Future<Output = Result<BTreeSet<crate::keys::DeviceId>>> {
        std::future::ready(Ok(self.revocations_inner(did)))
    }

    /// Remembers device revocations for `did`.
    pub fn remember_revocations(
        &self,
        did: &str,
        devices: &BTreeSet<crate::keys::DeviceId>,
    ) -> impl std::future::Future<Output = Result<()>> {
        self.remember_revocations_inner(did, devices);
        std::future::ready(Ok(()))
    }

    /// Stores a vault snapshot for offline use.
    pub fn cache_snapshot(
        &self,
        snapshot: &VaultSnapshot,
    ) -> impl std::future::Future<Output = Result<()>> {
        std::future::ready(self.cache_snapshot_inner(snapshot))
    }

    /// Loads the cached snapshot of `vault`.
    pub fn cached_snapshot(
        &self,
        vault: &VaultRef,
    ) -> impl std::future::Future<Output = Result<Option<VaultSnapshot>>> {
        std::future::ready(Ok(self.cached_snapshot_inner(vault)))
    }

    /// Stores an account's verified published records.
    /// Loads an account's cached records.
    pub fn cached_account(
        &self,
        did: &str,
    ) -> impl std::future::Future<Output = Result<Option<AccountRecords>>> {
        std::future::ready(Ok(self.cached_account_inner(did)))
    }

    /// Remembers a vault this device has opened.
    pub fn remember_vault(
        &self,
        vault: &VaultRef,
    ) -> impl std::future::Future<Output = Result<()>> {
        self.remember_vault_inner(vault);
        std::future::ready(Ok(()))
    }

    /// Vaults this device has opened.
    pub fn known_vaults(&self) -> impl std::future::Future<Output = Result<Vec<VaultRef>>> {
        std::future::ready(Ok(self.known_vaults_inner()))
    }

    /// Persists the current state of an in-progress key rotation for `vault`.
    pub fn save_rotation(
        &self,
        vault: &VaultRef,
        rotation: &Rotation,
    ) -> impl std::future::Future<Output = Result<()>> {
        std::future::ready(self.save_rotation_inner(vault, rotation))
    }

    /// Loads an interrupted key rotation for `vault`, if any.
    pub fn pending_rotation(
        &self,
        vault: &VaultRef,
    ) -> impl std::future::Future<Output = Result<Option<Rotation>>> {
        std::future::ready(Ok(self.pending_rotation_inner(vault)))
    }

    /// Clears persisted rotation state for `vault`.
    pub fn clear_rotation(
        &self,
        vault: &VaultRef,
    ) -> impl std::future::Future<Output = Result<()>> {
        self.clear_rotation_inner(vault);
        std::future::ready(Ok(()))
    }

    /// Reconciles the normalized search/autofill index for `vault`.
    pub fn upsert_item_index(
        &self,
        vault: &VaultRef,
        items: &[IndexedItemMeta],
    ) -> impl std::future::Future<Output = Result<()>> {
        std::future::ready(self.upsert_item_index_inner(vault, items))
    }

    /// Removes a single item from `vault`'s normalized index.
    pub fn remove_item_index(
        &self,
        vault: &VaultRef,
        item_id: &str,
    ) -> impl std::future::Future<Output = Result<()>> {
        self.remove_item_index_inner(vault, item_id);
        std::future::ready(Ok(()))
    }

    /// Queries indexed items matching structured `filter` criteria.
    pub fn query_item_index(
        &self,
        filter: &ItemIndexFilter,
    ) -> impl std::future::Future<Output = Result<Vec<IndexedItemMeta>>> {
        std::future::ready(Ok(self.query_item_index_inner(filter)))
    }

    /// Performs a fast case-insensitive search across indexed items.
    pub fn search_item_index(
        &self,
        vault: Option<&VaultRef>,
        query: &str,
        include_archived: bool,
        include_trashed: bool,
    ) -> impl std::future::Future<Output = Result<Vec<IndexedItemMeta>>> {
        std::future::ready(Ok(self.search_item_index_inner(
            vault,
            query,
            include_archived,
            include_trashed,
        )))
    }

    /// Enqueues or updates an offline item write in the outbox.
    pub fn enqueue_write(
        &self,
        entry: &PendingWrite,
    ) -> impl std::future::Future<Output = Result<()>> {
        std::future::ready(self.enqueue_write_inner(entry))
    }

    /// Lists unsynced pending writes in FIFO order.
    pub fn pending_writes(
        &self,
        vault: Option<&VaultRef>,
    ) -> impl std::future::Future<Output = Result<Vec<PendingWrite>>> {
        std::future::ready(Ok(self.pending_writes_inner(vault)))
    }

    /// Marks a queued offline write as synced.
    pub fn mark_write_synced(&self, id: &str) -> impl std::future::Future<Output = Result<()>> {
        self.mark_write_synced_inner(id);
        std::future::ready(Ok(()))
    }

    /// Permanently removes a queued write from the outbox.
    pub fn drop_pending_write(&self, id: &str) -> impl std::future::Future<Output = Result<()>> {
        self.drop_pending_write_inner(id);
        std::future::ready(Ok(()))
    }

    /// Saves the incremental delta sync cursor.
    pub fn save_sync_cursor(
        &self,
        cursor: &SyncCursor,
    ) -> impl std::future::Future<Output = Result<()>> {
        std::future::ready(self.save_sync_cursor_inner(cursor))
    }

    /// Loads the saved incremental delta sync cursor.
    pub fn sync_cursor(
        &self,
        vault: &VaultRef,
        repo_did: &str,
    ) -> impl std::future::Future<Output = Result<Option<SyncCursor>>> {
        std::future::ready(Ok(self.sync_cursor_inner(vault, repo_did)))
    }

    /// Records a generated secret in encrypted local history.
    pub fn record_generated(
        &self,
        entry: &GeneratorHistoryEntry,
    ) -> impl std::future::Future<Output = Result<()>> {
        self.record_generated_inner(entry);
        std::future::ready(Ok(()))
    }

    /// Lists encrypted generator history entries (newest first).
    pub fn generated_history(
        &self,
        now: u64,
        limit: Option<usize>,
    ) -> impl std::future::Future<Output = Result<Vec<GeneratorHistoryEntry>>> {
        std::future::ready(Ok(self.generated_history_inner(now, limit)))
    }

    /// Deletes generator history entries strictly older than `cutoff_unix_secs`.
    pub fn prune_generated_history(
        &self,
        cutoff_unix_secs: u64,
    ) -> impl std::future::Future<Output = Result<usize>> {
        std::future::ready(Ok(self.prune_generated_history_inner(cutoff_unix_secs)))
    }

    /// Permanently clears all generator history entries.
    pub fn clear_generated_history(&self) -> impl std::future::Future<Output = Result<()>> {
        self.clear_generated_history_inner();
        std::future::ready(Ok(()))
    }

    /// Loads the per-device Travel Mode state persisted in this store.
    pub fn travel_state(&self) -> impl std::future::Future<Output = Result<TravelModeState>> {
        std::future::ready(Ok(self.travel_state_inner()))
    }

    /// Persists the per-device Travel Mode state.
    pub fn save_travel_state(
        &self,
        state: &TravelModeState,
    ) -> impl std::future::Future<Output = Result<()>> {
        self.save_travel_state_inner(state);
        std::future::ready(Ok(()))
    }

    /// Purges cached state for `vault` while keeping anti-rollback marks and trust pins.
    pub fn purge_vault_data(
        &self,
        vault: &VaultRef,
    ) -> impl std::future::Future<Output = Result<()>> {
        self.purge_vault_data_inner(vault);
        std::future::ready(Ok(()))
    }

    /// Atomically persists Travel Mode state and purges excluded vaults.
    pub fn enable_travel_mode_and_purge(
        &self,
        state: &TravelModeState,
    ) -> impl std::future::Future<Output = Result<Vec<VaultRef>>> {
        std::future::ready(Ok(self.enable_travel_mode_and_purge_inner(state)))
    }
}

#[async_trait]
impl PinStore for MemoryTrust {
    async fn pinned_root(&self, did: &str) -> Result<Option<VerifyingKey>> {
        Ok(self.pinned_root_inner(did))
    }

    async fn pin_root(&self, did: &str, key: &VerifyingKey) -> Result<()> {
        self.pin_root_inner(did, key)
    }

    async fn set_pinned_root(
        &self,
        did: &str,
        expected_old: &VerifyingKey,
        new_key: &VerifyingKey,
    ) -> Result<()> {
        self.set_pinned_root_inner(did, expected_old, new_key)
    }

    async fn identity_head(&self, did: &str) -> Result<Option<crate::identity::Marker>> {
        Ok(self
            .state
            .lock()
            .expect("lock")
            .identity_heads
            .get(did)
            .copied())
    }

    async fn commit_identity(
        &self,
        did: &str,
        commit: &crate::identity::IdentityCommit,
    ) -> Result<()> {
        self.commit_identity_inner(did, commit)
    }
}

#[async_trait]
impl RollbackStore for MemoryTrust {
    async fn observe_recovery(&self, root: &str, prefixes: &[[u8; 32]]) -> Result<()> {
        let head = prefixes
            .last()
            .ok_or_else(|| Error::Protocol("empty recovery set".into()))?;
        let mut state = self.state.lock().expect("lock");
        if state
            .recovery
            .get(root)
            .is_some_and(|old| !prefixes.contains(old))
        {
            return Err(Error::Protocol("stale or conflicting recovery set".into()));
        }
        state.recovery.insert(root.into(), *head);
        Ok(())
    }

    async fn item_high_water(&self, vault: &VaultRef) -> Result<BTreeMap<String, ItemMark>> {
        Ok(self.item_high_water_inner(vault))
    }

    async fn set_item_high_water(
        &self,
        vault: &VaultRef,
        marks: &BTreeMap<String, ItemMark>,
    ) -> Result<()> {
        self.set_item_high_water_inner(vault, marks);
        Ok(())
    }

    async fn meta_high_water(&self, vault: &VaultRef) -> Result<Option<(u64, [u8; 32])>> {
        Ok(self.meta_high_water_inner(vault))
    }

    async fn set_meta_high_water(&self, vault: &VaultRef, head: (u64, [u8; 32])) -> Result<()> {
        self.set_meta_high_water_inner(vault, head);
        Ok(())
    }

    async fn audit_high_water(&self, vault: &VaultRef) -> Result<Option<(u64, [u8; 32])>> {
        Ok(self
            .state
            .lock()
            .expect("lock")
            .audits
            .get(vault)
            .and_then(|tips| tips.iter().max_by_key(|(seq, _)| *seq).copied()))
    }

    async fn audit_high_waters(&self, vault: &VaultRef) -> Result<Vec<(u64, [u8; 32])>> {
        Ok(self
            .state
            .lock()
            .expect("lock")
            .audits
            .get(vault)
            .cloned()
            .unwrap_or_default())
    }

    async fn set_audit_high_water(&self, vault: &VaultRef, head: (u64, [u8; 32])) -> Result<()> {
        let mut state = self.state.lock().expect("lock");
        if state
            .audits
            .get(vault)
            .is_none_or(|tips| tips.iter().all(|old| head.0 > old.0))
        {
            state.audits.insert(vault.clone(), vec![head]);
        }
        Ok(())
    }

    async fn set_audit_high_waters(
        &self,
        vault: &VaultRef,
        tips: &[(u64, [u8; 32])],
    ) -> Result<()> {
        if !tips.is_empty() {
            self.state
                .lock()
                .expect("lock")
                .audits
                .insert(vault.clone(), tips.to_vec());
        }
        Ok(())
    }

    async fn replace_audit_high_water(
        &self,
        vault: &VaultRef,
        head: Option<(u64, [u8; 32])>,
    ) -> Result<()> {
        let mut state = self.state.lock().expect("lock");
        match head {
            Some(head) => state.audits.insert(vault.clone(), vec![head]),
            None => state.audits.remove(vault),
        };
        Ok(())
    }

    async fn revocations(&self, did: &str) -> Result<BTreeSet<crate::keys::DeviceId>> {
        Ok(self.revocations_inner(did))
    }

    async fn remember_revocations(
        &self,
        did: &str,
        devices: &BTreeSet<crate::keys::DeviceId>,
    ) -> Result<()> {
        self.remember_revocations_inner(did, devices);
        Ok(())
    }
}

#[async_trait]
impl VaultCacheStore for MemoryTrust {
    async fn cache_snapshot(&self, snapshot: &VaultSnapshot) -> Result<()> {
        self.cache_snapshot_inner(snapshot)
    }

    async fn cached_snapshot(&self, vault: &VaultRef) -> Result<Option<VaultSnapshot>> {
        Ok(self.cached_snapshot_inner(vault))
    }

    async fn cached_account(&self, did: &str) -> Result<Option<AccountRecords>> {
        Ok(self.cached_account_inner(did))
    }

    async fn remember_vault(&self, vault: &VaultRef) -> Result<()> {
        self.remember_vault_inner(vault);
        Ok(())
    }

    async fn known_vaults(&self) -> Result<Vec<VaultRef>> {
        Ok(self.known_vaults_inner())
    }

    async fn upsert_item_index(&self, vault: &VaultRef, items: &[IndexedItemMeta]) -> Result<()> {
        self.upsert_item_index_inner(vault, items)
    }

    async fn remove_item_index(&self, vault: &VaultRef, item_id: &str) -> Result<()> {
        self.remove_item_index_inner(vault, item_id);
        Ok(())
    }

    async fn query_item_index(&self, filter: &ItemIndexFilter) -> Result<Vec<IndexedItemMeta>> {
        Ok(self.query_item_index_inner(filter))
    }

    async fn search_item_index(
        &self,
        vault: Option<&VaultRef>,
        query: &str,
        include_archived: bool,
        include_trashed: bool,
    ) -> Result<Vec<IndexedItemMeta>> {
        Ok(self.search_item_index_inner(vault, query, include_archived, include_trashed))
    }

    async fn save_sync_cursor(&self, cursor: &SyncCursor) -> Result<()> {
        self.save_sync_cursor_inner(cursor)
    }

    async fn sync_cursor(&self, vault: &VaultRef, repo_did: &str) -> Result<Option<SyncCursor>> {
        Ok(self.sync_cursor_inner(vault, repo_did))
    }
}

#[async_trait]
impl OutboxStore for MemoryTrust {
    async fn enqueue_write(&self, entry: &PendingWrite) -> Result<()> {
        self.enqueue_write_inner(entry)
    }

    async fn pending_writes(&self, vault: Option<&VaultRef>) -> Result<Vec<PendingWrite>> {
        Ok(self.pending_writes_inner(vault))
    }

    async fn mark_write_synced(&self, id: &str) -> Result<()> {
        self.mark_write_synced_inner(id);
        Ok(())
    }

    async fn drop_pending_write(&self, id: &str) -> Result<()> {
        self.drop_pending_write_inner(id);
        Ok(())
    }
}

#[async_trait]
impl RotationStore for MemoryTrust {
    async fn save_rotation(&self, vault: &VaultRef, rotation: &Rotation) -> Result<()> {
        self.save_rotation_inner(vault, rotation)
    }

    async fn pending_rotation(&self, vault: &VaultRef) -> Result<Option<Rotation>> {
        Ok(self.pending_rotation_inner(vault))
    }

    async fn clear_rotation(&self, vault: &VaultRef) -> Result<()> {
        self.clear_rotation_inner(vault);
        Ok(())
    }
}

#[async_trait]
impl GeneratorHistoryStore for MemoryTrust {
    async fn record_generated(&self, entry: &GeneratorHistoryEntry) -> Result<()> {
        self.record_generated_inner(entry);
        Ok(())
    }

    async fn generated_history(
        &self,
        now: u64,
        limit: Option<usize>,
    ) -> Result<Vec<GeneratorHistoryEntry>> {
        Ok(self.generated_history_inner(now, limit))
    }

    async fn prune_generated_history(&self, cutoff_unix_secs: u64) -> Result<usize> {
        Ok(self.prune_generated_history_inner(cutoff_unix_secs))
    }

    async fn clear_generated_history(&self) -> Result<()> {
        self.clear_generated_history_inner();
        Ok(())
    }
}

#[async_trait]
impl TravelStore for MemoryTrust {
    async fn travel_state(&self) -> Result<TravelModeState> {
        Ok(self.travel_state_inner())
    }

    async fn save_travel_state(&self, state: &TravelModeState) -> Result<()> {
        self.save_travel_state_inner(state);
        Ok(())
    }

    async fn purge_vault_data(&self, vault: &VaultRef) -> Result<()> {
        self.purge_vault_data_inner(vault);
        Ok(())
    }

    async fn enable_travel_mode_and_purge(&self, state: &TravelModeState) -> Result<Vec<VaultRef>> {
        let purged = self.enable_travel_mode_and_purge_inner(state);
        if self
            .state
            .lock()
            .expect("lock")
            .fail_travel_purge_after_commit
        {
            return Err(Error::port(
                "memory",
                "travel purge committed, then scrubbing the store failed",
            ));
        }
        Ok(purged)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::{MlDsaKey, Signer as _};
    use crate::generate::GeneratedKind;
    use crate::keys::DeviceId;
    use crate::ports::TrustStore;

    fn assert_trust_store<T: TrustStore>(_: &T) {}
    async fn read_pin<S: PinStore>(store: &S, did: &str) -> Option<VerifyingKey> {
        store.pinned_root(did).await.unwrap()
    }
    async fn read_marks<S: RollbackStore>(store: &S, vault: &VaultRef) -> usize {
        store.item_high_water(vault).await.unwrap().len()
    }
    async fn read_known<S: VaultCacheStore>(store: &S) -> Vec<VaultRef> {
        store.known_vaults().await.unwrap()
    }
    async fn read_outbox<S: OutboxStore>(store: &S) -> Vec<PendingWrite> {
        store.pending_writes(None).await.unwrap()
    }
    async fn read_rot<S: RotationStore>(store: &S, vault: &VaultRef) -> Option<Rotation> {
        store.pending_rotation(vault).await.unwrap()
    }
    async fn read_gen<S: GeneratorHistoryStore>(store: &S) -> Vec<GeneratorHistoryEntry> {
        store.generated_history(100, None).await.unwrap()
    }
    async fn read_travel<S: TravelStore>(store: &S) -> TravelModeState {
        store.travel_state().await.unwrap()
    }

    #[tokio::test]
    async fn memory_trust_satisfies_all_sub_traits_and_blanket_trust_store() {
        let store = MemoryTrust::default();
        assert_trust_store(&store);

        let vault = VaultRef::parse(
            "at:space/did:plc:aaaaaaaaaaaaaaaaaaaaaaaa/academy.rawkode.dern.vault/v",
        )
        .unwrap();
        let vk = MlDsaKey::generate().verifying_key();
        PinStore::pin_root(&store, "did:a", &vk).await.unwrap();
        assert_eq!(read_pin(&store, "did:a").await, Some(vk));

        RollbackStore::remember_revocations(
            &store,
            "did:a",
            &BTreeSet::from([DeviceId("d".into())]),
        )
        .await
        .unwrap();
        assert_eq!(read_marks(&store, &vault).await, 0);

        VaultCacheStore::remember_vault(&store, &vault)
            .await
            .unwrap();
        assert_eq!(read_known(&store).await, vec![vault.clone()]);
        assert_eq!(read_outbox(&store).await, Vec::new());
        assert!(read_rot(&store, &vault).await.is_none());

        GeneratorHistoryStore::record_generated(
            &store,
            &GeneratorHistoryEntry::new(
                "g1",
                GeneratedKind::Password,
                zeroize::Zeroizing::new("secret".into()),
                None,
                90,
            ),
        )
        .await
        .unwrap();
        assert_eq!(read_gen(&store).await.len(), 1);
        assert!(!read_travel(&store).await.enabled);
    }
}
