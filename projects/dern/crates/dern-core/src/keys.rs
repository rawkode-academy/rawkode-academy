//! Key hierarchy.
//!
//! ```text
//! account root key (ML-DSA-65) ── certifies ──▶ device keys (ML-DSA-65 + X-Wing)
//! account key (X-Wing)       ◀── vault keys are also wrapped here, for recovery
//! ```
//!
//! The root and account keys are derived from the recovery kit and exist only
//! while it is entered (initial setup, enrolling or revoking a device,
//! recovery). Devices hold their own device keys and nothing else.

use serde::{Deserialize, Serialize};
use zeroize::{Zeroize as _, Zeroizing};

use crate::crypto::{KemKey, KemPublicKey, MlDsaKey, Opener, Sealed, Signer, VerifyingKey};
use crate::encoding::{Bytes, hex, sha256};
use crate::{Error, Result};

/// Identifies a device: the first 16 bytes of `SHA-256(sign_key || kem_key)`,
/// hex encoded. Also the record key of its certificate.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DeviceId(pub String);

impl DeviceId {
    /// Derives the identifier from a device's public keys.
    #[must_use]
    pub fn of(sign: &VerifyingKey, kem: &KemPublicKey) -> Self {
        let mut buf = Vec::with_capacity(sign.as_slice().len() + kem.as_slice().len());
        buf.extend_from_slice(sign.as_slice());
        buf.extend_from_slice(kem.as_slice());
        Self(hex(&sha256(&buf)[..16]))
    }
}

impl std::fmt::Display for DeviceId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// What kind of principal a device is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeviceKind {
    /// A phone, laptop or CLI install used by a person.
    Full,
    /// A workload that only ever receives the vault keys it needs.
    Machine,
}

impl DeviceKind {
    /// Stable wire label.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Machine => "machine",
        }
    }
}

/// The public half of a device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DevicePublic {
    /// Device identifier.
    pub id: DeviceId,
    /// ML-DSA-65 key the device signs records with.
    pub sign: VerifyingKey,
    /// X-Wing key vault keys are wrapped to.
    pub kem: KemPublicKey,
}

/// A device's private keys.
#[derive(Clone)]
pub struct DeviceKeys {
    sign: MlDsaKey,
    kem: KemKey,
}

impl DeviceKeys {
    /// Generates a fresh device.
    #[must_use]
    pub fn generate() -> Self {
        Self {
            sign: MlDsaKey::generate(),
            kem: KemKey::generate(),
        }
    }

    /// The device's public half.
    #[must_use]
    pub fn public(&self) -> DevicePublic {
        let sign = self.sign.verifying_key();
        let kem = self.kem.public_key();
        DevicePublic {
            id: DeviceId::of(&sign, &kem),
            sign,
            kem,
        }
    }

    /// The device identifier.
    #[must_use]
    pub fn id(&self) -> DeviceId {
        self.public().id
    }

    /// The device's signer.
    #[must_use]
    pub fn signer(&self) -> &dyn Signer {
        &self.sign
    }

    /// The device's X-Wing opener.
    #[must_use]
    pub fn opener(&self) -> &dyn Opener {
        &self.kem
    }

    /// The device's underlying X-Wing decapsulation key.
    #[must_use]
    pub fn kem_key(&self) -> &KemKey {
        &self.kem
    }

    /// Serializes both seeds, for machine key files. Handle with care.
    #[must_use]
    pub fn export(&self) -> Zeroizing<Vec<u8>> {
        let mut out = Zeroizing::new(Vec::with_capacity(64));
        out.extend_from_slice(self.sign.to_seed().as_ref());
        out.extend_from_slice(self.kem.to_secret().as_ref());
        out
    }

    /// Restores keys from [`DeviceKeys::export`] output.
    pub fn import(bytes: &[u8]) -> Result<Self> {
        let (sign, kem) = bytes
            .split_at_checked(32)
            .filter(|(_, k)| k.len() == 32)
            .ok_or_else(|| Error::malformed("device keys", "expected 64 bytes"))?;
        let mut sign_seed = Zeroizing::new([0u8; 32]);
        sign_seed.copy_from_slice(sign);
        let mut kem_secret = Zeroizing::new([0u8; 32]);
        kem_secret.copy_from_slice(kem);
        Ok(Self {
            sign: MlDsaKey::from_seed(&sign_seed),
            kem: KemKey::from_secret(*kem_secret),
        })
    }

    /// Opens a box addressed to this device.
    pub fn open(
        &self,
        what: &'static str,
        info: &[u8],
        aad: &[u8],
        sealed: &Sealed,
    ) -> Result<Zeroizing<Vec<u8>>> {
        self.kem.open(what, info, aad, sealed)
    }
}

impl std::fmt::Debug for DeviceKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "DeviceKeys({})", self.id())
    }
}

/// The account-level keys held by full devices.
#[derive(Clone)]
pub struct AccountKeys {
    root: MlDsaKey,
    account: KemKey,
}

impl AccountKeys {
    /// Generates fresh account keys.
    #[must_use]
    pub fn generate() -> Self {
        Self {
            root: MlDsaKey::generate(),
            account: KemKey::generate(),
        }
    }

    /// The root signer that certifies devices.
    #[must_use]
    pub fn root(&self) -> &dyn Signer {
        &self.root
    }

    /// The account key that receives a copy of every vault key.
    #[must_use]
    pub fn account(&self) -> &dyn Opener {
        &self.account
    }

    /// The underlying X-Wing decapsulation key for the account.
    #[must_use]
    pub fn account_kem(&self) -> &KemKey {
        &self.account
    }

    /// Serializes both secrets as 64 bytes of seeds.
    #[must_use]
    pub fn export(&self) -> Zeroizing<Vec<u8>> {
        let mut out = Zeroizing::new(Vec::with_capacity(64));
        out.extend_from_slice(self.root.to_seed().as_ref());
        out.extend_from_slice(self.account.to_secret().as_ref());
        out
    }

    /// Restores account keys from [`AccountKeys::export`] output.
    pub fn import(bytes: &[u8]) -> Result<Self> {
        if bytes.len() != 64 {
            return Err(Error::malformed("account keys", "expected 64 bytes"));
        }
        let mut seed = Zeroizing::new([0u8; 32]);
        seed.copy_from_slice(&bytes[..32]);
        let mut secret = Zeroizing::new([0u8; 32]);
        secret.copy_from_slice(&bytes[32..]);
        Ok(Self {
            root: MlDsaKey::from_seed(&seed),
            account: KemKey::from_secret(*secret),
        })
    }
}

impl std::fmt::Debug for AccountKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "AccountKeys({:?})", self.root.verifying_key())
    }
}

/// Everything this device knows about itself, persisted encrypted at rest.
#[derive(Clone, Debug)]
pub struct LocalIdentity {
    /// The atproto account this device belongs to.
    pub did: String,
    /// The device's own keys.
    pub device: DeviceKeys,
    /// What kind of device this is.
    pub kind: DeviceKind,
    /// Human-readable device name.
    pub name: String,
    /// Account keys, present only while a recovery kit is entered.
    pub account: Option<AccountKeys>,
}

/// Serialized form of [`LocalIdentity`]. Contains secrets.
#[derive(Serialize, Deserialize)]
struct LocalIdentityWire {
    did: String,
    kind: DeviceKind,
    name: String,
    device_sign: Bytes,
    device_kem: Bytes,
    account: Option<Bytes>,
}

impl Drop for LocalIdentityWire {
    fn drop(&mut self) {
        self.device_sign.0.zeroize();
        self.device_kem.0.zeroize();
        if let Some(account) = &mut self.account {
            account.0.zeroize();
        }
    }
}

impl LocalIdentity {
    /// Serializes the identity, secrets included.
    #[must_use]
    pub fn to_secret_json(&self) -> Zeroizing<Vec<u8>> {
        let wire = LocalIdentityWire {
            did: self.did.clone(),
            kind: self.kind,
            name: self.name.clone(),
            device_sign: Bytes::from(*self.device.sign.to_seed()),
            device_kem: Bytes::from(*self.device.kem.to_secret()),
            account: self.account.as_ref().map(|a| Bytes(a.export().to_vec())),
        };
        Zeroizing::new(serde_json::to_vec(&wire).expect("identity serializes"))
    }

    /// Restores an identity from [`LocalIdentity::to_secret_json`] output.
    pub fn from_secret_json(bytes: &[u8]) -> Result<Self> {
        let wire: LocalIdentityWire =
            serde_json::from_slice(bytes).map_err(|e| Error::malformed("identity", e))?;
        let device_sign = Zeroizing::new(wire.device_sign.to_array("device sign key")?);
        let device_kem = Zeroizing::new(wire.device_kem.to_array("device kem key")?);
        Ok(Self {
            did: wire.did.clone(),
            kind: wire.kind,
            name: wire.name.clone(),
            device: DeviceKeys {
                sign: MlDsaKey::from_seed(&device_sign),
                kem: KemKey::from_secret(*device_kem),
            },
            account: wire
                .account
                .as_ref()
                .map(|a| AccountKeys::import(a.as_slice()))
                .transpose()?,
        })
    }

    /// Returns the account keys, or an error asking for the recovery kit.
    pub fn account(&self) -> Result<&AccountKeys> {
        self.account.as_ref().ok_or_else(|| {
            Error::NotAuthorized("this needs the account keys: enter the recovery kit".into())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_round_trips_through_secret_json() {
        let id = LocalIdentity {
            did: "did:plc:alice".into(),
            device: DeviceKeys::generate(),
            kind: DeviceKind::Full,
            name: "laptop".into(),
            account: Some(AccountKeys::generate()),
        };
        let restored = LocalIdentity::from_secret_json(&id.to_secret_json()).unwrap();
        assert_eq!(restored.device.public(), id.device.public());
        assert_eq!(
            restored.account.unwrap().root().verifying_key(),
            id.account.unwrap().root().verifying_key()
        );
    }
}
