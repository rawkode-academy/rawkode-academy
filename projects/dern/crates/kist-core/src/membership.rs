//! Vault membership as a signed, hash-chained log.
//!
//! Entry 0 is signed by a device of the space authority, who is its first
//! owner. Each later entry must be signed by an owner listed in the entry
//! before it, and must point at that entry's digest. If an entry drops a
//! member, its epoch must be one higher: removing someone always rotates the
//! vault key. An entry may also rotate without removing anyone, for example
//! after a device is revoked.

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
    /// Entries are only considered from their author's own repo. Invalid
    /// entries (bad signature, unauthorised author, broken chain) are dropped
    /// with a warning rather than failing the whole log, so a writer cannot
    /// break a vault by planting junk. Two different valid entries at the same
    /// position are a fork: the one matching `seen` (the head this device
    /// accepted before) wins; with no such evidence the higher digest does,
    /// so every reader resolves a race between the authority's devices alike.
    /// `seen` must also still be part of the log, or it is a rollback.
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
            let group = by_seq.entry(entry.seq).or_default();
            if !group.iter().any(|e| e.sig == entry.sig) {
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

        let mut log: Vec<MetaRecord> = Vec::new();
        loop {
            let seq = log.len() as u64;
            let Some(candidates) = by_seq.remove(&seq) else {
                break;
            };
            let mut valid: Vec<MetaRecord> = Vec::new();
            for entry in candidates {
                match check_entry(vault, &entry, log.last(), accounts, seen) {
                    Ok(()) => valid.push(entry),
                    Err(e) => warnings.push(format!("membership entry {seq}: {e}")),
                }
            }
            let chosen = match valid.len() {
                0 => break,
                1 => valid.remove(0),
                _ => {
                    if let Some(digest) = accepted.get(&seq).copied() {
                        valid
                            .into_iter()
                            .find(|e| e.digest() == digest)
                            .ok_or_else(|| {
                                Error::Rollback(format!("membership log of {vault} forks at {seq}"))
                            })?
                    } else {
                        // Two devices of the authority raced. Pick the same
                        // branch everywhere, and say so.
                        warnings.push(format!(
                            "membership log forks at entry {seq}; using the higher digest"
                        ));
                        valid
                            .into_iter()
                            .max_by_key(MetaRecord::digest)
                            .expect("two or more")
                    }
                }
            };
            log.push(chosen);
        }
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

    /// Every entry, oldest first.
    #[must_use]
    pub fn entries(&self) -> &[MetaRecord] {
        &self.entries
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
        String::from_utf8(raw).map_err(|e| Error::malformed("vault name", e))
    }
}

/// Checks one entry as the successor of `prev`.
fn check_entry(
    vault: &VaultRef,
    entry: &MetaRecord,
    prev: Option<&MetaRecord>,
    accounts: &BTreeMap<String, VerifiedAccount>,
    seen: Option<(u64, [u8; 32])>,
) -> Result<()> {
    let signer_ok = match prev {
        None => entry.author.did == vault.authority(),
        Some(prev) => role_in(prev, &entry.author.did) == Some(Role::Owner),
    };
    if !signer_ok {
        return Err(Error::NotAuthorized(format!(
            "{} may not change membership",
            entry.author.did
        )));
    }
    let account = accounts
        .get(&entry.author.did)
        .ok_or_else(|| Error::NotFound(format!("account {}", entry.author.did)))?;
    // A device revoked later still vouches for entries this device already
    // accepted; it cannot extend the log.
    let already_seen = seen.is_some_and(|(s, _)| entry.seq <= s);
    let device = match account.device(&entry.author.device) {
        Ok(d) => d,
        Err(e) => match account.any_device(&entry.author.device) {
            Some(d) if already_seen => d,
            _ => return Err(e),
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
    Ok(())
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
            devices: vec![certify_device(
                did,
                keys.root(),
                &device.public(),
                "d",
                DeviceKind::Full,
                0,
            )],
            revocations: vec![],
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
        let alice = party("did:alice");
        let bob = party("did:bob");
        let vault = VaultRef::parse("at:space/did:alice/rawkode.academy.kist.vault/v").unwrap();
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
        let tag = |e: &MetaRecord| ("did:alice".to_owned(), e.clone());
        let mut w = Vec::new();
        let log = MembershipLog::verify(&vault, vec![tag(&e1), tag(&e0)], &accounts, None, &mut w)
            .unwrap();
        assert_eq!(log.members().get("did:bob"), Some(&Role::Writer));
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
                    vec![tag(&e0), tag(&e1), ("did:bob".to_owned(), coup)],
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
}
