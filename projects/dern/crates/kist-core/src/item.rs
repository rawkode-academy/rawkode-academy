//! Items: the secrets themselves, sealed per version.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::crypto::{Signer, VerifyingKey};
use crate::encoding::{Bytes, Transcript, hex};
use crate::records::{AuthorRef, ItemRecord, types};
use crate::vault::{VaultKey, VaultRef};
use crate::{Error, Result};

/// Ciphertext sizes plaintexts are padded up to, so that sizes leak little.
const PAD_BUCKETS: [usize; 5] = [256, 1024, 4096, 16_384, 65_536];

/// An item's type: the name of a CUE definition in the vault's config, such
/// as `#Passport`, or one of Kist's reserved internal types.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ItemType(String);

impl ItemType {
    /// The vault's CUE config module (hidden from listings).
    pub const CONFIG: &'static str = "kist.config";
    /// A link to an item shared through its own vault.
    pub const LINK: &'static str = "kist.link";
    /// Environment variables for `kist run` and machine bundles, when the
    /// vault's config does not define `env` itself.
    pub const ENV: &'static str = "#Env";

    /// Parses a user-supplied type: a CUE definition name (`#Name`).
    pub fn parse(s: &str) -> Result<Self> {
        let name = s
            .strip_prefix('#')
            .ok_or_else(|| Error::malformed("item type", "must look like #Name"))?;
        let mut chars = name.chars();
        let valid = chars
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
        if valid {
            Ok(Self(s.to_owned()))
        } else {
            Err(Error::malformed(
                "item type",
                format!("{s:?} is not a CUE definition name"),
            ))
        }
    }

    /// An internal type.
    #[must_use]
    pub fn internal(name: &'static str) -> Self {
        Self(name.to_owned())
    }

    /// The type as written.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether this is a reserved internal type.
    #[must_use]
    pub fn is_internal(&self) -> bool {
        self.0.starts_with("kist.")
    }
}

impl std::fmt::Display for ItemType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// The decrypted content of an item version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemPlaintext {
    /// Display name, unique within a vault.
    pub name: String,
    /// The item's type.
    pub kind: ItemType,
    /// Named fields such as `username`, `password` or env var names.
    pub fields: BTreeMap<String, String>,
    /// Free-text notes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    /// Tombstone: the item was deleted in this version.
    #[serde(default)]
    pub deleted: bool,
    /// Someone who could read this item lost access; rotate the secret.
    #[serde(default)]
    pub needs_rotation: bool,
}

/// Generates a fresh random item identifier.
#[must_use]
pub fn new_item_id() -> String {
    hex(&crate::crypto::random::<12>())
}

fn item_key(
    key: &VaultKey,
    vault: &str,
    item_id: &str,
    epoch: u64,
    version: u64,
) -> crate::crypto::SymmetricKey {
    let mut t = Transcript::new("kist/v1/item-key");
    t.append_str("vault", vault)
        .append_str("itemId", item_id)
        .append_u64("epoch", epoch)
        .append_u64("version", version);
    key.0.derive(t.as_bytes())
}

fn pad(plain: &[u8]) -> Result<Vec<u8>> {
    let need = plain.len() + 4;
    let bucket = PAD_BUCKETS
        .iter()
        .copied()
        .find(|b| *b >= need)
        .ok_or_else(|| Error::Protocol(format!("item too large: {} bytes", plain.len())))?;
    let mut out = Vec::with_capacity(bucket);
    out.extend_from_slice(
        &u32::try_from(plain.len())
            .expect("bounded by buckets")
            .to_be_bytes(),
    );
    out.extend_from_slice(plain);
    out.resize(bucket, 0);
    Ok(out)
}

fn unpad(padded: &[u8]) -> Result<&[u8]> {
    let len_bytes: [u8; 4] = padded
        .get(..4)
        .and_then(|b| b.try_into().ok())
        .ok_or(Error::Decrypt("item"))?;
    let len = u32::from_be_bytes(len_bytes) as usize;
    padded.get(4..4 + len).ok_or(Error::Decrypt("item"))
}

/// Inputs for sealing one item version.
#[derive(Debug)]
pub struct SealItem<'a> {
    /// Target vault.
    pub vault: &'a VaultRef,
    /// Item identifier.
    pub item_id: &'a str,
    /// Epoch whose key to use.
    pub epoch: u64,
    /// Key for that epoch.
    pub key: &'a VaultKey,
    /// Version number; the previous version's plus one.
    pub version: u64,
    /// Digest of the previous version.
    pub prev: Option<[u8; 32]>,
    /// Writing device.
    pub author: &'a AuthorRef,
}

/// Encrypts and signs one item version.
pub fn seal(
    args: &SealItem<'_>,
    signer: &dyn Signer,
    plaintext: &ItemPlaintext,
) -> Result<ItemRecord> {
    if args.version == 0 || (args.version == 1) != args.prev.is_none() {
        return Err(Error::Protocol(
            "version 1 has no prev; later versions must".into(),
        ));
    }
    let mut rec = ItemRecord {
        ty: types::ITEM.into(),
        vault: args.vault.as_str().into(),
        item_id: args.item_id.into(),
        epoch: args.epoch,
        version: args.version,
        prev: args.prev.map(Bytes::from),
        nonce: Bytes::default(),
        ct: Bytes::default(),
        author: args.author.clone(),
        sig: Bytes::default(),
    };
    let json = serde_json::to_vec(plaintext).map_err(|e| Error::malformed("item", e))?;
    let key = item_key(args.key, &rec.vault, &rec.item_id, rec.epoch, rec.version);
    let (nonce, ct) = key.seal(&rec.aad(), &pad(&json)?);
    rec.nonce = nonce;
    rec.ct = ct;
    rec.sig = signer.sign(rec.transcript().as_bytes());
    Ok(rec)
}

/// Verifies an item version's signature against its author's device key.
pub fn verify(rec: &ItemRecord, author_key: &VerifyingKey) -> Result<()> {
    author_key.verify("item", rec.transcript().as_bytes(), &rec.sig)
}

/// Decrypts an item version. Call [`verify`] first.
pub fn open(rec: &ItemRecord, key: &VaultKey) -> Result<ItemPlaintext> {
    let k = item_key(key, &rec.vault, &rec.item_id, rec.epoch, rec.version);
    let padded = k.open("item", &rec.nonce, &rec.aad(), rec.ct.as_slice())?;
    serde_json::from_slice(unpad(&padded)?).map_err(|e| Error::malformed("item", e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::DeviceKeys;

    fn plaintext() -> ItemPlaintext {
        ItemPlaintext {
            name: "github".into(),
            kind: ItemType::parse("#Login").unwrap(),
            fields: BTreeMap::from([("password".into(), "hunter2".into())]),
            notes: None,
            deleted: false,
            needs_rotation: false,
        }
    }

    #[test]
    fn items_round_trip_padded_and_reject_tampering() {
        let device = DeviceKeys::generate();
        let vault = VaultRef::parse("at:space/did:a/rawkode.academy.kist.vault/x").unwrap();
        let key = VaultKey::generate();
        let author = AuthorRef {
            did: "did:a".into(),
            device: device.id(),
        };
        let rec = seal(
            &SealItem {
                vault: &vault,
                item_id: "i1",
                epoch: 1,
                key: &key,
                version: 1,
                prev: None,
                author: &author,
            },
            device.signer(),
            &plaintext(),
        )
        .unwrap();
        assert_eq!(rec.ct.as_slice().len(), 256 + 16);
        verify(&rec, &device.public().sign).unwrap();
        assert_eq!(open(&rec, &key).unwrap(), plaintext());

        let mut bumped = rec.clone();
        bumped.version = 2;
        assert!(verify(&bumped, &device.public().sign).is_err());
        assert!(open(&bumped, &key).is_err());
    }
}
