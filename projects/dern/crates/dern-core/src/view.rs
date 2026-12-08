//! Turns an untrusted vault snapshot into a verified, decrypted view.
//!
//! This is the heart of Dern's "trust nothing from the network" model. Given
//! every record from every writer's repo, the verified accounts of those
//! writers and this device's high-water marks, it:
//!
//! 1. verifies the membership log ([`MembershipLog`]), dropping invalid
//!    entries and refusing forks and rollbacks of the head it saw before;
//! 2. verifies every envelope: wrapped by an active, certified device of a
//!    member (an owner, if wrapped for someone else), stored in the wrapper's
//!    own repo; and opens this device's;
//! 3. verifies each item's version chain: every version is signed by a
//!    certified device of a member who could write during its epoch, stored in
//!    that member's repo, numbered one past its predecessor and pointing at
//!    its digest;
//! 4. picks the newest version encrypted under the current epoch, written by
//!    an active device (or by a since-revoked one, if this device already
//!    accepted exactly that version); config items only from owners;
//! 5. refuses any item older than one this device has already accepted.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use crate::cert::{VerifiedAccount, VerifiedDevice};
use crate::item::{self, CONFIG_ITEM_ID, CONTACTS_ITEM_ID, ItemPlaintext, ItemType};
use crate::keys::{DeviceId, LocalIdentity};
use crate::membership::{MembershipLog, Role};
use crate::nsid;
use crate::ports::{ItemMark, VaultSnapshot};
use crate::records::{EnvelopeRecord, ItemRecord, MetaRecord};
use crate::vault::{self, VaultKey, VaultRef};
use crate::{Error, Result};

/// Item versions above this are refused, so a version can never overflow.
pub const MAX_VERSION: u64 = 1 << 48;

/// One live item.
#[derive(Debug, Clone)]
pub struct ViewItem {
    /// The winning record.
    pub record: ItemRecord,
    /// Its decrypted content.
    pub plaintext: ItemPlaintext,
}

/// A revoked device that still holds access to or authored items in the
/// current epoch, indicating the vault key should be rotated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevocationAlert {
    /// Account whose device was revoked.
    pub did: String,
    /// Revoked device identifier.
    pub device: DeviceId,
    /// Why this alert was raised.
    pub reason: String,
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
    /// Verified envelopes, as `(epoch, recipient did, recipient device)`.
    pub envelopes: Vec<EnvelopeEntry>,
    /// Members whose time-limited grant has expired (`expires_at <= now`),
    /// mapped to their expiry timestamp in Unix seconds.
    pub expired_grants: BTreeMap<String, u64>,
    /// Member devices revoked since current epoch creation that still hold a
    /// current-epoch envelope or authored a current-epoch record.
    pub revocation_alerts: Vec<RevocationAlert>,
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

    fn is_owner_authored(&self, item: &ViewItem) -> bool {
        self.log
            .role_during(&item.record.author.did, item.record.epoch)
            == Some(Role::Owner)
    }

    fn outranks(&self, candidate: &ViewItem, existing: &ViewItem) -> bool {
        (
            self.is_owner_authored(candidate),
            Reverse(candidate.record.item_id.as_str()),
        ) > (
            self.is_owner_authored(existing),
            Reverse(existing.record.item_id.as_str()),
        )
    }

    /// Live (not deleted) items by name, internal config and contacts excluded.
    ///
    /// On name collisions, owner-authored items beat writer-authored ones,
    /// breaking ties by lowest `item_id`.
    #[must_use]
    pub fn items(&self) -> BTreeMap<&str, &ViewItem> {
        let mut chosen: BTreeMap<&str, &ViewItem> = BTreeMap::new();
        for item in self.latest.values().filter(|i| {
            !i.plaintext.deleted
                && !matches!(
                    i.plaintext.kind.as_str(),
                    ItemType::CONFIG | ItemType::CONTACTS
                )
        }) {
            let name = item.plaintext.name.as_str();
            if chosen
                .get(name)
                .is_none_or(|existing| self.outranks(item, existing))
            {
                chosen.insert(name, item);
            }
        }
        chosen
    }

    /// Finds the active vault config item, preferring the canonical
    /// [`CONFIG_ITEM_ID`] and then owner-authored / lowest `item_id`.
    #[must_use]
    pub fn config_item(&self) -> Option<&ViewItem> {
        self.latest
            .values()
            .filter(|i| {
                !i.plaintext.deleted
                    && i.plaintext.kind.as_str() == ItemType::CONFIG
                    && self.is_owner_authored(i)
            })
            .max_by_key(|i| {
                (
                    i.record.item_id == CONFIG_ITEM_ID,
                    Reverse(i.record.item_id.as_str()),
                )
            })
    }

    /// Finds the active synced contacts item (for the owner's personal vault).
    #[must_use]
    pub fn contacts_item(&self) -> Option<&ViewItem> {
        self.latest
            .values()
            .filter(|i| {
                !i.plaintext.deleted
                    && i.plaintext.kind.as_str() == ItemType::CONTACTS
                    && self.is_owner_authored(i)
            })
            .max_by_key(|i| {
                (
                    i.record.item_id == CONTACTS_ITEM_ID,
                    Reverse(i.record.item_id.as_str()),
                )
            })
    }

    /// Finds a live item by name.
    pub fn item(&self, name: &str) -> Result<&ViewItem> {
        self.items()
            .get(name)
            .copied()
            .ok_or_else(|| Error::NotFound(format!("item {name}")))
    }

    /// High-water marks to persist after accepting this view: `previous`,
    /// raised by every item seen now.
    #[must_use]
    pub fn high_water(&self, previous: &BTreeMap<String, ItemMark>) -> BTreeMap<String, ItemMark> {
        let mut marks = previous.clone();
        marks.extend(self.latest.iter().map(|(id, i)| {
            (
                id.clone(),
                ItemMark {
                    version: i.record.version,
                    epoch: i.record.epoch,
                    digest: i.record.digest(),
                },
            )
        }));
        marks
    }

    /// Whether a verified envelope exists for a recipient in an epoch.
    #[must_use]
    pub fn has_envelope(&self, epoch: u64, did: &str, device: Option<&str>) -> bool {
        self.envelopes
            .iter()
            .any(|(e, d, dev)| *e == epoch && d == did && dev.as_deref() == device)
    }
}

/// A verified envelope: `(epoch, recipient did, recipient device)`.
pub type EnvelopeEntry = (u64, String, Option<String>);

/// Everything [`build`] needs besides the snapshot.
#[derive(Debug)]
pub struct ViewContext<'a> {
    /// This device.
    pub me: &'a LocalIdentity,
    /// Verified accounts of every repo in the snapshot and the authority.
    pub accounts: &'a BTreeMap<String, VerifiedAccount>,
    /// Newest item versions this device has accepted.
    pub item_high_water: &'a BTreeMap<String, ItemMark>,
    /// Membership log head this device has accepted.
    pub meta_high_water: Option<(u64, [u8; 32])>,
    /// Current wall-clock time in Unix seconds, for checking grant expiry.
    pub now: u64,
}

struct Parsed {
    metas: Vec<(String, MetaRecord)>,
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
                nsid::META => raw
                    .parse::<MetaRecord>()
                    .map(|r| p.metas.push((repo.did.clone(), r))),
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

/// The accounts [`build`] needs: every repo in the snapshot, and the space
/// authority. Members named only inside records are never fetched here, so a
/// writer cannot make readers contact arbitrary hosts.
#[must_use]
pub fn involved_dids(snapshot: &VaultSnapshot) -> Vec<String> {
    let mut dids: Vec<String> = snapshot.repos.iter().map(|r| r.did.clone()).collect();
    dids.push(snapshot.vault.authority().to_owned());
    dids.sort();
    dids.dedup();
    dids
}

/// A certified device, revoked or not, and whether it is still active.
fn certified_device<'a>(
    accounts: &'a BTreeMap<String, VerifiedAccount>,
    did: &str,
    device: &DeviceId,
) -> Result<(&'a VerifiedDevice, bool)> {
    let account = accounts
        .get(did)
        .ok_or_else(|| Error::NotFound(format!("account {did}")))?;
    match account.device(device) {
        Ok(d) => Ok((d, true)),
        Err(e) => account.any_device(device).map(|d| (d, false)).ok_or(e),
    }
}

fn verify_envelope(
    repo: &str,
    env: &EnvelopeRecord,
    log: &MembershipLog,
    ctx: &ViewContext<'_>,
) -> Result<bool> {
    if env.author.did != repo {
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
    let (author, active) = certified_device(ctx.accounts, &env.author.did, &env.author.device)?;
    vault::verify_envelope(env, &author.public.sign)?;
    Ok(active)
}

fn push_revocation_alert(
    alerts: &mut Vec<RevocationAlert>,
    seen: &mut BTreeSet<(String, DeviceId)>,
    did: String,
    device: DeviceId,
    reason: &str,
) {
    if seen.insert((did.clone(), device.clone())) {
        alerts.push(RevocationAlert {
            did,
            device,
            reason: reason.to_owned(),
        });
    }
}

fn open_envelopes(
    log: &MembershipLog,
    envelopes: &[(String, EnvelopeRecord)],
    ctx: &ViewContext<'_>,
    alerts: &mut Vec<RevocationAlert>,
    alert_seen: &mut BTreeSet<(String, DeviceId)>,
    warnings: &mut Vec<String>,
) -> (BTreeMap<u64, VaultKey>, Vec<EnvelopeEntry>) {
    let me = ctx.me;
    let my_device = me.device.id();
    let current_epoch = log.epoch();
    let current_members = log.members();
    let mut keys = BTreeMap::new();
    let mut verified = Vec::new();
    for (repo, env) in envelopes {
        let active = match verify_envelope(repo, env, log, ctx) {
            Ok(active) => active,
            Err(e) => {
                warnings.push(format!(
                    "envelope from {} for epoch {}: {e}",
                    env.author.did, env.epoch
                ));
                continue;
            }
        };
        if env.epoch == current_epoch {
            if !active && current_members.contains_key(&env.author.did) {
                push_revocation_alert(
                    alerts,
                    alert_seen,
                    env.author.did.clone(),
                    env.author.device.clone(),
                    "signed current-epoch envelope before revocation",
                );
            }
            if let Some(rec_dev) = &env.recipient_device
                && current_members.contains_key(&env.recipient_did)
                && ctx
                    .accounts
                    .get(&env.recipient_did)
                    .is_some_and(|a| a.revoked.contains(rec_dev))
            {
                push_revocation_alert(
                    alerts,
                    alert_seen,
                    env.recipient_did.clone(),
                    rec_dev.clone(),
                    "holds current-epoch envelope after revocation",
                );
            }
        }
        // An envelope from a since-revoked device does not count as
        // delivered, so an owner wraps the key again from an active device.
        if active {
            verified.push((
                env.epoch,
                env.recipient_did.clone(),
                env.recipient_device.as_ref().map(|d| d.0.clone()),
            ));
        }
        if env.recipient_did != me.did || keys.contains_key(&env.epoch) {
            continue;
        }
        let opened = if env.recipient_device.as_ref() == Some(&my_device) {
            Some(vault::open_envelope(env, me.device.opener()))
        } else if env.recipient_device.is_none() {
            me.account
                .as_ref()
                .map(|a| vault::open_envelope(env, a.account()))
        } else {
            None
        };
        match opened {
            // Verify the unwrapped key matches the membership log's encrypted
            // vault name for ALL envelopes, not only revoked ones, so a rogue
            // member cannot plant a bogus key first.
            Some(Ok(k)) if !log.encrypted_under(env.epoch, &k) => {
                warnings.push(format!(
                    "envelope for epoch {} from {} does not match the log",
                    env.epoch, env.author.did
                ));
            }
            Some(Ok(k)) => {
                keys.insert(env.epoch, k);
            }
            Some(Err(e)) => warnings.push(format!("envelope for epoch {}: {e}", env.epoch)),
            None => {}
        }
    }
    (keys, verified)
}

/// An item version whose signature and authorship check out.
struct Authentic<'a> {
    repo: &'a str,
    rec: &'a ItemRecord,
    digest: [u8; 32],
    active: bool,
}

fn authenticate<'a>(
    repo: &'a str,
    rec: &'a ItemRecord,
    log: &MembershipLog,
    accounts: &BTreeMap<String, VerifiedAccount>,
    mark: Option<&ItemMark>,
) -> Result<Authentic<'a>> {
    if rec.author.did != repo {
        return Err(Error::Protocol("stored outside its author's repo".into()));
    }
    if rec.version == 0 || rec.version > MAX_VERSION {
        return Err(Error::Protocol(format!(
            "version {} out of range",
            rec.version
        )));
    }
    if !log
        .role_during(&rec.author.did, rec.epoch)
        .is_some_and(Role::can_write)
    {
        return Err(Error::NotAuthorized(format!(
            "{} could not write in epoch {}",
            rec.author.did, rec.epoch
        )));
    }
    let account = accounts
        .get(&rec.author.did)
        .ok_or_else(|| Error::NotFound(format!("account {}", rec.author.did)))?;
    let device = account
        .any_device(&rec.author.device)
        .ok_or_else(|| Error::NotFound(format!("device {}", rec.author.device)))?;
    item::verify(rec, &device.public.sign)?;
    let digest = rec.digest();
    if let Some(exp) = log.expiry_during(&rec.author.did, rec.epoch) {
        let already_accepted = mark.is_some_and(|m| m.version == rec.version && m.digest == digest);
        if !already_accepted {
            match rec.created_at {
                Some(ts) if ts >= exp => {
                    return Err(Error::NotAuthorized(format!(
                        "{} wrote item {} after grant expired at {exp}",
                        rec.author.did, rec.item_id
                    )));
                }
                None => {
                    return Err(Error::NotAuthorized(format!(
                        "{} wrote item {} without createdAt under a timed grant",
                        rec.author.did, rec.item_id
                    )));
                }
                Some(_) => {}
            }
        }
    }
    Ok(Authentic {
        repo,
        rec,
        digest,
        active: account.devices.contains_key(&rec.author.device),
    })
}

fn validate_item_plaintext(
    a: &Authentic<'_>,
    plaintext: &ItemPlaintext,
    is_owner: bool,
    warnings: &mut Vec<String>,
) -> bool {
    if matches!(
        plaintext.kind.as_str(),
        ItemType::CONFIG | ItemType::CONTACTS
    ) && !is_owner
    {
        warnings.push(format!(
            "{} from non-owner {} ignored",
            plaintext.kind.as_str(),
            a.rec.author.did
        ));
        return false;
    }
    if a.rec.item_id == CONFIG_ITEM_ID
        && !plaintext.deleted
        && plaintext.kind.as_str() != ItemType::CONFIG
    {
        warnings.push(format!(
            "reserved config id {} has unexpected type {}",
            a.rec.item_id, plaintext.kind
        ));
        return false;
    }
    if a.rec.item_id == CONTACTS_ITEM_ID
        && !plaintext.deleted
        && plaintext.kind.as_str() != ItemType::CONTACTS
    {
        warnings.push(format!(
            "reserved contacts id {} has unexpected type {}",
            a.rec.item_id, plaintext.kind
        ));
        return false;
    }
    if plaintext.name.starts_with('.')
        && !matches!(
            plaintext.kind.as_str(),
            ItemType::CONFIG | ItemType::CONTACTS
        )
        && !is_owner
    {
        warnings.push(format!(
            "item {} from non-owner {} uses reserved '.' name",
            a.rec.item_id, a.rec.author.did
        ));
        return false;
    }
    if plaintext.kind.is_internal()
        && !matches!(
            plaintext.kind.as_str(),
            ItemType::CONFIG | ItemType::LINK | ItemType::CONTACTS
        )
    {
        warnings.push(format!("item {} has unknown internal type", a.rec.item_id));
        return false;
    }
    true
}

/// Picks the live version of one item, or explains why there is none.
fn resolve_item(
    versions: &[Authentic<'_>],
    log: &MembershipLog,
    keys: &BTreeMap<u64, VaultKey>,
    mark: Option<&ItemMark>,
    warnings: &mut Vec<String>,
) -> Option<ViewItem> {
    // Chain: v1 has no prev; every later version points at a valid v-1, so
    // a writer cannot jump an item's version to the limit and freeze it.
    // Owners may re-base an item whose history is gone (a removed member's
    // repo is no longer served), as rotation does; and a version this device
    // accepted before stays acceptable.
    let mut chained: Vec<&Authentic<'_>> = Vec::new();
    let mut sorted: Vec<&Authentic<'_>> = versions.iter().collect();
    sorted.sort_by_key(|a| (a.rec.version, a.digest));
    for a in sorted {
        let owner = log.role_during(&a.rec.author.did, a.rec.epoch) == Some(Role::Owner);
        if (a.rec.item_id == CONFIG_ITEM_ID || a.rec.item_id == CONTACTS_ITEM_ID) && !owner {
            warnings.push(format!(
                "config from non-owner {} ignored",
                a.rec.author.did
            ));
            continue;
        }
        let seen = mark.is_some_and(|m| m.version == a.rec.version && m.digest == a.digest);
        let ok = seen
            || match (a.rec.version, &a.rec.prev) {
                (1, None) => true,
                (v, Some(prev)) if v > 1 => {
                    owner
                        || chained.iter().any(|p| {
                            p.rec.version == v - 1 && p.digest.as_slice() == prev.as_slice()
                        })
                }
                _ => false,
            };
        if ok {
            chained.push(a);
        } else {
            warnings.push(format!(
                "item {} v{} from {}: not chained to an earlier version",
                a.rec.item_id, a.rec.version, a.repo
            ));
        }
    }
    let mut live: Vec<&&Authentic<'_>> = chained
        .iter()
        .filter(|a| a.rec.epoch == log.epoch())
        .filter(|a| {
            a.active || mark.is_some_and(|m| m.version == a.rec.version && m.digest == a.digest)
        })
        .collect();
    live.sort_by_key(|a| Reverse((a.rec.version, a.digest)));
    for a in live {
        let Some(key) = keys.get(&a.rec.epoch) else {
            continue;
        };
        let is_owner = log.role_during(&a.rec.author.did, a.rec.epoch) == Some(Role::Owner);
        match item::open(a.rec, key) {
            Ok(plaintext) if validate_item_plaintext(a, &plaintext, is_owner, warnings) => {
                return Some(ViewItem {
                    record: a.rec.clone(),
                    plaintext,
                });
            }
            Ok(_) => {}
            Err(e) => warnings.push(format!("item {} v{}: {e}", a.rec.item_id, a.rec.version)),
        }
    }
    None
}

fn check_collisions(latest: &BTreeMap<String, ViewItem>, warnings: &mut Vec<String>) {
    let mut name_counts: BTreeMap<&str, usize> = BTreeMap::new();
    let mut config_count = 0usize;
    for item in latest.values() {
        if item.plaintext.deleted {
            continue;
        }
        if item.plaintext.kind.as_str() == ItemType::CONFIG {
            config_count += 1;
        } else if item.plaintext.kind.as_str() != ItemType::CONTACTS {
            *name_counts.entry(item.plaintext.name.as_str()).or_default() += 1;
        }
    }
    for (name, count) in name_counts {
        if count > 1 {
            warnings.push(format!(
                "multiple live items ({count}) share the name {name:?}; \
                 preferring owner-authored then lowest item id"
            ));
        }
    }
    if config_count > 1 {
        warnings.push(format!(
            "multiple live config items ({config_count}) exist; preferring canonical config item"
        ));
    }
}

fn collect_alerts_and_expiries(
    log: &MembershipLog,
    latest: &BTreeMap<String, ViewItem>,
    ctx: &ViewContext<'_>,
    revocation_alerts: &mut Vec<RevocationAlert>,
    alert_seen: &mut BTreeSet<(String, DeviceId)>,
    warnings: &mut Vec<String>,
) -> BTreeMap<String, u64> {
    let current_members = log.members();
    for item in latest.values() {
        if current_members.contains_key(&item.record.author.did)
            && ctx
                .accounts
                .get(&item.record.author.did)
                .is_some_and(|a| a.revoked.contains(&item.record.author.device))
        {
            push_revocation_alert(
                revocation_alerts,
                alert_seen,
                item.record.author.did.clone(),
                item.record.author.device.clone(),
                "authored current-epoch item before revocation",
            );
        }
    }
    for alert in revocation_alerts.iter() {
        warnings.push(format!(
            "member {} revoked device {} ({}); rotate vault key (`dern vault sweep --auto`)",
            alert.did, alert.device, alert.reason
        ));
    }

    let mut expired_grants = BTreeMap::new();
    for (did, exp) in log.expiries() {
        if exp <= ctx.now {
            expired_grants.insert(did.clone(), exp);
            warnings.push(format!(
                "grant for {did} expired at {exp}; run `dern vault sweep`"
            ));
        }
    }
    expired_grants
}

fn check_item_high_water(
    latest: &BTreeMap<String, ViewItem>,
    high_water: &BTreeMap<String, ItemMark>,
    warnings: &mut Vec<String>,
) -> Result<()> {
    for (id, mark) in high_water {
        // A missing item is withheld or not yet re-encrypted. Hiding is
        // always possible for a host, so warn; the mark is kept, so an older
        // copy reappearing later is still refused.
        let Some(cur) = latest.get(id) else {
            warnings.push(format!("item {id} is missing from this copy of the vault"));
            continue;
        };
        let (version, epoch, digest) = (cur.record.version, cur.record.epoch, cur.record.digest());
        let older = version < mark.version;
        let epoch_rollback = epoch < mark.epoch;
        // At the same version, a different record is acceptable only if it
        // is a re-encryption into a newer epoch, or the deterministic winner
        // of a concurrent write (the higher digest).
        let replaced = version == mark.version
            && digest != mark.digest
            && epoch == mark.epoch
            && digest < mark.digest;
        if older || epoch_rollback || replaced {
            return Err(Error::Rollback(format!(
                "item {id} went back from v{} (epoch {}) to v{version} (epoch {epoch})",
                mark.version, mark.epoch
            )));
        }
    }
    Ok(())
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

    let log = MembershipLog::verify(
        &vault,
        metas,
        ctx.accounts,
        ctx.meta_high_water,
        &mut warnings,
    )?;
    let mut revocation_alerts = Vec::new();
    let mut alert_seen = BTreeSet::new();
    let (keys, envelopes) = open_envelopes(
        &log,
        &envelopes,
        ctx,
        &mut revocation_alerts,
        &mut alert_seen,
        &mut warnings,
    );
    let current = keys.get(&log.epoch()).ok_or_else(|| {
        Error::NotAuthorized(format!(
            "this device has no key for epoch {} of {vault}",
            log.epoch()
        ))
    })?;
    let name = log.name(current)?;

    let mut by_item: BTreeMap<&str, Vec<Authentic<'_>>> = BTreeMap::new();
    for (repo, rec) in &items {
        let mark = ctx.item_high_water.get(rec.item_id.as_str());
        match authenticate(repo, rec, &log, ctx.accounts, mark) {
            Ok(a) => by_item.entry(rec.item_id.as_str()).or_default().push(a),
            Err(e) => warnings.push(format!(
                "item {} v{} from {repo}: {e}",
                rec.item_id, rec.version
            )),
        }
    }
    let mut latest = BTreeMap::new();
    for (id, versions) in &by_item {
        let mark = ctx.item_high_water.get(*id);
        if let Some(item) = resolve_item(versions, &log, &keys, mark, &mut warnings) {
            latest.insert((*id).to_owned(), item);
        }
    }
    check_collisions(&latest, &mut warnings);

    let expired_grants = collect_alerts_and_expiries(
        &log,
        &latest,
        ctx,
        &mut revocation_alerts,
        &mut alert_seen,
        &mut warnings,
    );
    check_item_high_water(&latest, ctx.item_high_water, &mut warnings)?;

    Ok(VaultView {
        vault,
        name,
        log,
        keys,
        latest,
        envelopes,
        expired_grants,
        revocation_alerts,
        warnings,
    })
}
