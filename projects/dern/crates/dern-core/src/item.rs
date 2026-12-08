//! Items: the secrets themselves, sealed per version.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::crypto::{Signer, VerifyingKey};
use crate::encoding::{Bytes, Transcript, hex};
use crate::records::{AuthorRef, ItemRecord, types};
use crate::vault::{VaultKey, VaultRef};
use crate::{Error, Result};

/// Ciphertext sizes plaintexts are padded up to, so that sizes leak little.
const PAD_BUCKETS: [usize; 5] = [256, 1024, 4096, 16_384, 65_536];

/// Deterministic `item_id` for a vault's `dern.config` module.
pub const CONFIG_ITEM_ID: &str = "dern-config";

/// Deterministic `item_id` for an account's synced verified contacts item.
pub const CONTACTS_ITEM_ID: &str = "dern-contacts";

/// An item's type: the name of a CUE definition in the vault's config, such
/// as `#Passport`, or one of Dern's reserved internal types.
///
/// Every way of making one checks it, deserialising included, because items
/// come from other writers and the type is used to build CUE source.
#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    Zeroize,
    ZeroizeOnDrop,
)]
#[serde(try_from = "String", into = "String")]
pub struct ItemType(String);

/// Whether `s` is a CUE identifier that is safe to use as an exported
/// definition name: an ASCII letter (never `_`, which marks hidden CUE
/// definitions), then ASCII letters, digits or `_`.
fn is_definition_name(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

impl ItemType {
    /// The vault's CUE config module (hidden from listings).
    pub const CONFIG: &'static str = "dern.config";
    /// A link to an item shared through its own vault.
    pub const LINK: &'static str = "dern.link";
    /// Synced verified contacts stored in the account's personal vault.
    pub const CONTACTS: &'static str = "dern.contacts";
    /// Environment variables for `dern run` and machine bundles, when the
    /// vault's config does not define `env` itself.
    pub const ENV: &'static str = "#Env";

    /// Parses a user-supplied type: a CUE definition name (`#Name`).
    pub fn parse(s: &str) -> Result<Self> {
        let name = s
            .strip_prefix('#')
            .ok_or_else(|| Error::malformed("item type", "must look like #Name"))?;
        if is_definition_name(name) {
            Ok(Self(s.to_owned()))
        } else {
            Err(Error::malformed(
                "item type",
                format!("{s:?} is not a CUE definition name"),
            ))
        }
    }

    /// An internal type: [`Self::CONFIG`], [`Self::LINK`] or [`Self::CONTACTS`].
    ///
    /// # Panics
    ///
    /// If `name` is not one of those, which is a bug in the caller.
    #[must_use]
    pub fn internal(name: &'static str) -> Self {
        assert!(
            Self::is_reserved(name),
            "{name:?} is not a reserved internal type"
        );
        Self(name.to_owned())
    }

    fn is_reserved(s: &str) -> bool {
        matches!(s, Self::CONFIG | Self::LINK | Self::CONTACTS)
    }

    /// The CUE definition this type names, without its `#`, checked again
    /// here so that callers building CUE source never splice raw text.
    /// `None` for internal types or hidden `#_...` names.
    #[must_use]
    pub fn definition(&self) -> Option<&str> {
        self.0
            .strip_prefix('#')
            .filter(|name| is_definition_name(name))
    }

    /// The type as written.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether this is a reserved internal type.
    #[must_use]
    pub fn is_internal(&self) -> bool {
        self.0.starts_with("dern.")
    }
}

impl TryFrom<String> for ItemType {
    type Error = Error;

    /// Accepts a CUE definition name or a reserved internal type, and
    /// nothing else.
    fn try_from(s: String) -> Result<Self> {
        if Self::is_reserved(&s) {
            Ok(Self(s))
        } else {
            Self::parse(&s)
        }
    }
}

impl From<ItemType> for String {
    fn from(mut t: ItemType) -> Self {
        std::mem::take(&mut t.0)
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

impl Zeroize for ItemPlaintext {
    fn zeroize(&mut self) {
        self.name.zeroize();
        self.kind.zeroize();
        while let Some((mut k, mut v)) = self.fields.pop_first() {
            k.zeroize();
            v.zeroize();
        }
        self.notes.zeroize();
        self.deleted.zeroize();
        self.needs_rotation.zeroize();
    }
}

impl Drop for ItemPlaintext {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for ItemPlaintext {}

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
    let mut t = Transcript::new("dern/v1/item-key");
    t.append_str("vault", vault)
        .append_str("itemId", item_id)
        .append_u64("epoch", epoch)
        .append_u64("version", version);
    key.0.derive(t.as_bytes())
}

fn pad(plain: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    let need = plain.len() + 4;
    let bucket = PAD_BUCKETS
        .iter()
        .copied()
        .find(|b| *b >= need)
        .ok_or_else(|| Error::Protocol(format!("item too large: {} bytes", plain.len())))?;
    let mut out = Zeroizing::new(Vec::with_capacity(bucket));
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
    /// Optional author-asserted creation time in Unix seconds.
    pub created_at: Option<u64>,
    /// Writing device.
    pub author: &'a AuthorRef,
}

/// Encrypts and signs one item version.
pub fn seal(
    args: &SealItem<'_>,
    signer: &dyn Signer,
    plaintext: &ItemPlaintext,
) -> Result<ItemRecord> {
    let json =
        Zeroizing::new(serde_json::to_vec(plaintext).map_err(|e| Error::malformed("item", e))?);
    seal_json(args, signer, &json)
}

/// Encrypts and signs already-serialised plaintext. Tests use it to forge
/// items that [`ItemPlaintext`] cannot represent.
pub(crate) fn seal_json(
    args: &SealItem<'_>,
    signer: &dyn Signer,
    json: &[u8],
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
        created_at: args.created_at,
        nonce: Bytes::default(),
        ct: Bytes::default(),
        author: args.author.clone(),
        sig: Bytes::default(),
    };
    let key = item_key(args.key, &rec.vault, &rec.item_id, rec.epoch, rec.version);
    let padded = pad(json)?;
    let (nonce, ct) = key.seal(&rec.aad(), &padded);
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
        let vault = VaultRef::parse("at:space/did:plc:a/academy.rawkode.dern.vault/x").unwrap();
        let key = VaultKey::generate();
        let author = AuthorRef {
            did: "did:plc:a".into(),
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
                created_at: Some(1_700_000_000),
                author: &author,
            },
            device.signer(),
            &plaintext(),
        )
        .unwrap();
        assert_eq!(rec.ct.as_slice().len(), 256 + 16);
        verify(&rec, &device.public().sign).unwrap();
        assert_eq!(open(&rec, &key).unwrap(), plaintext());

        let mut tampered_ts = rec.clone();
        tampered_ts.created_at = Some(1_700_000_001);
        assert!(verify(&tampered_ts, &device.public().sign).is_err());
        assert!(open(&tampered_ts, &key).is_err());

        let mut stripped_ts = rec.clone();
        stripped_ts.created_at = None;
        assert!(verify(&stripped_ts, &device.public().sign).is_err());
        assert!(open(&stripped_ts, &key).is_err());

        let mut bumped = rec.clone();
        bumped.version = 2;
        assert!(verify(&bumped, &device.public().sign).is_err());
        assert!(open(&bumped, &key).is_err());
    }

    fn kind_of(s: &str) -> Result<ItemType> {
        let json = serde_json::to_string(s).unwrap();
        serde_json::from_str(&json).map_err(|e| Error::malformed("item type", e))
    }

    #[test]
    fn deserialising_checks_the_type() {
        assert_eq!(kind_of("#Login").unwrap().as_str(), "#Login");
        assert_eq!(kind_of("dern.config").unwrap().as_str(), ItemType::CONFIG);
        assert_eq!(kind_of("dern.link").unwrap().as_str(), ItemType::LINK);
        assert_eq!(
            kind_of("dern.contacts").unwrap().as_str(),
            ItemType::CONTACTS
        );
        for bad in [
            "",
            "#",
            "#_",
            "#_hidden",
            "Login",
            "#1Login",
            "dern.other",
            "#Env} & {}\nenv: GIT_CONFIG_COUNT: \"1\"\nx: #Env & {",
            "#Login ",
            "#L\u{f6}gin",
        ] {
            assert!(kind_of(bad).is_err(), "{bad:?} was accepted");
        }
        let mut json = serde_json::to_value(plaintext()).unwrap();
        json["kind"] = serde_json::json!("#Env} & {}\nenv: X: \"1\"\nz: {");
        assert!(serde_json::from_value::<ItemPlaintext>(json).is_err());
    }

    #[test]
    fn definitions_are_identifiers() {
        assert_eq!(
            ItemType::parse("#Login").unwrap().definition(),
            Some("Login")
        );
        assert!(ItemType::parse("#_secret").is_err());
        assert_eq!(ItemType("#_secret".into()).definition(), None);
        assert_eq!(ItemType::internal(ItemType::LINK).definition(), None);
    }

    #[test]
    #[should_panic(expected = "not a reserved internal type")]
    fn only_reserved_names_are_internal() {
        let _ = ItemType::internal("dern.other");
    }

    #[test]
    fn item_plaintext_zeroizes_fields() {
        let mut pt = plaintext();
        pt.notes = Some("secret note".into());
        pt.zeroize();
        assert_eq!(pt.name, "");
        assert_eq!(pt.kind.as_str(), "");
        assert!(pt.fields.is_empty());
        assert!(pt.notes.is_none());
    }
}
