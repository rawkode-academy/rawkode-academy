//! An account's private identity space and the head chain that covers it.
//!
//! Every account owns one member space of type
//! [`nsid::IDENTITY_SPACE`] with the space key `self`, so its address
//! follows from the DID alone ([`space_for`]). It holds the account's root,
//! root rotations, device certificates and revocations, and an
//! [`IdentityHead`] for every change. Nothing about an account's identity is
//! published anywhere else: the account's own devices write the space, and
//! the PDS lets other accounts read it only once the account grants them.
//!
//! A head lists the digest of every identity record it covers and the digest
//! of the head before it, and is signed by a full device that counts at that
//! head. Heads are written create-only at [`IdentityHead::rkey_for`], so two
//! devices cannot both write the next one. [`check`] is the only way an
//! account's identity is verified: it is a pure function of what the host
//! served and what this device remembers, and its result is committed to the
//! trust store in one step ([`crate::ports::PinStore::commit_identity`]).
//!
//! The host is untrusted. It can withhold the space (the account is then
//! unverifiable), serve an older head than this device has seen, fork the
//! chain or withhold records a head covers; [`check`] refuses each of those.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::cert::{AccountRecords, VerifiedAccount};
use crate::crypto::{Signer, VerifyingKey};
use crate::encoding::{Bytes, Transcript, hex};
use crate::keys::{DeviceId, DeviceKind};
use crate::nsid;
use crate::records::{
    DeviceRecord, RawRecord, RevocationRecord, RootRecord, RootRotationRecord, to_value,
};
use crate::{Error, Result};

/// The space key of every identity space: one per account.
pub const IDENTITY_SKEY: &str = "self";

/// Record key of the root record.
pub const ROOT_RKEY: &str = "self";

/// Most heads a reader walks in one check. A host that serves more refuses
/// the account rather than making the reader verify without bound.
pub const MAX_HEADS: usize = 100_000;

/// The identity space of `did`.
#[must_use]
pub fn space_for(did: &str) -> String {
    format!("at:space/{did}/{}/{IDENTITY_SKEY}", nsid::IDENTITY_SPACE)
}

/// The position and digest of the newest head this device accepted for an
/// account.
pub type Marker = (u64, [u8; 32]);

/// One identity change: the head that covers every identity record in the
/// space after it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IdentityHead {
    /// Lexicon type (`academy.rawkode.dern.identityHead`).
    #[serde(rename = "$type")]
    pub ty: String,
    /// Position in the chain, from 1.
    pub seq: u64,
    /// Digest of the head at `seq - 1`; absent for the first head.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prev: Option<Bytes>,
    /// Digests of every identity record this head covers, sorted and
    /// without duplicates ([`record_digest`]).
    pub records: Vec<Bytes>,
    /// The full device that signed this head.
    pub signer: DeviceId,
    /// Unix seconds.
    pub created_at: u64,
    /// Signature by `signer` over [`Self::transcript`].
    pub sig: Bytes,
}

impl IdentityHead {
    /// Record key of the head at `seq`.
    #[must_use]
    pub fn rkey_for(seq: u64) -> String {
        format!("h{seq:012}")
    }

    /// Transcript the signing device signs.
    #[must_use]
    pub fn transcript(&self, did: &str) -> Transcript {
        let mut t = Transcript::new("dern/v1/identity-head");
        t.append_str("did", did)
            .append_u64("seq", self.seq)
            .append_opt("prev", self.prev.as_ref().map(Bytes::as_slice))
            .append_u64("records", self.records.len() as u64);
        for digest in &self.records {
            t.append("record", digest.as_slice());
        }
        t.append_str("signer", &self.signer.0)
            .append_u64("createdAt", self.created_at);
        t
    }

    /// Digest that the next head's `prev` must equal.
    #[must_use]
    pub fn digest(&self, did: &str) -> [u8; 32] {
        let mut t = self.transcript(did);
        t.append("sig", self.sig.as_slice());
        t.digest()
    }

    /// This head as a record.
    #[must_use]
    pub fn raw(&self) -> RawRecord {
        RawRecord {
            collection: nsid::IDENTITY_HEAD.into(),
            rkey: Self::rkey_for(self.seq),
            value: to_value(self),
        }
    }
}

/// Signs the head that follows `prev` and covers `records`.
#[must_use]
pub fn sign_head(
    did: &str,
    prev: Option<(u64, [u8; 32])>,
    records: &AccountRecords,
    signer: &DeviceId,
    key: &dyn Signer,
    now: u64,
) -> IdentityHead {
    let mut head = IdentityHead {
        ty: nsid::IDENTITY_HEAD.into(),
        seq: prev.map_or(1, |(seq, _)| seq + 1),
        prev: prev.map(|(_, digest)| Bytes::from(digest)),
        records: digests(did, records).into_iter().map(Bytes::from).collect(),
        signer: signer.clone(),
        created_at: now,
        sig: Bytes::default(),
    };
    head.sig = key.sign(head.transcript(did).as_bytes());
    head
}

/// Digest of one identity record: its signed transcript and signature, so a
/// host that re-serialises the JSON cannot change it.
fn signed_digest(kind: &str, mut transcript: Transcript, sig: &Bytes) -> [u8; 32] {
    transcript.append("sig", sig.as_slice());
    let mut t = Transcript::new("dern/v1/identity-record");
    t.append_str("collection", kind)
        .append("digest", &transcript.digest());
    t.digest()
}

/// Digest of a root record.
#[must_use]
pub fn root_digest(did: &str, rec: &RootRecord) -> [u8; 32] {
    signed_digest(nsid::ROOT, rec.transcript(did), &rec.sig)
}

/// Digest of a root rotation record.
#[must_use]
pub fn rotation_digest(did: &str, rec: &RootRotationRecord) -> [u8; 32] {
    signed_digest(nsid::ROOT_ROTATION, rec.transcript(did), &rec.sig)
}

/// Digest of a device certificate.
#[must_use]
pub fn device_digest(did: &str, rec: &DeviceRecord) -> [u8; 32] {
    signed_digest(nsid::DEVICE, rec.transcript(did), &rec.sig)
}

/// Digest of a revocation.
#[must_use]
pub fn revocation_digest(did: &str, rec: &RevocationRecord) -> [u8; 32] {
    signed_digest(nsid::REVOCATION, rec.transcript(did), &rec.sig)
}

/// The sorted, deduplicated digests of every record in `records`.
#[must_use]
pub fn digests(did: &str, records: &AccountRecords) -> BTreeSet<[u8; 32]> {
    let mut out = BTreeSet::new();
    out.extend(records.root.iter().map(|r| root_digest(did, r)));
    out.extend(
        records
            .root_rotations
            .iter()
            .map(|r| rotation_digest(did, r)),
    );
    out.extend(records.devices.iter().map(|r| device_digest(did, r)));
    out.extend(
        records
            .revocations
            .iter()
            .map(|r| revocation_digest(did, r)),
    );
    out
}

/// Record key of an identity record: a kind prefix and its digest. Records
/// are never overwritten: a change writes new records beside the old ones,
/// and only the next head says which count, so a reader never finds a record
/// its head covers replaced mid-change.
#[must_use]
pub fn rkey_for(prefix: char, digest: &[u8; 32]) -> String {
    format!("{prefix}{}", hex(digest))
}

/// The record a root record is stored as.
#[must_use]
pub fn root_raw(did: &str, rec: &RootRecord) -> RawRecord {
    RawRecord {
        collection: nsid::ROOT.into(),
        rkey: rkey_for('r', &root_digest(did, rec)),
        value: to_value(rec),
    }
}

/// The record a root rotation is stored as.
#[must_use]
pub fn rotation_raw(did: &str, rec: &RootRotationRecord) -> RawRecord {
    RawRecord {
        collection: nsid::ROOT_ROTATION.into(),
        rkey: rkey_for('o', &rotation_digest(did, rec)),
        value: to_value(rec),
    }
}

/// The record a device certificate is stored as.
#[must_use]
pub fn device_raw(did: &str, rec: &DeviceRecord) -> RawRecord {
    RawRecord {
        collection: nsid::DEVICE.into(),
        rkey: rkey_for('d', &device_digest(did, rec)),
        value: to_value(rec),
    }
}

/// The record a revocation is stored as.
#[must_use]
pub fn revocation_raw(did: &str, rec: &RevocationRecord) -> RawRecord {
    RawRecord {
        collection: nsid::REVOCATION.into(),
        rkey: rkey_for('x', &revocation_digest(did, rec)),
        value: to_value(rec),
    }
}

/// Every record of `records`, as stored.
#[must_use]
pub fn raws(did: &str, records: &AccountRecords) -> Vec<RawRecord> {
    let mut out = Vec::new();
    out.extend(records.root.iter().map(|r| root_raw(did, r)));
    out.extend(records.root_rotations.iter().map(|r| rotation_raw(did, r)));
    out.extend(records.devices.iter().map(|r| device_raw(did, r)));
    out.extend(records.revocations.iter().map(|r| revocation_raw(did, r)));
    out
}

/// What an identity space holds, parsed but not yet trusted.
#[derive(Debug, Clone, Default)]
pub struct Parsed {
    roots: Vec<([u8; 32], RootRecord)>,
    rotations: Vec<([u8; 32], RootRotationRecord)>,
    devices: Vec<([u8; 32], DeviceRecord)>,
    revocations: Vec<([u8; 32], RevocationRecord)>,
    /// Every head that parsed and sits at its own key, by position.
    pub heads: BTreeMap<u64, Vec<IdentityHead>>,
}

impl Parsed {
    /// Parses what the host served. Records that do not parse, or sit at
    /// another key than their content gives, are left out: the coverage
    /// check then finds them missing if a head covers them.
    #[must_use]
    pub fn from_records(did: &str, raw: &[RawRecord]) -> Self {
        let mut out = Self::default();
        for rec in raw {
            match rec.collection.as_str() {
                nsid::ROOT => {
                    if let Ok(r) = rec.parse::<RootRecord>()
                        && r.ty == nsid::ROOT
                    {
                        let d = root_digest(did, &r);
                        if rec.rkey == rkey_for('r', &d) {
                            out.roots.push((d, r));
                        }
                    }
                }
                nsid::ROOT_ROTATION => {
                    if let Ok(r) = rec.parse::<RootRotationRecord>()
                        && r.ty == nsid::ROOT_ROTATION
                    {
                        let d = rotation_digest(did, &r);
                        if rec.rkey == rkey_for('o', &d) {
                            out.rotations.push((d, r));
                        }
                    }
                }
                nsid::DEVICE => {
                    if let Ok(r) = rec.parse::<DeviceRecord>()
                        && r.ty == nsid::DEVICE
                    {
                        let d = device_digest(did, &r);
                        if rec.rkey == rkey_for('d', &d) {
                            out.devices.push((d, r));
                        }
                    }
                }
                nsid::REVOCATION => {
                    if let Ok(r) = rec.parse::<RevocationRecord>()
                        && r.ty == nsid::REVOCATION
                    {
                        let d = revocation_digest(did, &r);
                        if rec.rkey == rkey_for('x', &d) {
                            out.revocations.push((d, r));
                        }
                    }
                }
                nsid::IDENTITY_HEAD => {
                    if let Ok(h) = rec.parse::<IdentityHead>()
                        && h.seq > 0
                        && rec.rkey == IdentityHead::rkey_for(h.seq)
                        && h.ty == nsid::IDENTITY_HEAD
                    {
                        out.heads.entry(h.seq).or_default().push(h);
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// Whether the space holds no identity at all: an account that never
    /// ran `dern init`, or one that was purged.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.heads.is_empty()
            && self.roots.is_empty()
            && self.rotations.is_empty()
            && self.devices.is_empty()
            && self.revocations.is_empty()
    }

    /// The newest head, if every head at its position agrees.
    pub fn newest(&self, did: &str) -> Result<Option<&IdentityHead>> {
        let Some((_, heads)) = self.heads.last_key_value() else {
            return Ok(None);
        };
        single(did, heads).map(Some)
    }

    /// The records `head` lists, all of which must be served, and every
    /// revocation it does not list (unchecked: verification drops the
    /// invalid ones).
    fn covered(&self, did: &str, head: &IdentityHead) -> Result<(AccountRecords, AccountRecords)> {
        let listed: BTreeSet<[u8; 32]> = head
            .records
            .iter()
            .map(|d| d.to_array::<32>("identity record digest"))
            .collect::<Result<_>>()?;
        let mut found = BTreeSet::new();
        let mut covered = AccountRecords::default();
        let mut uncovered = AccountRecords::default();
        for (d, r) in &self.roots {
            if listed.contains(d) && found.insert(*d) {
                if covered.root.is_some() {
                    return Err(Error::Protocol(format!(
                        "identity head of {did} covers two roots"
                    )));
                }
                covered.root = Some(r.clone());
            }
        }
        for (d, r) in &self.rotations {
            if listed.contains(d) && found.insert(*d) {
                covered.root_rotations.push(r.clone());
            }
        }
        for (d, r) in &self.devices {
            if listed.contains(d) && found.insert(*d) {
                covered.devices.push(r.clone());
            }
        }
        for (d, r) in &self.revocations {
            if listed.contains(d) {
                if found.insert(*d) {
                    covered.revocations.push(r.clone());
                }
            } else if !uncovered.revocations.contains(r) {
                uncovered.revocations.push(r.clone());
            }
        }
        if found != listed {
            return Err(Error::Rollback(format!(
                "identity of {did}: the host withholds records its newest head covers"
            )));
        }
        covered.root_rotations.sort_by_key(|r| r.seq);
        Ok((covered, uncovered))
    }
}

/// The one head at a position, or a refusal if the host serves two.
fn single<'a>(did: &str, heads: &'a [IdentityHead]) -> Result<&'a IdentityHead> {
    let first = &heads[0];
    let digest = first.digest(did);
    if heads.iter().any(|h| h.digest(did) != digest) {
        return Err(Error::Rollback(format!(
            "identity of {did} has two heads at position {}",
            first.seq
        )));
    }
    Ok(first)
}

/// The outcome of [`check`]: everything to commit, in one step, once the
/// whole candidate is valid.
#[derive(Debug, Clone)]
pub struct IdentityCommit {
    /// The account as the newest head shows it.
    pub account: VerifiedAccount,
    /// The records the newest head covers, plus any valid revocation it does
    /// not cover yet, for the offline cache.
    pub records: AccountRecords,
    /// The newest head, to remember as the marker. `None` for an account
    /// this device has not pinned: nothing about it is trusted, so a host
    /// that serves a forged identity on first contact cannot leave a marker
    /// that refuses the genuine one later.
    pub head: Option<Marker>,
    /// The pinned root and the root it moves to, for a verified rotation.
    pub pin: Option<(VerifyingKey, VerifyingKey)>,
    /// Revocations to remember, when the account is pinned and they differ
    /// from what is remembered.
    pub revocations: Option<BTreeSet<DeviceId>>,
}

/// Verifies `did`'s identity space as served, against this device's marker,
/// pinned root and remembered revocations. Pure: it changes nothing, and
/// nothing changes unless the caller commits the result.
///
/// 1. The heads form one chain from the marker (or from the first head) to
///    the newest, with no gap, no fork and nothing older than the marker.
///    The marker only counts for a pinned account.
/// 2. Every record the newest head lists is served.
/// 3. The covered records verify against the pinned root and remembered
///    revocations ([`VerifiedAccount::verify`]). A valid revocation that no
///    head covers yet is applied too, since it can only reduce trust.
/// 4. The newest head is signed by a full device that counts in that result,
///    and every earlier head in the range by a device whose certificate is
///    among the covered records.
pub fn check(
    did: &str,
    served: &[RawRecord],
    marker: Option<Marker>,
    pinned: Option<&VerifyingKey>,
    remembered: &BTreeSet<DeviceId>,
) -> Result<IdentityCommit> {
    let parsed = Parsed::from_records(did, served);
    let Some(newest) = parsed.newest(did)? else {
        return Err(Error::NotFound(format!("identity head of {did}")));
    };
    let marker = marker.filter(|_| pinned.is_some());
    let chain = walk_chain(did, &parsed, newest, marker)?;
    let (mut covered, uncovered) = parsed.covered(did, newest)?;
    // A revocation no head covers yet still counts: it can only reduce
    // trust, and verification drops one that does not verify.
    covered.revocations.extend(uncovered.revocations);

    let account = VerifiedAccount::verify(did, &covered, pinned, remembered)?;

    // The newest head speaks for the account now.
    let signer = account.device(&newest.signer)?;
    if signer.kind != DeviceKind::Full {
        return Err(Error::NotAuthorized(format!(
            "identity head of {did} signed by a machine"
        )));
    }
    signer.public.sign.verify(
        "identity head",
        newest.transcript(did).as_bytes(),
        &newest.sig,
    )?;
    check_earlier_signatures(did, &chain[1..], &covered)?;

    let pin = pinned
        .filter(|_| account.rotated_from_pinned)
        .map(|old| (old.clone(), account.root.clone()));
    let revocations = ((pinned.is_some() || account.rotated_from_pinned)
        && account.revoked != *remembered)
        .then(|| account.revoked.clone());
    Ok(IdentityCommit {
        head: pinned.is_some().then(|| (newest.seq, newest.digest(did))),
        account,
        records: covered,
        pin,
        revocations,
    })
}

/// Earlier heads are bound to the newest through their digests. Each must
/// still be signed by a device whose certificate is among `records`.
fn check_earlier_signatures(
    did: &str,
    heads: &[&IdentityHead],
    records: &AccountRecords,
) -> Result<()> {
    let mut keys: BTreeMap<&DeviceId, Vec<VerifyingKey>> = BTreeMap::new();
    for rec in &records.devices {
        if let Ok(key) = VerifyingKey::from_bytes(&rec.sign_key) {
            keys.entry(&rec.device_id).or_default().push(key);
        }
    }
    for head in heads {
        let transcript = head.transcript(did);
        let ok = keys.get(&head.signer).is_some_and(|ks| {
            ks.iter().any(|k| {
                k.verify("identity head", transcript.as_bytes(), &head.sig)
                    .is_ok()
            })
        });
        if !ok {
            return Err(Error::BadSignature("identity head"));
        }
    }
    Ok(())
}

/// Where a writer builds the next identity change from.
#[derive(Debug, Clone)]
pub struct WriterState {
    /// The newest head, if there is one.
    pub head: Option<Marker>,
    /// The records it covers, plus every revocation no head covers yet that
    /// a root of the account signed: an interrupted revocation is kept.
    pub records: AccountRecords,
}

/// The state this account's own identity space is in, for its next change.
/// Checks the head chain from `marker`, the signatures on every head and
/// that the newest head's records are all served, but not the records
/// themselves: a change in progress may have replaced the root.
pub fn writer_state(
    did: &str,
    served: &[RawRecord],
    marker: Option<Marker>,
) -> Result<WriterState> {
    let parsed = Parsed::from_records(did, served);
    let Some(newest) = parsed.newest(did)? else {
        if marker.is_some() {
            return Err(Error::Rollback(format!(
                "identity of {did}: every head is gone"
            )));
        }
        return Ok(WriterState {
            head: None,
            records: AccountRecords::default(),
        });
    };
    let chain = walk_chain(did, &parsed, newest, marker)?;
    let (mut covered, uncovered) = parsed.covered(did, newest)?;
    check_earlier_signatures(did, &chain, &covered)?;
    let mut roots: Vec<VerifyingKey> = Vec::new();
    roots.extend(
        covered
            .root
            .iter()
            .filter_map(|r| VerifyingKey::from_bytes(&r.root_key).ok()),
    );
    for r in &covered.root_rotations {
        roots.extend(VerifyingKey::from_bytes(&r.old_root_key).ok());
        roots.extend(VerifyingKey::from_bytes(&r.new_root_key).ok());
    }
    for rev in uncovered.revocations {
        let transcript = rev.transcript(did);
        if roots.iter().any(|k| {
            k.verify("revocation", transcript.as_bytes(), &rev.sig)
                .is_ok()
        }) {
            covered.revocations.push(rev);
        }
    }
    Ok(WriterState {
        head: Some((newest.seq, newest.digest(did))),
        records: covered,
    })
}

/// Whether `served` holds no identity at all.
#[must_use]
pub fn is_empty(did: &str, served: &[RawRecord]) -> bool {
    Parsed::from_records(did, served).is_empty()
}

/// The heads from just after `marker` (or from the first) to `newest`,
/// each linked to the one before by digest.
fn walk_chain<'a>(
    did: &str,
    parsed: &'a Parsed,
    newest: &'a IdentityHead,
    marker: Option<Marker>,
) -> Result<Vec<&'a IdentityHead>> {
    let rollback = |why: &str| Error::Rollback(format!("identity of {did}: {why}"));
    let floor = marker.map_or(0, |(seq, _)| seq);
    if newest.seq < floor {
        return Err(rollback("the newest head is older than one already seen"));
    }
    if !usize::try_from(newest.seq - floor).is_ok_and(|n| n <= MAX_HEADS) {
        return Err(rollback("too many heads to verify"));
    }
    if let Some((seq, digest)) = marker
        && let Some(heads) = parsed.heads.get(&seq)
        && single(did, heads)?.digest(did) != digest
    {
        return Err(rollback("the head already seen was replaced"));
    }
    if let Some((seq, digest)) = marker
        && seq == newest.seq
    {
        if newest.digest(did) != digest {
            return Err(rollback("the head already seen was replaced"));
        }
        return Ok(vec![newest]);
    }
    let mut chain = vec![newest];
    let mut at = newest;
    loop {
        let expected_prev = if at.seq - 1 == floor {
            marker.map(|(_, digest)| digest)
        } else {
            let heads = parsed
                .heads
                .get(&(at.seq - 1))
                .ok_or_else(|| rollback("a head is missing from the chain"))?;
            Some(single(did, heads)?.digest(did))
        };
        let prev = at
            .prev
            .as_ref()
            .map(|p| p.to_array::<32>("identity head prev"))
            .transpose()?;
        if prev != expected_prev {
            return Err(rollback("the head chain is broken"));
        }
        if at.seq - 1 == floor {
            return Ok(chain);
        }
        at = single(did, &parsed.heads[&(at.seq - 1)])?;
        chain.push(at);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cert;
    use crate::keys::{AccountKeys, DeviceKeys};

    const DID: &str = "did:plc:alice";

    struct Fixture {
        account: AccountKeys,
        device: DeviceKeys,
        records: AccountRecords,
        served: Vec<RawRecord>,
        heads: Vec<IdentityHead>,
    }

    impl Fixture {
        fn new() -> Self {
            let account = AccountKeys::generate();
            let device = DeviceKeys::generate();
            let root = cert::sign_root(DID, &account, 10);
            let dev = cert::certify_device(
                DID,
                account.root(),
                &device.public(),
                "laptop",
                DeviceKind::Full,
                10,
            )
            .unwrap();
            let mut f = Self {
                account,
                device,
                records: AccountRecords::default(),
                served: Vec::new(),
                heads: Vec::new(),
            };
            f.put(root_raw(DID, &root));
            f.put(device_raw(DID, &dev));
            f.records.root = Some(root);
            f.records.devices.push(dev);
            f.head();
            f
        }

        fn put(&mut self, raw: RawRecord) {
            self.served
                .retain(|r| !(r.collection == raw.collection && r.rkey == raw.rkey));
            self.served.push(raw);
        }

        fn head(&mut self) {
            let prev = self.heads.last().map(|h| (h.seq, h.digest(DID)));
            let head = sign_head(
                DID,
                prev,
                &self.records,
                &self.device.id(),
                self.device.signer(),
                20,
            );
            self.put(head.raw());
            self.heads.push(head);
        }

        fn revoke(&mut self) -> DeviceId {
            let other = DeviceKeys::generate();
            let cert = cert::certify_device(
                DID,
                self.account.root(),
                &other.public(),
                "phone",
                DeviceKind::Full,
                11,
            )
            .unwrap();
            self.put(device_raw(DID, &cert));
            self.records.devices.push(cert);
            self.head();
            let rev = cert::revoke_device(DID, self.account.root(), &other.id(), 12);
            self.put(revocation_raw(DID, &rev));
            self.records.revocations.push(rev);
            self.head();
            other.id()
        }

        fn pin(&self) -> VerifyingKey {
            self.account.root().verifying_key()
        }

        fn marker(&self, seq: u64) -> Marker {
            let h = &self.heads[usize::try_from(seq).unwrap() - 1];
            (h.seq, h.digest(DID))
        }
    }

    #[test]
    fn accepts_a_chain_from_the_first_head_and_from_a_marker() {
        let mut f = Fixture::new();
        let revoked = f.revoke();
        let commit = check(DID, &f.served, None, None, &BTreeSet::new()).unwrap();
        assert_eq!(commit.head, None, "no marker for an unpinned account");
        let commit = check(DID, &f.served, None, Some(&f.pin()), &BTreeSet::new()).unwrap();
        assert_eq!(commit.head, Some(f.marker(3)));
        assert!(commit.account.revoked.contains(&revoked));
        let commit = check(
            DID,
            &f.served,
            Some(f.marker(2)),
            Some(&f.pin()),
            &BTreeSet::new(),
        )
        .unwrap();
        assert_eq!(commit.head.unwrap().0, 3);
        let commit = check(
            DID,
            &f.served,
            Some(f.marker(3)),
            Some(&f.pin()),
            &BTreeSet::new(),
        )
        .unwrap();
        assert_eq!(commit.head.unwrap().0, 3);
    }

    #[test]
    fn refuses_a_missing_space_a_gap_a_fork_and_a_rollback() {
        let mut f = Fixture::new();
        f.revoke();
        assert!(matches!(
            check(DID, &[], None, None, &BTreeSet::new()),
            Err(Error::NotFound(_))
        ));

        // Rolled back below the marker.
        let old: Vec<RawRecord> = f
            .served
            .iter()
            .filter(|r| r.rkey != IdentityHead::rkey_for(3))
            .cloned()
            .collect();
        assert!(matches!(
            check(
                DID,
                &old,
                Some(f.marker(3)),
                Some(&f.pin()),
                &BTreeSet::new()
            ),
            Err(Error::Rollback(_))
        ));

        // A gap in the chain.
        let gap: Vec<RawRecord> = f
            .served
            .iter()
            .filter(|r| r.rkey != IdentityHead::rkey_for(2))
            .cloned()
            .collect();
        assert!(matches!(
            check(DID, &gap, None, None, &BTreeSet::new()),
            Err(Error::Rollback(_))
        ));

        // A second head at the newest position.
        let mut forked = f.served.clone();
        let mut other = f.heads[2].clone();
        other.created_at += 1;
        other.sig = f.device.signer().sign(other.transcript(DID).as_bytes());
        forked.push(other.raw());
        assert!(matches!(
            check(DID, &forked, None, None, &BTreeSet::new()),
            Err(Error::Rollback(_))
        ));

        // A head replaced at the marker.
        let mut replaced = f.served.clone();
        replaced.retain(|r| r.rkey != IdentityHead::rkey_for(3));
        replaced.push(other.raw());
        assert!(matches!(
            check(
                DID,
                &replaced,
                Some(f.marker(3)),
                Some(&f.pin()),
                &BTreeSet::new()
            ),
            Err(Error::Rollback(_))
        ));
    }

    #[test]
    fn refuses_withheld_records_but_applies_an_uncovered_revocation() {
        let mut f = Fixture::new();
        let revoked = f.revoke();
        let withheld: Vec<RawRecord> = f
            .served
            .iter()
            .filter(|r| r.collection != nsid::REVOCATION)
            .cloned()
            .collect();
        assert!(matches!(
            check(DID, &withheld, None, None, &BTreeSet::new()),
            Err(Error::Rollback(_))
        ));

        // A revocation written without its head still counts.
        let mut g = Fixture::new();
        let phone = DeviceKeys::generate();
        let cert = cert::certify_device(
            DID,
            g.account.root(),
            &phone.public(),
            "phone",
            DeviceKind::Full,
            11,
        )
        .unwrap();
        g.put(device_raw(DID, &cert));
        g.records.devices.push(cert);
        g.head();
        let rev = cert::revoke_device(DID, g.account.root(), &phone.id(), 12);
        g.put(revocation_raw(DID, &rev));
        let commit = check(DID, &g.served, None, None, &BTreeSet::new()).unwrap();
        assert!(commit.account.revoked.contains(&phone.id()));
        assert!(!commit.account.devices.contains_key(&phone.id()));
        let _ = revoked;
    }

    #[test]
    fn refuses_a_head_signed_by_a_revoked_or_unknown_device() {
        let f = Fixture::new();
        let stranger = DeviceKeys::generate();
        let head = sign_head(
            DID,
            Some(f.marker(1)),
            &f.records,
            &stranger.id(),
            stranger.signer(),
            30,
        );
        let mut served = f.served.clone();
        served.push(head.raw());
        assert!(check(DID, &served, None, None, &BTreeSet::new()).is_err());

        // The signing device itself revoked at the newest head.
        let mut g = Fixture::new();
        let rev = cert::revoke_device(DID, g.account.root(), &g.device.id(), 12);
        g.put(revocation_raw(DID, &rev));
        g.records.revocations.push(rev);
        g.head();
        assert!(matches!(
            check(DID, &g.served, None, None, &BTreeSet::new()),
            Err(Error::NotAuthorized(_))
        ));
    }

    #[test]
    fn records_at_the_wrong_key_are_ignored() {
        let mut f = Fixture::new();
        let mut moved = f.served.clone();
        for r in &mut moved {
            if r.collection == nsid::DEVICE {
                r.rkey = "elsewhere".into();
            }
        }
        assert!(check(DID, &moved, None, None, &BTreeSet::new()).is_err());
        f.head();
        assert!(check(DID, &f.served, None, None, &BTreeSet::new()).is_ok());
    }
}
