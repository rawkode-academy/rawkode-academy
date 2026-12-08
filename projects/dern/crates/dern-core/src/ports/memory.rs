//! In-memory port implementations that model the PDS's access rules, for
//! tests and for exercising the engine without a network.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;

use super::{
    Directory, ItemMark, PairingMailbox, Publisher, RepoSnapshot, SpacePolicy, TrustStore,
    VaultSnapshot, VaultTransport,
};
use crate::cert::AccountRecords;
use crate::crypto::VerifyingKey;
use crate::membership::Role;
use crate::nsid;
use crate::pairing::PairingPost;
use crate::records::{DeviceRecord, RawRecord, RevocationRecord, RootRecord};
use crate::vault::VaultRef;
use crate::{Error, Result};

#[derive(Default)]
struct Space {
    policy: Option<SpacePolicy>,
    members: BTreeMap<String, Role>,
    repos: BTreeMap<String, BTreeMap<(String, String), serde_json::Value>>,
    removed: std::collections::BTreeSet<String>,
}

#[derive(Default)]
struct World {
    handles: BTreeMap<String, String>,
    public: BTreeMap<String, AccountRecords>,
    spaces: BTreeMap<VaultRef, Space>,
    next_skey: u64,
    leaky: bool,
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

    /// Mutates a record in place, as a malicious PDS might.
    pub fn tamper(
        &self,
        vault: &VaultRef,
        repo: &str,
        f: impl FnOnce(&mut BTreeMap<(String, String), serde_json::Value>),
    ) {
        let mut w = self.world.lock().expect("lock");
        if let Some(r) = w.spaces.get_mut(vault).and_then(|s| s.repos.get_mut(repo)) {
            f(r);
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

#[async_trait]
impl Directory for MemoryClient {
    async fn resolve_handle(&self, handle: &str) -> Result<String> {
        self.with(|w| w.handles.get(handle).cloned())
            .ok_or_else(|| Error::NotFound(format!("handle {handle}")))
    }

    async fn account_records(&self, did: &str) -> Result<AccountRecords> {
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
        Ok(self.with(|w| {
            w.spaces
                .iter()
                .filter(|(v, s)| v.authority() == self.did || s.repos.contains_key(&self.did))
                .map(|(v, _)| v.clone())
                .collect()
        }))
    }

    async fn put_members(&self, vault: &VaultRef, members: &BTreeMap<String, Role>) -> Result<()> {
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
        self.with(|w| {
            let space = w
                .spaces
                .get_mut(vault)
                .ok_or_else(|| Error::NotFound(vault.to_string()))?;
            let may_write = w.leaky
                || vault.authority() == self.did
                || space.members.get(&self.did).is_some_and(|r| r.can_write());
            if !may_write {
                return Err(Error::NotAuthorized(format!(
                    "{} may not write to {vault}",
                    self.did
                )));
            }
            space.repos.entry(self.did.clone()).or_default().insert(
                (record.collection.clone(), record.rkey.clone()),
                record.value.clone(),
            );
            Ok(())
        })
    }

    async fn snapshot(&self, vault: &VaultRef) -> Result<VaultSnapshot> {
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
            let repos = space
                .repos
                .iter()
                .filter(|(did, _)| leaky || !space.removed.contains(*did))
                .map(|(did, recs)| RepoSnapshot {
                    did: did.clone(),
                    records: recs
                        .iter()
                        .map(|((collection, rkey), value)| RawRecord {
                            collection: collection.clone(),
                            rkey: rkey.clone(),
                            value: value.clone(),
                        })
                        .collect(),
                })
                .collect();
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
    revoked: BTreeMap<String, std::collections::BTreeSet<crate::keys::DeviceId>>,
    cache: BTreeMap<VaultRef, VaultSnapshot>,
    known: std::collections::BTreeSet<VaultRef>,
}

/// An in-memory [`TrustStore`].
#[derive(Clone, Default)]
pub struct MemoryTrust {
    state: Arc<Mutex<TrustState>>,
}

#[async_trait]
impl TrustStore for MemoryTrust {
    async fn pinned_root(&self, did: &str) -> Result<Option<VerifyingKey>> {
        Ok(self.state.lock().expect("lock").pins.get(did).cloned())
    }

    async fn pin_root(&self, did: &str, key: &VerifyingKey) -> Result<()> {
        self.state
            .lock()
            .expect("lock")
            .pins
            .insert(did.into(), key.clone());
        Ok(())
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

    async fn revocations(
        &self,
        did: &str,
    ) -> Result<std::collections::BTreeSet<crate::keys::DeviceId>> {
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
        devices: &std::collections::BTreeSet<crate::keys::DeviceId>,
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
}
