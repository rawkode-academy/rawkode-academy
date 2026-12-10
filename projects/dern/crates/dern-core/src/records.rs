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

/// Public record: a signed rotation from an account's previous root and
/// account keys to a new pair. `rkey = r<seq>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RootRotationRecord {
    /// Lexicon type (`academy.rawkode.dern.rootRotation`).
    #[serde(rename = "$type")]
    pub ty: String,
    /// Monotonically increasing rotation sequence number, from 1.
    pub seq: u64,
    /// Previous ML-DSA-65 root key signing this transition.
    pub old_root_key: Bytes,
    /// New ML-DSA-65 root key.
    pub new_root_key: Bytes,
    /// New X-Wing account key.
    pub new_account_key: Bytes,
    /// Unix seconds when the rotation occurred.
    pub rotated_at: u64,
    /// Signature by `old_root_key` over [`Self::transcript`].
    pub sig: Bytes,
}

impl RootRotationRecord {
    /// Record key for a rotation sequence number.
    #[must_use]
    pub fn rkey_for(seq: u64) -> String {
        format!("r{seq:012}")
    }

    /// Transcript the previous root key (`old_root_key`) signs.
    #[must_use]
    pub fn transcript(&self, did: &str) -> Transcript {
        let mut t = Transcript::new("dern/v2/root-rotation");
        t.append_str("did", did)
            .append_u64("seq", self.seq)
            .append("oldRootKey", self.old_root_key.as_slice())
            .append("newRootKey", self.new_root_key.as_slice())
            .append("newAccountKey", self.new_account_key.as_slice())
            .append_u64("rotatedAt", self.rotated_at);
        t
    }

    /// SHA-256 digest of the signed rotation record.
    #[must_use]
    pub fn digest(&self, did: &str) -> [u8; 32] {
        let mut t = self.transcript(did);
        t.append("sig", self.sig.as_slice());
        t.digest()
    }
}

/// Argon2id cost parameters stored in a [`RecoveryRecord`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Argon2Params {
    /// Memory cost in KiB.
    pub m_cost: u32,
    /// Time cost (iterations).
    pub t_cost: u32,
    /// Parallelism (lanes).
    pub p_cost: u32,
}

impl Argon2Params {
    /// Minimum memory cost accepted from untrusted records (16 MiB).
    pub const MIN_M_COST: u32 = 16 * 1024;
    /// Maximum memory cost accepted from untrusted records (1 GiB).
    pub const MAX_M_COST: u32 = 1024 * 1024;
    /// Minimum iteration count accepted from untrusted records.
    pub const MIN_T_COST: u32 = 1;
    /// Maximum iteration count accepted from untrusted records.
    pub const MAX_T_COST: u32 = 100;
    /// Minimum lane count accepted from untrusted records.
    pub const MIN_P_COST: u32 = 1;
    /// Maximum lane count accepted from untrusted records.
    pub const MAX_P_COST: u32 = 16;

    /// OWASP baseline defaults (64 MiB, 3 passes, 1 lane).
    pub const DEFAULT: Self = Self {
        m_cost: 64 * 1024,
        t_cost: 3,
        p_cost: 1,
    };

    /// Checks that all cost parameters lie within safe bounds.
    pub fn validate(&self) -> Result<()> {
        if !(Self::MIN_M_COST..=Self::MAX_M_COST).contains(&self.m_cost)
            || !(Self::MIN_T_COST..=Self::MAX_T_COST).contains(&self.t_cost)
            || !(Self::MIN_P_COST..=Self::MAX_P_COST).contains(&self.p_cost)
        {
            return Err(Error::malformed(
                "recovery record",
                "Argon2id parameters out of allowed range",
            ));
        }
        Ok(())
    }
}

impl Default for Argon2Params {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// 2SKD recovery record (`academy.rawkode.dern.recovery`): stores Argon2id
/// parameters and a random salt together with `AccountKeys` sealed under the
/// client-derived `MUK`. Neither the Secret Key nor the Master Password ever
/// leaves the client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryRecord {
    /// Lexicon type (`academy.rawkode.dern.recovery`).
    #[serde(rename = "$type")]
    pub ty: String,
    /// Account DID this recovery record belongs to.
    pub did: String,
    /// ML-DSA-65 root public key corresponding to the sealed account keys.
    pub root_key: Bytes,
    /// Random salt (16..=64 bytes) mixed with `did` before Argon2id.
    pub salt: Bytes,
    /// Argon2id cost parameters.
    pub argon2: Argon2Params,
    /// XChaCha20-Poly1305 nonce (24 bytes).
    pub nonce: Bytes,
    /// Sealed 64-byte `AccountKeys` export encrypted under `MUK`.
    pub ct: Bytes,
    /// Unix seconds when this record was created or rewrapped.
    pub created_at: u64,
    /// ML-DSA-65 signature by the root key over [`Self::transcript`].
    pub sig: Bytes,
}

impl RecoveryRecord {
    /// Canonical record key (`self`).
    pub const RKEY: &'static str = "self";

    /// Associated data binding `(did, root_key, created_at)` and Argon2id
    /// parameters into the AEAD ciphertext.
    #[must_use]
    pub fn aad(&self) -> Vec<u8> {
        let mut t = Transcript::new("dern/v2/recovery-aad");
        t.append_str("did", &self.did)
            .append("rootKey", self.root_key.as_slice())
            .append_u64("createdAt", self.created_at)
            .append("salt", self.salt.as_slice())
            .append_u64("mCost", u64::from(self.argon2.m_cost))
            .append_u64("tCost", u64::from(self.argon2.t_cost))
            .append_u64("pCost", u64::from(self.argon2.p_cost));
        t.as_bytes().to_vec()
    }

    /// Transcript signed by the account root key.
    #[must_use]
    pub fn transcript(&self) -> Transcript {
        let mut t = Transcript::new("dern/v2/recovery");
        t.append("aad", &self.aad())
            .append("nonce", self.nonce.as_slice())
            .append("ct", self.ct.as_slice());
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
    /// Optional author-asserted creation timestamp in Unix seconds, bound into
    /// both the AEAD AAD and the ML-DSA signature when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<u64>,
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
        if let Some(created_at) = self.created_at {
            t.append_u64("createdAt", created_at);
        }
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

/// Space record: metadata for an encrypted chunked attachment blob.
/// `rkey = <blob_id>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlobRecord {
    /// Lexicon type (`academy.rawkode.dern.blob`).
    #[serde(rename = "$type")]
    pub ty: String,
    /// Vault (space reference).
    pub vault: String,
    /// Owning item identifier.
    pub item_id: String,
    /// Unique attachment identifier (`rkey`).
    pub blob_id: String,
    /// `ATProto` blob CID (`$link` from `com.atproto.repo.uploadBlob`).
    pub cid: String,
    /// Optional raw `ATProto` blob reference object (keeps the PDS blob pinned).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blob: Option<serde_json::Value>,
    /// Plaintext payload bytes per chunk (`BLOB_CHUNK_PAYLOAD_MAX`).
    pub chunk_size: u64,
    /// Number of 64 KiB padded encrypted chunks.
    pub chunk_count: u64,
    /// Total ciphertext length in bytes.
    pub ciphertext_size: u64,
    /// SHA-256 digest of the complete ciphertext stream (32 bytes).
    pub sha256_ciphertext: Bytes,
    /// Unix seconds when uploaded.
    pub created_at: u64,
    /// Uploading device.
    pub author: AuthorRef,
    /// Device signature over [`Self::transcript`].
    pub sig: Bytes,
}

impl BlobRecord {
    /// Transcript the uploading device signs.
    #[must_use]
    pub fn transcript(&self) -> Transcript {
        let mut t = Transcript::new("dern/v2/blob");
        t.append_str("vault", &self.vault)
            .append_str("itemId", &self.item_id)
            .append_str("blobId", &self.blob_id)
            .append_str("cid", &self.cid)
            .append_u64("chunkSize", self.chunk_size)
            .append_u64("chunkCount", self.chunk_count)
            .append_u64("ciphertextSize", self.ciphertext_size)
            .append("sha256Ciphertext", self.sha256_ciphertext.as_slice())
            .append_u64("createdAt", self.created_at);
        self.author.append_to(&mut t);
        t
    }

    /// Verifies the record's signature against `author_key`.
    pub fn verify(&self, author_key: &crate::crypto::VerifyingKey) -> Result<()> {
        author_key.verify("blob", self.transcript().as_bytes(), &self.sig)
    }
}

/// Space record: an encrypted invitation to join a shared vault, enabling
/// in-app invite discovery. `rkey = rkey_for(recipient_did)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InviteRecord {
    /// Lexicon type (`academy.rawkode.dern.invite`).
    #[serde(rename = "$type")]
    pub ty: String,
    /// Target vault (`at:space/...`).
    pub vault: String,
    /// Inviter account DID (space authority).
    pub inviter_did: String,
    /// Invited recipient DID.
    pub recipient_did: String,
    /// Granted role (`reader`, `writer`, or `owner`).
    pub role: Role,
    /// XChaCha20-Poly1305 nonce for the encrypted vault name.
    pub name_nonce: Bytes,
    /// Encrypted vault name under the vault's epoch key.
    pub name_ct: Bytes,
    /// Optional grant expiry timestamp in Unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<u64>,
    /// Unix seconds when the invite was created.
    pub created_at: u64,
    /// Inviting device.
    pub author: AuthorRef,
    /// Inviting device's ML-DSA-65 signature over [`Self::transcript`].
    pub sig: Bytes,
}

impl InviteRecord {
    /// Deterministic record key for an invite targeting `recipient_did`.
    #[must_use]
    pub fn rkey_for(recipient_did: &str) -> String {
        let mut t = Transcript::new("dern/v2/invite-rkey");
        t.append_str("recipientDid", recipient_did);
        crate::encoding::hex(&t.digest()[..16])
    }

    /// Associated data binding the encrypted vault name to the invite parameters.
    #[must_use]
    pub fn name_aad(
        vault: &str,
        inviter_did: &str,
        recipient_did: &str,
        role: Role,
        expires_at: Option<u64>,
    ) -> Vec<u8> {
        let mut t = Transcript::new("dern/v2/invite-name");
        t.append_str("vault", vault)
            .append_str("inviterDid", inviter_did)
            .append_str("recipientDid", recipient_did)
            .append_str("role", role.as_str());
        if let Some(exp) = expires_at {
            t.append_u64("expiresAt", exp);
        }
        t.as_bytes().to_vec()
    }

    /// Transcript the inviting device signs.
    #[must_use]
    pub fn transcript(&self) -> Transcript {
        let mut t = Transcript::new("dern/v2/invite");
        t.append_str("vault", &self.vault)
            .append_str("inviterDid", &self.inviter_did)
            .append_str("recipientDid", &self.recipient_did)
            .append_str("role", self.role.as_str())
            .append("nameNonce", self.name_nonce.as_slice())
            .append("nameCt", self.name_ct.as_slice())
            .append_u64("createdAt", self.created_at);
        if let Some(exp) = self.expires_at {
            t.append_u64("expiresAt", exp);
        }
        self.author.append_to(&mut t);
        t
    }

    /// Verifies the invite's signature against `author_key`.
    pub fn verify(&self, author_key: &crate::crypto::VerifyingKey) -> Result<()> {
        author_key.verify("invite", self.transcript().as_bytes(), &self.sig)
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
    /// [`super::RootRotationRecord`].
    pub const ROOT_ROTATION: &str = nsid::ROOT_ROTATION;
    /// [`super::DeviceRecord`].
    pub const DEVICE: &str = nsid::DEVICE;
    /// [`super::RevocationRecord`].
    pub const REVOCATION: &str = nsid::REVOCATION;
    /// [`super::RecoveryRecord`].
    pub const RECOVERY: &str = nsid::RECOVERY;
    /// [`super::MetaRecord`].
    pub const META: &str = nsid::META;
    /// [`super::EnvelopeRecord`].
    pub const ENVELOPE: &str = nsid::ENVELOPE;
    /// [`super::ItemRecord`].
    pub const ITEM: &str = nsid::ITEM;
    /// [`crate::bundle::SignedCrl`].
    pub const CRL: &str = nsid::CRL;
    /// [`super::BlobRecord`].
    pub const BLOB: &str = nsid::BLOB;
    /// Personal account index (`dern.index`).
    pub const INDEX: &str = nsid::INDEX;
    /// [`super::InviteRecord`].
    pub const INVITE: &str = nsid::INVITE;
    /// [`crate::audit_log::AuditEntry`].
    pub const AUDIT_LOG: &str = nsid::AUDIT_LOG;
    /// [`crate::shamir::RecoveryShareRecord`].
    pub const RECOVERY_SHARE: &str = nsid::RECOVERY_SHARE;
}
