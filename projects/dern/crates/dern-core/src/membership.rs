//! Vault membership as a signed, hash-chained log.
//!
//! Every entry is signed by a device of the space authority, who is its
//! first owner and stays an owner. Each later entry must point at the digest
//! of the entry before it. Members are strictly sorted by DID. If an entry
//! drops a member, its epoch must be one higher: removing someone always
//! rotates the vault key. An entry may also rotate without removing anyone,
//! for example after a device is revoked.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::cert::VerifiedAccount;
use crate::crypto::Signer;
use crate::encoding::Bytes;
use crate::records::{AuthorRef, Member, MetaRecord, types};
use crate::vault::{VaultKey, VaultRef};
use crate::{Error, Result};

/// What a member may do in a vault.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// Read items.
    Reader,
    /// Read and write items.
    Writer,
    /// Read, write and manage membership.
    Owner,
}

impl Role {
    /// Stable wire label.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Reader => "reader",
            Self::Writer => "writer",
            Self::Owner => "owner",
        }
    }

    /// Whether this role may write items.
    #[must_use]
    pub fn can_write(self) -> bool {
        self >= Self::Writer
    }

    /// Parses a wire label.
    pub fn parse(s: &str) -> Result<Self> {
        match s {
            "reader" => Ok(Self::Reader),
            "writer" => Ok(Self::Writer),
            "owner" => Ok(Self::Owner),
            other => Err(Error::malformed("role", other)),
        }
    }
}

/// Inputs for a new membership log entry.
#[derive(Debug)]
pub struct NewEntry<'a> {
    /// Vault.
    pub vault: &'a VaultRef,
    /// Log position.
    pub seq: u64,
    /// Key epoch.
    pub epoch: u64,
    /// Key of that epoch, used to encrypt the vault name.
    pub key: &'a VaultKey,
    /// Vault name.
    pub name: &'a str,
    /// Members.
    pub members: BTreeMap<String, Role>,
    /// Expiry times for members granted access with a TTL.
    pub expiries: BTreeMap<String, u64>,
    /// Previous entry.
    pub prev: Option<&'a MetaRecord>,
    /// Signing device.
    pub author: &'a AuthorRef,
}

/// Builds and signs a membership log entry.
#[must_use]
pub fn sign_entry(args: NewEntry<'_>, signer: &dyn Signer) -> MetaRecord {
    let aad = MetaRecord::name_aad(args.vault.as_str(), args.seq, args.epoch);
    let (name_nonce, name_ct) = args.key.0.seal(&aad, args.name.as_bytes());
    let mut rec = MetaRecord {
        ty: types::META.into(),
        vault: args.vault.as_str().into(),
        seq: args.seq,
        epoch: args.epoch,
        members: args
            .members
            .into_iter()
            .map(|(did, role)| Member {
                expires_at: args.expiries.get(&did).copied(),
                did,
                role,
            })
            .collect(),
        name_nonce,
        name_ct,
        prev: args.prev.map(|p| Bytes::from(p.digest())),
        author: args.author.clone(),
        sig: Bytes::default(),
    };
    rec.sig = signer.sign(rec.transcript().as_bytes());
    rec
}

/// A verified membership log.
#[derive(Debug, Clone)]
pub struct MembershipLog {
    entries: Vec<MetaRecord>,
}

impl MembershipLog {
    /// Verifies a set of `(repo, entry)` pairs, in any order.
    ///
    /// Entries are only considered from their author's own repo, and only
    /// the space authority's devices may sign them. Invalid entries (bad
    /// signature, unauthorised author, broken chain, unsorted members) are
    /// dropped with a warning rather than failing the whole log, so a writer
    /// cannot break a vault by planting junk.
    ///
    /// An entry signed by a device that has since been revoked still counts
    /// if an entry signed by an active device chains over it, or if this
    /// device accepted it before (`seen`). So a revocation does not break
    /// history, but a revoked device cannot extend the log.
    ///
    /// Two different valid entries at the same position are a fork. The one
    /// on the branch this device accepted before wins. With no such evidence
    /// the branch the authority went on to extend furthest wins; if that is
    /// a tie, the fork is unexplained and the log is refused. `seen` must
    /// also still be part of the log, or it is a rollback.
    ///
    /// `accounts` must contain every author's verified account.
    pub fn verify(
        vault: &VaultRef,
        entries: Vec<(String, MetaRecord)>,
        accounts: &BTreeMap<String, VerifiedAccount>,
        seen: Option<(u64, [u8; 32])>,
        warnings: &mut Vec<String>,
    ) -> Result<Self> {
        let mut by_seq: BTreeMap<u64, Vec<MetaRecord>> = BTreeMap::new();
        for (repo, entry) in entries {
            if entry.vault != vault.as_str() {
                continue;
            }
            if entry.author.did != repo {
                warnings.push(format!(
                    "membership entry {} stored outside its author's repo",
                    entry.seq
                ));
                continue;
            }
            if entry.author.did != vault.authority() {
                warnings.push(format!(
                    "membership entry {}: {} may not change membership",
                    entry.seq, entry.author.did
                ));
                continue;
            }
            let digest = entry.digest();
            let group = by_seq.entry(entry.seq).or_default();
            if !group.iter().any(|e| e.digest() == digest) {
                group.push(entry);
            }
        }

        // Digests of the branch this device accepted before, by position,
        // so a fork below the remembered head resolves to that branch.
        let mut accepted: BTreeMap<u64, [u8; 32]> = BTreeMap::new();
        if let Some((seq, digest)) = seen {
            let mut cursor = Some((seq, digest));
            while let Some((s, d)) = cursor {
                accepted.insert(s, d);
                cursor = by_seq
                    .get(&s)
                    .and_then(|g| g.iter().find(|e| e.digest() == d))
                    .and_then(|e| {
                        Some((
                            s.checked_sub(1)?,
                            <[u8; 32]>::try_from(e.prev.as_ref()?.0.as_slice()).ok()?,
                        ))
                    });
            }
        }

        let tree = Tree::grow(vault, by_seq, accounts, &accepted, warnings);
        let log = tree.choose(vault, &accepted, warnings)?;
        if log.is_empty() {
            return Err(Error::NotFound(format!("membership log of {vault}")));
        }
        if let Some((seq, digest)) = seen {
            let held = log.get(usize::try_from(seq).unwrap_or(usize::MAX));
            if held.is_none_or(|e| e.digest() != digest) {
                return Err(Error::Rollback(format!("membership log of {vault}")));
            }
        }
        Ok(Self { entries: log })
    }

    /// The newest entry.
    #[must_use]
    pub fn head(&self) -> &MetaRecord {
        self.entries.last().expect("verified logs are never empty")
    }

    /// The current key epoch.
    #[must_use]
    pub fn epoch(&self) -> u64 {
        self.head().epoch
    }

    /// Current members and roles.
    #[must_use]
    pub fn members(&self) -> BTreeMap<String, Role> {
        self.head()
            .members
            .iter()
            .map(|m| (m.did.clone(), m.role))
            .collect()
    }

    /// Current members' expiry times, for those granted access with a TTL.
    #[must_use]
    pub fn expiries(&self) -> BTreeMap<String, u64> {
        self.head()
            .members
            .iter()
            .filter_map(|m| m.expires_at.map(|e| (m.did.clone(), e)))
            .collect()
    }

    /// Members whose access has expired at `now`.
    #[must_use]
    pub fn expired(&self, now: u64) -> Vec<String> {
        self.expiries()
            .into_iter()
            .filter(|(_, e)| *e <= now)
            .map(|(d, _)| d)
            .collect()
    }

    /// A member's role while `epoch` was current, taking the most permissive
    /// role they held during it.
    #[must_use]
    pub fn role_during(&self, did: &str, epoch: u64) -> Option<Role> {
        self.entries
            .iter()
            .filter(|e| e.epoch == epoch)
            .filter_map(|e| role_in(e, did))
            .max()
    }

    /// A member's expiry timestamp while `epoch` was current, from the latest
    /// membership entry of that epoch in which they appear.
    #[must_use]
    pub fn expiry_during(&self, did: &str, epoch: u64) -> Option<u64> {
        self.entries
            .iter()
            .rev()
            .filter(|e| e.epoch == epoch)
            .find_map(|e| {
                e.members
                    .iter()
                    .find(|m| m.did == did)
                    .map(|m| m.expires_at)
            })
            .flatten()
    }

    /// Every entry, oldest first.
    #[must_use]
    pub fn entries(&self) -> &[MetaRecord] {
        &self.entries
    }

    /// Whether some entry of `epoch` has its vault name encrypted under
    /// `key`, which ties the key to the log.
    #[must_use]
    pub fn encrypted_under(&self, epoch: u64, key: &VaultKey) -> bool {
        self.entries.iter().filter(|e| e.epoch == epoch).any(|e| {
            let aad = MetaRecord::name_aad(&e.vault, e.seq, e.epoch);
            key.0
                .open("vault name", &e.name_nonce, &aad, e.name_ct.as_slice())
                .is_ok()
        })
    }

    /// Decrypts the vault name from the head entry.
    pub fn name(&self, key: &VaultKey) -> Result<String> {
        let head = self.head();
        let aad = MetaRecord::name_aad(&head.vault, head.seq, head.epoch);
        let raw = key.0.open(
            "vault name",
            &head.name_nonce,
            &aad,
            head.name_ct.as_slice(),
        )?;
        std::str::from_utf8(&raw)
            .map(str::to_owned)
            .map_err(|e| Error::malformed("vault name", e))
    }
}

/// Every valid membership entry, linked to the entry it chains from.
struct Tree {
    nodes: Vec<Node>,
}

struct Node {
    entry: MetaRecord,
    digest: [u8; 32],
    parent: Option<usize>,
    /// Signed by a device that is still active, or accepted before.
    vouched: bool,
    /// Vouched for, by itself or by an entry that chains over it.
    anchored: bool,
    /// Anchored entries after this one on its longest anchored branch.
    height: u64,
}

impl Tree {
    /// Links each entry to its predecessor and keeps those that verify.
    fn grow(
        vault: &VaultRef,
        mut by_seq: BTreeMap<u64, Vec<MetaRecord>>,
        accounts: &BTreeMap<String, VerifiedAccount>,
        accepted: &BTreeMap<u64, [u8; 32]>,
        warnings: &mut Vec<String>,
    ) -> Self {
        let mut nodes: Vec<Node> = Vec::new();
        let mut level: Vec<usize> = Vec::new();
        let mut seq = 0u64;
        while let Some(candidates) = by_seq.remove(&seq) {
            let mut next = Vec::new();
            for entry in candidates {
                let parent = if seq == 0 {
                    None
                } else {
                    let prev = entry.prev.as_ref().map(Bytes::as_slice);
                    let Some(i) = level
                        .iter()
                        .copied()
                        .find(|&i| prev == Some(nodes[i].digest.as_slice()))
                    else {
                        warnings.push(format!("membership entry {seq}: breaks the chain"));
                        continue;
                    };
                    Some(i)
                };
                match check_entry(vault, &entry, parent.map(|i| &nodes[i].entry), accounts) {
                    Ok(active) => {
                        let digest = entry.digest();
                        next.push(nodes.len());
                        nodes.push(Node {
                            vouched: active || accepted.get(&seq) == Some(&digest),
                            entry,
                            digest,
                            parent,
                            anchored: false,
                            height: 0,
                        });
                    }
                    Err(e) => warnings.push(format!("membership entry {seq}: {e}")),
                }
            }
            if next.is_empty() {
                break;
            }
            level = next;
            seq += 1;
        }
        // Successors come after their predecessors, so one backwards pass
        // carries anchors and heights all the way down.
        for i in (0..nodes.len()).rev() {
            nodes[i].anchored |= nodes[i].vouched;
            if !nodes[i].anchored {
                warnings.push(format!(
                    "membership entry {}: signed by a revoked device and not confirmed since",
                    nodes[i].entry.seq
                ));
                continue;
            }
            if let Some(p) = nodes[i].parent {
                let height = nodes[i].height + 1;
                nodes[p].anchored = true;
                nodes[p].height = nodes[p].height.max(height);
            }
        }
        Self { nodes }
    }

    /// Walks from entry 0 along anchored entries, resolving forks.
    fn choose(
        self,
        vault: &VaultRef,
        accepted: &BTreeMap<u64, [u8; 32]>,
        warnings: &mut Vec<String>,
    ) -> Result<Vec<MetaRecord>> {
        let nodes = &self.nodes;
        let mut chosen: Vec<usize> = Vec::new();
        loop {
            let parent = chosen.last().copied();
            let seq = chosen.len() as u64;
            let kids: Vec<usize> = (0..nodes.len())
                .filter(|&i| {
                    nodes[i].anchored && nodes[i].parent == parent && nodes[i].entry.seq == seq
                })
                .collect();
            let pick = match kids.as_slice() {
                [] => break,
                [only] => *only,
                _ => {
                    if let Some(digest) = accepted.get(&seq) {
                        kids.iter()
                            .copied()
                            .find(|&i| nodes[i].digest == *digest)
                            .ok_or_else(|| {
                                Error::Rollback(format!("membership log of {vault} forks at {seq}"))
                            })?
                    } else {
                        // Only the authority's devices can sign entries, so
                        // this is a race between them, and grinding a digest
                        // gains an attacker nothing. Follow the branch the
                        // authority went on to extend; on a tie, pick the
                        // same branch everywhere.
                        warnings.push(format!(
                            "membership log forks at entry {seq}; following the longest branch"
                        ));
                        kids.iter()
                            .copied()
                            .max_by_key(|&i| (nodes[i].height, nodes[i].digest))
                            .expect("two or more")
                    }
                }
            };
            chosen.push(pick);
        }
        Ok(chosen.into_iter().map(|i| nodes[i].entry.clone()).collect())
    }
}

/// Checks one entry as the successor of `prev`. Returns whether its signing
/// device is still active; an entry from a revoked device needs an active
/// one to chain over it before it counts.
fn check_entry(
    vault: &VaultRef,
    entry: &MetaRecord,
    prev: Option<&MetaRecord>,
    accounts: &BTreeMap<String, VerifiedAccount>,
) -> Result<bool> {
    // Only the space authority changes membership. Co-owners may wrap keys
    // for others, but the log has a single writer, so a removed co-owner
    // cannot fork it.
    let signer_ok = entry.author.did == vault.authority()
        && prev.is_none_or(|p| role_in(p, &entry.author.did) == Some(Role::Owner));
    if !signer_ok {
        return Err(Error::NotAuthorized(format!(
            "{} may not change membership",
            entry.author.did
        )));
    }
    // Lookups take the first match and listings the last, so a DID listed
    // twice could show one role and grant another.
    if !entry.members.windows(2).all(|w| w[0].did < w[1].did) {
        return Err(Error::Protocol(
            "members are not sorted by DID or are listed twice".into(),
        ));
    }
    let account = accounts
        .get(&entry.author.did)
        .ok_or_else(|| Error::NotFound(format!("account {}", entry.author.did)))?;
    let (device, active) = match account.device(&entry.author.device) {
        Ok(d) => (d, true),
        Err(e) => match account.any_device(&entry.author.device) {
            Some(d) => (d, false),
            None => return Err(e),
        },
    };
    device.public.sign.verify(
        "membership entry",
        entry.transcript().as_bytes(),
        &entry.sig,
    )?;
    match prev {
        None => {
            if entry.prev.is_some() || entry.epoch != 1 {
                return Err(Error::Protocol(
                    "first entry must be epoch 1 without prev".into(),
                ));
            }
            if role_in(entry, vault.authority()) != Some(Role::Owner) {
                return Err(Error::Protocol(
                    "space authority must be the first owner".into(),
                ));
            }
        }
        Some(prev) => {
            if entry.prev.as_ref().map(Bytes::as_slice) != Some(prev.digest().as_slice()) {
                return Err(Error::Protocol("breaks the chain".into()));
            }
            // Removing someone, or lowering their role, must rotate the key:
            // otherwise they keep powers the old key still grants.
            let weakened = prev
                .members
                .iter()
                .any(|m| role_in(entry, &m.did).is_none_or(|r| r < m.role));
            let rotated = entry.epoch == prev.epoch + 1;
            if !(rotated || (!weakened && entry.epoch == prev.epoch)) {
                return Err(Error::Protocol(format!(
                    "epoch {} after {}{}",
                    entry.epoch,
                    prev.epoch,
                    if weakened {
                        " removes or demotes a member, so must rotate"
                    } else {
                        ""
                    }
                )));
            }
        }
    }
    Ok(active)
}

fn role_in(entry: &MetaRecord, did: &str) -> Option<Role> {
    entry.members.iter().find(|m| m.did == did).map(|m| m.role)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cert::{AccountRecords, certify_device, sign_root};
    use crate::keys::{AccountKeys, DeviceKeys, DeviceKind};

    struct Party {
        did: String,
        device: DeviceKeys,
        account: VerifiedAccount,
    }

    fn party(did: &str) -> Party {
        let keys = AccountKeys::generate();
        let device = DeviceKeys::generate();
        let records = AccountRecords {
            root: Some(sign_root(did, &keys, 0)),
            devices: vec![
                certify_device(did, keys.root(), &device.public(), "d", DeviceKind::Full, 0)
                    .unwrap(),
            ],
            revocations: vec![],
            root_rotations: vec![],
        };
        Party {
            did: did.into(),
            account: VerifiedAccount::verify(
                did,
                &records,
                None,
                &std::collections::BTreeSet::new(),
            )
            .unwrap(),
            device,
        }
    }

    fn author(p: &Party) -> AuthorRef {
        AuthorRef {
            did: p.did.clone(),
            device: p.device.id(),
        }
    }

    #[test]
    #[allow(clippy::too_many_lines)] // one scenario, read top to bottom
    fn enforces_owner_signatures_chain_and_rotation_on_removal() {
        let alice = party("did:plc:alice");
        let bob = party("did:plc:bob");
        let vault = VaultRef::parse("at:space/did:plc:alice/academy.rawkode.dern.vault/v").unwrap();
        let accounts = BTreeMap::from([
            (alice.did.clone(), alice.account.clone()),
            (bob.did.clone(), bob.account.clone()),
        ]);
        let key = VaultKey::generate();
        let a = author(&alice);
        let e0 = sign_entry(
            NewEntry {
                vault: &vault,
                seq: 0,
                epoch: 1,
                key: &key,
                name: "team",
                members: BTreeMap::from([(alice.did.clone(), Role::Owner)]),
                expiries: BTreeMap::new(),
                prev: None,
                author: &a,
            },
            alice.device.signer(),
        );
        let e1 = sign_entry(
            NewEntry {
                vault: &vault,
                seq: 1,
                epoch: 1,
                key: &key,
                name: "team",
                members: BTreeMap::from([
                    (alice.did.clone(), Role::Owner),
                    (bob.did.clone(), Role::Writer),
                ]),
                expiries: BTreeMap::new(),
                prev: Some(&e0),
                author: &a,
            },
            alice.device.signer(),
        );
        let tag = |e: &MetaRecord| ("did:plc:alice".to_owned(), e.clone());
        let mut w = Vec::new();
        let log = MembershipLog::verify(&vault, vec![tag(&e1), tag(&e0)], &accounts, None, &mut w)
            .unwrap();
        assert_eq!(log.members().get("did:plc:bob"), Some(&Role::Writer));
        assert_eq!(log.name(&key).unwrap(), "team");

        // Removing bob without rotating the epoch is dropped.
        let lazy = sign_entry(
            NewEntry {
                vault: &vault,
                seq: 2,
                epoch: 1,
                key: &key,
                name: "team",
                members: BTreeMap::from([(alice.did.clone(), Role::Owner)]),
                expiries: BTreeMap::new(),
                prev: Some(&e1),
                author: &a,
            },
            alice.device.signer(),
        );
        assert_eq!(
            MembershipLog::verify(
                &vault,
                vec![tag(&e0), tag(&e1), tag(&lazy)],
                &accounts,
                None,
                &mut w
            )
            .unwrap()
            .head()
            .seq,
            1
        );

        // A writer cannot change membership, nor break the log by trying.
        let b = author(&bob);
        let coup = sign_entry(
            NewEntry {
                vault: &vault,
                seq: 2,
                epoch: 1,
                key: &key,
                name: "team",
                members: BTreeMap::from([
                    (alice.did.clone(), Role::Owner),
                    (bob.did.clone(), Role::Owner),
                ]),
                expiries: BTreeMap::new(),
                prev: Some(&e1),
                author: &b,
            },
            bob.device.signer(),
        );
        assert!(
            matches!(
                MembershipLog::verify(
                    &vault,
                    vec![tag(&e0), tag(&e1), ("did:plc:bob".to_owned(), coup)],
                    &accounts,
                    None,
                    &mut w
                )
                .map(|l| l.head().seq),
                Ok(1)
            ),
            "a writer's entry is dropped, not applied"
        );
        assert!(w.iter().any(|w| w.contains("may not change membership")));
    }

    #[test]
    fn drops_entries_with_duplicate_or_unsorted_members() {
        let alice = party("did:plc:alice");
        let vault = VaultRef::parse("at:space/did:plc:alice/academy.rawkode.dern.vault/v").unwrap();
        let accounts = BTreeMap::from([(alice.did.clone(), alice.account.clone())]);
        let key = VaultKey::generate();
        let a = author(&alice);
        let entry = |seq, prev, members: BTreeMap<String, Role>| {
            sign_entry(
                NewEntry {
                    vault: &vault,
                    seq,
                    epoch: 1,
                    key: &key,
                    name: "team",
                    members,
                    expiries: BTreeMap::new(),
                    prev,
                    author: &a,
                },
                alice.device.signer(),
            )
        };
        let e0 = entry(0, None, BTreeMap::from([(alice.did.clone(), Role::Owner)]));
        let honest = entry(
            1,
            Some(&e0),
            BTreeMap::from([
                (alice.did.clone(), Role::Owner),
                ("did:plc:bob".to_owned(), Role::Writer),
            ]),
        );
        // Bob listed twice: lookups would see Writer and listings Reader.
        let mut twice = honest.clone();
        twice.members.push(Member {
            did: "did:plc:bob".into(),
            role: Role::Reader,
            expires_at: None,
        });
        twice.sig = alice.device.signer().sign(twice.transcript().as_bytes());
        let mut unsorted = honest.clone();
        unsorted.members.reverse();
        unsorted.sig = alice.device.signer().sign(unsorted.transcript().as_bytes());

        let tag = |e: &MetaRecord| ("did:plc:alice".to_owned(), e.clone());
        for bad in [twice, unsorted] {
            let mut w = Vec::new();
            let log =
                MembershipLog::verify(&vault, vec![tag(&e0), tag(&bad)], &accounts, None, &mut w)
                    .unwrap();
            assert_eq!(log.head().seq, 0);
            assert!(w.iter().any(|w| w.contains("not sorted by DID")), "{w:?}");
        }
    }

    #[test]
    fn non_authority_copying_signature_before_authority_entry_does_not_drop_log() {
        let alice = party("did:plc:zzzalice");
        let bob = party("did:plc:aaabob");
        let vault =
            VaultRef::parse("at:space/did:plc:zzzalice/academy.rawkode.dern.vault/v").unwrap();
        let accounts = BTreeMap::from([
            (alice.did.clone(), alice.account.clone()),
            (bob.did.clone(), bob.account.clone()),
        ]);
        let key = VaultKey::generate();
        let a = author(&alice);
        let e0 = sign_entry(
            NewEntry {
                vault: &vault,
                seq: 0,
                epoch: 1,
                key: &key,
                name: "team",
                members: BTreeMap::from([
                    (bob.did.clone(), Role::Writer),
                    (alice.did.clone(), Role::Owner),
                ]),
                expiries: BTreeMap::new(),
                prev: None,
                author: &a,
            },
            alice.device.signer(),
        );
        let mut spoof = e0.clone();
        spoof.author = author(&bob);
        // Bob's spoofed entry with Alice's stolen signature arrives BEFORE Alice's real entry.
        let mut warnings = Vec::new();
        let log = MembershipLog::verify(
            &vault,
            vec![(bob.did.clone(), spoof), (alice.did.clone(), e0.clone())],
            &accounts,
            None,
            &mut warnings,
        )
        .unwrap();
        assert_eq!(log.head().digest(), e0.digest());
        assert!(
            warnings
                .iter()
                .any(|w| w.contains("may not change membership")),
            "{warnings:?}"
        );
    }
}
