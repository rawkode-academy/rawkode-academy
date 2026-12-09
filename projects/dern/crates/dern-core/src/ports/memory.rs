//! In-memory port implementations that model the PDS's access rules, for
//! tests and for exercising the engine without a network.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;

use super::{
    Directory, GENERATOR_HISTORY_TTL_SECS, GeneratorHistoryEntry, IndexedItemMeta, ItemIndexFilter,
    ItemMark, PairingMailbox, PendingWrite, Publisher, RecordPrecondition, RepoDelta, RepoSnapshot,
    SpacePolicy, SyncCursor, TrustStore, UploadedBlob, VaultSnapshot, VaultTransport,
};
use crate::cert::AccountRecords;
use crate::crypto::VerifyingKey;
use crate::encoding::{hex, sha256};
use crate::membership::Role;
use crate::nsid;
use crate::pairing::PairingPost;
use crate::records::{DeviceRecord, RawRecord, RevocationRecord, RootRecord, RootRotationRecord};
use crate::rotation::Rotation;
use crate::travel::TravelModeState;
use crate::vault::VaultRef;
use crate::{Error, Result};

const MAX_MEMORY_BLOB_BYTES: usize = 64 * 1024 * 1024;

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

#[derive(Default)]
struct World {
    handles: BTreeMap<String, String>,
    public: BTreeMap<String, AccountRecords>,
    spaces: BTreeMap<VaultRef, Space>,
    blobs: BTreeMap<(String, String), Vec<u8>>,
    next_skey: u64,
    leaky: bool,
    /// Repo sync fetches performed so far (full or incremental).
    listings: u64,
    /// Full repo scans performed so far (excluding incremental deltas).
    full_listings: u64,
    /// Incremental delta fetches performed so far.
    delta_fetches: u64,
    /// Accounts whose records are refused, as if their host were down.
    unreachable: bool,
    /// Pairing mailboxes by (account, session).
    pairing: BTreeMap<(String, String), Vec<PairingPost>>,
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

    /// Mutates an account's published records, as a malicious PDS might.
    pub fn tamper_account(&self, did: &str, f: impl FnOnce(&mut AccountRecords)) {
        let mut w = self.world.lock().expect("lock");
        f(w.public.entry(did.into()).or_default());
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

    async fn account_records(&self, did: &str) -> Result<AccountRecords> {
        self.reachable()?;
        Ok(self
            .with(|w| w.public.get(did).cloned())
            .unwrap_or_default())
    }
}

#[async_trait]
impl Publisher for MemoryClient {
    fn did(&self) -> &str {
        &self.did
    }

    async fn publish_root(&self, record: &RootRecord) -> Result<()> {
        self.with(|w| w.public.entry(self.did.clone()).or_default().root = Some(record.clone()));
        Ok(())
    }

    async fn publish_root_rotation(&self, record: &RootRotationRecord) -> Result<()> {
        self.with(|w| {
            let acct = w.public.entry(self.did.clone()).or_default();
            acct.root_rotations.retain(|r| r.seq != record.seq);
            acct.root_rotations.push(record.clone());
            acct.root_rotations.sort_by_key(|r| r.seq);
        });
        Ok(())
    }

    async fn publish_device(&self, record: &DeviceRecord) -> Result<()> {
        self.with(|w| {
            let acct = w.public.entry(self.did.clone()).or_default();
            acct.devices.retain(|d| d.device_id != record.device_id);
            acct.devices.push(record.clone());
        });
        Ok(())
    }

    async fn publish_revocation(&self, record: &RevocationRecord) -> Result<()> {
        self.with(|w| {
            w.public
                .entry(self.did.clone())
                .or_default()
                .revocations
                .push(record.clone());
        });
        Ok(())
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
        cursor: Option<&SyncCursor>,
    ) -> Result<RepoDelta> {
        self.reachable()?;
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

            let records: Vec<RawRecord> = space
                .repos
                .get(repo_did)
                .map(|recs| {
                    recs.iter()
                        .map(|((collection, rkey), value)| RawRecord {
                            collection: collection.clone(),
                            rkey: rkey.clone(),
                            value: value.clone(),
                        })
                        .collect()
                })
                .unwrap_or_default();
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
    pins: BTreeMap<String, VerifyingKey>,
    items: BTreeMap<VaultRef, BTreeMap<String, ItemMark>>,
    metas: BTreeMap<VaultRef, (u64, [u8; 32])>,
    revoked: BTreeMap<String, BTreeSet<crate::keys::DeviceId>>,
    cache: BTreeMap<VaultRef, VaultSnapshot>,
    accounts: BTreeMap<String, AccountRecords>,
    known: BTreeSet<VaultRef>,
    rotations: BTreeMap<VaultRef, Rotation>,
    item_index: BTreeMap<(VaultRef, String), IndexedItemMeta>,
    outbox: Vec<PendingWrite>,
    sync_cursors: BTreeMap<(VaultRef, String), SyncCursor>,
    generator_history: Vec<(u64, GeneratorHistoryEntry)>,
    gen_seq: u64,
    travel_state: TravelModeState,
}

/// An in-memory [`TrustStore`].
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

#[async_trait]
impl TrustStore for MemoryTrust {
    async fn pinned_root(&self, did: &str) -> Result<Option<VerifyingKey>> {
        Ok(self.state.lock().expect("lock").pins.get(did).cloned())
    }

    async fn pin_root(&self, did: &str, key: &VerifyingKey) -> Result<()> {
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

    async fn set_pinned_root(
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

    async fn item_high_water(&self, vault: &VaultRef) -> Result<BTreeMap<String, ItemMark>> {
        Ok(self
            .state
            .lock()
            .expect("lock")
            .items
            .get(vault)
            .cloned()
            .unwrap_or_default())
    }

    async fn set_item_high_water(
        &self,
        vault: &VaultRef,
        marks: &BTreeMap<String, ItemMark>,
    ) -> Result<()> {
        self.state
            .lock()
            .expect("lock")
            .items
            .insert(vault.clone(), marks.clone());
        Ok(())
    }

    async fn meta_high_water(&self, vault: &VaultRef) -> Result<Option<(u64, [u8; 32])>> {
        Ok(self.state.lock().expect("lock").metas.get(vault).copied())
    }

    async fn set_meta_high_water(&self, vault: &VaultRef, head: (u64, [u8; 32])) -> Result<()> {
        self.state
            .lock()
            .expect("lock")
            .metas
            .insert(vault.clone(), head);
        Ok(())
    }

    async fn revocations(&self, did: &str) -> Result<BTreeSet<crate::keys::DeviceId>> {
        Ok(self
            .state
            .lock()
            .expect("lock")
            .revoked
            .get(did)
            .cloned()
            .unwrap_or_default())
    }

    async fn remember_revocations(
        &self,
        did: &str,
        devices: &BTreeSet<crate::keys::DeviceId>,
    ) -> Result<()> {
        self.state
            .lock()
            .expect("lock")
            .revoked
            .entry(did.into())
            .or_default()
            .extend(devices.iter().cloned());
        Ok(())
    }

    async fn cache_snapshot(&self, snapshot: &VaultSnapshot) -> Result<()> {
        self.state
            .lock()
            .expect("lock")
            .cache
            .insert(snapshot.vault.clone(), snapshot.clone());
        Ok(())
    }

    async fn cached_snapshot(&self, vault: &VaultRef) -> Result<Option<VaultSnapshot>> {
        Ok(self.state.lock().expect("lock").cache.get(vault).cloned())
    }

    async fn cache_account(&self, did: &str, records: &AccountRecords) -> Result<()> {
        self.state
            .lock()
            .expect("lock")
            .accounts
            .insert(did.into(), records.clone());
        Ok(())
    }

    async fn cached_account(&self, did: &str) -> Result<Option<AccountRecords>> {
        Ok(self.state.lock().expect("lock").accounts.get(did).cloned())
    }

    async fn remember_vault(&self, vault: &VaultRef) -> Result<()> {
        self.state.lock().expect("lock").known.insert(vault.clone());
        Ok(())
    }

    async fn known_vaults(&self) -> Result<Vec<VaultRef>> {
        Ok(self
            .state
            .lock()
            .expect("lock")
            .known
            .iter()
            .cloned()
            .collect())
    }

    async fn save_rotation(&self, vault: &VaultRef, rotation: &Rotation) -> Result<()> {
        let mut guard = self.state.lock().expect("lock");
        if rotation.plan_ref().is_none() {
            guard.rotations.remove(vault);
        } else {
            guard.rotations.insert(vault.clone(), rotation.clone());
        }
        Ok(())
    }

    async fn pending_rotation(&self, vault: &VaultRef) -> Result<Option<Rotation>> {
        Ok(self
            .state
            .lock()
            .expect("lock")
            .rotations
            .get(vault)
            .cloned())
    }

    async fn clear_rotation(&self, vault: &VaultRef) -> Result<()> {
        self.state.lock().expect("lock").rotations.remove(vault);
        Ok(())
    }

    async fn upsert_item_index(&self, vault: &VaultRef, items: &[IndexedItemMeta]) -> Result<()> {
        let mut guard = self.state.lock().expect("lock");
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

    async fn remove_item_index(&self, vault: &VaultRef, item_id: &str) -> Result<()> {
        self.state
            .lock()
            .expect("lock")
            .item_index
            .remove(&(vault.clone(), item_id.to_owned()));
        Ok(())
    }

    async fn query_item_index(&self, filter: &ItemIndexFilter) -> Result<Vec<IndexedItemMeta>> {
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
        Ok(out)
    }

    async fn search_item_index(
        &self,
        vault: Option<&VaultRef>,
        query: &str,
        include_archived: bool,
        include_trashed: bool,
    ) -> Result<Vec<IndexedItemMeta>> {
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
        Ok(out)
    }

    async fn enqueue_write(&self, entry: &PendingWrite) -> Result<()> {
        let mut guard = self.state.lock().expect("lock");
        if let Some(pos) = guard.outbox.iter().position(|w| w.id == entry.id) {
            guard.outbox[pos] = entry.clone();
        } else {
            guard.outbox.push(entry.clone());
        }
        Ok(())
    }

    async fn pending_writes(&self, vault: Option<&VaultRef>) -> Result<Vec<PendingWrite>> {
        let guard = self.state.lock().expect("lock");
        Ok(guard
            .outbox
            .iter()
            .filter(|w| !w.synced && vault.is_none_or(|v| &w.vault == v))
            .cloned()
            .collect())
    }

    async fn mark_write_synced(&self, id: &str) -> Result<()> {
        let mut guard = self.state.lock().expect("lock");
        if let Some(w) = guard.outbox.iter_mut().find(|w| w.id == id) {
            w.synced = true;
            w.conflict = None;
        }
        Ok(())
    }

    async fn drop_pending_write(&self, id: &str) -> Result<()> {
        self.state
            .lock()
            .expect("lock")
            .outbox
            .retain(|w| w.id != id);
        Ok(())
    }

    async fn save_sync_cursor(&self, cursor: &SyncCursor) -> Result<()> {
        self.state.lock().expect("lock").sync_cursors.insert(
            (cursor.vault.clone(), cursor.repo_did.clone()),
            cursor.clone(),
        );
        Ok(())
    }

    async fn sync_cursor(&self, vault: &VaultRef, repo_did: &str) -> Result<Option<SyncCursor>> {
        Ok(self
            .state
            .lock()
            .expect("lock")
            .sync_cursors
            .get(&(vault.clone(), repo_did.to_owned()))
            .cloned())
    }

    async fn record_generated(&self, entry: &GeneratorHistoryEntry) -> Result<()> {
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
        Ok(())
    }

    async fn generated_history(
        &self,
        now: u64,
        limit: Option<usize>,
    ) -> Result<Vec<GeneratorHistoryEntry>> {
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
        Ok(sorted.into_iter().map(|(_, e)| e).collect())
    }

    async fn prune_generated_history(&self, cutoff_unix_secs: u64) -> Result<usize> {
        let mut guard = self.state.lock().expect("lock");
        let before = guard.generator_history.len();
        guard
            .generator_history
            .retain(|(_, e)| e.created_at >= cutoff_unix_secs);
        Ok(before - guard.generator_history.len())
    }

    async fn clear_generated_history(&self) -> Result<()> {
        self.state.lock().expect("lock").generator_history.clear();
        Ok(())
    }

    async fn travel_state(&self) -> Result<TravelModeState> {
        Ok(self.state.lock().expect("lock").travel_state.clone())
    }

    async fn save_travel_state(&self, state: &TravelModeState) -> Result<()> {
        self.state.lock().expect("lock").travel_state = state.clone();
        Ok(())
    }

    async fn purge_vault_data(&self, vault: &VaultRef) -> Result<()> {
        let mut guard = self.state.lock().expect("lock");
        guard.cache.remove(vault);
        guard.rotations.remove(vault);
        guard.item_index.retain(|(v, _), _| v != vault);
        guard.outbox.retain(|w| &w.vault != vault);
        guard.sync_cursors.retain(|(v, _), _| v != vault);
        Ok(())
    }

    async fn enable_travel_mode_and_purge(&self, state: &TravelModeState) -> Result<Vec<VaultRef>> {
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
        Ok(purged.into_iter().collect())
    }
}
