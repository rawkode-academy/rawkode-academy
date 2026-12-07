//! Turns an untrusted vault snapshot into a verified, decrypted view.
//!
//! This is the heart of Kist's "trust nothing from the network" model. Given
//! every record from every writer's repo, the verified accounts of everyone
//! involved and this device's high-water marks, it:
//!
//! 1. verifies the membership log ([`MembershipLog`]);
//! 2. finds and opens this device's envelopes, accepting only those wrapped
//!    by a member's certified device (and by an owner if wrapped for someone
//!    else);
//! 3. picks the latest valid version of each item: signed by a certified,
//!    unrevoked device of a member who could write during that epoch, stored
//!    in that member's own repo, and encrypted under the current epoch;
//! 4. refuses any item older than one this device has already seen.

use std::collections::BTreeMap;

use crate::cert::VerifiedAccount;
use crate::item::{self, ItemPlaintext};
use crate::keys::LocalIdentity;
use crate::membership::{MembershipLog, Role};
use crate::nsid;
use crate::ports::VaultSnapshot;
use crate::records::{EnvelopeRecord, ItemRecord, MetaRecord};
use crate::vault::{self, VaultKey, VaultRef};
use crate::{Error, Result};

/// One live item.
#[derive(Debug, Clone)]
pub struct ViewItem {
    /// The winning record.
    pub record: ItemRecord,
    /// Its decrypted content.
    pub plaintext: ItemPlaintext,
}

/// A verified, decrypted vault.
#[derive(Debug, Clone)]
pub struct VaultView {
    /// The vault.
    pub vault: VaultRef,
    /// Its decrypted name.
    pub name: String,
    /// Verified membership log.
    pub log: MembershipLog,
    /// Vault keys this device could open, by epoch.
    pub keys: BTreeMap<u64, VaultKey>,
    /// Latest version of every item, deleted ones included, by item id.
    pub latest: BTreeMap<String, ViewItem>,
    /// Envelopes already present, as `(epoch, recipient did, recipient device)`.
    pub envelopes: Vec<(u64, String, Option<String>)>,
    /// Problems that were skipped rather than fatal.
    pub warnings: Vec<String>,
}

impl VaultView {
    /// The current epoch.
    #[must_use]
    pub fn epoch(&self) -> u64 {
        self.log.epoch()
    }

    /// The current epoch's key.
    pub fn current_key(&self) -> Result<&VaultKey> {
        self.keys.get(&self.epoch()).ok_or_else(|| {
            Error::NotAuthorized(format!(
                "no key for epoch {} of {}",
                self.epoch(),
                self.vault
            ))
        })
    }

    /// Live (not deleted) items by name.
    #[must_use]
    pub fn items(&self) -> BTreeMap<&str, &ViewItem> {
        self.latest
            .values()
            .filter(|i| !i.plaintext.deleted)
            .map(|i| (i.plaintext.name.as_str(), i))
            .collect()
    }

    /// Finds a live item by name.
    pub fn item(&self, name: &str) -> Result<&ViewItem> {
        self.items()
            .get(name)
            .copied()
            .ok_or_else(|| Error::NotFound(format!("item {name}")))
    }

    /// High-water marks to persist after accepting this view.
    #[must_use]
    pub fn high_water(&self) -> BTreeMap<String, (u64, [u8; 32])> {
        self.latest
            .iter()
            .map(|(id, i)| (id.clone(), (i.record.version, i.record.digest())))
            .collect()
    }

    /// Whether an envelope already exists for a recipient in an epoch.
    #[must_use]
    pub fn has_envelope(&self, epoch: u64, did: &str, device: Option<&str>) -> bool {
        self.envelopes
            .iter()
            .any(|(e, d, dev)| *e == epoch && d == did && dev.as_deref() == device)
    }
}

/// Everything [`build`] needs besides the snapshot.
#[derive(Debug)]
pub struct ViewContext<'a> {
    /// This device.
    pub me: &'a LocalIdentity,
    /// Verified accounts of every DID in the snapshot.
    pub accounts: &'a BTreeMap<String, VerifiedAccount>,
    /// Highest item versions this device has seen.
    pub item_high_water: &'a BTreeMap<String, (u64, [u8; 32])>,
    /// Highest membership log position this device has seen.
    pub meta_high_water: Option<u64>,
}

struct Parsed {
    metas: Vec<MetaRecord>,
    envelopes: Vec<(String, EnvelopeRecord)>,
    items: Vec<(String, ItemRecord)>,
    warnings: Vec<String>,
}

fn parse(snapshot: &VaultSnapshot) -> Parsed {
    let mut p = Parsed {
        metas: vec![],
        envelopes: vec![],
        items: vec![],
        warnings: vec![],
    };
    for repo in &snapshot.repos {
        for raw in &repo.records {
            let res = match raw.collection.as_str() {
                nsid::META => raw.parse::<MetaRecord>().map(|r| p.metas.push(r)),
                nsid::ENVELOPE => raw
                    .parse::<EnvelopeRecord>()
                    .map(|r| p.envelopes.push((repo.did.clone(), r))),
                nsid::ITEM => raw
                    .parse::<ItemRecord>()
                    .map(|r| p.items.push((repo.did.clone(), r))),
                _ => Ok(()),
            };
            if let Err(e) = res {
                p.warnings
                    .push(format!("{}/{}/{}: {e}", repo.did, raw.collection, raw.rkey));
            }
        }
    }
    p
}

/// Every DID whose account must be verified before [`build`] can run.
#[must_use]
pub fn involved_dids(snapshot: &VaultSnapshot) -> Vec<String> {
    let p = parse(snapshot);
    let mut dids: Vec<String> = snapshot.repos.iter().map(|r| r.did.clone()).collect();
    dids.push(snapshot.vault.authority().to_owned());
    dids.extend(
        p.metas
            .iter()
            .flat_map(|m| m.members.iter().map(|x| x.did.clone())),
    );
    dids.sort();
    dids.dedup();
    dids
}

fn open_keys(
    log: &MembershipLog,
    envelopes: &[(String, EnvelopeRecord)],
    ctx: &ViewContext<'_>,
    warnings: &mut Vec<String>,
) -> BTreeMap<u64, VaultKey> {
    let me = ctx.me;
    let my_device = me.device.id();
    let mut keys = BTreeMap::new();
    for (repo, env) in envelopes {
        if env.recipient_did != me.did || keys.contains_key(&env.epoch) {
            continue;
        }
        let for_device = env.recipient_device.as_ref() == Some(&my_device);
        let for_account = env.recipient_device.is_none() && me.account.is_some();
        if !(for_device || for_account) {
            continue;
        }
        let check = || -> Result<VaultKey> {
            if &env.author.did != repo {
                return Err(Error::Protocol(
                    "envelope stored outside its author's repo".into(),
                ));
            }
            let role = log
                .role_during(&env.author.did, env.epoch)
                .ok_or_else(|| Error::NotAuthorized("envelope author was not a member".into()))?;
            if env.author.did != env.recipient_did && role != Role::Owner {
                return Err(Error::NotAuthorized(
                    "only owners wrap keys for others".into(),
                ));
            }
            let author = ctx
                .accounts
                .get(&env.author.did)
                .ok_or_else(|| Error::NotFound(env.author.did.clone()))?
                .device(&env.author.device)?;
            vault::verify_envelope(env, &author.public.sign)?;
            if for_device {
                vault::open_envelope(env, me.device.opener())
            } else {
                vault::open_envelope(env, me.account()?.account())
            }
        };
        match check() {
            Ok(k) => {
                keys.insert(env.epoch, k);
            }
            Err(e) => warnings.push(format!(
                "envelope from {} for epoch {}: {e}",
                env.author.did, env.epoch
            )),
        }
    }
    keys
}

fn valid_item(
    repo: &str,
    rec: &ItemRecord,
    log: &MembershipLog,
    keys: &BTreeMap<u64, VaultKey>,
    ctx: &ViewContext<'_>,
) -> Result<ItemPlaintext> {
    if rec.author.did != repo {
        return Err(Error::Protocol(
            "item stored outside its author's repo".into(),
        ));
    }
    if rec.epoch != log.epoch() {
        return Err(Error::Protocol(format!(
            "item is from stale epoch {}",
            rec.epoch
        )));
    }
    if !log
        .role_during(&rec.author.did, rec.epoch)
        .is_some_and(Role::can_write)
    {
        return Err(Error::NotAuthorized(format!(
            "{} may not write items",
            rec.author.did
        )));
    }
    let author = ctx
        .accounts
        .get(&rec.author.did)
        .ok_or_else(|| Error::NotFound(rec.author.did.clone()))?
        .device(&rec.author.device)?;
    item::verify(rec, &author.public.sign)?;
    let key = keys
        .get(&rec.epoch)
        .ok_or_else(|| Error::NotAuthorized(format!("no key for epoch {}", rec.epoch)))?;
    item::open(rec, key)
}

/// Builds a verified view of a vault. See the module docs for the rules.
pub fn build(snapshot: &VaultSnapshot, ctx: &ViewContext<'_>) -> Result<VaultView> {
    let Parsed {
        metas,
        envelopes,
        items,
        mut warnings,
    } = parse(snapshot);
    let vault = snapshot.vault.clone();

    let log = MembershipLog::verify(&vault, metas, ctx.accounts)?;
    if ctx.meta_high_water.is_some_and(|hw| log.head().seq < hw) {
        return Err(Error::Rollback(format!("membership log of {vault}")));
    }
    let keys = open_keys(&log, &envelopes, ctx, &mut warnings);
    if !keys.contains_key(&log.epoch()) {
        return Err(Error::NotAuthorized(format!(
            "this device has no key for epoch {} of {vault}",
            log.epoch()
        )));
    }
    let name = log.name(&keys[&log.epoch()])?;

    let mut latest: BTreeMap<String, ViewItem> = BTreeMap::new();
    for (repo, rec) in items {
        // Older epochs are history; newer ones belong to a rotation that has
        // not been activated yet. Neither is live.
        if rec.epoch != log.epoch() {
            continue;
        }
        match valid_item(&repo, &rec, &log, &keys, ctx) {
            Ok(plaintext) => {
                let replace = latest.get(&rec.item_id).is_none_or(|cur| {
                    (rec.version, rec.digest()) > (cur.record.version, cur.record.digest())
                });
                if let Some(cur) = latest.get(&rec.item_id)
                    && cur.record.version == rec.version
                    && cur.record.digest() != rec.digest()
                {
                    warnings.push(format!(
                        "item {} has conflicting version {}",
                        rec.item_id, rec.version
                    ));
                }
                if replace {
                    latest.insert(
                        rec.item_id.clone(),
                        ViewItem {
                            record: rec,
                            plaintext,
                        },
                    );
                }
            }
            Err(e) => warnings.push(format!(
                "item {} v{} from {repo}: {e}",
                rec.item_id, rec.version
            )),
        }
    }

    for (id, (version, digest)) in ctx.item_high_water {
        match latest.get(id) {
            None => return Err(Error::Rollback(format!("item {id} disappeared"))),
            Some(cur) if cur.record.version < *version => {
                return Err(Error::Rollback(format!(
                    "item {id} went back from v{version} to v{}",
                    cur.record.version
                )));
            }
            Some(cur) if cur.record.version == *version && cur.record.digest() != *digest => {
                return Err(Error::Rollback(format!(
                    "item {id} v{version} was replaced"
                )));
            }
            Some(_) => {}
        }
    }

    let envelopes = envelopes
        .iter()
        .map(|(_, e)| {
            (
                e.epoch,
                e.recipient_did.clone(),
                e.recipient_device.as_ref().map(|d| d.0.clone()),
            )
        })
        .collect();

    Ok(VaultView {
        vault,
        name,
        log,
        keys,
        latest,
        envelopes,
        warnings,
    })
}
