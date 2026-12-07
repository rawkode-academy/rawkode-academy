//! Account and device certificates: creating them and verifying a whole
//! account's published key material.

use std::collections::{BTreeMap, BTreeSet};

use crate::crypto::{KemPublicKey, Signer, VerifyingKey};
use crate::encoding::Bytes;
use crate::keys::{AccountKeys, DeviceId, DeviceKind, DevicePublic};
use crate::records::{DeviceRecord, RevocationRecord, RootRecord, types};
use crate::{Error, Result};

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
#[must_use]
pub fn certify_device(
    did: &str,
    root: &dyn Signer,
    device: &DevicePublic,
    name: &str,
    kind: DeviceKind,
    now: u64,
) -> DeviceRecord {
    let mut rec = DeviceRecord {
        ty: types::DEVICE.into(),
        device_id: device.id.clone(),
        name: name.into(),
        kind,
        sign_key: device.sign.to_bytes(),
        kem_key: device.kem.to_bytes(),
        created_at: now,
        sig: Bytes::default(),
    };
    rec.sig = root.sign(rec.transcript(did).as_bytes());
    rec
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
#[derive(Debug, Clone, Default)]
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
    /// Devices with a valid revocation, published or remembered.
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

        let mut devices = BTreeMap::new();
        let mut revoked_devices = BTreeMap::new();
        for rec in &records.devices {
            let Ok(device) = verify_device(did, &root, rec) else {
                continue;
            };
            if revoked.contains(&device.public.id) {
                revoked_devices.insert(device.public.id.clone(), device);
            } else {
                devices.insert(device.public.id.clone(), device);
            }
        }
        Ok(Self {
            did: did.into(),
            root,
            account_key,
            devices,
            revoked,
            revoked_devices,
        })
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

/// Verifies one device certificate against a root key.
pub fn verify_device(did: &str, root: &VerifyingKey, rec: &DeviceRecord) -> Result<VerifiedDevice> {
    root.verify(
        "device certificate",
        rec.transcript(did).as_bytes(),
        &rec.sig,
    )?;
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
            root: Some(sign_root("did:x", &account, 1)),
            devices: vec![
                certify_device(
                    "did:x",
                    account.root(),
                    &laptop.public(),
                    "laptop",
                    DeviceKind::Full,
                    1,
                ),
                certify_device(
                    "did:x",
                    account.root(),
                    &phone.public(),
                    "phone",
                    DeviceKind::Full,
                    1,
                ),
            ],
            revocations: vec![revoke_device("did:x", account.root(), &phone.id(), 2)],
        };
        let verified = VerifiedAccount::verify("did:x", &records, None, &BTreeSet::new()).unwrap();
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
            root: Some(sign_root("did:x", &account, 1)),
            devices: vec![certify_device(
                "did:x",
                attacker.root(),
                &device.public(),
                "evil",
                DeviceKind::Full,
                1,
            )],
            revocations: vec![],
        };
        let verified = VerifiedAccount::verify("did:x", &records, None, &BTreeSet::new()).unwrap();
        assert!(
            verified.devices.is_empty(),
            "forged certificate must be dropped"
        );

        let pinned = account.root().verifying_key();
        records.root = Some(sign_root("did:x", &attacker, 2));
        assert!(matches!(
            VerifiedAccount::verify("did:x", &records, Some(&pinned), &BTreeSet::new()),
            Err(Error::RootKeyChanged { .. })
        ));
    }
}
