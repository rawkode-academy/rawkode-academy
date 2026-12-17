//! Account and device certificates: creating them and verifying a whole
//! account's published key material.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use crate::crypto::{KemPublicKey, Signer, VerifyingKey};
use crate::encoding::Bytes;
use crate::keys::{AccountKeys, DeviceId, DeviceKeys, DeviceKind, DevicePublic};
use crate::records::{DeviceRecord, RevocationRecord, RootRecord, RootRotationRecord, types};
use crate::{Error, Result};

/// Maximum device name length in Unicode scalar values.
pub const MAX_DEVICE_NAME_LEN: usize = 128;

/// Checks that a device name fits within [`MAX_DEVICE_NAME_LEN`] characters.
pub fn validate_device_name(name: &str) -> Result<()> {
    if name.chars().count() > MAX_DEVICE_NAME_LEN {
        return Err(Error::malformed(
            "device name",
            format!("must be at most {MAX_DEVICE_NAME_LEN} characters"),
        ));
    }
    Ok(())
}

/// Builds and signs an account's root record.
#[must_use]
pub fn sign_root(did: &str, account: &AccountKeys, now: u64) -> RootRecord {
    let mut rec = RootRecord {
        ty: types::ROOT.into(),
        root_key: account.root().verifying_key().to_bytes(),
        account_key: account.account().public_key().to_bytes(),
        created_at: now,
        sig: Bytes::default(),
    };
    rec.sig = account.root().sign(rec.transcript(did).as_bytes());
    rec
}

/// Builds and signs a root and account key rotation record using `old_root`.
#[must_use]
pub fn sign_root_rotation(
    did: &str,
    old_root: &dyn Signer,
    new_account: &AccountKeys,
    seq: u64,
    now: u64,
) -> RootRotationRecord {
    let mut rec = RootRotationRecord {
        ty: types::ROOT_ROTATION.into(),
        seq,
        old_root_key: old_root.verifying_key().to_bytes(),
        new_root_key: new_account.root().verifying_key().to_bytes(),
        new_account_key: new_account.account().public_key().to_bytes(),
        rotated_at: now,
        sig: Bytes::default(),
    };
    rec.sig = old_root.sign(rec.transcript(did).as_bytes());
    rec
}

/// Certifies a device with the account's root key.
pub fn certify_device(
    did: &str,
    root: &dyn Signer,
    device: &DevicePublic,
    name: &str,
    kind: DeviceKind,
    now: u64,
) -> Result<DeviceRecord> {
    validate_device_name(name)?;
    let mut rec = DeviceRecord {
        ty: types::DEVICE.into(),
        device_id: device.id.clone(),
        name: name.into(),
        kind,
        sign_key: device.sign.to_bytes(),
        kem_key: device.kem.to_bytes(),
        created_at: now,
        issuer: None,
        root_key: None,
        sig: Bytes::default(),
    };
    rec.sig = root.sign(rec.transcript(did).as_bytes());
    Ok(rec)
}

/// Certifies a device with an enrolled full device's own key, so adding a
/// device does not need a recovery credential. The certificate counts only while
/// the issuer itself is certified and unrevoked, and is bound to `root` so a
/// pre-rotation vouched certificate cannot survive a root key rotation without
/// re-certification.
pub fn vouch_for_device(
    did: &str,
    root: &VerifyingKey,
    issuer: &DeviceKeys,
    device: &DevicePublic,
    name: &str,
    kind: DeviceKind,
    now: u64,
) -> Result<DeviceRecord> {
    validate_device_name(name)?;
    let mut rec = DeviceRecord {
        ty: types::DEVICE.into(),
        device_id: device.id.clone(),
        name: name.into(),
        kind,
        sign_key: device.sign.to_bytes(),
        kem_key: device.kem.to_bytes(),
        created_at: now,
        issuer: Some(issuer.id()),
        root_key: Some(root.to_bytes()),
        sig: Bytes::default(),
    };
    rec.sig = issuer.signer().sign(rec.transcript(did).as_bytes());
    Ok(rec)
}

/// Revokes a device with the account's root key.
#[must_use]
pub fn revoke_device(
    did: &str,
    root: &dyn Signer,
    device: &DeviceId,
    now: u64,
) -> RevocationRecord {
    let mut rec = RevocationRecord {
        ty: types::REVOCATION.into(),
        device_id: device.clone(),
        revoked_at: now,
        sig: Bytes::default(),
    };
    rec.sig = root.sign(rec.transcript(did).as_bytes());
    rec
}

/// An account's published key material, as fetched and not yet trusted.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct AccountRecords {
    /// The root record, if published.
    pub root: Option<RootRecord>,
    /// Device certificates.
    pub devices: Vec<DeviceRecord>,
    /// Revocations.
    pub revocations: Vec<RevocationRecord>,
    /// Signed root and account key rotation records.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub root_rotations: Vec<RootRotationRecord>,
}

/// A device whose certificate verified.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedDevice {
    /// Public keys.
    pub public: DevicePublic,
    /// Name from the certificate.
    pub name: String,
    /// Kind from the certificate.
    pub kind: DeviceKind,
    /// The device that vouched for it, or `None` if the root key certified
    /// it.
    pub issuer: Option<DeviceId>,
}

/// An account whose key material verified against its root key.
#[derive(Debug, Clone)]
pub struct VerifiedAccount {
    /// Account DID.
    pub did: String,
    /// Root key.
    pub root: VerifyingKey,
    /// Account key, which receives a copy of every vault key.
    pub account_key: KemPublicKey,
    /// Devices that are certified and not revoked.
    pub devices: BTreeMap<DeviceId, VerifiedDevice>,
    /// Devices with a valid revocation, published or remembered, and every
    /// device that some revoked device vouched for, directly or not.
    pub revoked: BTreeSet<DeviceId>,
    /// Certificates of revoked devices, to recognise records they wrote
    /// before revocation.
    pub revoked_devices: BTreeMap<DeviceId, VerifiedDevice>,
    /// Highest verified rotation sequence number ending at `root` (`0` if unrotated).
    pub rotation_seq: u64,
    /// `created_at` of the root record for `root`: when that key became the
    /// account's root. Legacy vouched certificates without `rootKey` count
    /// only if they were signed at or after it.
    pub root_created_at: u64,
    /// Whether `root` transitioned from a differing `pinned` key through a
    /// verified [`RootRotationRecord`] chain.
    pub rotated_from_pinned: bool,
}

struct ParsedRotation<'a> {
    rec: &'a RootRotationRecord,
    old_vk: VerifyingKey,
    new_vk: VerifyingKey,
    new_acct: KemPublicKey,
}

fn verify_rotation_chain(
    did: &str,
    pinned: &VerifyingKey,
    target_root: &VerifyingKey,
    target_account_key: &KemPublicKey,
    rotations: &[RootRotationRecord],
) -> Option<(u64, Vec<VerifyingKey>)> {
    let mut candidates: Vec<ParsedRotation<'_>> = rotations
        .iter()
        .filter(|r| r.ty == types::ROOT_ROTATION && r.seq > 0)
        .filter_map(|r| {
            let old_vk = VerifyingKey::from_bytes(&r.old_root_key).ok()?;
            let new_vk = VerifyingKey::from_bytes(&r.new_root_key).ok()?;
            let new_acct = KemPublicKey::from_bytes(&r.new_account_key).ok()?;
            (old_vk != new_vk).then_some(ParsedRotation {
                rec: r,
                old_vk,
                new_vk,
                new_acct,
            })
        })
        .collect();
    candidates.sort_by_key(|c| (c.rec.seq, c.rec.rotated_at));

    let mut by_old: HashMap<Vec<u8>, Vec<ParsedRotation<'_>>> = HashMap::new();
    for c in candidates {
        by_old
            .entry(c.old_vk.as_slice().to_vec())
            .or_default()
            .push(c);
    }

    let mut visited: HashSet<Vec<u8>> = HashSet::new();
    visited.insert(pinned.as_slice().to_vec());
    let mut queue = VecDeque::new();
    queue.push_back((pinned.clone(), 0u64, 0u64, vec![pinned.clone()]));

    while let Some((cur_vk, cur_seq, cur_time, path)) = queue.pop_front() {
        let Some(edges) = by_old.get(cur_vk.as_slice()) else {
            continue;
        };
        let signed: Vec<&ParsedRotation<'_>> = edges
            .iter()
            .filter(|edge| {
                cur_vk
                    .verify(
                        "root rotation",
                        edge.rec.transcript(did).as_bytes(),
                        &edge.rec.sig,
                    )
                    .is_ok()
            })
            .collect();
        // A root is replaced once. Two signed successors mean someone else
        // holds the old root's seed, for example through a retired recovery
        // credential, so neither branch can be trusted.
        if signed.iter().any(|edge| edge.new_vk != signed[0].new_vk) {
            return None;
        }
        for edge in signed {
            if edge.rec.seq <= cur_seq || edge.rec.rotated_at < cur_time {
                continue;
            }
            if edge.new_vk != *target_root && visited.contains(edge.new_vk.as_slice()) {
                continue;
            }
            let mut next_path = path.clone();
            next_path.push(edge.new_vk.clone());
            if edge.new_vk == *target_root {
                if edge.new_acct == *target_account_key {
                    return Some((edge.rec.seq, next_path));
                }
                continue;
            }
            if visited.insert(edge.new_vk.as_slice().to_vec()) {
                queue.push_back((
                    edge.new_vk.clone(),
                    edge.rec.seq,
                    edge.rec.rotated_at,
                    next_path,
                ));
            }
        }
    }
    None
}

fn highest_rotation_seq_to(
    did: &str,
    target_root: &VerifyingKey,
    target_account_key: &KemPublicKey,
    rotations: &[RootRotationRecord],
) -> u64 {
    rotations
        .iter()
        .filter(|r| r.ty == types::ROOT_ROTATION && r.seq > 0)
        .filter_map(|r| {
            let old_vk = VerifyingKey::from_bytes(&r.old_root_key).ok()?;
            let new_vk = VerifyingKey::from_bytes(&r.new_root_key).ok()?;
            let new_acct = KemPublicKey::from_bytes(&r.new_account_key).ok()?;
            if old_vk == new_vk || new_vk != *target_root || new_acct != *target_account_key {
                return None;
            }
            old_vk
                .verify("root rotation", r.transcript(did).as_bytes(), &r.sig)
                .ok()
                .map(|()| r.seq)
        })
        .max()
        .unwrap_or(0)
}

impl VerifiedAccount {
    /// Verifies every record against the root key. Records with bad
    /// signatures are dropped, not trusted. `pinned` is the root key seen
    /// before, if any; a different key is accepted only via a verified chain of
    /// [`RootRotationRecord`] transitions from `pinned` to the published root
    /// and account keys, and otherwise refused with [`Error::RootKeyChanged`].
    /// `remembered` are revocations seen before, which stay in force even if
    /// the PDS hides them.
    ///
    /// A device counts if the current root key certified it, or if a full
    /// device that counts vouched for it. Only a root key revokes, and revoking
    /// a device revokes everything below it: a certificate whose issuer is
    /// revoked never counts, whenever it was signed, so a stolen device cannot
    /// keep adding devices once it is revoked.
    pub fn verify(
        did: &str,
        records: &AccountRecords,
        pinned: Option<&VerifyingKey>,
        remembered: &BTreeSet<DeviceId>,
    ) -> Result<Self> {
        let root_rec = records
            .root
            .as_ref()
            .ok_or_else(|| Error::NotFound(format!("dern root record for {did}")))?;
        let root = VerifyingKey::from_bytes(&root_rec.root_key)?;
        root.verify(
            "root record",
            root_rec.transcript(did).as_bytes(),
            &root_rec.sig,
        )?;
        let account_key = KemPublicKey::from_bytes(&root_rec.account_key)?;

        let (rotation_seq, rotated_from_pinned, revocation_roots) = match pinned {
            Some(pin) if *pin != root => {
                let (seq, chain_roots) =
                    verify_rotation_chain(did, pin, &root, &account_key, &records.root_rotations)
                        .ok_or_else(|| Error::RootKeyChanged { did: did.into() })?;
                (seq, true, chain_roots)
            }
            _ => (
                highest_rotation_seq_to(did, &root, &account_key, &records.root_rotations),
                false,
                vec![root.clone()],
            ),
        };

        let mut revoked: BTreeSet<DeviceId> = remembered.clone();
        revoked.extend(
            records
                .revocations
                .iter()
                .filter(|r| {
                    revocation_roots.iter().any(|vk| {
                        vk.verify("revocation", r.transcript(did).as_bytes(), &r.sig)
                            .is_ok()
                    })
                })
                .map(|r| r.device_id.clone()),
        );

        // Every device reachable from the root, ignoring revocations, so
        // records that revoked devices wrote before can still be recognised.
        let root_created_at = root_rec.created_at;
        let certified = reachable(did, &root, root_created_at, &records.devices, |_| true);
        // Devices with a chain of unrevoked devices up to the root.
        let devices = reachable(did, &root, root_created_at, &records.devices, |id| {
            !revoked.contains(id)
        });
        let revoked_devices: BTreeMap<DeviceId, VerifiedDevice> = certified
            .into_iter()
            .filter(|(id, _)| !devices.contains_key(id))
            .collect();
        revoked.extend(revoked_devices.keys().cloned());
        Ok(Self {
            did: did.into(),
            root,
            account_key,
            devices,
            revoked,
            revoked_devices,
            rotation_seq,
            root_created_at,
            rotated_from_pinned,
        })
    }

    /// The certificates above `device`, which a new device or a machine
    /// needs to verify it: its issuer's, then that device's issuer's, up to
    /// one the root certified. Empty if the root certified `device`.
    #[must_use]
    pub fn chain(&self, records: &AccountRecords, device: &DeviceId) -> Vec<DeviceRecord> {
        let mut out = Vec::new();
        let mut at = self.devices.get(device);
        while let Some(issuer) = at.and_then(|d| d.issuer.as_ref()) {
            let Some(next) = self.devices.get(issuer) else {
                break;
            };
            let Some(cert) = records.devices.iter().find(|r| {
                r.device_id == *issuer
                    && r.issuer == next.issuer
                    && verify_issued(
                        &self.did,
                        &self.root,
                        self.root_created_at,
                        &self.devices,
                        r,
                    )
                    .is_ok_and(|verified| {
                        verified.public == next.public
                            && verified.name == next.name
                            && verified.kind == next.kind
                    })
            }) else {
                break;
            };
            out.push(cert.clone());
            at = Some(next);
            if out.len() > records.devices.len() {
                break;
            }
        }
        out
    }

    /// Returns a certified device, revoked or not. Only for recognising
    /// records that were already accepted before the revocation.
    #[must_use]
    pub fn any_device(&self, id: &DeviceId) -> Option<&VerifiedDevice> {
        self.devices
            .get(id)
            .or_else(|| self.revoked_devices.get(id))
    }

    /// Returns a certified, unrevoked device.
    pub fn device(&self, id: &DeviceId) -> Result<&VerifiedDevice> {
        self.devices.get(id).ok_or_else(|| {
            if self.revoked.contains(id) {
                Error::NotAuthorized(format!("device {id} of {} is revoked", self.did))
            } else {
                Error::NotFound(format!("certified device {id} of {}", self.did))
            }
        })
    }
}

/// Devices whose certificates chain to `root` through devices that pass
/// `allowed`. Each round admits certificates whose issuer was admitted in an
/// earlier one, so chains are acyclic and the loop ends. A certificate is
/// checked at most once: only when its issuer is known, and dropped for good
/// if that check fails, so a host cannot make this quadratic in signatures.
fn reachable(
    did: &str,
    root: &VerifyingKey,
    root_created_at: u64,
    certs: &[DeviceRecord],
    allowed: impl Fn(&DeviceId) -> bool,
) -> BTreeMap<DeviceId, VerifiedDevice> {
    let mut found: BTreeMap<DeviceId, VerifiedDevice> = BTreeMap::new();
    let mut pending: Vec<&DeviceRecord> = certs.iter().filter(|r| allowed(&r.device_id)).collect();
    loop {
        let before = pending.len();
        pending.retain(|rec| {
            if found.contains_key(&rec.device_id) {
                return false;
            }
            if rec.issuer.as_ref().is_some_and(|i| !found.contains_key(i)) {
                return true;
            }
            if let Ok(device) = verify_issued(did, root, root_created_at, &found, rec) {
                found.insert(device.public.id.clone(), device);
            }
            false
        });
        if pending.len() == before {
            return found;
        }
    }
}

/// Verifies a certificate against the root key, or against an issuer in
/// `issuers`, which must be a full device and not the device itself.
///
/// A vouched certificate must be bound to `root` through `rootKey`. One
/// written before that binding existed (no `rootKey`) still counts if it was
/// signed at or after `root_created_at`, the time `root` became the root, so
/// devices vouched for under the current root survive the upgrade while a
/// certificate from before a rotation never verifies under the new root.
fn verify_issued(
    did: &str,
    root: &VerifyingKey,
    root_created_at: u64,
    issuers: &BTreeMap<DeviceId, VerifiedDevice>,
    rec: &DeviceRecord,
) -> Result<VerifiedDevice> {
    match &rec.issuer {
        None => verify_device(did, root, rec),
        Some(id) => {
            let bound = match rec.root_key.as_ref() {
                Some(key) => key.as_slice() == root.as_slice(),
                None => rec.created_at >= root_created_at,
            };
            if !bound {
                return Err(Error::Protocol(
                    "vouched device certificate is not bound to the active root key".into(),
                ));
            }
            let issuer = issuers
                .get(id)
                .filter(|i| i.kind == DeviceKind::Full && *id != rec.device_id)
                .ok_or_else(|| Error::NotFound(format!("issuer {id} of device certificate")))?;
            issuer.public.sign.verify(
                "device certificate",
                rec.transcript(did).as_bytes(),
                &rec.sig,
            )?;
            device_of(rec)
        }
    }
}

/// Verifies `leaf` and the certificates above it (`chain`) against a root
/// record, without revocations: for a new device in pairing and for
/// machines, which cannot see revocations.
pub fn verify_chain(
    did: &str,
    root: &RootRecord,
    chain: &[DeviceRecord],
    leaf: &DeviceRecord,
) -> Result<VerifiedDevice> {
    let mut devices = chain.to_vec();
    devices.push(leaf.clone());
    let records = AccountRecords {
        root: Some(root.clone()),
        devices,
        revocations: vec![],
        root_rotations: vec![],
    };
    let account = VerifiedAccount::verify(did, &records, None, &BTreeSet::new())?;
    let device = account.device(&leaf.device_id)?.clone();
    let expected = device_of(leaf)?;
    if device.public != expected.public || device.name != leaf.name || device.kind != leaf.kind {
        return Err(Error::Protocol(
            "another certificate for this device was given".into(),
        ));
    }
    Ok(device)
}

/// Verifies one root-signed device certificate.
pub fn verify_device(did: &str, root: &VerifyingKey, rec: &DeviceRecord) -> Result<VerifiedDevice> {
    if rec.issuer.is_some() {
        return Err(Error::Protocol(
            "device certificate is vouched for, not root-signed".into(),
        ));
    }
    if rec.root_key.is_some() {
        return Err(Error::Protocol(
            "root-signed device certificate must not carry rootKey".into(),
        ));
    }
    root.verify(
        "device certificate",
        rec.transcript(did).as_bytes(),
        &rec.sig,
    )?;
    device_of(rec)
}

/// The keys and details a certificate names, checked against its id.
fn device_of(rec: &DeviceRecord) -> Result<VerifiedDevice> {
    validate_device_name(&rec.name)?;
    let public = DevicePublic {
        id: rec.device_id.clone(),
        sign: VerifyingKey::from_bytes(&rec.sign_key)?,
        kem: KemPublicKey::from_bytes(&rec.kem_key)?,
    };
    if DeviceId::of(&public.sign, &public.kem) != public.id {
        return Err(Error::Protocol(format!(
            "device id {} does not match its keys",
            public.id
        )));
    }
    Ok(VerifiedDevice {
        public,
        name: rec.name.clone(),
        kind: rec.kind,
        issuer: rec.issuer.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::DeviceKeys;

    #[test]
    fn verifies_certified_devices_and_drops_revoked_ones() {
        let account = AccountKeys::generate();
        let laptop = DeviceKeys::generate();
        let phone = DeviceKeys::generate();
        let records = AccountRecords {
            root: Some(sign_root("did:plc:x", &account, 1)),
            devices: vec![
                certify_device(
                    "did:plc:x",
                    account.root(),
                    &laptop.public(),
                    "laptop",
                    DeviceKind::Full,
                    1,
                )
                .unwrap(),
                certify_device(
                    "did:plc:x",
                    account.root(),
                    &phone.public(),
                    "phone",
                    DeviceKind::Full,
                    1,
                )
                .unwrap(),
            ],
            revocations: vec![revoke_device("did:plc:x", account.root(), &phone.id(), 2)],
            root_rotations: vec![],
        };
        let verified =
            VerifiedAccount::verify("did:plc:x", &records, None, &BTreeSet::new()).unwrap();
        assert!(verified.device(&laptop.id()).is_ok());
        assert!(matches!(
            verified.device(&phone.id()),
            Err(Error::NotAuthorized(_))
        ));
    }

    #[test]
    fn refuses_a_changed_root_and_forged_certificates() {
        let account = AccountKeys::generate();
        let attacker = AccountKeys::generate();
        let device = DeviceKeys::generate();
        let mut records = AccountRecords {
            root: Some(sign_root("did:plc:x", &account, 1)),
            devices: vec![
                certify_device(
                    "did:plc:x",
                    attacker.root(),
                    &device.public(),
                    "evil",
                    DeviceKind::Full,
                    1,
                )
                .unwrap(),
            ],
            revocations: vec![],
            root_rotations: vec![],
        };
        let verified =
            VerifiedAccount::verify("did:plc:x", &records, None, &BTreeSet::new()).unwrap();
        assert!(
            verified.devices.is_empty(),
            "forged certificate must be dropped"
        );

        let pinned = account.root().verifying_key();
        records.root = Some(sign_root("did:plc:x", &attacker, 2));
        assert!(matches!(
            VerifiedAccount::verify("did:plc:x", &records, Some(&pinned), &BTreeSet::new()),
            Err(Error::RootKeyChanged { .. })
        ));
    }

    #[test]
    fn accepts_valid_root_rotation_chains_and_rejects_forged_or_mismatched_transitions() {
        let a0 = AccountKeys::generate();
        let a1 = AccountKeys::generate();
        let a2 = AccountKeys::generate();
        let evil = AccountKeys::generate();
        let laptop = DeviceKeys::generate();
        let old_phone = DeviceKeys::generate();
        let did = "did:plc:alice";

        let r0_pin = a0.root().verifying_key();
        let rot1 = sign_root_rotation(did, a0.root(), &a1, 1, 10);
        let rot2 = sign_root_rotation(did, a1.root(), &a2, 2, 20);
        let records = AccountRecords {
            root: Some(sign_root(did, &a2, 20)),
            devices: vec![
                certify_device(
                    did,
                    a2.root(),
                    &laptop.public(),
                    "laptop",
                    DeviceKind::Full,
                    20,
                )
                .unwrap(),
            ],
            revocations: vec![revoke_device(did, a0.root(), &old_phone.id(), 5)],
            root_rotations: vec![rot2.clone(), rot1.clone()],
        };

        let verified =
            VerifiedAccount::verify(did, &records, Some(&r0_pin), &BTreeSet::new()).unwrap();
        assert_eq!(verified.root, a2.root().verifying_key());
        assert_eq!(verified.account_key, a2.account().public_key());
        assert_eq!(verified.rotation_seq, 2);
        assert!(verified.rotated_from_pinned);
        assert!(verified.device(&laptop.id()).is_ok());
        assert!(verified.revoked.contains(&old_phone.id()));

        // A RootRotationRecord signed by the wrong key is rejected.
        let mut forged = records.clone();
        forged.root_rotations = vec![sign_root_rotation(did, evil.root(), &a2, 1, 10)];
        assert!(matches!(
            VerifiedAccount::verify(did, &forged, Some(&r0_pin), &BTreeSet::new()),
            Err(Error::RootKeyChanged { .. })
        ));

        // Mismatched account_key between RootRotationRecord and RootRecord is rejected.
        let mut mismatched_acct = records.clone();
        mismatched_acct.root_rotations = vec![
            rot1,
            RootRotationRecord {
                new_account_key: evil.account().public_key().to_bytes(),
                ..sign_root_rotation(did, a1.root(), &a2, 2, 20)
            },
        ];
        // Re-sign the mismatched rotation so signature is valid for evil account key,
        // yet RootRecord declares a2's account key.
        mismatched_acct.root_rotations[1].sig = a1
            .root()
            .sign(mismatched_acct.root_rotations[1].transcript(did).as_bytes());
        assert!(matches!(
            VerifiedAccount::verify(did, &mismatched_acct, Some(&r0_pin), &BTreeSet::new()),
            Err(Error::RootKeyChanged { .. })
        ));

        // A second successor of a superseded root, signed by whoever still
        // holds its seed, makes the whole chain untrusted.
        let mut two_successors = records.clone();
        two_successors
            .root_rotations
            .push(sign_root_rotation(did, a0.root(), &evil, 3, 30));
        assert!(matches!(
            VerifiedAccount::verify(did, &two_successors, Some(&r0_pin), &BTreeSet::new()),
            Err(Error::RootKeyChanged { .. })
        ));
        two_successors.root = Some(sign_root(did, &evil, 30));
        assert!(matches!(
            VerifiedAccount::verify(did, &two_successors, Some(&r0_pin), &BTreeSet::new()),
            Err(Error::RootKeyChanged { .. })
        ));

        // Non-increasing sequence numbers are rejected.
        let mut bad_seq = records;
        bad_seq.root_rotations[0].seq = 1;
        bad_seq.root_rotations[0].sig = a1
            .root()
            .sign(bad_seq.root_rotations[0].transcript(did).as_bytes());
        assert!(matches!(
            VerifiedAccount::verify(did, &bad_seq, Some(&r0_pin), &BTreeSet::new()),
            Err(Error::RootKeyChanged { .. })
        ));
    }

    #[test]
    fn rejects_overlong_device_names() {
        let account = AccountKeys::generate();
        let device = DeviceKeys::generate();
        let max = "a".repeat(128);
        let too_long = "a".repeat(129);
        assert!(
            certify_device(
                "did:plc:x",
                account.root(),
                &device.public(),
                &max,
                DeviceKind::Full,
                1,
            )
            .is_ok()
        );
        assert!(
            certify_device(
                "did:plc:x",
                account.root(),
                &device.public(),
                &too_long,
                DeviceKind::Full,
                1,
            )
            .is_err()
        );
        let acct = AccountKeys::generate();
        assert!(
            vouch_for_device(
                "did:plc:x",
                &acct.root().verifying_key(),
                &device,
                &device.public(),
                &too_long,
                DeviceKind::Full,
                1,
            )
            .is_err()
        );
    }

    #[test]
    fn legacy_vouched_cert_counts_only_if_signed_under_the_current_root() {
        let did = "did:plc:alice";
        let r0 = AccountKeys::generate();
        let r1 = AccountKeys::generate();
        let d = DeviceKeys::generate();
        let v = DeviceKeys::generate();
        // A certificate from before `rootKey` existed: v1 transcript, no binding.
        let legacy = |root: &AccountKeys, at: u64| {
            let mut rec = vouch_for_device(
                did,
                &root.root().verifying_key(),
                &d,
                &v.public(),
                "phone",
                DeviceKind::Full,
                at,
            )
            .unwrap();
            rec.root_key = None;
            rec.sig = d.signer().sign(rec.transcript(did).as_bytes());
            rec
        };
        let verify = |root: &AccountKeys, root_at: u64, vouched: DeviceRecord| {
            let d_cert = certify_device(
                did,
                root.root(),
                &d.public(),
                "laptop",
                DeviceKind::Full,
                root_at,
            )
            .unwrap();
            let recs = AccountRecords {
                root: Some(sign_root(did, root, root_at)),
                root_rotations: vec![],
                devices: vec![d_cert, vouched],
                revocations: vec![],
            };
            VerifiedAccount::verify(did, &recs, None, &BTreeSet::new()).unwrap()
        };

        // Vouched while R0 was the root: still counts after the upgrade.
        assert!(verify(&r0, 1, legacy(&r0, 5)).devices.contains_key(&v.id()));
        // Vouched before R1 became the root, even with rotations hidden: never counts.
        assert!(
            !verify(&r1, 10, legacy(&r0, 5))
                .devices
                .contains_key(&v.id())
        );
    }

    #[test]
    fn pre_rotation_vouched_cert_is_rejected_after_root_rotation_and_chain_matches_admitted_intermediate()
     {
        let did = "did:plc:alice";
        let r0 = AccountKeys::generate();
        let r1 = AccountKeys::generate();
        let d = DeviceKeys::generate();
        let v = DeviceKeys::generate();
        let _d_r0 =
            certify_device(did, r0.root(), &d.public(), "laptop", DeviceKind::Full, 1).unwrap();
        let v_r0 = vouch_for_device(
            did,
            &r0.root().verifying_key(),
            &d,
            &v.public(),
            "phone",
            DeviceKind::Full,
            2,
        )
        .unwrap();

        // Even with zero revocations visible, v_r0 bound to R0 must not verify under R1.
        let d_r1 =
            certify_device(did, r1.root(), &d.public(), "laptop", DeviceKind::Full, 10).unwrap();
        let recs_r1 = AccountRecords {
            root: Some(sign_root(did, &r1, 10)),
            root_rotations: vec![sign_root_rotation(did, r0.root(), &r1, 1, 10)],
            devices: vec![d_r1.clone(), v_r0],
            revocations: vec![],
        };
        let verified_r1 = VerifiedAccount::verify(did, &recs_r1, None, &BTreeSet::new()).unwrap();
        assert!(verified_r1.devices.contains_key(&d.id()));
        assert!(!verified_r1.devices.contains_key(&v.id()));

        // Chain emission skips an intermediate cert with conflicting name/issuer.
        let v_r1 = vouch_for_device(
            did,
            &r1.root().verifying_key(),
            &d,
            &v.public(),
            "phone",
            DeviceKind::Full,
            11,
        )
        .unwrap();
        let d_r1_renamed =
            certify_device(did, r1.root(), &d.public(), "renamed", DeviceKind::Full, 12).unwrap();
        let recs_dup = AccountRecords {
            root: Some(sign_root(did, &r1, 10)),
            root_rotations: vec![],
            devices: vec![d_r1.clone(), d_r1_renamed, v_r1],
            revocations: vec![],
        };
        let verified_dup = VerifiedAccount::verify(did, &recs_dup, None, &BTreeSet::new()).unwrap();
        let chain = verified_dup.chain(&recs_dup, &v.id());
        assert_eq!(chain, vec![d_r1]);
    }
}
