//! Signed, tamper-evident, hash-chained team audit log.
//!
//! Each [`AuditEntry`] carries a monotonic zero-based `seq`, a SHA-256
//! `prev_hash` chaining over the immediately preceding entry (absent at
//! `seq == 0`), and an ML-DSA-65 signature produced by a certified device of the
//! acting account over the entry's length-prefixed [`Transcript`].

use std::collections::BTreeMap;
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
}

impl AuditChain {
    /// Creates an empty audit chain scoped to `vault`.
    #[must_use]
    pub fn new(vault: impl Into<String>) -> Self {
        Self {
            vault: vault.into(),
            entries: Vec::new(),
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
    /// certified active device key lookup in `accounts`, and ML-DSA-65
    /// signatures.
    pub fn verify(
        vault: &str,
        entries: &[AuditEntry],
        accounts: &BTreeMap<String, VerifiedAccount>,
    ) -> Result<Self> {
        if vault.trim().is_empty() {
            return Err(Error::malformed("audit chain", "vault must not be empty"));
        }
        for (idx, entry) in entries.iter().enumerate() {
            let expected_seq = u64::try_from(idx)
                .map_err(|_| Error::Protocol("audit log sequence overflow".into()))?;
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
            if entry.seq != expected_seq {
                return Err(Error::Protocol(format!(
                    "audit sequence gap or reordering at index {expected_seq}: got seq {}",
                    entry.seq
                )));
            }
            if entry.metadata.len() > MAX_AUDIT_METADATA_ENTRIES {
                return Err(Error::malformed(
                    "audit entry",
                    format!("metadata exceeds {MAX_AUDIT_METADATA_ENTRIES} entries"),
                ));
            }
            match (expected_seq, &entry.prev_hash) {
                (0, None) => {}
                (0, Some(_)) => {
                    return Err(Error::Protocol(
                        "genesis audit entry (seq 0) must not carry prev_hash".into(),
                    ));
                }
                (_, None) => {
                    return Err(Error::Protocol(format!(
                        "audit entry seq {expected_seq} is missing prev_hash"
                    )));
                }
                (_, Some(prev_hash)) => {
                    let expected_prev = entries[idx - 1].entry_hash();
                    if prev_hash.as_slice() != expected_prev.as_slice() {
                        return Err(Error::Protocol(format!(
                            "audit hash mismatch at seq {expected_seq}"
                        )));
                    }
                }
            }
            let account = accounts.get(&entry.actor.did).ok_or_else(|| {
                Error::NotAuthorized(format!("untrusted audit actor account {}", entry.actor.did))
            })?;
            let device = account.device(&entry.actor.device)?;
            entry.verify_sig(&device.public.sign)?;
        }
        Ok(Self {
            vault: vault.to_owned(),
            entries: entries.to_vec(),
        })
    }

    /// Sorts `entries` by `seq` (useful when records were listed across
    /// multiple PDS repositories) and then runs full strict [`Self::verify`].
    pub fn verify_unordered(
        vault: &str,
        mut entries: Vec<AuditEntry>,
        accounts: &BTreeMap<String, VerifiedAccount>,
    ) -> Result<Self> {
        entries.sort_by_key(|e| e.seq);
        Self::verify(vault, &entries, accounts)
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
}
