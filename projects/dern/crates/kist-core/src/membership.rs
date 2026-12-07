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
            .map(|(did, role)| Member { did, role })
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
    /// Verifies a set of entries, in any order, from any repos.
    ///
    /// `accounts` must contain every author's verified account.
    pub fn verify(
        vault: &VaultRef,
        mut entries: Vec<MetaRecord>,
        accounts: &BTreeMap<String, VerifiedAccount>,
    ) -> Result<Self> {
        entries.retain(|e| e.vault == vault.as_str());
        entries.sort_by_key(|e| e.seq);
        entries.dedup_by(|a, b| a.seq == b.seq && a.sig == b.sig);

        let mut log: Vec<MetaRecord> = Vec::with_capacity(entries.len());
        for entry in entries {
            let expected = log.len() as u64;
            if entry.seq != expected {
                return Err(Error::Protocol(format!(
                    "membership log has {} at position {expected}",
                    if entry.seq < expected {
                        "two entries"
                    } else {
                        "a gap"
                    }
                )));
            }
            let signer_ok = match log.last() {
                None => entry.author.did == vault.authority(),
                Some(prev) => role_in(prev, &entry.author.did) == Some(Role::Owner),
            };
            if !signer_ok {
                return Err(Error::NotAuthorized(format!(
                    "{} may not write membership entry {}",
                    entry.author.did, entry.seq
                )));
            }
            let account = accounts
                .get(&entry.author.did)
                .ok_or_else(|| Error::NotFound(format!("account {}", entry.author.did)))?;
            let device = account.device(&entry.author.device)?;
            device.public.sign.verify(
                "membership entry",
                entry.transcript().as_bytes(),
                &entry.sig,
            )?;

            match log.last() {
                None => {
                    if entry.prev.is_some() || entry.epoch != 1 {
                        return Err(Error::Protocol(
                            "first membership entry must be epoch 1 without prev".into(),
                        ));
                    }
                    if role_in(&entry, vault.authority()) != Some(Role::Owner) {
                        return Err(Error::Protocol(
                            "space authority must be the first owner".into(),
                        ));
                    }
                }
                Some(prev) => {
                    if entry.prev.as_ref().map(Bytes::as_slice) != Some(prev.digest().as_slice()) {
                        return Err(Error::Protocol(format!(
                            "membership entry {} breaks the chain",
                            entry.seq
                        )));
                    }
                    let removed = prev
                        .members
                        .iter()
                        .any(|m| role_in(&entry, &m.did).is_none());
                    let rotated = entry.epoch == prev.epoch + 1;
                    if !(rotated || (!removed && entry.epoch == prev.epoch)) {
                        return Err(Error::Protocol(format!(
                            "membership entry {} has epoch {} after {}{}",
                            entry.seq,
                            entry.epoch,
                            prev.epoch,
                            if removed {
                                " and removes a member, so must rotate"
                            } else {
                                ""
                            }
                        )));
                    }
                }
            }
            log.push(entry);
        }
        if log.is_empty() {
            return Err(Error::NotFound(format!("membership log of {vault}")));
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
            account: VerifiedAccount::verify(did, &records, None).unwrap(),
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
                prev: Some(&e0),
                author: &a,
            },
            alice.device.signer(),
        );
        let log = MembershipLog::verify(&vault, vec![e1.clone(), e0.clone()], &accounts).unwrap();
        assert_eq!(log.members().get("did:bob"), Some(&Role::Writer));
        assert_eq!(log.name(&key).unwrap(), "team");

        // Removing bob without rotating the epoch is refused.
        let lazy = sign_entry(
            NewEntry {
                vault: &vault,
                seq: 2,
                epoch: 1,
                key: &key,
                name: "team",
                members: BTreeMap::from([(alice.did.clone(), Role::Owner)]),
                prev: Some(&e1),
                author: &a,
            },
            alice.device.signer(),
        );
        assert!(
            MembershipLog::verify(&vault, vec![e0.clone(), e1.clone(), lazy], &accounts).is_err()
        );

        // A writer cannot change membership.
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
                prev: Some(&e1),
                author: &b,
            },
            bob.device.signer(),
        );
        assert!(matches!(
            MembershipLog::verify(&vault, vec![e0, e1, coup], &accounts),
            Err(Error::NotAuthorized(_))
        ));
    }
}
