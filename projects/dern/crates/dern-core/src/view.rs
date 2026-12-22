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
use crate::encoding::Bytes;
use crate::item::{self, CONFIG_ITEM_ID, CONTACTS_ITEM_ID, INDEX_ITEM_ID, ItemPlaintext, ItemType};
use crate::keys::{DeviceId, DeviceKind, LocalIdentity};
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
    /// Latest version of every item, deleted, trashed and archived ones included, by item id.
    pub latest: BTreeMap<String, ViewItem>,
    /// All verified, decryptable historical versions per item id, sorted ascending by `(version, epoch, digest)`.
    /// Versions whose author can no longer write (a since-revoked device, or a
    /// removed or expired member) appear only if this device accepted them
    /// before or a later trusted version builds on them.
    pub history: BTreeMap<String, Vec<ViewItem>>,
    /// Competing concurrent versions at the winning height per item id (excluding the winner in `latest`).
    pub conflicts: BTreeMap<String, Vec<ViewItem>>,
    /// Item versions written under an earlier key that no version under the
    /// current key takes into account, by item id: the writer saved while the
    /// key was being rotated and the rotation did not see it. The engine
    /// writes them again under the current key. Only versions whose author
    /// can still write appear here, and only while nobody has edited the item
    /// since the rotation.
    pub left_behind: BTreeMap<String, ViewItem>,
    /// Verified envelopes, as `(epoch, recipient did, recipient device)`.
    pub envelopes: Vec<EnvelopeEntry>,
    /// Members whose time-limited grant has expired (`expires_at <= now`),
    /// mapped to their expiry timestamp in Unix seconds.
    pub expired_grants: BTreeMap<String, u64>,
    /// Member devices revoked since current epoch creation that still hold a
    /// current-epoch envelope or authored a current-epoch record.
    pub revocation_alerts: Vec<RevocationAlert>,
    /// Members who replaced their account key since the current epoch began:
    /// the owner's envelope for their old key still opens it. Reading and
    /// writing go on; the owner's next sweep rotates the key.
    pub replaced_account_keys: BTreeSet<String>,
    /// Problems that were skipped rather than fatal.
    pub warnings: Vec<String>,
    /// Writers whose repository could not be fetched when the vault was
    /// opened for a key rotation. Their items may be missing or stale, so a
    /// rotation may remove them but must not keep them as members.
    pub unsynced: BTreeSet<String>,
}

fn is_hidden_internal(kind: &ItemType) -> bool {
    matches!(
        kind.as_str(),
        ItemType::CONFIG | ItemType::CONTACTS | ItemType::INDEX | ItemType::INVITE
    )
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

    /// Whether an owner chose `item`'s content: an owner wrote this
    /// version, and it is not a non-owner's version an owner re-encrypted
    /// in a key rotation.
    #[must_use]
    pub fn is_owner_authored(&self, item: &ViewItem) -> bool {
        item.plaintext.origin.is_none()
            && self
                .log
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

    /// Active (not deleted, not trashed and not archived) items by name,
    /// internal config/contacts/index/invite items excluded.
    ///
    /// On name collisions, owner-authored items beat writer-authored ones,
    /// breaking ties by lowest `item_id`.
    #[must_use]
    pub fn items(&self) -> BTreeMap<&str, &ViewItem> {
        self.active_items()
    }

    /// Active (not deleted, not trashed and not archived) user items by name,
    /// internal items excluded.
    #[must_use]
    pub fn active_items(&self) -> BTreeMap<&str, &ViewItem> {
        let mut chosen: BTreeMap<&str, &ViewItem> = BTreeMap::new();
        for item in self
            .latest
            .values()
            .filter(|i| i.plaintext.is_active() && !is_hidden_internal(&i.plaintext.kind))
        {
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

    /// Soft-deleted items in Trash (`deleted_at.is_some()` and not tombstoned),
    /// sorted most recently trashed first, then by name and `item_id`.
    #[must_use]
    pub fn trashed_items(&self) -> Vec<&ViewItem> {
        let mut out: Vec<&ViewItem> = self
            .latest
            .values()
            .filter(|i| i.plaintext.is_trashed() && !is_hidden_internal(&i.plaintext.kind))
            .collect();
        out.sort_by_key(|i| {
            (
                Reverse(i.plaintext.deleted_at),
                i.plaintext.name.as_str(),
                i.record.item_id.as_str(),
            )
        });
        out
    }

    /// Archived items (not deleted, not trashed, `archived == true`), sorted
    /// by name and `item_id`.
    #[must_use]
    pub fn archived_items(&self) -> Vec<&ViewItem> {
        let mut out: Vec<&ViewItem> = self
            .latest
            .values()
            .filter(|i| {
                !i.plaintext.deleted
                    && i.plaintext.deleted_at.is_none()
                    && i.plaintext.archived
                    && !is_hidden_internal(&i.plaintext.kind)
            })
            .collect();
        out.sort_by_key(|i| (i.plaintext.name.as_str(), i.record.item_id.as_str()));
        out
    }

    /// All verified, decryptable historical versions of `item_id`, sorted
    /// ascending by `(version, epoch, digest)`.
    #[must_use]
    pub fn item_versions(&self, item_id: &str) -> &[ViewItem] {
        self.history.get(item_id).map_or(&[], Vec::as_slice)
    }

    /// Competing concurrent versions at the winning height for `item_id`,
    /// excluding the winner in `latest`.
    #[must_use]
    pub fn item_conflicts(&self, item_id: &str) -> &[ViewItem] {
        self.conflicts.get(item_id).map_or(&[], Vec::as_slice)
    }

    /// Finds the latest version of any item by `item_id` (active, trashed,
    /// archived, deleted or internal).
    pub fn item_by_id(&self, item_id: &str) -> Result<&ViewItem> {
        self.latest
            .get(item_id)
            .ok_or_else(|| Error::NotFound(format!("item id {item_id}")))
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

    /// Finds the active encrypted personal index item (`dern.index`).
    #[must_use]
    pub fn index_item(&self) -> Option<&ViewItem> {
        self.latest
            .values()
            .filter(|i| {
                !i.plaintext.deleted
                    && i.plaintext.kind.as_str() == ItemType::INDEX
                    && self.is_owner_authored(i)
            })
            .max_by_key(|i| {
                (
                    i.record.item_id == INDEX_ITEM_ID,
                    Reverse(i.record.item_id.as_str()),
                )
            })
    }

    /// Returns all live internal invite items (`dern.invite`).
    #[must_use]
    pub fn invite_items(&self) -> Vec<&ViewItem> {
        self.latest
            .values()
            .filter(|i| !i.plaintext.deleted && i.plaintext.kind.as_str() == ItemType::INVITE)
            .collect()
    }

    /// Finds a live active item by name.
    pub fn item(&self, name: &str) -> Result<&ViewItem> {
        self.items()
            .get(name)
            .copied()
            .ok_or_else(|| Error::NotFound(format!("item {name}")))
    }

    /// The newest version of every item, counting those a rotation left
    /// behind: what a new epoch has to hold.
    #[must_use]
    pub fn latest_to_carry_over(&self) -> BTreeMap<String, ViewItem> {
        let mut out = self.latest.clone();
        for (id, item) in &self.left_behind {
            if out
                .get(id)
                .is_none_or(|cur| cur.record.version <= item.record.version)
            {
                out.insert(id.clone(), item.clone());
            }
        }
        out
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
    vault: &VaultRef,
    repo: &str,
    env: &EnvelopeRecord,
    log: &MembershipLog,
    ctx: &ViewContext<'_>,
) -> Result<bool> {
    if env.vault != vault.as_str() {
        return Err(Error::Protocol(format!(
            "envelope belongs to vault {}, expected {vault}",
            env.vault
        )));
    }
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

/// What the verified envelopes of a vault give.
struct OpenedEnvelopes {
    keys: BTreeMap<u64, VaultKey>,
    verified: Vec<EnvelopeEntry>,
    replaced_account_keys: BTreeSet<String>,
}

fn open_envelopes(
    vault: &VaultRef,
    log: &MembershipLog,
    envelopes: &[(String, EnvelopeRecord)],
    ctx: &ViewContext<'_>,
    alerts: &mut Vec<RevocationAlert>,
    alert_seen: &mut BTreeSet<(String, DeviceId)>,
    warnings: &mut Vec<String>,
) -> OpenedEnvelopes {
    let me = ctx.me;
    let my_device = me.device.id();
    let current_epoch = log.epoch();
    let current_members = log.members();
    let mut keys = BTreeMap::new();
    let mut verified = Vec::new();
    let mut replaced_account_keys = BTreeSet::new();
    for (repo, env) in envelopes {
        let active = match verify_envelope(vault, repo, env, log, ctx) {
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
            // The owner wraps each epoch to the members' account keys. A
            // member does so only after replacing theirs.
            if env.recipient_device.is_none()
                && env.author.did == env.recipient_did
                && env.author.did != vault.authority()
                && current_members.contains_key(&env.author.did)
            {
                replaced_account_keys.insert(env.author.did.clone());
            }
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
    for did in &replaced_account_keys {
        warnings.push(format!(
            "member {did} replaced their account key, and the old one still opens this vault; \
             the owner should rotate the vault key (`dern vault sweep --auto`)"
        ));
    }
    OpenedEnvelopes {
        keys,
        verified,
        replaced_account_keys,
    }
}

/// An item version whose signature and authorship check out.
struct Authentic<'a> {
    repo: &'a str,
    rec: &'a ItemRecord,
    digest: [u8; 32],
    /// Whether its author can no longer write here: a since-revoked device,
    /// or an account that is no longer a writer in the current epoch or whose
    /// grant has expired by this device's clock. Such an author still holds
    /// the keys of the epochs it saw and signs its own createdAt, so it can
    /// add versions that look as old as its genuine ones. Its versions stay
    /// links in the chain, but enter history only when this device accepted
    /// them before or a later trusted version builds on them.
    needs_endorsement: bool,
    /// Whether a full device, not a machine, signed it.
    full_device: bool,
}

fn authenticate<'a>(
    repo: &'a str,
    rec: &'a ItemRecord,
    log: &MembershipLog,
    accounts: &BTreeMap<String, VerifiedAccount>,
    mark: Option<&ItemMark>,
    now: u64,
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
    let current_epoch = log.epoch();
    let writes_now = log
        .role_during(&rec.author.did, current_epoch)
        .is_some_and(Role::can_write)
        && log
            .expiry_during(&rec.author.did, current_epoch)
            .is_none_or(|exp| exp > now);
    Ok(Authentic {
        repo,
        rec,
        digest,
        needs_endorsement: !writes_now || !account.devices.contains_key(&rec.author.device),
        full_device: device.kind == DeviceKind::Full,
    })
}

fn validate_item_plaintext(
    a: &Authentic<'_>,
    plaintext: &ItemPlaintext,
    is_owner: bool,
    warnings: &mut Vec<String>,
) -> bool {
    // A non-owner's content re-encrypted by an owner is still theirs.
    let is_owner = is_owner && plaintext.origin.is_none();
    if matches!(
        plaintext.kind.as_str(),
        ItemType::CONFIG | ItemType::CONTACTS | ItemType::INDEX
    ) && !is_owner
    {
        warnings.push(format!(
            "{} from non-owner {} ignored",
            plaintext.kind.as_str(),
            a.rec.author.did
        ));
        return false;
    }
    // Contact pins and the account index (Travel Mode policy) set trust, so
    // only a person's full device may write them, never a machine that was
    // given the owner's Personal vault.
    if matches!(
        plaintext.kind.as_str(),
        ItemType::CONTACTS | ItemType::INDEX
    ) && !a.full_device
    {
        warnings.push(format!(
            "{} from machine device {} of {} ignored",
            plaintext.kind.as_str(),
            a.rec.author.device,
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
    if a.rec.item_id == INDEX_ITEM_ID
        && !plaintext.deleted
        && plaintext.kind.as_str() != ItemType::INDEX
    {
        warnings.push(format!(
            "reserved index id {} has unexpected type {}",
            a.rec.item_id, plaintext.kind
        ));
        return false;
    }
    if plaintext.name.starts_with('.')
        && !matches!(
            plaintext.kind.as_str(),
            ItemType::CONFIG | ItemType::CONTACTS | ItemType::INDEX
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
            ItemType::CONFIG
                | ItemType::LINK
                | ItemType::CONTACTS
                | ItemType::INDEX
                | ItemType::INVITE
        )
    {
        warnings.push(format!("item {} has unknown internal type", a.rec.item_id));
        return false;
    }
    // Uploads check attachment names, but a member's modified client can
    // sign any name, and readers save downloads under it.
    if plaintext
        .attachments
        .iter()
        .any(|att| item::validate_attachment_meta(&att.filename, &att.mime_type).is_err())
    {
        warnings.push(format!(
            "item {} v{} from {} has an invalid attachment name or type",
            a.rec.item_id, a.rec.version, a.rec.author.did
        ));
        return false;
    }
    true
}

struct ItemResolution {
    latest: Option<ViewItem>,
    history: Vec<ViewItem>,
    conflicts: Vec<ViewItem>,
    left_behind: Option<ViewItem>,
}

/// Whether two versions hold the same content, whoever wrote or re-encrypted
/// them and whenever.
fn same_content(a: &ItemPlaintext, b: &ItemPlaintext) -> bool {
    let bare = |p: &ItemPlaintext| {
        let mut p = p.clone();
        p.origin = None;
        p.needs_rotation = false;
        p.updated_at = 0;
        p
    };
    bare(a) == bare(b)
}

fn version_with_digest<'a>(history: &'a [ViewItem], digest: &Bytes) -> Option<&'a ViewItem> {
    history
        .iter()
        .find(|v| v.record.digest().as_slice() == digest.as_slice())
}

/// The branches that compete with `winner`: concurrent versions at the same
/// height, and those that competed with the version a key rotation
/// re-encrypted into it. A rotation carries one branch into the new epoch,
/// so without the latter it would settle the conflict unseen.
fn competing_versions(history: &[ViewItem], winner: &ViewItem) -> Vec<ViewItem> {
    let mut out: Vec<ViewItem> = Vec::new();
    let mut at = winner;
    loop {
        for v in history {
            if v.record.epoch == at.record.epoch
                && v.record.version == at.record.version
                && v.record.digest() != at.record.digest()
                // Two devices restoring the same left-behind version.
                && !(v.record.prev == at.record.prev && same_content(&v.plaintext, &at.plaintext))
            {
                out.push(v.clone());
            }
        }
        match at
            .record
            .prev
            .as_ref()
            .and_then(|prev| version_with_digest(history, prev))
        {
            Some(source) if source.record.epoch < at.record.epoch => at = source,
            _ => break,
        }
    }
    out.sort_by_key(|v| Reverse((v.record.epoch, v.record.digest())));
    out
}

/// The newest version under an earlier key that the current epoch does not
/// take into account. A rotation re-encrypts the version it found newest, so
/// that is a later version it did not see, or any version of an item with
/// nothing in the current epoch. `writers_now` holds the versions whose
/// author can still write.
fn left_behind<'a>(
    history: &'a [ViewItem],
    log: &MembershipLog,
    writers_now: &BTreeSet<[u8; 32]>,
) -> Option<&'a ViewItem> {
    let epoch = log.epoch();
    let first = history.iter().find(|v| v.record.epoch == epoch);
    let carried = first.map_or(0, |first| match &first.record.prev {
        Some(prev) => version_with_digest(history, prev)
            .map_or(first.record.version - 1, |source| source.record.version),
        None => first.record.version,
    });
    let mut built_on: BTreeSet<&[u8]> = BTreeSet::new();
    for v in history.iter().rev() {
        if (v.record.epoch == epoch || built_on.contains(v.record.digest().as_slice()))
            && let Some(prev) = &v.record.prev
        {
            built_on.insert(prev.as_slice());
        }
    }
    history.iter().rfind(|v| {
        let digest = v.record.digest();
        v.record.epoch < epoch
            && v.record.version > carried
            && !built_on.contains(digest.as_slice())
            && writers_now.contains(&digest)
            // Internal items were checked against the role their author had
            // in the earlier epoch, which may have been taken away since.
            && (!(v.plaintext.kind.is_internal() || v.plaintext.name.starts_with('.'))
                || log.role_during(&v.record.author.did, epoch) == Some(Role::Owner))
            && !history
                .iter()
                .any(|c| c.record.epoch == epoch && same_content(&c.plaintext, &v.plaintext))
    })
}

/// The digests of the chained versions that may enter history.
///
/// A version whose author can no longer write (see
/// `Authentic::needs_endorsement`) may have been signed after it lost
/// access, with a createdAt from before. Nothing in the record tells it
/// apart from a genuine one, but honest writers build only on versions they
/// trusted, so a genuine one has a trusted successor (an edit, a deletion or
/// a rotation's re-encryption), and one added afterwards does not. Trust
/// flows from each trusted version to its predecessor, from the highest
/// version down.
fn trusted_versions(chained: &[&Authentic<'_>], mark: Option<&ItemMark>) -> BTreeSet<[u8; 32]> {
    let mut endorsed: BTreeSet<[u8; 32]> = BTreeSet::new();
    let mut trusted: BTreeSet<[u8; 32]> = BTreeSet::new();
    let mut descending = chained.to_vec();
    descending.sort_by_key(|a| Reverse(a.rec.version));
    for a in descending {
        let seen = mark.is_some_and(|m| m.version == a.rec.version && m.digest == a.digest);
        if a.needs_endorsement && !seen && !endorsed.contains(&a.digest) {
            continue;
        }
        trusted.insert(a.digest);
        if let Some(prev) = a.rec.prev.as_ref()
            && let Ok(prev) = <[u8; 32]>::try_from(prev.as_slice())
        {
            endorsed.insert(prev);
        }
    }
    trusted
}

/// Whether the left-behind version `left` can be written again under the
/// current key. On top of an edit made since the rotation it would undo that
/// edit, so it then stays in history, with a warning, for someone to restore.
fn can_write_again(
    left: &ViewItem,
    history: &[ViewItem],
    latest: Option<&ViewItem>,
    conflicts: &[ViewItem],
    warnings: &mut Vec<String>,
) -> bool {
    let edited_since = latest.is_some_and(|cur| {
        history
            .iter()
            .find(|v| v.record.epoch == cur.record.epoch)
            .is_some_and(|first| first.record.digest() != cur.record.digest())
    });
    let can = !edited_since && conflicts.is_empty();
    if !can {
        warnings.push(format!(
            "item {} v{}: saved while the vault's key was being rotated, and only in the \
             item's history",
            left.record.item_id, left.record.version
        ));
    }
    can
}

/// Resolves the live version, verified history, and any active concurrent write
/// conflicts for one item.
fn resolve_item(
    versions: &[Authentic<'_>],
    log: &MembershipLog,
    keys: &BTreeMap<u64, VaultKey>,
    mark: Option<&ItemMark>,
    warnings: &mut Vec<String>,
) -> ItemResolution {
    // Chain: v1 has no prev; every later version points at a valid v-1, so
    // a writer cannot jump an item's version to the limit and freeze it.
    // Owners may re-base an item whose history is gone (a removed member's
    // repo is no longer served), as rotation does; and a version this device
    // accepted before stays acceptable.
    let mut chained: Vec<&Authentic<'_>> = Vec::new();
    let mut sorted: Vec<&Authentic<'_>> = versions.iter().collect();
    sorted.sort_by_key(|a| (a.rec.version, a.rec.epoch, a.digest));
    sorted.dedup_by_key(|a| a.digest);
    for a in sorted {
        let owner = log.role_during(&a.rec.author.did, a.rec.epoch) == Some(Role::Owner);
        if (a.rec.item_id == CONFIG_ITEM_ID
            || a.rec.item_id == CONTACTS_ITEM_ID
            || a.rec.item_id == INDEX_ITEM_ID)
            && !owner
        {
            warnings.push(format!(
                "config from non-owner {} ignored",
                a.rec.author.did
            ));
            continue;
        }
        if (a.rec.item_id == CONTACTS_ITEM_ID || a.rec.item_id == INDEX_ITEM_ID) && !a.full_device {
            warnings.push(format!(
                "item {} from machine device {} of {} ignored",
                a.rec.item_id, a.rec.author.device, a.rec.author.did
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

    let trusted = trusted_versions(&chained, mark);
    let writers_now: BTreeSet<[u8; 32]> = chained
        .iter()
        .filter(|a| !a.needs_endorsement)
        .map(|a| a.digest)
        .collect();

    let current_epoch = log.epoch();
    let mut history: Vec<ViewItem> = Vec::new();
    for a in chained {
        if !trusted.contains(&a.digest) {
            warnings.push(format!(
                "item {} v{} from {}: its author can no longer write and no trusted version builds on it",
                a.rec.item_id, a.rec.version, a.repo
            ));
            continue;
        }
        let Some(key) = keys.get(&a.rec.epoch) else {
            continue;
        };
        let is_owner = log.role_during(&a.rec.author.did, a.rec.epoch) == Some(Role::Owner);
        match item::open(a.rec, key) {
            Ok(plaintext) if validate_item_plaintext(a, &plaintext, is_owner, warnings) => {
                history.push(ViewItem {
                    record: a.rec.clone(),
                    plaintext,
                });
            }
            Ok(_) => {}
            Err(e) => warnings.push(format!("item {} v{}: {e}", a.rec.item_id, a.rec.version)),
        }
    }
    history.sort_by_key(|v| (v.record.version, v.record.epoch, v.record.digest()));

    let latest = history
        .iter()
        .rfind(|v| v.record.epoch == current_epoch)
        .cloned();
    let conflicts = latest
        .as_ref()
        .map_or_else(Vec::new, |winner| competing_versions(&history, winner));

    let left_behind = left_behind(&history, log, &writers_now)
        .cloned()
        .filter(|v| can_write_again(v, &history, latest.as_ref(), &conflicts, warnings));

    ItemResolution {
        latest,
        history,
        conflicts,
        left_behind,
    }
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
        } else if item.plaintext.is_active() && !is_hidden_internal(&item.plaintext.kind) {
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
    let OpenedEnvelopes {
        keys,
        verified: envelopes,
        replaced_account_keys,
    } = open_envelopes(
        &vault,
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
        match authenticate(repo, rec, &log, ctx.accounts, mark, ctx.now) {
            Ok(a) => by_item.entry(rec.item_id.as_str()).or_default().push(a),
            Err(e) => warnings.push(format!(
                "item {} v{} from {repo}: {e}",
                rec.item_id, rec.version
            )),
        }
    }
    let mut latest = BTreeMap::new();
    let mut history = BTreeMap::new();
    let mut conflicts = BTreeMap::new();
    let mut left_behind = BTreeMap::new();
    for (id, versions) in &by_item {
        let mark = ctx.item_high_water.get(*id);
        let resolved = resolve_item(versions, &log, &keys, mark, &mut warnings);
        if let Some(item) = resolved.latest {
            latest.insert((*id).to_owned(), item);
        }
        if !resolved.history.is_empty() {
            history.insert((*id).to_owned(), resolved.history);
        }
        if !resolved.conflicts.is_empty() {
            conflicts.insert((*id).to_owned(), resolved.conflicts);
        }
        if let Some(item) = resolved.left_behind {
            left_behind.insert((*id).to_owned(), item);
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
        history,
        conflicts,
        left_behind,
        envelopes,
        expired_grants,
        revocation_alerts,
        replaced_account_keys,
        warnings,
        unsynced: BTreeSet::new(),
    })
}

/// Enforces `travel` vault accessibility before building a verified [`VaultView`].
pub fn build_scoped(
    snapshot: &VaultSnapshot,
    ctx: &ViewContext<'_>,
    travel: &crate::travel::TravelModeState,
) -> Result<VaultView> {
    travel.require_vault_accessible(&snapshot.vault)?;
    build(snapshot, ctx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cert;
    use crate::item::{ItemPlaintext, SealItem};
    use crate::keys::{AccountKeys, DeviceKeys, DeviceKind};
    use crate::membership::{self, NewEntry};
    use crate::ports::RepoSnapshot;
    use crate::records::{AuthorRef, to_value};
    use crate::vault;

    struct Actor {
        did: String,
        acct: AccountKeys,
        dev: DeviceKeys,
        verified: VerifiedAccount,
    }

    impl Actor {
        fn new(did: &str) -> Self {
            let acct = AccountKeys::generate();
            let dev = DeviceKeys::generate();
            let recs = cert::AccountRecords {
                root: Some(cert::sign_root(did, &acct, 1)),
                root_rotations: vec![],
                devices: vec![
                    cert::certify_device(
                        did,
                        acct.root(),
                        &dev.public(),
                        "dev",
                        DeviceKind::Full,
                        1,
                    )
                    .unwrap(),
                ],
                revocations: vec![],
            };
            let verified = VerifiedAccount::verify(did, &recs, None, &BTreeSet::new()).unwrap();
            Self {
                did: did.to_owned(),
                acct,
                dev,
                verified,
            }
        }

        fn author(&self) -> AuthorRef {
            AuthorRef {
                did: self.did.clone(),
                device: self.dev.id(),
            }
        }

        fn identity(&self) -> LocalIdentity {
            LocalIdentity {
                did: self.did.clone(),
                device: self.dev.clone(),
                kind: DeviceKind::Full,
                name: "dev".into(),
                account: Some(self.acct.clone()),
            }
        }
    }

    struct TestVault {
        vault_ref: VaultRef,
        alice: Actor,
        bob: Actor,
        bob_revoked_dev: DeviceKeys,
        accounts: BTreeMap<String, VerifiedAccount>,
        key1: VaultKey,
        key2: VaultKey,
        base_alice_records: Vec<crate::records::RawRecord>,
    }

    fn raw(col: &str, rkey: String, v: serde_json::Value) -> crate::records::RawRecord {
        crate::records::RawRecord {
            collection: col.into(),
            rkey,
            value: v,
        }
    }

    fn item_rec(
        vault: &VaultRef,
        actor: &Actor,
        item_id: &str,
        epoch_key: (u64, &VaultKey),
        ver_prev: (u64, Option<[u8; 32]>),
        pt: &ItemPlaintext,
    ) -> ItemRecord {
        let (epoch, key) = epoch_key;
        let (version, prev) = ver_prev;
        item::seal(
            &SealItem {
                vault,
                item_id,
                epoch,
                key,
                version,
                prev,
                created_at: Some(1_000 + version),
                author: &actor.author(),
            },
            actor.dev.signer(),
            pt,
        )
        .unwrap()
    }

    fn certify_bob_with_revoked(bob: &Actor) -> (DeviceKeys, VerifiedAccount) {
        let bob_revoked_dev = DeviceKeys::generate();
        let bob_recs = cert::AccountRecords {
            root: Some(cert::sign_root(&bob.did, &bob.acct, 1)),
            root_rotations: vec![],
            devices: vec![
                cert::certify_device(
                    &bob.did,
                    bob.acct.root(),
                    &bob.dev.public(),
                    "bob-main",
                    DeviceKind::Full,
                    1,
                )
                .unwrap(),
                cert::certify_device(
                    &bob.did,
                    bob.acct.root(),
                    &bob_revoked_dev.public(),
                    "bob-stolen",
                    DeviceKind::Full,
                    1,
                )
                .unwrap(),
            ],
            revocations: vec![cert::revoke_device(
                &bob.did,
                bob.acct.root(),
                &bob_revoked_dev.id(),
                2,
            )],
        };
        let bob_verified =
            VerifiedAccount::verify(&bob.did, &bob_recs, None, &BTreeSet::new()).unwrap();
        (bob_revoked_dev, bob_verified)
    }

    fn setup_test_vault() -> TestVault {
        let vault_ref =
            VaultRef::parse("at:space/did:plc:alice/academy.rawkode.dern.vault/team").unwrap();
        let alice = Actor::new("did:plc:alice");
        let bob = Actor::new("did:plc:bob");
        let (bob_revoked_dev, bob_verified) = certify_bob_with_revoked(&bob);
        let accounts = BTreeMap::from([
            (alice.did.clone(), alice.verified.clone()),
            (bob.did.clone(), bob_verified),
        ]);

        let (key1, key2) = (VaultKey::generate(), VaultKey::generate());
        let members = BTreeMap::from([
            (alice.did.clone(), Role::Owner),
            (bob.did.clone(), Role::Writer),
        ]);
        let m0 = membership::sign_entry(
            NewEntry {
                vault: &vault_ref,
                seq: 0,
                epoch: 1,
                key: &key1,
                name: "Team",
                members: members.clone(),
                expiries: BTreeMap::new(),
                prev: None,
                author: &alice.author(),
            },
            alice.dev.signer(),
        );
        let m1 = membership::sign_entry(
            NewEntry {
                vault: &vault_ref,
                seq: 1,
                epoch: 2,
                key: &key2,
                name: "Team",
                members,
                expiries: BTreeMap::new(),
                prev: Some(&m0),
                author: &alice.author(),
            },
            alice.dev.signer(),
        );
        let alice_dev_id = alice.dev.id();
        let alice_pub = alice.dev.public();
        let recp = vault::Recipient {
            did: &alice.did,
            device: Some(&alice_dev_id),
            kem: &alice_pub.kem,
        };
        let env1 = vault::wrap_key(
            &vault_ref,
            1,
            &key1,
            &recp,
            &alice.author(),
            alice.dev.signer(),
        )
        .unwrap();
        let env2 = vault::wrap_key(
            &vault_ref,
            2,
            &key2,
            &recp,
            &alice.author(),
            alice.dev.signer(),
        )
        .unwrap();
        let base_alice_records = vec![
            raw(nsid::META, MetaRecord::rkey_for(0), to_value(&m0)),
            raw(nsid::META, MetaRecord::rkey_for(1), to_value(&m1)),
            raw(
                nsid::ENVELOPE,
                EnvelopeRecord::rkey_for(1, &alice.did, Some(&alice.dev.id()), &alice.dev.id()),
                to_value(&env1),
            ),
            raw(
                nsid::ENVELOPE,
                EnvelopeRecord::rkey_for(2, &alice.did, Some(&alice.dev.id()), &alice.dev.id()),
                to_value(&env2),
            ),
        ];

        TestVault {
            vault_ref,
            alice,
            bob,
            bob_revoked_dev,
            accounts,
            key1,
            key2,
            base_alice_records,
        }
    }

    fn build_conflict_snapshot(tv: &TestVault) -> VaultSnapshot {
        let mut pt_v1 = ItemPlaintext::new("github", ItemType::parse("#Login").unwrap());
        pt_v1.fields.insert("password".into(), "pw1".into());
        let r1 = item_rec(
            &tv.vault_ref,
            &tv.alice,
            "item-1",
            (1, &tv.key1),
            (1, None),
            &pt_v1,
        );

        let mut alice_v2 = pt_v1.clone();
        alice_v2
            .fields
            .insert("password".into(), "pw2-alice".into());
        let rec_alice_v2 = item_rec(
            &tv.vault_ref,
            &tv.alice,
            "item-1",
            (2, &tv.key2),
            (2, Some(r1.digest())),
            &alice_v2,
        );

        let mut bob_v2 = pt_v1.clone();
        bob_v2.fields.insert("password".into(), "pw2-bob".into());
        let rec_bob_v2 = item_rec(
            &tv.vault_ref,
            &tv.bob,
            "item-1",
            (2, &tv.key2),
            (2, Some(r1.digest())),
            &bob_v2,
        );

        let mut rogue_v2 = pt_v1;
        rogue_v2
            .fields
            .insert("password".into(), "pw2-rogue".into());
        let rec_rogue = item::seal(
            &SealItem {
                vault: &tv.vault_ref,
                item_id: "item-1",
                epoch: 2,
                key: &tv.key2,
                version: 2,
                prev: Some(r1.digest()),
                created_at: Some(1_002),
                author: &AuthorRef {
                    did: tv.bob.did.clone(),
                    device: tv.bob_revoked_dev.id(),
                },
            },
            tv.bob_revoked_dev.signer(),
            &rogue_v2,
        )
        .unwrap();

        let mut alice_records = tv.base_alice_records.clone();
        alice_records.push(raw(
            nsid::ITEM,
            ItemRecord::rkey_for("item-1", 1),
            to_value(&r1),
        ));
        alice_records.push(raw(
            nsid::ITEM,
            ItemRecord::rkey_for("item-1", 2),
            to_value(&rec_alice_v2),
        ));
        VaultSnapshot {
            vault: tv.vault_ref.clone(),
            repos: vec![
                RepoSnapshot {
                    did: tv.alice.did.clone(),
                    rev: None,
                    records: alice_records,
                },
                RepoSnapshot {
                    did: tv.bob.did.clone(),
                    rev: None,
                    records: vec![
                        raw(
                            nsid::ITEM,
                            ItemRecord::rkey_for("item-1", 2),
                            to_value(&rec_bob_v2),
                        ),
                        raw(nsid::ITEM, "item-1-rogue".into(), to_value(&rec_rogue)),
                    ],
                },
            ],
        }
    }

    #[test]
    fn preserves_history_and_concurrent_conflicts() {
        let tv = setup_test_vault();
        let snap = build_conflict_snapshot(&tv);
        let me = tv.alice.identity();
        let view = build(
            &snap,
            &ViewContext {
                me: &me,
                accounts: &tv.accounts,
                item_high_water: &BTreeMap::new(),
                meta_high_water: None,
                now: 2_000,
            },
        )
        .unwrap();

        let versions = view.item_versions("item-1");
        assert_eq!(versions.len(), 3);
        assert_eq!(versions[0].record.version, 1);
        assert_eq!(versions[1].record.version, 2);
        assert_eq!(versions[2].record.version, 2);

        let winner = view.item_by_id("item-1").unwrap();
        let conflicts = view.item_conflicts("item-1");
        assert_eq!(conflicts.len(), 1);
        assert_ne!(winner.record.digest(), conflicts[0].record.digest());
        assert!(winner.record.digest() > conflicts[0].record.digest());

        // Writing v3 chaining off winner clears conflicts while keeping all 4 versions in history.
        let mut pt_v3 = winner.plaintext.clone();
        pt_v3
            .fields
            .insert("password".into(), "pw3-resolved".into());
        let r3 = item_rec(
            &tv.vault_ref,
            &tv.alice,
            "item-1",
            (2, &tv.key2),
            (3, Some(winner.record.digest())),
            &pt_v3,
        );
        let mut resolved_snap = snap;
        resolved_snap.repos[0].records.push(raw(
            nsid::ITEM,
            ItemRecord::rkey_for("item-1", 3),
            to_value(&r3),
        ));
        let resolved_view = build(
            &resolved_snap,
            &ViewContext {
                me: &me,
                accounts: &tv.accounts,
                item_high_water: &BTreeMap::new(),
                meta_high_water: None,
                now: 2_000,
            },
        )
        .unwrap();
        assert!(resolved_view.item_conflicts("item-1").is_empty());
        assert_eq!(resolved_view.item_versions("item-1").len(), 4);
        assert_eq!(
            resolved_view.item("github").unwrap().plaintext.fields["password"],
            "pw3-resolved"
        );
    }

    #[test]
    fn a_revoked_device_cannot_add_history_in_an_earlier_epoch() {
        let tv = setup_test_vault();
        let mut pt_v1 = ItemPlaintext::new("github", ItemType::parse("#Login").unwrap());
        pt_v1.fields.insert("password".into(), "pw1".into());
        let r1 = item_rec(
            &tv.vault_ref,
            &tv.alice,
            "item-1",
            (1, &tv.key1),
            (1, None),
            &pt_v1,
        );
        let r2 = item_rec(
            &tv.vault_ref,
            &tv.alice,
            "item-1",
            (2, &tv.key2),
            (2, Some(r1.digest())),
            &pt_v1,
        );
        // After the rotation to epoch 2, Bob's stolen device signs a version
        // under the epoch 1 key it kept, chained to the current version.
        let mut rogue_pt = pt_v1.clone();
        rogue_pt.fields.insert("password".into(), "pw-rogue".into());
        let rogue = item::seal(
            &SealItem {
                vault: &tv.vault_ref,
                item_id: "item-1",
                epoch: 1,
                key: &tv.key1,
                version: 3,
                prev: Some(r2.digest()),
                created_at: Some(1_003),
                author: &AuthorRef {
                    did: tv.bob.did.clone(),
                    device: tv.bob_revoked_dev.id(),
                },
            },
            tv.bob_revoked_dev.signer(),
            &rogue_pt,
        )
        .unwrap();
        let mut alice_records = tv.base_alice_records.clone();
        alice_records.push(raw(
            nsid::ITEM,
            ItemRecord::rkey_for("item-1", 1),
            to_value(&r1),
        ));
        alice_records.push(raw(
            nsid::ITEM,
            ItemRecord::rkey_for("item-1", 2),
            to_value(&r2),
        ));
        let snap = VaultSnapshot {
            vault: tv.vault_ref.clone(),
            repos: vec![
                RepoSnapshot {
                    did: tv.alice.did.clone(),
                    rev: None,
                    records: alice_records,
                },
                RepoSnapshot {
                    did: tv.bob.did.clone(),
                    rev: None,
                    records: vec![raw(
                        nsid::ITEM,
                        ItemRecord::rkey_for("item-1", 3),
                        to_value(&rogue),
                    )],
                },
            ],
        };
        let me = tv.alice.identity();
        let view = build(
            &snap,
            &ViewContext {
                me: &me,
                accounts: &tv.accounts,
                item_high_water: &BTreeMap::new(),
                meta_high_water: None,
                now: 2_000,
            },
        )
        .unwrap();
        let versions = view.item_versions("item-1");
        assert_eq!(versions.len(), 2);
        assert!(
            versions
                .iter()
                .all(|v| v.record.author.device != tv.bob_revoked_dev.id())
        );
        assert_eq!(
            view.item("github").unwrap().plaintext.fields["password"],
            "pw1"
        );
    }

    #[test]
    fn a_machine_device_of_the_owner_cannot_write_contacts_or_the_index() {
        let mut tv = setup_test_vault();
        let machine = DeviceKeys::generate();
        let alice_recs = cert::AccountRecords {
            root: Some(cert::sign_root(&tv.alice.did, &tv.alice.acct, 1)),
            root_rotations: vec![],
            devices: vec![
                cert::certify_device(
                    &tv.alice.did,
                    tv.alice.acct.root(),
                    &tv.alice.dev.public(),
                    "dev",
                    DeviceKind::Full,
                    1,
                )
                .unwrap(),
                cert::certify_device(
                    &tv.alice.did,
                    tv.alice.acct.root(),
                    &machine.public(),
                    "ci",
                    DeviceKind::Machine,
                    1,
                )
                .unwrap(),
            ],
            revocations: vec![],
        };
        tv.accounts.insert(
            tv.alice.did.clone(),
            VerifiedAccount::verify(&tv.alice.did, &alice_recs, None, &BTreeSet::new()).unwrap(),
        );
        let by_machine = |item_id: &str, pt: &ItemPlaintext| {
            item::seal(
                &SealItem {
                    vault: &tv.vault_ref,
                    item_id,
                    epoch: 2,
                    key: &tv.key2,
                    version: 1,
                    prev: None,
                    created_at: Some(1_001),
                    author: &AuthorRef {
                        did: tv.alice.did.clone(),
                        device: machine.id(),
                    },
                },
                machine.signer(),
                pt,
            )
            .unwrap()
        };
        let mut index_pt = ItemPlaintext::new(".dern/index", ItemType::internal(ItemType::INDEX));
        index_pt.fields.insert("version".into(), "1".into());
        let mut contacts_pt =
            ItemPlaintext::new(".dern/contacts", ItemType::internal(ItemType::CONTACTS));
        contacts_pt
            .fields
            .insert("did:plc:mallory".into(), "planted".into());
        let mut secret_pt = ItemPlaintext::new("deploy", ItemType::parse("#Secret").unwrap());
        secret_pt.fields.insert("value".into(), "ok".into());

        let mut records = tv.base_alice_records.clone();
        for (id, pt) in [
            (INDEX_ITEM_ID, &index_pt),
            (CONTACTS_ITEM_ID, &contacts_pt),
            ("other-contacts", &contacts_pt),
            ("item-secret", &secret_pt),
        ] {
            records.push(raw(
                nsid::ITEM,
                ItemRecord::rkey_for(id, 1),
                to_value(&by_machine(id, pt)),
            ));
        }
        let snap = VaultSnapshot {
            vault: tv.vault_ref.clone(),
            repos: vec![RepoSnapshot {
                did: tv.alice.did.clone(),
                rev: None,
                records,
            }],
        };
        let me = tv.alice.identity();
        let view = build(
            &snap,
            &ViewContext {
                me: &me,
                accounts: &tv.accounts,
                item_high_water: &BTreeMap::new(),
                meta_high_water: None,
                now: 2_000,
            },
        )
        .unwrap();
        assert!(view.index_item().is_none());
        assert!(view.contacts_item().is_none());
        // Ordinary items from the machine are still accepted.
        assert!(view.items().contains_key("deploy"));
    }

    #[test]
    fn a_revoked_devices_version_that_others_built_on_stays_in_history() {
        let tv = setup_test_vault();
        let revoked_author = AuthorRef {
            did: tv.bob.did.clone(),
            device: tv.bob_revoked_dev.id(),
        };
        let mut pt_v1 = ItemPlaintext::new("github", ItemType::parse("#Login").unwrap());
        pt_v1.fields.insert("password".into(), "pw1".into());
        // Before it was revoked, Bob's old device wrote v1 and Alice built on it.
        let r1 = item::seal(
            &SealItem {
                vault: &tv.vault_ref,
                item_id: "item-1",
                epoch: 1,
                key: &tv.key1,
                version: 1,
                prev: None,
                created_at: Some(1_001),
                author: &revoked_author,
            },
            tv.bob_revoked_dev.signer(),
            &pt_v1,
        )
        .unwrap();
        let mut pt_v2 = pt_v1.clone();
        pt_v2.fields.insert("password".into(), "pw2".into());
        let r2 = item_rec(
            &tv.vault_ref,
            &tv.alice,
            "item-1",
            (1, &tv.key1),
            (2, Some(r1.digest())),
            &pt_v2,
        );
        let r3 = item_rec(
            &tv.vault_ref,
            &tv.alice,
            "item-1",
            (2, &tv.key2),
            (3, Some(r2.digest())),
            &pt_v2,
        );
        let mut alice_records = tv.base_alice_records.clone();
        for (version, rec) in [(2, &r2), (3, &r3)] {
            alice_records.push(raw(
                nsid::ITEM,
                ItemRecord::rkey_for("item-1", version),
                to_value(rec),
            ));
        }
        let snap = VaultSnapshot {
            vault: tv.vault_ref.clone(),
            repos: vec![
                RepoSnapshot {
                    did: tv.alice.did.clone(),
                    rev: None,
                    records: alice_records,
                },
                RepoSnapshot {
                    did: tv.bob.did.clone(),
                    rev: None,
                    records: vec![raw(
                        nsid::ITEM,
                        ItemRecord::rkey_for("item-1", 1),
                        to_value(&r1),
                    )],
                },
            ],
        };
        let me = tv.alice.identity();
        let view = build(
            &snap,
            &ViewContext {
                me: &me,
                accounts: &tv.accounts,
                item_high_water: &BTreeMap::new(),
                meta_high_water: None,
                now: 2_000,
            },
        )
        .unwrap();
        let versions = view.item_versions("item-1");
        assert_eq!(versions.len(), 3);
        assert_eq!(versions[0].plaintext.fields["password"], "pw1");
        assert_eq!(versions[0].record.author.device, tv.bob_revoked_dev.id());
    }

    #[test]
    fn filters_active_trashed_archived_index_and_invite_states() {
        let tv = setup_test_vault();
        let mut active_pt = ItemPlaintext::new("github", ItemType::parse("#Secret").unwrap());
        active_pt.fields.insert("value".into(), "active".into());
        let r_active = item_rec(
            &tv.vault_ref,
            &tv.alice,
            "item-active",
            (2, &tv.key2),
            (1, None),
            &active_pt,
        );

        let mut trashed_pt = ItemPlaintext::new("old-token", ItemType::parse("#Secret").unwrap());
        trashed_pt.fields.insert("value".into(), "t".into());
        trashed_pt.deleted_at = Some(1_700_000_000);
        let r_trash = item_rec(
            &tv.vault_ref,
            &tv.alice,
            "item-trash",
            (2, &tv.key2),
            (1, None),
            &trashed_pt,
        );

        let mut archived_pt = ItemPlaintext::new("legacy-db", ItemType::parse("#Secret").unwrap());
        archived_pt.fields.insert("value".into(), "a".into());
        archived_pt.archived = true;
        let r_arch = item_rec(
            &tv.vault_ref,
            &tv.alice,
            "item-arch",
            (2, &tv.key2),
            (1, None),
            &archived_pt,
        );

        let mut index_pt = ItemPlaintext::new(".dern/index", ItemType::internal(ItemType::INDEX));
        index_pt.fields.insert("version".into(), "1".into());
        let r_index = item_rec(
            &tv.vault_ref,
            &tv.alice,
            INDEX_ITEM_ID,
            (2, &tv.key2),
            (1, None),
            &index_pt,
        );

        let invite_pt = ItemPlaintext::new("inv-1", ItemType::internal(ItemType::INVITE));
        let r_invite = item_rec(
            &tv.vault_ref,
            &tv.alice,
            "item-inv",
            (2, &tv.key2),
            (1, None),
            &invite_pt,
        );

        let mut records = tv.base_alice_records;
        for (id, rec) in [
            ("item-active", r_active),
            ("item-trash", r_trash),
            ("item-arch", r_arch),
            (INDEX_ITEM_ID, r_index),
            ("item-inv", r_invite),
        ] {
            records.push(raw(nsid::ITEM, ItemRecord::rkey_for(id, 1), to_value(&rec)));
        }

        let snap = VaultSnapshot {
            vault: tv.vault_ref,
            repos: vec![RepoSnapshot {
                did: tv.alice.did.clone(),
                rev: None,
                records,
            }],
        };
        let me = tv.alice.identity();
        let view = build(
            &snap,
            &ViewContext {
                me: &me,
                accounts: &tv.accounts,
                item_high_water: &BTreeMap::new(),
                meta_high_water: None,
                now: 2_000,
            },
        )
        .unwrap();

        assert!(view.items().contains_key("github"));
        assert!(!view.items().contains_key("old-token"));
        assert!(!view.items().contains_key("legacy-db"));
        assert!(!view.items().contains_key(".dern/index"));
        assert!(!view.items().contains_key("inv-1"));
        assert_eq!(view.active_items().len(), 1);
        assert_eq!(view.trashed_items().len(), 1);
        assert_eq!(view.trashed_items()[0].record.item_id, "item-trash");
        assert_eq!(view.archived_items().len(), 1);
        assert_eq!(view.archived_items()[0].record.item_id, "item-arch");
        assert_eq!(view.index_item().unwrap().record.item_id, INDEX_ITEM_ID);
        assert_eq!(view.invite_items().len(), 1);
    }

    #[test]
    fn cross_vault_envelope_replay_is_rejected() {
        let tv = setup_test_vault();
        let other_vault =
            VaultRef::parse("at:space/did:plc:alice/academy.rawkode.dern.vault/other").unwrap();
        let bob_dev_id = tv.bob.dev.id();
        let bob_pub = tv.bob.dev.public();
        let other_env = vault::wrap_key(
            &other_vault,
            2,
            &VaultKey::generate(),
            &vault::Recipient {
                did: &tv.bob.did,
                device: Some(&bob_dev_id),
                kem: &bob_pub.kem,
            },
            &tv.alice.author(),
            tv.alice.dev.signer(),
        )
        .unwrap();
        let mut records = tv.base_alice_records;
        records.push(raw(
            nsid::ENVELOPE,
            EnvelopeRecord::rkey_for(2, &tv.bob.did, Some(&bob_dev_id), &tv.alice.dev.id()),
            to_value(&other_env),
        ));
        let snap = VaultSnapshot {
            vault: tv.vault_ref,
            repos: vec![RepoSnapshot {
                did: tv.alice.did.clone(),
                rev: None,
                records,
            }],
        };
        let me = tv.alice.identity();
        let view = build(
            &snap,
            &ViewContext {
                me: &me,
                accounts: &tv.accounts,
                item_high_water: &BTreeMap::new(),
                meta_high_water: None,
                now: 2_000,
            },
        )
        .unwrap();
        assert!(!view.has_envelope(2, &tv.bob.did, Some(&bob_dev_id.0)));
    }
}
