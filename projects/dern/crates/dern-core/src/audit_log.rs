//! Signed, tamper-evident, hash-chained team audit log.
//!
//! Each [`AuditEntry`] carries a monotonic zero-based `seq`, a SHA-256
//! `prev_hash` chaining over the immediately preceding entry (absent at
//! `seq == 0`), and an ML-DSA-65 signature produced by a certified device of the
//! acting account over the entry's length-prefixed [`Transcript`].
//!
//! Entries live in each author's own repository, so nothing stops two members
//! writing the same `seq`, or one deleting an entry of their own. When reading
//! the log, [`AuditChain::verify_unordered`] keeps every entry that verifies,
//! whatever branch it is on, and reports forks, gaps left by deleted entries,
//! and entries that fail verification as warnings instead of rejecting the
//! whole log. No member can push another member's entries out of the log, and
//! a reader that verified a head before refuses a log that no longer lists it.
//!
//! An entry is checked against the signer's validity now, not at the time it
//! claims, since that time is the signer's own word. An entry signed by a
//! device revoked since, or by an account no longer a member, is kept only
//! when a later entry from a current member's active device chains over it:
//! that member's client accepted it before appending. Otherwise it is
//! reported as unconfirmed, so a revoked device or a removed member cannot
//! add entries, and an ordinary revocation does not break the log.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Write as _};

use serde::{Deserialize, Serialize};

use crate::cert::VerifiedAccount;
use crate::crypto::{Signer, VerifyingKey};
use crate::encoding::{Bytes, Transcript, hex};
use crate::nsid;
use crate::records::{AuthorRef, types};
use crate::{Error, Result};

/// Maximum number of metadata entries attached to a single [`AuditEntry`].
pub const MAX_AUDIT_METADATA_ENTRIES: usize = 64;

/// Auditable security and administrative event kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AuditAction {
    /// A secret item was read or decrypted.
    ItemAccessed,
    /// One or more secret items were exported.
    ItemExported,
    /// A member was added to a vault or had their role updated.
    MemberAdded,
    /// A member was removed or a device was revoked.
    MemberRevoked,
    /// A vault epoch key or account root key was rotated.
    KeyRotated,
    /// Travel Mode was enabled, disabled, or a vault's travel flag changed.
    TravelModeChanged,
    /// A Shamir recovery share was sealed and issued to a trusted contact.
    RecoveryShareIssued,
    /// An ephemeral workload credential or bundle was issued via OIDC federation.
    WorkloadIssued,
}

impl AuditAction {
    /// Canonical camelCase wire label matching `academy.rawkode.dern.audit`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ItemAccessed => "itemAccessed",
            Self::ItemExported => "itemExported",
            Self::MemberAdded => "memberAdded",
            Self::MemberRevoked => "memberRevoked",
            Self::KeyRotated => "keyRotated",
            Self::TravelModeChanged => "travelModeChanged",
            Self::RecoveryShareIssued => "recoveryShareIssued",
            Self::WorkloadIssued => "workloadIssued",
        }
    }

    /// Parses an audit action from its camelCase, `PascalCase`, or `snake_case` name.
    pub fn parse(s: &str) -> Result<Self> {
        match s.trim() {
            "itemAccessed" | "ItemAccessed" | "item_accessed" => Ok(Self::ItemAccessed),
            "itemExported" | "ItemExported" | "item_exported" => Ok(Self::ItemExported),
            "memberAdded" | "MemberAdded" | "member_added" => Ok(Self::MemberAdded),
            "memberRevoked" | "MemberRevoked" | "member_revoked" => Ok(Self::MemberRevoked),
            "keyRotated" | "KeyRotated" | "key_rotated" => Ok(Self::KeyRotated),
            "travelModeChanged" | "TravelModeChanged" | "travel_mode_changed" => {
                Ok(Self::TravelModeChanged)
            }
            "recoveryShareIssued" | "RecoveryShareIssued" | "recovery_share_issued" => {
                Ok(Self::RecoveryShareIssued)
            }
            "workloadIssued" | "WorkloadIssued" | "workload_issued" => Ok(Self::WorkloadIssued),
            other => Err(Error::malformed("audit action", other)),
        }
    }
}

impl fmt::Display for AuditAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One append-only, hash-chained, ML-DSA-65 signed audit log entry
/// (`academy.rawkode.dern.audit`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditEntry {
    /// Lexicon type (`academy.rawkode.dern.audit`).
    #[serde(rename = "$type")]
    pub ty: String,
    /// Vault or team scope identifier (`at:space/...`).
    pub vault: String,
    /// Zero-based monotonic sequence number (`0, 1, 2, ...`).
    pub seq: u64,
    /// Unix timestamp in seconds when the event occurred.
    pub timestamp: u64,
    /// Event action category.
    pub action: AuditAction,
    /// Acting account and certified device that signed this entry.
    pub actor: AuthorRef,
    /// Optional non-secret target identifier (item ID, member DID, subject, etc.).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// Optional non-secret structured metadata key/value pairs.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: BTreeMap<String, String>,
    /// SHA-256 digest of the immediately preceding entry (`None` for `seq == 0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prev_hash: Option<Bytes>,
    /// ML-DSA-65 signature by `actor` over [`Self::transcript`].
    pub sig: Bytes,
}

impl AuditEntry {
    /// Canonical record key for sequence number `seq` (`a<12-digit seq>`).
    #[must_use]
    pub fn rkey_for(seq: u64) -> String {
        format!("a{seq:012}")
    }

    /// Length-prefixed domain-separated transcript signed by `actor`.
    #[must_use]
    pub fn transcript(&self) -> Transcript {
        let mut t = Transcript::new("dern/v2/audit");
        t.append_str("ty", &self.ty)
            .append_str("vault", &self.vault)
            .append_u64("seq", self.seq)
            .append_u64("timestamp", self.timestamp)
            .append_str("action", self.action.as_str())
            .append_str("actor.did", &self.actor.did)
            .append_str("actor.device", &self.actor.device.0)
            .append_opt("target", self.target.as_deref().map(str::as_bytes))
            .append_u64("metadataCount", self.metadata.len() as u64);
        for (k, v) in &self.metadata {
            t.append_str("meta.key", k).append_str("meta.val", v);
        }
        t.append_opt("prevHash", self.prev_hash.as_ref().map(Bytes::as_slice));
        t
    }

    /// SHA-256 hash of this entry (transcript plus signature) that the next
    /// entry's `prev_hash` must equal.
    #[must_use]
    pub fn entry_hash(&self) -> [u8; 32] {
        let mut t = self.transcript();
        t.append("sig", self.sig.as_slice());
        t.digest()
    }

    /// Verifies the ML-DSA-65 signature on this entry against `author_key`.
    pub fn verify_sig(&self, author_key: &VerifyingKey) -> Result<()> {
        author_key.verify("audit entry", self.transcript().as_bytes(), &self.sig)
    }

    /// Converts this entry into a SIEM-friendly JSONL record structure.
    #[must_use]
    pub fn to_siem_record(&self) -> SiemAuditRecord {
        SiemAuditRecord {
            schema: "academy.rawkode.dern.audit/v1".into(),
            vault: self.vault.clone(),
            seq: self.seq,
            timestamp: self.timestamp,
            action: self.action,
            actor_did: self.actor.did.clone(),
            actor_device: self.actor.device.0.clone(),
            target: self.target.clone(),
            metadata: self.metadata.clone(),
            prev_hash: self.prev_hash.as_ref().map(|b| hex(b.as_slice())),
            entry_hash: hex(&self.entry_hash()),
        }
    }
}

/// SIEM-formatted JSONL representation of one verified [`AuditEntry`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SiemAuditRecord {
    /// SIEM schema tag (`"academy.rawkode.dern.audit/v1"`).
    pub schema: String,
    /// Vault or scope reference.
    pub vault: String,
    /// Sequence number within the chain.
    pub seq: u64,
    /// Event timestamp in Unix seconds.
    pub timestamp: u64,
    /// Audit action type.
    pub action: AuditAction,
    /// Acting account DID.
    pub actor_did: String,
    /// Acting certified device ID.
    pub actor_device: String,
    /// Optional target identifier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// Optional non-secret structured metadata.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: BTreeMap<String, String>,
    /// Lowercase hex SHA-256 digest of the previous entry, if `seq > 0`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prev_hash: Option<String>,
    /// Lowercase hex SHA-256 digest of this entry.
    pub entry_hash: String,
}

/// Verified, append-only hash-chained team audit log for one vault or scope.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AuditChain {
    vault: String,
    entries: Vec<AuditEntry>,
    /// Index in `entries` of the entry the next one chains onto.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    head: Option<usize>,
    /// Listed entries left out of the chain, and why.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    warnings: Vec<String>,
}

/// SHA-256 of an entry, as stored in the next entry's `prev_hash`.
type EntryHash = [u8; 32];

/// Whether an entry stands on its own or needs a later entry to confirm it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Standing {
    /// Signed by an active device of a current member.
    Confirmed,
    /// Signed by a device revoked since, or by a former member.
    Unconfirmed(&'static str),
}

/// Checks everything about one entry that does not depend on its neighbours:
/// type, vault, metadata size, the shape of `prev_hash`, and the signature by
/// a certified device of the actor's account. `members` are the vault's
/// current members, when known.
fn check_entry(
    vault: &str,
    entry: &AuditEntry,
    accounts: &BTreeMap<String, VerifiedAccount>,
    members: Option<&BTreeSet<String>>,
) -> Result<Standing> {
    if entry.ty != nsid::AUDIT_LOG {
        return Err(Error::Malformed {
            what: "audit entry",
            detail: format!(
                "unexpected $type {:?}, expected {:?}",
                entry.ty,
                nsid::AUDIT_LOG
            ),
        });
    }
    if entry.vault != vault {
        return Err(Error::Protocol(format!(
            "audit entry {} belongs to vault {}, expected {vault}",
            entry.seq, entry.vault
        )));
    }
    if entry.metadata.len() > MAX_AUDIT_METADATA_ENTRIES {
        return Err(Error::malformed(
            "audit entry",
            format!("metadata exceeds {MAX_AUDIT_METADATA_ENTRIES} entries"),
        ));
    }
    match (entry.seq, &entry.prev_hash) {
        (0, None) => {}
        (0, Some(_)) => {
            return Err(Error::Protocol(
                "genesis audit entry (seq 0) must not carry prev_hash".into(),
            ));
        }
        (seq, None) => {
            return Err(Error::Protocol(format!(
                "audit entry seq {seq} is missing prev_hash"
            )));
        }
        (seq, Some(prev_hash)) => {
            if prev_hash.as_slice().len() != 32 {
                return Err(Error::Protocol(format!(
                    "audit entry seq {seq} has a malformed prev_hash"
                )));
            }
        }
    }
    let account = accounts.get(&entry.actor.did).ok_or_else(|| {
        Error::NotAuthorized(format!("untrusted audit actor account {}", entry.actor.did))
    })?;
    let device = account.any_device(&entry.actor.device).ok_or_else(|| {
        Error::NotFound(format!(
            "certified device {} of {}",
            entry.actor.device, entry.actor.did
        ))
    })?;
    entry.verify_sig(&device.public.sign)?;
    Ok(if !account.devices.contains_key(&entry.actor.device) {
        Standing::Unconfirmed("signed by a device revoked since")
    } else if members.is_some_and(|m| !m.contains(&entry.actor.did)) {
        Standing::Unconfirmed("signed by a former member")
    } else {
        Standing::Confirmed
    })
}

/// Most entries a missing stretch of the log may span and still be bridged
/// when choosing the head to append on. Entries after a longer gap are still
/// listed; only new appends do not continue from them.
pub const MAX_AUDIT_GAP: u64 = 1024;

/// One verified entry in [`AuditTree`].
struct AuditNode {
    entry: AuditEntry,
    hash: EntryHash,
    standing: Standing,
    /// Whether the chain up to a pinned head holds this entry.
    pinned: bool,
    parent: Option<usize>,
    children: Vec<usize>,
    /// Length of the longest counted branch from here, or 0 if this entry
    /// does not count.
    depth: usize,
}

impl AuditNode {
    fn counts(&self) -> bool {
        self.depth > 0
    }
}

/// Verified entries linked by `prev_hash`, for [`AuditChain::verify_unordered`].
#[derive(Default)]
struct AuditTree {
    nodes: Vec<AuditNode>,
    by_hash: BTreeMap<EntryHash, usize>,
    /// Genesis entries (`seq == 0`).
    roots: Vec<usize>,
    /// Entries whose predecessor is not among the verified entries.
    detached: Vec<usize>,
}

impl AuditTree {
    fn insert(&mut self, entry: AuditEntry, standing: Standing) {
        let hash = entry.entry_hash();
        self.by_hash.insert(hash, self.nodes.len());
        self.nodes.push(AuditNode {
            entry,
            hash,
            standing,
            pinned: false,
            parent: None,
            children: Vec::new(),
            depth: 0,
        });
    }

    fn link(&mut self) {
        for i in 0..self.nodes.len() {
            match prev_hash_of(&self.nodes[i].entry) {
                None => self.roots.push(i),
                Some(prev) => {
                    if let Some(&parent) = self.by_hash.get(&prev)
                        && self.nodes[parent].entry.seq.checked_add(1)
                            == Some(self.nodes[i].entry.seq)
                    {
                        self.nodes[i].parent = Some(parent);
                        self.nodes[parent].children.push(i);
                    } else {
                        self.detached.push(i);
                    }
                }
            }
        }
    }

    /// Entries up to one this reader verified before count whoever signed
    /// them: they were accepted while their signer was in good standing.
    fn confirm_ancestors(&mut self, hash: &EntryHash) {
        let mut at = self.by_hash.get(hash).copied();
        while let Some(i) = at {
            self.nodes[i].pinned = true;
            at = self.nodes[i].parent;
        }
    }

    /// Children first: an entry counts if it is confirmed, pinned, or a
    /// counted entry follows it.
    fn measure(&mut self) {
        let mut order: Vec<usize> = (0..self.nodes.len()).collect();
        order.sort_by_key(|&i| std::cmp::Reverse(self.nodes[i].entry.seq));
        for i in order {
            let node = &self.nodes[i];
            let below = node
                .children
                .iter()
                .map(|&c| self.nodes[c].depth)
                .max()
                .unwrap_or(0);
            if below > 0 || node.pinned || node.standing == Standing::Confirmed {
                self.nodes[i].depth = 1 + below;
            }
        }
    }

    /// The entry to append on. Starting before genesis, each step moves to
    /// the counted direct child with the deepest verified subtree (and lowest
    /// hash on a tie). Only when no direct child exists (i.e. an entry was
    /// deleted) does it bridge across a gap of up to [`MAX_AUDIT_GAP`]
    /// missing entries to the deepest, earliest-`seq` detached entry, so a
    /// detached entry with an inflated `seq` can never bypass an unbroken
    /// chain.
    fn head(&self) -> Option<usize> {
        let mut tip: Option<usize> = None;
        loop {
            let (children, first) = match tip {
                None => (&self.roots, 0),
                Some(t) => (
                    &self.nodes[t].children,
                    self.nodes[t].entry.seq.saturating_add(1),
                ),
            };
            let direct = children
                .iter()
                .copied()
                .filter(|&i| self.nodes[i].counts())
                .max_by(|&a, &b| {
                    self.nodes[a]
                        .depth
                        .cmp(&self.nodes[b].depth)
                        .then_with(|| self.nodes[b].hash.cmp(&self.nodes[a].hash))
                });
            let next = direct.or_else(|| {
                self.detached
                    .iter()
                    .copied()
                    .filter(|&i| {
                        if !self.nodes[i].counts() {
                            return false;
                        }
                        let seq = self.nodes[i].entry.seq;
                        seq >= first && seq - first <= MAX_AUDIT_GAP
                    })
                    .max_by(|&a, &b| {
                        self.nodes[a]
                            .depth
                            .cmp(&self.nodes[b].depth)
                            .then_with(|| self.nodes[b].entry.seq.cmp(&self.nodes[a].entry.seq))
                            .then_with(|| self.nodes[b].hash.cmp(&self.nodes[a].hash))
                    })
            });
            match next {
                Some(next) => tip = Some(next),
                None => return tip,
            }
        }
    }

    /// Warnings about entries left out, entries whose predecessor is missing,
    /// and sequence numbers that hold more than one entry.
    fn warnings(&self) -> Vec<String> {
        let mut warnings = Vec::new();
        let mut by_seq: BTreeMap<u64, usize> = BTreeMap::new();
        for node in &self.nodes {
            let short = &hex(&node.hash)[..16];
            if !node.counts() {
                let Standing::Unconfirmed(why) = node.standing else {
                    continue;
                };
                warnings.push(format!(
                    "audit entry seq {} by {} ({short}) is left out: it was {why}, \
                     and no later entry confirms it",
                    node.entry.seq, node.entry.actor.did,
                ));
                continue;
            }
            *by_seq.entry(node.entry.seq).or_default() += 1;
        }
        for &i in &self.detached {
            let node = &self.nodes[i];
            if !node.counts() {
                continue;
            }
            let prev = prev_hash_of(&node.entry).map_or_else(String::new, |h| hex(&h));
            warnings.push(format!(
                "audit entry seq {} by {} ({}) follows entry {} at seq {}, which is not \
                 among the verified entries: it was deleted, never published, or failed \
                 verification",
                node.entry.seq,
                node.entry.actor.did,
                &hex(&node.hash)[..16],
                &prev[..16.min(prev.len())],
                node.entry.seq.saturating_sub(1),
            ));
        }
        for (seq, count) in by_seq {
            if count > 1 {
                warnings.push(format!(
                    "audit log holds {count} entries at seq {seq}: members appended at once, \
                     or one forked the log"
                ));
            }
        }
        warnings
    }
}

fn prev_hash_of(entry: &AuditEntry) -> Option<EntryHash> {
    entry
        .prev_hash
        .as_ref()
        .and_then(|h| EntryHash::try_from(h.as_slice()).ok())
}

impl AuditChain {
    /// Creates an empty audit chain scoped to `vault`.
    #[must_use]
    pub fn new(vault: impl Into<String>) -> Self {
        Self {
            vault: vault.into(),
            entries: Vec::new(),
            head: None,
            warnings: Vec::new(),
        }
    }

    /// The vault or scope this chain covers.
    #[must_use]
    pub fn vault(&self) -> &str {
        &self.vault
    }

    /// Every verified entry, ordered by `seq` and then entry hash. A log
    /// read with [`Self::verify_unordered`] may hold two entries at one `seq`
    /// (a fork) or skip one (a deleted entry); [`Self::warnings`] says where.
    #[must_use]
    pub fn entries(&self) -> &[AuditEntry] {
        &self.entries
    }

    /// Consumes the chain and returns all entries.
    #[must_use]
    pub fn into_entries(self) -> Vec<AuditEntry> {
        self.entries
    }

    /// Number of entries in the chain.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the chain has zero entries.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// What is wrong with the listed log: entries that failed verification
    /// or that no current member confirms (left out), entries whose
    /// predecessor is missing, and sequence numbers holding more than one
    /// entry.
    #[must_use]
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// Adds warnings about listed entries rejected before verification.
    pub fn add_warnings(&mut self, warnings: impl IntoIterator<Item = String>) {
        self.warnings.extend(warnings);
    }

    /// The entry the next appended entry chains onto, if any.
    #[must_use]
    pub fn head(&self) -> Option<&AuditEntry> {
        self.head.and_then(|i| self.entries.get(i))
    }

    /// SHA-256 digest of the chain head, if non-empty.
    #[must_use]
    pub fn head_hash(&self) -> Option<[u8; 32]> {
        self.head().map(AuditEntry::entry_hash)
    }

    /// Next expected sequence number (`0` for an empty chain).
    #[must_use]
    pub fn next_seq(&self) -> u64 {
        self.head().map_or(0, |e| e.seq.saturating_add(1))
    }

    /// Appends and ML-DSA-65 signs a new entry chained onto the current head.
    pub fn append(
        &mut self,
        action: AuditAction,
        timestamp: u64,
        actor: &AuthorRef,
        signer: &dyn Signer,
        target: Option<&str>,
        metadata: BTreeMap<String, String>,
    ) -> Result<&AuditEntry> {
        if self.vault.trim().is_empty() {
            return Err(Error::malformed("audit chain", "vault must not be empty"));
        }
        if actor.did.trim().is_empty() || actor.device.0.trim().is_empty() {
            return Err(Error::malformed(
                "audit entry",
                "actor DID and device must not be empty",
            ));
        }
        if metadata.len() > MAX_AUDIT_METADATA_ENTRIES {
            return Err(Error::malformed(
                "audit entry",
                format!("metadata exceeds {MAX_AUDIT_METADATA_ENTRIES} entries"),
            ));
        }
        let seq = match self.head() {
            None => 0,
            Some(head) => head
                .seq
                .checked_add(1)
                .ok_or_else(|| Error::Protocol("audit log sequence overflow".into()))?,
        };
        let prev_hash = self.head().map(|e| Bytes::from(e.entry_hash()));
        let mut entry = AuditEntry {
            ty: types::AUDIT_LOG.into(),
            vault: self.vault.clone(),
            seq,
            timestamp,
            action,
            actor: actor.clone(),
            target: target.map(str::to_owned),
            metadata,
            prev_hash,
            sig: Bytes::default(),
        };
        entry.sig = signer.sign(entry.transcript().as_bytes());
        let hash = entry.entry_hash();
        let at = self
            .entries
            .partition_point(|e| (e.seq, e.entry_hash()) < (seq, hash));
        self.entries.insert(at, entry);
        self.head = Some(at);
        Ok(&self.entries[at])
    }

    /// Strictly verifies `entries` in the exact slice order supplied:
    /// checks sequence continuity (`0..entries.len()`, catching gaps,
    /// duplicates, and reordering), `prev_hash` SHA-256 links, vault scope,
    /// certified device key lookup in `accounts`, and ML-DSA-65 signatures.
    /// An entry signed by a device revoked since must be followed by an entry
    /// from an active device.
    pub fn verify(
        vault: &str,
        entries: &[AuditEntry],
        accounts: &BTreeMap<String, VerifiedAccount>,
    ) -> Result<Self> {
        if vault.trim().is_empty() {
            return Err(Error::malformed("audit chain", "vault must not be empty"));
        }
        let mut unconfirmed = None;
        for (idx, entry) in entries.iter().enumerate() {
            let expected_seq = u64::try_from(idx)
                .map_err(|_| Error::Protocol("audit log sequence overflow".into()))?;
            if entry.seq != expected_seq {
                return Err(Error::Protocol(format!(
                    "audit sequence gap or reordering at index {expected_seq}: got seq {}",
                    entry.seq
                )));
            }
            match check_entry(vault, entry, accounts, None)? {
                Standing::Confirmed => unconfirmed = None,
                Standing::Unconfirmed(why) => {
                    unconfirmed.get_or_insert((entry.seq, why));
                }
            }
            if idx > 0 && prev_hash_of(entry) != Some(entries[idx - 1].entry_hash()) {
                return Err(Error::Protocol(format!(
                    "audit hash mismatch at seq {expected_seq}"
                )));
            }
        }
        if let Some((seq, why)) = unconfirmed {
            return Err(Error::NotAuthorized(format!(
                "audit entry seq {seq} was {why}, and no later entry confirms it"
            )));
        }
        Ok(Self {
            vault: vault.to_owned(),
            entries: entries.to_vec(),
            head: entries.len().checked_sub(1),
            warnings: Vec::new(),
        })
    }

    /// Rebuilds the log like [`Self::verify_unordered`], checking every pinned
    /// branch tip in `pinned`. Every pinned entry must still be listed or the
    /// log is refused with [`Error::Rollback`].
    pub fn verify_unordered_with_pins(
        vault: &str,
        entries: Vec<AuditEntry>,
        accounts: &BTreeMap<String, VerifiedAccount>,
        members: &BTreeSet<String>,
        pinned: &[(u64, EntryHash)],
    ) -> Result<Self> {
        if vault.trim().is_empty() {
            return Err(Error::malformed("audit chain", "vault must not be empty"));
        }
        for &(seq, hash) in pinned {
            if !entries.iter().any(|e| e.entry_hash() == hash) {
                return Err(Error::Rollback(format!(
                    "audit log of {vault} no longer holds entry seq {seq} verified before"
                )));
            }
        }
        let mut warnings = Vec::new();
        let mut tree = AuditTree::default();
        for entry in entries {
            if tree.by_hash.contains_key(&entry.entry_hash()) {
                continue;
            }
            match check_entry(vault, &entry, accounts, Some(members)) {
                Ok(standing) => tree.insert(entry, standing),
                Err(e) => warnings.push(format!(
                    "audit entry seq {} by {} was rejected: {e}",
                    entry.seq, entry.actor.did
                )),
            }
        }
        tree.link();
        for &(_, hash) in pinned {
            tree.confirm_ancestors(&hash);
        }
        tree.measure();
        warnings.extend(tree.warnings());
        let head_hash = tree.head().map(|i| tree.nodes[i].hash);
        let mut kept: Vec<(u64, EntryHash, AuditEntry)> = tree
            .nodes
            .into_iter()
            .filter(AuditNode::counts)
            .map(|n| (n.entry.seq, n.hash, n.entry))
            .collect();
        kept.sort_by_key(|(seq, hash, _)| (*seq, *hash));
        let head = head_hash.and_then(|h| kept.iter().position(|(_, hash, _)| *hash == h));
        Ok(Self {
            vault: vault.to_owned(),
            entries: kept.into_iter().map(|(_, _, e)| e).collect(),
            head,
            warnings,
        })
    }

    /// Computes the updated set of pinned branch tips given `existing` tips:
    /// retains every previously pinned tip that is not a strict ancestor of
    /// the current [`Self::head`], and includes [`Self::head`], so switching
    /// branches or equal-`seq` forks never unpins a previously verified branch.
    #[must_use]
    pub fn merge_audit_pins(&self, existing: &[(u64, EntryHash)]) -> Vec<(u64, EntryHash)> {
        let mut by_hash: std::collections::BTreeMap<EntryHash, &AuditEntry> =
            std::collections::BTreeMap::new();
        for e in &self.entries {
            by_hash.insert(e.entry_hash(), e);
        }
        let mut head_ancestors: BTreeSet<EntryHash> = BTreeSet::new();
        let mut cur = self.head();
        while let Some(entry) = cur {
            let h = entry.entry_hash();
            if !head_ancestors.insert(h) {
                break;
            }
            cur = prev_hash_of(entry).and_then(|p| by_hash.get(&p).copied());
        }
        let mut out: Vec<(u64, EntryHash)> = existing
            .iter()
            .copied()
            .filter(|(_, h)| !head_ancestors.contains(h))
            .collect();
        if let Some(head) = self.head() {
            let pair = (head.seq, head.entry_hash());
            if !out.contains(&pair) {
                out.push(pair);
            }
        }
        out
    }

    /// Rebuilds the log from entries listed in any order, across every
    /// member's repository, keeping every entry that verifies.
    ///
    /// Entries that fail [`Self::verify`]'s per-entry checks are left out.
    /// The rest are linked through their `prev_hash`. An entry signed by a
    /// device revoked since, or by an actor not in `members` (the vault's
    /// current members), counts only if an entry from a current member's
    /// active device follows it, or if it is part of the chain up to
    /// `pinned`; otherwise it is left out. Every other entry is kept, so no
    /// member can push another member's entries out of the log: two entries
    /// at one `seq` (members appending at once, or a fork) are both kept, and
    /// entries after a deleted one are kept. [`Self::warnings`] reports each
    /// fork, gap and left-out entry.
    ///
    /// The head that new entries chain onto follows the longest counted
    /// branch from genesis, the lowest entry hash on a tie, and continues
    /// across a gap of up to [`MAX_AUDIT_GAP`] missing entries, so every
    /// reader appends on the same entry.
    ///
    /// `pinned` is the head `(seq, entry hash)` this reader verified before.
    /// If that entry is no longer listed, it was deleted, and nothing later
    /// would show it was ever there: the log is refused with
    /// [`Error::Rollback`]. A listed entry that no longer verifies is not a
    /// deletion; it is reported like any other.
    pub fn verify_unordered(
        vault: &str,
        entries: Vec<AuditEntry>,
        accounts: &BTreeMap<String, VerifiedAccount>,
        members: &BTreeSet<String>,
        pinned: Option<(u64, EntryHash)>,
    ) -> Result<Self> {
        let pins: Vec<(u64, EntryHash)> = pinned.into_iter().collect();
        Self::verify_unordered_with_pins(vault, entries, accounts, members, &pins)
    }

    /// Exports the verified audit log in newline-delimited JSON (JSONL) format
    /// suitable for SIEM ingestion.
    #[must_use]
    pub fn to_jsonl(&self) -> String {
        let mut out = String::new();
        for entry in &self.entries {
            let line = serde_json::to_string(&entry.to_siem_record())
                .expect("SIEM audit record serializes");
            let _ = writeln!(out, "{line}");
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::cert::{self, AccountRecords};
    use crate::keys::{AccountKeys, DeviceKeys, DeviceKind};

    const VAULT: &str = "at:space/did:plc:alice/academy.rawkode.dern.vault/team";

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
            let recs = AccountRecords {
                root: Some(cert::sign_root(did, &acct, 10)),
                root_rotations: vec![],
                devices: vec![
                    cert::certify_device(
                        did,
                        acct.root(),
                        &dev.public(),
                        "laptop",
                        DeviceKind::Full,
                        10,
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
    }

    #[test]
    fn append_verify_and_jsonl_cover_all_audit_actions() {
        let alice = Actor::new("did:plc:alice");
        let bob = Actor::new("did:plc:bob");
        let accounts = BTreeMap::from([
            (alice.did.clone(), alice.verified.clone()),
            (bob.did.clone(), bob.verified.clone()),
        ]);

        let mut chain = AuditChain::new(VAULT);
        let actions = [
            AuditAction::MemberAdded,
            AuditAction::ItemAccessed,
            AuditAction::ItemExported,
            AuditAction::KeyRotated,
            AuditAction::TravelModeChanged,
            AuditAction::RecoveryShareIssued,
            AuditAction::WorkloadIssued,
            AuditAction::MemberRevoked,
        ];
        for (i, &action) in actions.iter().enumerate() {
            let actor = if i % 2 == 0 { &alice } else { &bob };
            chain
                .append(
                    action,
                    1_700_000_000 + u64::try_from(i).unwrap(),
                    &actor.author(),
                    actor.dev.signer(),
                    Some(&format!("target-{i}")),
                    BTreeMap::from([("index".into(), i.to_string())]),
                )
                .unwrap();
        }

        let verified = AuditChain::verify(VAULT, chain.entries(), &accounts).unwrap();
        assert_eq!(verified.len(), actions.len());

        let jsonl = verified.to_jsonl();
        let lines: Vec<&str> = jsonl.lines().collect();
        assert_eq!(lines.len(), actions.len());
        for (i, line) in lines.iter().enumerate() {
            let rec: SiemAuditRecord = serde_json::from_str(line).unwrap();
            assert_eq!(rec.seq, u64::try_from(i).unwrap());
            assert_eq!(rec.action, actions[i]);
            assert_eq!(rec.vault, VAULT);
            if i == 0 {
                assert!(rec.prev_hash.is_none());
            } else {
                assert!(rec.prev_hash.is_some());
            }
        }
    }

    #[test]
    fn verify_rejects_gaps_reordering_hash_mismatch_untrusted_keys_and_bad_sigs() {
        let alice = Actor::new("did:plc:alice");
        let bob = Actor::new("did:plc:bob");
        let accounts = BTreeMap::from([(alice.did.clone(), alice.verified.clone())]);

        let mut chain = AuditChain::new(VAULT);
        chain
            .append(
                AuditAction::ItemAccessed,
                100,
                &alice.author(),
                alice.dev.signer(),
                Some("item-1"),
                BTreeMap::new(),
            )
            .unwrap();
        chain
            .append(
                AuditAction::ItemExported,
                101,
                &alice.author(),
                alice.dev.signer(),
                Some("item-1"),
                BTreeMap::new(),
            )
            .unwrap();
        chain
            .append(
                AuditAction::KeyRotated,
                102,
                &alice.author(),
                alice.dev.signer(),
                None,
                BTreeMap::new(),
            )
            .unwrap();

        let entries = chain.entries().to_vec();

        // 1. Sequence gap (delete entry 1).
        let gapped = vec![entries[0].clone(), entries[2].clone()];
        assert!(AuditChain::verify(VAULT, &gapped, &accounts).is_err());

        // 2. Reordering (swap entries 0 and 1).
        let reordered = vec![entries[1].clone(), entries[0].clone(), entries[2].clone()];
        assert!(AuditChain::verify(VAULT, &reordered, &accounts).is_err());

        // 3. Hash mismatch on prev_hash.
        let mut bad_hash = entries.clone();
        bad_hash[1].prev_hash = Some(Bytes(vec![0xAA; 32]));
        assert!(AuditChain::verify(VAULT, &bad_hash, &accounts).is_err());

        // 4. Genesis entry carrying prev_hash.
        let mut bad_genesis = entries.clone();
        bad_genesis[0].prev_hash = Some(Bytes(vec![0x11; 32]));
        assert!(AuditChain::verify(VAULT, &bad_genesis, &accounts).is_err());

        // 5. Tampered payload (signature invalidated).
        let mut tampered_target = entries.clone();
        tampered_target[0].target = Some("tampered".into());
        assert!(matches!(
            AuditChain::verify(VAULT, &tampered_target, &accounts),
            Err(Error::BadSignature(_))
        ));

        // 6. Unknown account DID.
        let mut unknown_acct = AuditChain::new(VAULT);
        unknown_acct
            .append(
                AuditAction::MemberAdded,
                200,
                &bob.author(),
                bob.dev.signer(),
                None,
                BTreeMap::new(),
            )
            .unwrap();
        assert!(AuditChain::verify(VAULT, unknown_acct.entries(), &accounts).is_err());
    }

    #[test]
    fn verify_rejects_uncertified_and_revoked_device_keys() {
        let alice = Actor::new("did:plc:alice");
        let rogue = DeviceKeys::generate();
        let accounts = BTreeMap::from([(alice.did.clone(), alice.verified.clone())]);

        let mut chain = AuditChain::new(VAULT);
        chain
            .append(
                AuditAction::ItemAccessed,
                100,
                &alice.author(),
                alice.dev.signer(),
                Some("item-1"),
                BTreeMap::new(),
            )
            .unwrap();

        let mut uncertified = AuditChain::new(VAULT);
        uncertified
            .append(
                AuditAction::MemberAdded,
                200,
                &AuthorRef {
                    did: alice.did.clone(),
                    device: rogue.id(),
                },
                rogue.signer(),
                None,
                BTreeMap::new(),
            )
            .unwrap();
        assert!(AuditChain::verify(VAULT, uncertified.entries(), &accounts).is_err());

        let revoked_rec = cert::revoke_device(&alice.did, alice.acct.root(), &alice.dev.id(), 50);
        let recs_after_revoke = AccountRecords {
            root: Some(cert::sign_root(&alice.did, &alice.acct, 10)),
            devices: vec![
                cert::certify_device(
                    &alice.did,
                    alice.acct.root(),
                    &alice.dev.public(),
                    "laptop",
                    DeviceKind::Full,
                    10,
                )
                .unwrap(),
            ],
            revocations: vec![revoked_rec],
            root_rotations: vec![],
        };
        let alice_revoked =
            VerifiedAccount::verify(&alice.did, &recs_after_revoke, None, &BTreeSet::new())
                .unwrap();
        let revoked_accounts = BTreeMap::from([(alice.did.clone(), alice_revoked)]);
        assert!(AuditChain::verify(VAULT, chain.entries(), &revoked_accounts).is_err());
    }

    fn append_on(chain: &AuditChain, actor: &Actor, timestamp: u64) -> AuditChain {
        let mut next = chain.clone();
        next.append(
            AuditAction::ItemAccessed,
            timestamp,
            &actor.author(),
            actor.dev.signer(),
            None,
            BTreeMap::new(),
        )
        .unwrap();
        next
    }

    #[test]
    fn verify_unordered_keeps_both_sides_of_a_fork() {
        let alice = Actor::new("did:plc:alice");
        let bob = Actor::new("did:plc:bob");
        let accounts = BTreeMap::from([
            (alice.did.clone(), alice.verified.clone()),
            (bob.did.clone(), bob.verified.clone()),
        ]);
        let members: BTreeSet<String> = accounts.keys().cloned().collect();
        let genesis = append_on(&AuditChain::new(VAULT), &alice, 100);
        let left = append_on(&genesis, &alice, 101);
        let right = append_on(&genesis, &bob, 101);
        let left_entry = left.entries()[1].clone();
        let right_entry = right.entries()[1].clone();

        // Two entries with the same seq are both kept, in any listing order,
        // and the fork is reported. The head is the lower hash.
        let listed = vec![
            right_entry.clone(),
            genesis.entries()[0].clone(),
            left_entry.clone(),
        ];
        let chain =
            AuditChain::verify_unordered(VAULT, listed.clone(), &accounts, &members, None).unwrap();
        let mut reversed = listed;
        reversed.reverse();
        assert_eq!(
            AuditChain::verify_unordered(VAULT, reversed, &accounts, &members, None).unwrap(),
            chain
        );
        assert_eq!(chain.len(), 3);
        assert!(chain.entries().contains(&left_entry));
        assert!(chain.entries().contains(&right_entry));
        assert_eq!(chain.warnings().len(), 1);
        assert!(chain.warnings()[0].contains("2 entries at seq 1"));
        let winner = if left_entry.entry_hash() < right_entry.entry_hash() {
            &left_entry
        } else {
            &right_entry
        };
        assert_eq!(chain.head(), Some(winner));
        assert_eq!(chain.next_seq(), 2);

        // A longer branch moves the head, but the other branch stays listed:
        // no member can push another member's entries out of the log.
        let loser = if winner == &left_entry { &right } else { &left };
        let extended = append_on(&append_on(loser, &bob, 102), &bob, 103);
        let mut listed = extended.entries().to_vec();
        listed.push(winner.clone());
        let chain = AuditChain::verify_unordered(VAULT, listed, &accounts, &members, None).unwrap();
        assert_eq!(chain.len(), 5);
        assert!(chain.entries().contains(winner));
        assert_eq!(chain.head(), extended.head());
        assert!(chain.to_jsonl().contains(&hex(&winner.entry_hash())));

        // An entry that fails verification is reported, not fatal.
        let mut forged = extended.entries().to_vec();
        forged[3].target = Some("forged".into());
        let chain = AuditChain::verify_unordered(VAULT, forged, &accounts, &members, None).unwrap();
        assert_eq!(chain.len(), 3);
        assert!(chain.warnings()[0].contains("rejected"));
    }

    #[test]
    fn verify_unordered_keeps_entries_after_a_deleted_one_and_appends_past_the_gap() {
        let alice = Actor::new("did:plc:alice");
        let bob = Actor::new("did:plc:bob");
        let accounts = BTreeMap::from([
            (alice.did.clone(), alice.verified.clone()),
            (bob.did.clone(), bob.verified.clone()),
        ]);
        let members: BTreeSet<String> = accounts.keys().cloned().collect();
        let mut log = append_on(&AuditChain::new(VAULT), &alice, 100);
        log = append_on(&log, &bob, 101);
        log = append_on(&log, &bob, 102);
        log = append_on(&log, &alice, 103);
        log = append_on(&log, &alice, 104);
        let all = log.entries().to_vec();

        // Bob deletes both of his entries: Alice's later entries stay, and
        // the gap is reported.
        let gapped = vec![all[0].clone(), all[3].clone(), all[4].clone()];
        let chain =
            AuditChain::verify_unordered(VAULT, gapped.clone(), &accounts, &members, None).unwrap();
        assert_eq!(chain.entries(), gapped.as_slice());
        assert!(
            chain
                .warnings()
                .iter()
                .any(|w| w.contains("seq 3") && w.contains("deleted")),
            "{:?}",
            chain.warnings()
        );

        // The next entry extends the log after the gap instead of forking it.
        assert_eq!(chain.head(), Some(&all[4]));
        let next = append_on(&chain, &alice, 105);
        assert_eq!(next.head().unwrap().seq, 5);
        assert_eq!(
            next.head().unwrap().prev_hash.as_ref().unwrap().as_slice(),
            all[4].entry_hash().as_slice()
        );

        // Even the genesis entry can be missing.
        let chain =
            AuditChain::verify_unordered(VAULT, all[1..].to_vec(), &accounts, &members, None)
                .unwrap();
        assert_eq!(chain.len(), 4);
        assert_eq!(chain.head(), Some(&all[4]));

        // A gap wider than MAX_AUDIT_GAP is not bridged, but its entries are
        // still listed.
        let mut far = AuditChain::new(VAULT);
        far.entries.push(all[4].clone());
        far.entries[0].seq = MAX_AUDIT_GAP + 10;
        far.entries[0].sig = alice
            .dev
            .signer()
            .sign(far.entries[0].transcript().as_bytes());
        let mut listed = all[..2].to_vec();
        listed.push(far.entries[0].clone());
        let chain = AuditChain::verify_unordered(VAULT, listed, &accounts, &members, None).unwrap();
        assert_eq!(chain.len(), 3);
        assert_eq!(chain.head(), Some(&all[1]));
    }

    fn revoked(actor: &Actor) -> VerifiedAccount {
        let records = AccountRecords {
            root: Some(cert::sign_root(&actor.did, &actor.acct, 10)),
            devices: vec![
                cert::certify_device(
                    &actor.did,
                    actor.acct.root(),
                    &actor.dev.public(),
                    "laptop",
                    DeviceKind::Full,
                    10,
                )
                .unwrap(),
            ],
            revocations: vec![cert::revoke_device(
                &actor.did,
                actor.acct.root(),
                &actor.dev.id(),
                50,
            )],
            root_rotations: vec![],
        };
        VerifiedAccount::verify(&actor.did, &records, None, &BTreeSet::new()).unwrap()
    }

    #[test]
    fn revoking_an_author_device_keeps_its_confirmed_entries() {
        let alice = Actor::new("did:plc:alice");
        let bob = Actor::new("did:plc:bob");
        let accounts = BTreeMap::from([
            (alice.did.clone(), revoked(&alice)),
            (bob.did.clone(), bob.verified.clone()),
        ]);
        let members: BTreeSet<String> = accounts.keys().cloned().collect();
        let first = append_on(&AuditChain::new(VAULT), &alice, 100);
        let confirmed = append_on(&first, &bob, 101);

        // Alice's device was revoked after her entry; Bob's later entry
        // confirms it, so the log still verifies.
        assert!(AuditChain::verify(VAULT, confirmed.entries(), &accounts).is_ok());
        let chain = AuditChain::verify_unordered(
            VAULT,
            confirmed.entries().to_vec(),
            &accounts,
            &members,
            None,
        )
        .unwrap();
        assert_eq!(chain.entries(), confirmed.entries());
        assert_eq!(chain.warnings(), &[] as &[String]);

        // A new entry from the revoked device is not confirmed by anyone.
        let late = append_on(&confirmed, &alice, 200);
        assert!(matches!(
            AuditChain::verify(VAULT, late.entries(), &accounts),
            Err(Error::NotAuthorized(_))
        ));
        let chain =
            AuditChain::verify_unordered(VAULT, late.entries().to_vec(), &accounts, &members, None)
                .unwrap();
        assert_eq!(chain.entries(), confirmed.entries());
        assert!(chain.warnings()[0].contains("revoked"));
    }

    #[test]
    fn entries_from_former_members_need_a_current_member_to_confirm_them() {
        let alice = Actor::new("did:plc:alice");
        let bob = Actor::new("did:plc:bob");
        let accounts = BTreeMap::from([
            (alice.did.clone(), alice.verified.clone()),
            (bob.did.clone(), bob.verified.clone()),
        ]);
        // Bob has been removed from the vault.
        let members = BTreeSet::from([alice.did.clone()]);
        let first = append_on(&AuditChain::new(VAULT), &alice, 100);
        let while_member = append_on(&first, &bob, 101);
        let confirmed = append_on(&while_member, &alice, 102);
        let chain = AuditChain::verify_unordered(
            VAULT,
            confirmed.entries().to_vec(),
            &accounts,
            &members,
            None,
        )
        .unwrap();
        assert_eq!(chain.entries(), confirmed.entries());

        // After removal, Bob adds an entry nobody confirms: it is left out.
        let after_removal = append_on(&confirmed, &bob, 200);
        let chain = AuditChain::verify_unordered(
            VAULT,
            after_removal.entries().to_vec(),
            &accounts,
            &members,
            None,
        )
        .unwrap();
        assert_eq!(chain.entries(), confirmed.entries());
        assert!(chain.warnings()[0].contains("former member"));

        // Nor can a removed member win a fork with a longer branch of its own.
        let fork_a = append_on(&first, &bob, 300);
        let fork_b = append_on(&fork_a, &bob, 301);
        let fork_c = append_on(&fork_b, &bob, 302);
        let mut listed = confirmed.entries().to_vec();
        listed.extend(fork_c.entries()[1..].iter().cloned());
        let chain = AuditChain::verify_unordered(VAULT, listed, &accounts, &members, None).unwrap();
        assert_eq!(chain.entries(), confirmed.entries());
        assert_eq!(chain.warnings().len(), 3);
    }

    #[test]
    fn verify_unordered_refuses_a_log_that_lost_entries_seen_before() {
        let alice = Actor::new("did:plc:alice");
        let bob = Actor::new("did:plc:bob");
        let accounts = BTreeMap::from([
            (alice.did.clone(), alice.verified.clone()),
            (bob.did.clone(), bob.verified.clone()),
        ]);
        let members: BTreeSet<String> = accounts.keys().cloned().collect();
        let first = append_on(&AuditChain::new(VAULT), &alice, 100);
        let second = append_on(&first, &bob, 101);
        let head = second.head().unwrap();
        let pinned = Some((head.seq, head.entry_hash()));
        let all = second.entries().to_vec();
        assert!(
            AuditChain::verify_unordered(VAULT, all.clone(), &accounts, &members, pinned).is_ok()
        );

        // Bob deletes his latest entry: the tail is gone.
        let truncated = vec![all[0].clone()];
        assert!(matches!(
            AuditChain::verify_unordered(VAULT, truncated, &accounts, &members, pinned),
            Err(Error::Rollback(_))
        ));

        // Bob cannot hide it by forking before it and appending a longer
        // branch either: the pinned entry stays in the log.
        let fork = append_on(&append_on(&first, &bob, 102), &bob, 103);
        let mut listed = fork.entries().to_vec();
        listed.push(all[1].clone());
        let chain =
            AuditChain::verify_unordered(VAULT, listed, &accounts, &members, pinned).unwrap();
        assert!(chain.entries().contains(&all[1]));
        assert!(chain.to_jsonl().contains(&hex(&all[1].entry_hash())));

        // Alice deletes the middle of a longer log: the pinned entry is still
        // listed, so the deletion shows as a gap rather than a rollback.
        let third = append_on(&second, &alice, 102);
        let head = third.head().unwrap();
        let pinned = Some((head.seq, head.entry_hash()));
        let gapped = vec![third.entries()[0].clone(), third.entries()[2].clone()];
        let chain =
            AuditChain::verify_unordered(VAULT, gapped.clone(), &accounts, &members, pinned)
                .unwrap();
        assert_eq!(chain.entries(), gapped.as_slice());
        assert!(chain.warnings().iter().any(|w| w.contains("deleted")));

        // A listed entry that no longer verifies, because its signer's
        // account cannot be verified now, is reported, not a rollback.
        let alice_only = BTreeMap::from([(alice.did.clone(), alice.verified.clone())]);
        let pinned = Some((1, all[1].entry_hash()));
        let chain = AuditChain::verify_unordered(VAULT, all.clone(), &alice_only, &members, pinned)
            .unwrap();
        assert_eq!(chain.entries(), &all[..1]);
        assert!(chain.warnings()[0].contains("rejected"));

        // An entry seen before stays on the chain even if its signer has
        // since left the vault.
        let alice_members = BTreeSet::from([alice.did.clone()]);
        let chain =
            AuditChain::verify_unordered(VAULT, all, &accounts, &alice_members, pinned).unwrap();
        assert_eq!(chain.entries(), second.entries());
    }

    #[test]
    fn detached_high_seq_entry_cannot_hijack_genesis_head_and_fork_pins_catch_deletion() {
        let alice = Actor::new("did:plc:alice");
        let bob = Actor::new("did:plc:bob");
        let accounts = BTreeMap::from([
            (alice.did.clone(), alice.verified.clone()),
            (bob.did.clone(), bob.verified.clone()),
        ]);
        let members: BTreeSet<String> = accounts.keys().cloned().collect();

        let mut chain = append_on(&AuditChain::new(VAULT), &alice, 100);
        chain = append_on(&chain, &alice, 101);
        chain = append_on(&chain, &alice, 102);
        chain = append_on(&chain, &alice, 103);
        let legit_head = chain.head().unwrap().clone();

        // Bob plants a detached entry at seq 3 with an arbitrary prev_hash while the
        // unbroken genesis chain reaches seq 3; even if detached has a lower hash or
        // sits at the same seq, the unbroken genesis chain must not be bypassed.
        let mut detached = legit_head.clone();
        detached.seq = 3;
        detached.actor = AuthorRef {
            did: bob.did.clone(),
            device: bob.dev.id(),
        };
        detached.prev_hash = Some(Bytes::from(vec![0xaa; 32]));
        detached.sig = bob.dev.signer().sign(detached.transcript().as_bytes());

        let mut listed = chain.entries().to_vec();
        listed.push(detached);
        let verified =
            AuditChain::verify_unordered_with_pins(VAULT, listed, &accounts, &members, &[])
                .unwrap();
        assert_eq!(verified.head(), Some(&legit_head));

        // Pinning multiple branch tips prevents equal-seq or longer-fork silent deletion.
        let branch_a = append_on(&chain, &alice, 200);
        let tip_a = branch_a.head().unwrap().clone();
        let branch_b = append_on(&append_on(&chain, &bob, 201), &bob, 202);
        let tip_b = branch_b.head().unwrap().clone();

        let pins_a = branch_a.merge_audit_pins(&[]);
        assert_eq!(pins_a, vec![(tip_a.seq, tip_a.entry_hash())]);

        let mut both_entries = branch_b.entries().to_vec();
        both_entries.push(tip_a.clone());
        let seen_both = AuditChain::verify_unordered_with_pins(
            VAULT,
            both_entries,
            &accounts,
            &members,
            &pins_a,
        )
        .unwrap();
        let pins_both = seen_both.merge_audit_pins(&pins_a);
        assert_eq!(pins_both.len(), 2);
        assert!(pins_both.contains(&(tip_a.seq, tip_a.entry_hash())));
        assert!(pins_both.contains(&(tip_b.seq, tip_b.entry_hash())));

        // Deleting tip_a while keeping branch_b must still fail with Error::Rollback.
        assert!(matches!(
            AuditChain::verify_unordered_with_pins(
                VAULT,
                branch_b.entries().to_vec(),
                &accounts,
                &members,
                &pins_both,
            ),
            Err(Error::Rollback(_))
        ));
    }
}
