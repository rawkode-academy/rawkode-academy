//! Signed, tamper-evident, hash-chained team audit log.
//!
//! Each [`AuditEntry`] carries a monotonic zero-based `seq`, a SHA-256
//! `prev_hash` chaining over the immediately preceding entry (absent at
//! `seq == 0`), and an ML-DSA-65 signature produced by a certified device of the
//! acting account over the entry's length-prefixed [`Transcript`].
//!
//! Entries live in each author's own repository, so nothing stops two members
//! writing the same `seq`, or one deleting an entry of their own. When reading
//! the log, [`AuditChain::verify_unordered`] follows the hash links from the
//! genesis entry and picks one branch deterministically. Entries that fail
//! verification, conflict with the chosen branch, or follow a missing entry
//! are reported as warnings instead of rejecting the whole log.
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

/// Verified entries linked by `prev_hash`, for [`AuditChain::verify_unordered`].
#[derive(Default)]
struct AuditTree {
    nodes: Vec<AuditNode>,
    by_hash: BTreeMap<EntryHash, usize>,
    roots: Vec<usize>,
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
                    }
                }
            }
        }
    }

    /// Entries up to one this reader verified before count whoever signed
    /// them: they were accepted while their signer was in good standing.
    /// Returns whether that entry is still listed and linked all the way back
    /// to a genesis entry.
    fn confirm_ancestors(&mut self, hash: &EntryHash) -> bool {
        let mut at = self.by_hash.get(hash).copied();
        let mut last = None;
        while let Some(i) = at {
            self.nodes[i].pinned = true;
            last = Some(i);
            at = self.nodes[i].parent;
        }
        last.is_some_and(|i| self.nodes[i].entry.seq == 0)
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

    fn best(&self, candidates: &[usize]) -> Option<usize> {
        candidates
            .iter()
            .copied()
            .filter(|&i| self.nodes[i].depth > 0)
            .max_by(|&a, &b| {
                let (a, b) = (&self.nodes[a], &self.nodes[b]);
                a.depth.cmp(&b.depth).then_with(|| b.hash.cmp(&a.hash))
            })
    }

    fn choose(&self) -> Vec<usize> {
        let mut path = Vec::new();
        let mut next = self.best(&self.roots);
        while let Some(i) = next {
            path.push(i);
            next = self.best(&self.nodes[i].children);
        }
        path
    }

    fn off_path_warnings(&self, path: &[usize]) -> Vec<String> {
        let on_path: BTreeSet<usize> = path.iter().copied().collect();
        self.nodes
            .iter()
            .enumerate()
            .filter(|(i, _)| !on_path.contains(i))
            .map(|(_, node)| {
                let reason = match node.standing {
                    Standing::Unconfirmed(why) if node.depth == 0 => {
                        format!("it was {why}, and no later entry confirms it")
                    }
                    _ => "it conflicts with another entry at that seq or follows a missing entry"
                        .to_owned(),
                };
                format!(
                    "audit entry seq {} by {} ({}) is not on the verified chain: {reason}",
                    node.entry.seq,
                    node.entry.actor.did,
                    &hex(&node.hash)[..16],
                )
            })
            .collect()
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
            warnings: Vec::new(),
        }
    }

    /// The vault or scope this chain covers.
    #[must_use]
    pub fn vault(&self) -> &str {
        &self.vault
    }

    /// All entries in chronological sequence order (`0..len`).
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

    /// Listed entries that were left out of the chain, and why: entries that
    /// failed verification, conflict with the chosen branch, or follow an
    /// entry that is missing.
    #[must_use]
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// Adds warnings about listed entries rejected before verification.
    pub fn add_warnings(&mut self, warnings: impl IntoIterator<Item = String>) {
        self.warnings.extend(warnings);
    }

    /// Most recent entry in the chain, if non-empty.
    #[must_use]
    pub fn head(&self) -> Option<&AuditEntry> {
        self.entries.last()
    }

    /// SHA-256 digest of the chain head, if non-empty.
    #[must_use]
    pub fn head_hash(&self) -> Option<[u8; 32]> {
        self.entries.last().map(AuditEntry::entry_hash)
    }

    /// Next expected sequence number (`0` for an empty chain).
    #[must_use]
    pub fn next_seq(&self) -> u64 {
        u64::try_from(self.entries.len()).unwrap_or(u64::MAX)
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
        let seq = u64::try_from(self.entries.len())
            .map_err(|_| Error::Protocol("audit log sequence overflow".into()))?;
        let prev_hash = self.entries.last().map(|e| Bytes::from(e.entry_hash()));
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
        self.entries.push(entry);
        Ok(self.entries.last().expect("entry was just pushed"))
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
            warnings: Vec::new(),
        })
    }

    /// Rebuilds the chain from entries listed in any order, across every
    /// member's repository.
    ///
    /// Entries that fail [`Self::verify`]'s per-entry checks are left out.
    /// The rest form a tree through their `prev_hash` links. An entry signed
    /// by a device revoked since, or by an actor not in `members` (the
    /// vault's current members), counts only if an entry from a current
    /// member's active device follows it, or if it is part of the chain up to
    /// `pinned`. Starting at a genesis entry, each step takes the next entry
    /// with the longest counted branch below it, and the lowest entry hash on
    /// a tie, so every reader chooses the same chain. A duplicate `seq` from
    /// two members appending at once, or an entry whose predecessor was
    /// deleted, therefore costs only the entries off the chosen chain, which
    /// are reported in [`Self::warnings`].
    ///
    /// `pinned` is the head `(seq, entry hash)` this reader verified before.
    /// If that entry, or one before it, is no longer listed, or the chain is
    /// now shorter than it, entries were deleted: the log is refused with
    /// [`Error::Rollback`]. The pinned entry may sit on a losing branch of a
    /// fork, since a concurrent append can resolve either way.
    pub fn verify_unordered(
        vault: &str,
        entries: Vec<AuditEntry>,
        accounts: &BTreeMap<String, VerifiedAccount>,
        members: &BTreeSet<String>,
        pinned: Option<(u64, EntryHash)>,
    ) -> Result<Self> {
        if vault.trim().is_empty() {
            return Err(Error::malformed("audit chain", "vault must not be empty"));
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
        if let Some((seq, hash)) = pinned
            && !tree.confirm_ancestors(&hash)
        {
            return Err(Error::Rollback(format!(
                "audit log of {vault} no longer holds entry seq {seq} verified before, \
                 or an entry before it"
            )));
        }
        tree.measure();
        let path = tree.choose();
        if let Some((seq, _)) = pinned
            && u64::try_from(path.len()).unwrap_or(u64::MAX) <= seq
        {
            return Err(Error::Rollback(format!(
                "audit log of {vault} is shorter than the seq {seq} verified before"
            )));
        }
        warnings.extend(tree.off_path_warnings(&path));
        let mut nodes: Vec<Option<AuditEntry>> =
            tree.nodes.into_iter().map(|n| Some(n.entry)).collect();
        let entries = path.into_iter().filter_map(|i| nodes[i].take()).collect();
        Ok(Self {
            vault: vault.to_owned(),
            entries,
            warnings,
        })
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
    fn verify_unordered_resolves_forks_and_reports_orphans() {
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

        // Two entries with the same seq: one wins, by the lower hash, in any
        // listing order, and the other is reported.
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
        assert_eq!(chain.len(), 2);
        assert_eq!(chain.warnings().len(), 1);
        let winner = if left_entry.entry_hash() < right_entry.entry_hash() {
            &left_entry
        } else {
            &right_entry
        };
        assert_eq!(&chain.entries()[1], winner);

        // The longer branch wins whatever the hashes.
        let loser = if winner == &left_entry { &right } else { &left };
        let extended = append_on(loser, &bob, 102);
        let mut listed = extended.entries().to_vec();
        listed.push(winner.clone());
        let chain = AuditChain::verify_unordered(VAULT, listed, &accounts, &members, None).unwrap();
        assert_eq!(chain.entries(), extended.entries());
        assert!(AuditChain::verify(VAULT, chain.entries(), &accounts).is_ok());

        // A deleted middle entry drops only the entries after it.
        let gapped = vec![extended.entries()[0].clone(), extended.entries()[2].clone()];
        let chain = AuditChain::verify_unordered(VAULT, gapped, &accounts, &members, None).unwrap();
        assert_eq!(chain.len(), 1);
        assert_eq!(chain.warnings().len(), 1);

        // An entry that fails verification is reported, not fatal.
        let mut forged = extended.entries().to_vec();
        forged[2].target = Some("forged".into());
        let chain = AuditChain::verify_unordered(VAULT, forged, &accounts, &members, None).unwrap();
        assert_eq!(chain.len(), 2);
        assert!(chain.warnings()[0].contains("rejected"));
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

        // Alice deletes the middle of a longer log: the pinned entry is still
        // listed, but no longer on a chain from genesis.
        let third = append_on(&second, &alice, 102);
        let head = third.head().unwrap();
        let pinned = Some((head.seq, head.entry_hash()));
        let gapped = vec![third.entries()[0].clone(), third.entries()[2].clone()];
        assert!(matches!(
            AuditChain::verify_unordered(VAULT, gapped, &accounts, &members, pinned),
            Err(Error::Rollback(_))
        ));

        // An entry seen before stays on the chain even if its signer has
        // since left the vault.
        let alice_only = BTreeSet::from([alice.did.clone()]);
        let pinned = Some((1, second.entries()[1].entry_hash()));
        let chain =
            AuditChain::verify_unordered(VAULT, all, &accounts, &alice_only, pinned).unwrap();
        assert_eq!(chain.entries(), second.entries());
    }
}
