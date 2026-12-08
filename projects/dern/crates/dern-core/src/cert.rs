//! Account and device certificates: creating them and verifying a whole
//! account's published key material.

use std::collections::{BTreeMap, BTreeSet};

use crate::crypto::{KemPublicKey, Signer, VerifyingKey};
use crate::encoding::Bytes;
use crate::keys::{AccountKeys, DeviceId, DeviceKeys, DeviceKind, DevicePublic};
use crate::records::{DeviceRecord, RevocationRecord, RootRecord, types};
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
        sig: Bytes::default(),
    };
    rec.sig = root.sign(rec.transcript(did).as_bytes());
    Ok(rec)
}

/// Certifies a device with an enrolled full device's own key, so adding a
/// device does not need the recovery kit. The certificate counts only while
/// the issuer itself is certified and unrevoked, so revoking a device also
/// revokes every device it vouched for.
pub fn vouch_for_device(
    did: &str,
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
}

impl VerifiedAccount {
    /// Verifies every record against the root key. Records with bad
    /// signatures are dropped, not trusted. `pinned` is the root key seen
    /// before, if any; a different key is refused. `remembered` are
    /// revocations seen before, which stay in force even if the PDS hides
    /// them.
    ///
    /// A device counts if the root key certified it, or if a full device
    /// that counts vouched for it. Only the root key revokes, and revoking a
    /// device revokes everything below it: a certificate whose issuer is
    /// revoked never counts, whenever it was signed, so a stolen device
    /// cannot keep adding devices once it is revoked.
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
        if pinned.is_some_and(|p| *p != root) {
            return Err(Error::RootKeyChanged { did: did.into() });
        }
        root.verify(
            "root record",
            root_rec.transcript(did).as_bytes(),
            &root_rec.sig,
        )?;
        let account_key = KemPublicKey::from_bytes(&root_rec.account_key)?;

        let mut revoked: BTreeSet<DeviceId> = remembered.clone();
        revoked.extend(
            records
                .revocations
                .iter()
                .filter(|r| {
                    root.verify("revocation", r.transcript(did).as_bytes(), &r.sig)
                        .is_ok()
                })
                .map(|r| r.device_id.clone()),
        );

        // Every device reachable from the root, ignoring revocations, so
        // records that revoked devices wrote before can still be recognised.
        let certified = reachable(did, &root, &records.devices, |_| true);
        // Devices with a chain of unrevoked devices up to the root.
        let devices = reachable(did, &root, &records.devices, |id| !revoked.contains(id));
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
            let Some(cert) = records.devices.iter().find(|r| {
                r.device_id == *issuer
                    && verify_issued(&self.did, &self.root, &self.devices, r).is_ok()
            }) else {
                break;
            };
            out.push(cert.clone());
            at = self.devices.get(issuer);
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
            if let Ok(device) = verify_issued(did, root, &found, rec) {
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
fn verify_issued(
    did: &str,
    root: &VerifyingKey,
    issuers: &BTreeMap<DeviceId, VerifiedDevice>,
    rec: &DeviceRecord,
) -> Result<VerifiedDevice> {
    match &rec.issuer {
        None => verify_device(did, root, rec),
        Some(id) => {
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
        assert!(
            vouch_for_device(
                "did:plc:x",
                &device,
                &device.public(),
                &too_long,
                DeviceKind::Full,
                1,
            )
            .is_err()
        );
    }
}
