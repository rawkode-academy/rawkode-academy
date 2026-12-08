//! Wire records, exactly as stored on a PDS, and their signing transcripts.
//!
//! Every record carries a `sig` over a [`Transcript`] of its other fields.
//! The JSON shape is for storage only: it is never what gets signed.

use serde::{Deserialize, Serialize};

use crate::encoding::{Bytes, Transcript};
use crate::keys::{DeviceId, DeviceKind};
use crate::membership::Role;
use crate::nsid;
use crate::{Error, Result};

/// Who wrote a record: an account and one of its devices.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AuthorRef {
    /// Account DID.
    pub did: String,
    /// Device within that account.
    pub device: DeviceId,
}

impl AuthorRef {
    fn append_to(&self, t: &mut Transcript) {
        t.append_str("author.did", &self.did)
            .append_str("author.device", &self.device.0);
    }
}

/// Public record: an account's root and account keys. `rkey = self`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RootRecord {
    /// Lexicon type.
    #[serde(rename = "$type")]
    pub ty: String,
    /// ML-DSA-65 root key.
    pub root_key: Bytes,
    /// X-Wing account key.
    pub account_key: Bytes,
    /// Unix seconds.
    pub created_at: u64,
    /// Root key's signature.
    pub sig: Bytes,
}

impl RootRecord {
    /// Transcript the root key signs.
    #[must_use]
    pub fn transcript(&self, did: &str) -> Transcript {
        let mut t = Transcript::new("dern/v1/root");
        t.append_str("did", did)
            .append("rootKey", self.root_key.as_slice())
            .append("accountKey", self.account_key.as_slice())
            .append_u64("createdAt", self.created_at);
        t
    }
}

/// Public record: a device certificate. `rkey = device id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceRecord {
    /// Lexicon type.
    #[serde(rename = "$type")]
    pub ty: String,
    /// Device identifier.
    pub device_id: DeviceId,
    /// Human-readable name.
    pub name: String,
    /// Full device or machine.
    pub kind: DeviceKind,
    /// ML-DSA-65 signing key.
    pub sign_key: Bytes,
    /// X-Wing encryption key.
    pub kem_key: Bytes,
    /// Unix seconds.
    pub created_at: u64,
    /// The full device that vouched for this one, which signed it with its
    /// own key. Absent when the root key signed it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issuer: Option<DeviceId>,
    /// Signature by the root key, or by the issuer's device key.
    pub sig: Bytes,
}

impl DeviceRecord {
    /// Transcript the root key, or the issuing device, signs. The two are
    /// domain-separated, and a root-signed transcript is unchanged from
    /// before devices could vouch.
    #[must_use]
    pub fn transcript(&self, did: &str) -> Transcript {
        let mut t = Transcript::new(if self.issuer.is_some() {
            "dern/v1/device-vouched"
        } else {
            "dern/v1/device"
        });
        t.append_str("did", did)
            .append_str("deviceId", &self.device_id.0)
            .append_str("name", &self.name)
            .append_str("kind", self.kind.as_str())
            .append("signKey", self.sign_key.as_slice())
            .append("kemKey", self.kem_key.as_slice())
            .append_u64("createdAt", self.created_at);
        if let Some(issuer) = &self.issuer {
            t.append_str("issuer", &issuer.0);
        }
        t
    }
}

/// Public record: a device revocation. `rkey = device id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RevocationRecord {
    /// Lexicon type.
    #[serde(rename = "$type")]
    pub ty: String,
    /// Revoked device.
    pub device_id: DeviceId,
    /// Unix seconds.
    pub revoked_at: u64,
    /// Root key's signature.
    pub sig: Bytes,
}

impl RevocationRecord {
    /// Transcript the root key signs.
    #[must_use]
    pub fn transcript(&self, did: &str) -> Transcript {
        let mut t = Transcript::new("dern/v1/revocation");
        t.append_str("did", did)
            .append_str("deviceId", &self.device_id.0)
            .append_u64("revokedAt", self.revoked_at);
        t
    }
}

/// A vault member and their role.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Member {
    /// Member account.
    pub did: String,
    /// What the member may do.
    pub role: Role,
    /// Unix seconds after which owners remove the member and rotate the key.
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "expires_at")]
    pub expires_at: Option<u64>,
}

/// Space record: one entry in a vault's membership log. `rkey = s<seq>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetaRecord {
    /// Lexicon type.
    #[serde(rename = "$type")]
    pub ty: String,
    /// Vault (space reference).
    pub vault: String,
    /// Position in the membership log, from 0.
    pub seq: u64,
    /// Key epoch in force from this entry on.
    pub epoch: u64,
    /// Members, strictly sorted by DID. Readers drop entries that are not.
    pub members: Vec<Member>,
    /// Vault name, encrypted under this epoch's vault key.
    pub name_nonce: Bytes,
    /// Vault name ciphertext.
    pub name_ct: Bytes,
    /// Digest of the previous entry, absent for `seq = 0`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prev: Option<Bytes>,
    /// Signing device.
    pub author: AuthorRef,
    /// Device signature.
    pub sig: Bytes,
}

impl MetaRecord {
    /// Record key for a log position.
    #[must_use]
    pub fn rkey_for(seq: u64) -> String {
        format!("s{seq:012}")
    }

    /// Associated data binding the encrypted name to this entry.
    #[must_use]
    pub fn name_aad(vault: &str, seq: u64, epoch: u64) -> Vec<u8> {
        let mut t = Transcript::new("dern/v1/meta-name");
        t.append_str("vault", vault)
            .append_u64("seq", seq)
            .append_u64("epoch", epoch);
        t.as_bytes().to_vec()
    }

    /// Transcript the author device signs.
    #[must_use]
    pub fn transcript(&self) -> Transcript {
        let mut t = Transcript::new("dern/v1/meta");
        t.append_str("vault", &self.vault)
            .append_u64("seq", self.seq)
            .append_u64("epoch", self.epoch)
            .append_u64("members", self.members.len() as u64);
        for m in &self.members {
            t.append_str("member.did", &m.did)
                .append_str("member.role", m.role.as_str());
            match m.expires_at {
                Some(e) => t
                    .append_u64("member.hasExpiry", 1)
                    .append_u64("member.expiresAt", e),
                None => t.append_u64("member.hasExpiry", 0),
            };
        }
        t.append("nameNonce", self.name_nonce.as_slice())
            .append("nameCt", self.name_ct.as_slice())
            .append_opt("prev", self.prev.as_ref().map(Bytes::as_slice));
        self.author.append_to(&mut t);
        t
    }

    /// Digest that the next entry's `prev` must equal.
    #[must_use]
    pub fn digest(&self) -> [u8; 32] {
        let mut t = self.transcript();
        t.append("sig", self.sig.as_slice());
        t.digest()
    }
}

/// Space record: a vault key wrapped to one recipient.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvelopeRecord {
    /// Lexicon type.
    #[serde(rename = "$type")]
    pub ty: String,
    /// Vault (space reference).
    pub vault: String,
    /// Key epoch.
    pub epoch: u64,
    /// Recipient account.
    pub recipient_did: String,
    /// Recipient device, or absent for the recipient's account key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipient_device: Option<DeviceId>,
    /// X-Wing ciphertext.
    pub enc: Bytes,
    /// Wrapped vault key.
    pub ct: Bytes,
    /// Wrapping device.
    pub author: AuthorRef,
    /// Device signature.
    pub sig: Bytes,
}

impl EnvelopeRecord {
    /// Record key, unique per vault, epoch and recipient.
    #[must_use]
    pub fn rkey_for(
        epoch: u64,
        recipient_did: &str,
        recipient_device: Option<&DeviceId>,
    ) -> String {
        let mut t = Transcript::new("dern/v1/envelope-rkey");
        t.append_u64("epoch", epoch)
            .append_str("did", recipient_did)
            .append_opt("device", recipient_device.map(|d| d.0.as_bytes()));
        crate::encoding::hex(&t.digest()[..16])
    }

    /// Context bound into the encryption.
    #[must_use]
    pub fn context(
        vault: &str,
        epoch: u64,
        recipient_did: &str,
        recipient_device: Option<&DeviceId>,
    ) -> Vec<u8> {
        let mut t = Transcript::new("dern/v1/envelope-context");
        t.append_str("vault", vault)
            .append_u64("epoch", epoch)
            .append_str("recipientDid", recipient_did)
            .append_opt("recipientDevice", recipient_device.map(|d| d.0.as_bytes()));
        t.as_bytes().to_vec()
    }

    /// Transcript the author device signs.
    #[must_use]
    pub fn transcript(&self) -> Transcript {
        let mut t = Transcript::new("dern/v1/envelope");
        t.append_str("vault", &self.vault)
            .append_u64("epoch", self.epoch)
            .append_str("recipientDid", &self.recipient_did)
            .append_opt(
                "recipientDevice",
                self.recipient_device.as_ref().map(|d| d.0.as_bytes()),
            )
            .append("enc", self.enc.as_slice())
            .append("ct", self.ct.as_slice());
        self.author.append_to(&mut t);
        t
    }
}

/// Space record: one version of an encrypted item. `rkey = <item id>-<version>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemRecord {
    /// Lexicon type.
    #[serde(rename = "$type")]
    pub ty: String,
    /// Vault (space reference).
    pub vault: String,
    /// Random item identifier.
    pub item_id: String,
    /// Key epoch the item is encrypted under.
    pub epoch: u64,
    /// Version, from 1.
    pub version: u64,
    /// Digest of the previous version, absent for version 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prev: Option<Bytes>,
    /// XChaCha20-Poly1305 nonce.
    pub nonce: Bytes,
    /// Padded, encrypted item.
    pub ct: Bytes,
    /// Writing device.
    pub author: AuthorRef,
    /// Device signature.
    pub sig: Bytes,
}

impl ItemRecord {
    /// Record key for an item version.
    #[must_use]
    pub fn rkey_for(item_id: &str, version: u64) -> String {
        format!("{item_id}-{version:010}")
    }

    /// Associated data: every header field, so none can be swapped.
    #[must_use]
    pub fn aad(&self) -> Vec<u8> {
        let mut t = Transcript::new("dern/v1/item-aad");
        t.append_str("vault", &self.vault)
            .append_str("itemId", &self.item_id)
            .append_u64("epoch", self.epoch)
            .append_u64("version", self.version)
            .append_opt("prev", self.prev.as_ref().map(Bytes::as_slice));
        self.author.append_to(&mut t);
        t.as_bytes().to_vec()
    }

    /// Transcript the author device signs.
    #[must_use]
    pub fn transcript(&self) -> Transcript {
        let mut t = Transcript::new("dern/v1/item");
        t.append("aad", &self.aad())
            .append("nonce", self.nonce.as_slice())
            .append("ct", self.ct.as_slice());
        t
    }

    /// Digest that the next version's `prev` must equal.
    #[must_use]
    pub fn digest(&self) -> [u8; 32] {
        let mut t = self.transcript();
        t.append("sig", self.sig.as_slice());
        t.digest()
    }
}

/// A record as listed from a repo, before it is interpreted.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RawRecord {
    /// Collection NSID.
    pub collection: String,
    /// Record key.
    pub rkey: String,
    /// Record body.
    pub value: serde_json::Value,
}

impl RawRecord {
    /// Deserializes the body into a typed record.
    pub fn parse<T: serde::de::DeserializeOwned>(&self) -> Result<T> {
        serde_json::from_value(self.value.clone()).map_err(|e| Error::malformed("record", e))
    }
}

/// Serializes a typed record for storage.
pub fn to_value<T: Serialize>(record: &T) -> serde_json::Value {
    serde_json::to_value(record).expect("records serialize")
}

/// Default `$type` for each record kind.
pub mod types {
    use super::nsid;
    /// [`super::RootRecord`].
    pub const ROOT: &str = nsid::ROOT;
    /// [`super::DeviceRecord`].
    pub const DEVICE: &str = nsid::DEVICE;
    /// [`super::RevocationRecord`].
    pub const REVOCATION: &str = nsid::REVOCATION;
    /// [`super::MetaRecord`].
    pub const META: &str = nsid::META;
    /// [`super::EnvelopeRecord`].
    pub const ENVELOPE: &str = nsid::ENVELOPE;
    /// [`super::ItemRecord`].
    pub const ITEM: &str = nsid::ITEM;
}
