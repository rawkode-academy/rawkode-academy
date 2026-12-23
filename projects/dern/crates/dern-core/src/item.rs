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
const PAD_BUCKETS: [usize; 7] = [256, 1024, 4096, 16_384, 65_536, 131_072, 262_144];

/// Deterministic `item_id` for a vault's `dern.config` module.
pub const CONFIG_ITEM_ID: &str = "dern-config";

/// Deterministic `item_id` for an account's synced verified contacts item.
pub const CONTACTS_ITEM_ID: &str = "dern-contacts";

/// Deterministic `item_id` for an account's encrypted personal vault/item index.
pub const INDEX_ITEM_ID: &str = "dern-index";

/// Core CUE type name for standalone passkey items.
pub const PASSKEY_ITEM_TYPE: &str = "#Passkey";

/// Default [`CustomSection::title`] used when attaching passkeys to a `#Login` item.
pub const PASSKEY_SECTION_TITLE: &str = "Passkey";

/// The field of each core type that names the account it signs in to. Lists
/// and the search index show it in clear, so only a field that is never
/// secret belongs here. A type that is not listed, such as `#Env` or one a
/// vault defines, shows none: its `username` could be secret.
pub const USERNAME_FIELDS: [(&str, &str); 6] = [
    ("#Login", "username"),
    ("#SsoLogin", "username"),
    ("#Database", "user"),
    ("#Passkey", "userName"),
    ("#Server", "username"),
    ("#WirelessRouter", "adminUsername"),
];

/// A card number shorter than this would give away too much with its end.
const SHORTEST_CARD_NUMBER: usize = 12;

/// How many digits of a card number a receipt prints, and a list shows.
const CARD_ENDING_DIGITS: usize = 4;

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
    /// Synced personal vault/item index stored in the account's personal vault.
    pub const INDEX: &'static str = "dern.index";
    /// An in-app vault invitation record.
    pub const INVITE: &'static str = "dern.invite";
    /// Environment variables for `dern run` and machine bundles, when the
    /// vault's config does not define `env` itself.
    pub const ENV: &'static str = "#Env";
    /// Standalone W3C `WebAuthn` passkey credential item.
    pub const PASSKEY: &'static str = PASSKEY_ITEM_TYPE;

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

    /// An internal type: [`Self::CONFIG`], [`Self::LINK`], [`Self::CONTACTS`],
    /// [`Self::INDEX`] or [`Self::INVITE`].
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
        matches!(
            s,
            Self::CONFIG | Self::LINK | Self::CONTACTS | Self::INDEX | Self::INVITE
        )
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

/// How a [`UrlBinding`] matches a target site or application during autofill.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub enum UrlMatchMode {
    /// Match the registrable base domain (eTLD+1).
    #[default]
    Domain,
    /// Match the exact hostname.
    Host,
    /// Match the complete URL string exactly.
    Exact,
    /// Match URLs starting with this prefix.
    StartsWith,
    /// Store the URL for reference only; never autofill.
    Never,
}

impl Zeroize for UrlMatchMode {
    fn zeroize(&mut self) {
        *self = Self::default();
    }
}

/// A website URL or application URI bound to an item for autofill.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UrlBinding {
    /// Target URL or app URI (such as `https://...` or `androidapp://...`).
    pub url: String,
    /// Matching mode used by autofill.
    #[serde(default)]
    pub mode: UrlMatchMode,
    /// Optional label describing this binding (such as `"Admin"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

impl Zeroize for UrlBinding {
    fn zeroize(&mut self) {
        self.url.zeroize();
        self.mode.zeroize();
        self.label.zeroize();
    }
}

impl Drop for UrlBinding {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for UrlBinding {}

/// Display and sensitivity kind of a [`CustomField`].
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub enum CustomFieldKind {
    /// Masked secret value.
    Concealed,
    /// Plain text value.
    #[default]
    Text,
    /// Website URL or application URI.
    Url,
    /// Email address.
    Email,
    /// Time-based one-time password URI or base32 secret.
    Totp,
    /// Calendar date (`YYYY-MM-DD`).
    Date,
    /// Month and year (`MM/YY` or `YYYY-MM`).
    MonthYear,
    /// Telephone number.
    Phone,
    /// Street or postal address.
    Address,
    /// Reference to another item or identifier.
    Reference,
}

impl Zeroize for CustomFieldKind {
    fn zeroize(&mut self) {
        *self = Self::default();
    }
}

/// A user-defined custom field stored in a [`CustomSection`], outside the
/// item's CUE-validated `fields`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomField {
    /// Field label shown to the user.
    pub label: String,
    /// Field value.
    pub value: String,
    /// Sensitivity and display kind.
    #[serde(default)]
    pub kind: CustomFieldKind,
}

impl Zeroize for CustomField {
    fn zeroize(&mut self) {
        self.label.zeroize();
        self.value.zeroize();
        self.kind.zeroize();
    }
}

impl Drop for CustomField {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for CustomField {}

/// A titled group of [`CustomField`] entries stored alongside CUE `fields`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomSection {
    /// Section heading.
    pub title: String,
    /// Custom fields in display order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<CustomField>,
}

impl Zeroize for CustomSection {
    fn zeroize(&mut self) {
        self.title.zeroize();
        while let Some(mut field) = self.fields.pop() {
            field.zeroize();
        }
    }
}

impl Drop for CustomSection {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for CustomSection {}

/// Checks an attachment's filename and media type: a filename must be a
/// single path component (no separators, `.` or `..`) without control
/// characters, so it is safe to save a download under it.
pub fn validate_attachment_meta(filename: &str, mime_type: &str) -> Result<()> {
    let trimmed_name = filename.trim();
    if trimmed_name.is_empty()
        || trimmed_name.len() > 255
        || trimmed_name == "."
        || trimmed_name == ".."
        || trimmed_name.contains('/')
        || trimmed_name.contains('\\')
        || trimmed_name.chars().any(|c| c.is_control() || c == '\0')
    {
        return Err(Error::malformed("attachment filename", "invalid filename"));
    }
    let trimmed_mime = mime_type.trim();
    if trimmed_mime.is_empty()
        || trimmed_mime.len() > 128
        || trimmed_mime.chars().any(|c| c.is_control() || c == '\0')
    {
        return Err(Error::malformed("attachment mimeType", "invalid MIME type"));
    }
    Ok(())
}

/// Reference to an encrypted out-of-band file attachment blob.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentRef {
    /// Blob or content identifier on the PDS.
    pub blob_id: String,
    /// Original filename.
    pub filename: String,
    /// Media type (for example `application/pdf`).
    pub mime_type: String,
    /// Unencrypted plaintext byte length.
    pub size_bytes: u64,
    /// SHA-256 digest of the encrypted ciphertext payload (32 bytes).
    pub sha256_ciphertext: Bytes,
    /// Per-attachment 256-bit encryption key, zeroized on drop.
    pub blob_key: Bytes,
}

impl Zeroize for AttachmentRef {
    fn zeroize(&mut self) {
        self.blob_id.zeroize();
        self.filename.zeroize();
        self.mime_type.zeroize();
        self.size_bytes.zeroize();
        self.sha256_ciphertext.0.zeroize();
        self.blob_key.0.zeroize();
    }
}

impl Drop for AttachmentRef {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for AttachmentRef {}

// Serde's `skip_serializing_if` predicate always takes `&T`.
#[allow(clippy::trivially_copy_pass_by_ref)]
const fn is_false(b: &bool) -> bool {
    !*b
}

// Serde's `skip_serializing_if` predicate always takes `&T`.
#[allow(clippy::trivially_copy_pass_by_ref)]
const fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// A password retired before import. Never a candidate for autofill or CUE.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
pub struct PastPassword {
    /// Timestamp supplied by the source archive.
    pub time: u64,
    /// Original password, including any whitespace.
    pub value: String,
}

impl std::fmt::Debug for PastPassword {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PastPassword([redacted])")
    }
}

/// The decrypted content of an item version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
// Four independent boolean item states/flags (`deleted`, `needs_rotation`, `favorite`, `archived`).
#[allow(clippy::struct_excessive_bools)]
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
    /// Historical passwords preserved inside the encrypted item.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub past_passwords: Vec<PastPassword>,
    /// Tombstone: the item was permanently deleted in this version.
    #[serde(default)]
    pub deleted: bool,
    /// Someone who could read this item lost access; rotate the secret.
    #[serde(default)]
    pub needs_rotation: bool,
    /// User-defined tags for grouping and filtering.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Whether this item is pinned as a favourite.
    #[serde(default, skip_serializing_if = "is_false")]
    pub favorite: bool,
    /// Whether this item is archived.
    #[serde(default, skip_serializing_if = "is_false")]
    pub archived: bool,
    /// Client creation timestamp in Unix seconds (`0` for legacy items).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub created_at: u64,
    /// Last modification timestamp in Unix seconds (`0` for legacy items).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub updated_at: u64,
    /// Soft-delete timestamp in Unix seconds when placed in Trash.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted_at: Option<u64>,
    /// Associated website URLs and app URIs with autofill match rules.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub urls: Vec<UrlBinding>,
    /// Custom sections and fields stored alongside CUE-validated `fields`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sections: Vec<CustomSection>,
    /// Encrypted file attachments referenced by this item.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<AttachmentRef>,
    /// The account that chose this content, when an owner re-encrypted a
    /// non-owner's version in a key rotation. Owner-only rules treat the
    /// item as that account's, not the re-encrypting owner's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
}

impl ItemPlaintext {
    /// Creates an item plaintext with empty optional metadata.
    #[must_use]
    pub fn new(name: impl Into<String>, kind: ItemType) -> Self {
        Self {
            name: name.into(),
            kind,
            fields: BTreeMap::new(),
            notes: None,
            past_passwords: Vec::new(),
            deleted: false,
            needs_rotation: false,
            tags: Vec::new(),
            favorite: false,
            archived: false,
            created_at: 0,
            updated_at: 0,
            deleted_at: None,
            urls: Vec::new(),
            sections: Vec::new(),
            attachments: Vec::new(),
            origin: None,
        }
    }

    /// Whether the item is soft-deleted in Trash (not permanently tombstoned).
    #[must_use]
    pub fn is_trashed(&self) -> bool {
        !self.deleted && self.deleted_at.is_some()
    }

    /// Whether the item is active: neither tombstoned, trashed nor archived.
    #[must_use]
    pub fn is_active(&self) -> bool {
        !self.deleted && self.deleted_at.is_none() && !self.archived
    }

    /// The name the item signs in with, for lists: see [`USERNAME_FIELDS`].
    #[must_use]
    pub fn username(&self) -> Option<&str> {
        let (_, key) = USERNAME_FIELDS
            .iter()
            .find(|(kind, _)| *kind == self.kind.as_str())?;
        self.fields
            .get(*key)
            .map(|v| v.trim())
            .filter(|v| !v.is_empty())
    }

    /// The last four digits of a `#CreditCard`'s number, for lists: enough to
    /// tell two cards apart, and not enough to pay with. `None` for every
    /// other type, and for a number that is not a whole card number.
    #[must_use]
    pub fn card_ending(&self) -> Option<String> {
        if self.kind.as_str() != "#CreditCard" {
            return None;
        }
        let number = self.fields.get("number")?;
        let digits = || number.chars().filter(char::is_ascii_digit);
        let count = digits().count();
        (count >= SHORTEST_CARD_NUMBER).then(|| digits().skip(count - CARD_ENDING_DIGITS).collect())
    }

    /// Whether the item holds a non-empty TOTP secret in `fields` or custom sections.
    #[must_use]
    pub fn has_totp(&self) -> bool {
        self.fields.get("totp").is_some_and(|v| !v.is_empty())
            || self.sections.iter().any(|sec| {
                sec.fields
                    .iter()
                    .any(|f| f.kind == CustomFieldKind::Totp && !f.value.is_empty())
            })
    }

    /// Whether the item is a standalone `#Passkey` or carries at least one
    /// attached [`PASSKEY_SECTION_TITLE`] custom section.
    #[must_use]
    pub fn has_passkey(&self) -> bool {
        (self.kind.as_str() == PASSKEY_ITEM_TYPE
            && self
                .fields
                .get("credentialId")
                .is_some_and(|v| !v.is_empty())
            && self.fields.get("privateKey").is_some_and(|v| !v.is_empty()))
            || self.sections.iter().any(|sec| {
                sec.title == PASSKEY_SECTION_TITLE
                    && sec
                        .fields
                        .iter()
                        .any(|f| f.label == "credentialId" && !f.value.is_empty())
                    && sec
                        .fields
                        .iter()
                        .any(|f| f.label == "privateKey" && !f.value.is_empty())
            })
    }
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
        self.past_passwords.zeroize();
        self.deleted.zeroize();
        self.needs_rotation.zeroize();
        while let Some(mut tag) = self.tags.pop() {
            tag.zeroize();
        }
        self.favorite.zeroize();
        self.archived.zeroize();
        self.created_at.zeroize();
        self.updated_at.zeroize();
        self.deleted_at.zeroize();
        while let Some(mut url) = self.urls.pop() {
            url.zeroize();
        }
        while let Some(mut section) = self.sections.pop() {
            section.zeroize();
        }
        while let Some(mut att) = self.attachments.pop() {
            att.zeroize();
        }
        self.origin.zeroize();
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
        let mut pt = ItemPlaintext::new("github", ItemType::parse("#Login").unwrap());
        pt.fields = BTreeMap::from([("password".into(), "hunter2".into())]);
        pt
    }

    #[test]
    fn only_types_that_sign_in_show_a_username() {
        let with = |kind: &str, key: &str, value: &str| {
            let mut pt = ItemPlaintext::new("item", ItemType::parse(kind).unwrap());
            pt.fields.insert(key.into(), value.into());
            pt.username().map(ToOwned::to_owned)
        };
        assert_eq!(with("#Login", "username", " ana "), Some("ana".to_owned()));
        assert_eq!(with("#Database", "user", "app"), Some("app".to_owned()));
        assert_eq!(with("#Login", "username", "  "), None);
        assert_eq!(with("#Login", "password", "hunter2"), None);
        // Every value of an environment is secret, and nothing is known
        // about a type a vault defines.
        assert_eq!(with("#Env", "username", "hunter2"), None);
        assert_eq!(with("#Custom", "username", "hunter2"), None);
        assert_eq!(with("#CreditCard", "number", "4111"), None);
    }

    #[test]
    fn only_a_whole_card_number_shows_its_end() {
        let with = |kind: &str, number: &str| {
            let mut pt = ItemPlaintext::new("item", ItemType::parse(kind).unwrap());
            pt.fields.insert("number".into(), number.into());
            pt.card_ending()
        };
        assert_eq!(
            with("#CreditCard", "4242 4242 4242 4417").as_deref(),
            Some("4417")
        );
        assert_eq!(with("#CreditCard", "424242424417").as_deref(), Some("4417"));
        assert_eq!(with("#CreditCard", "4242 4417"), None);
        assert_eq!(with("#CreditCard", ""), None);
        // A number of any other type is secret as a whole.
        assert_eq!(with("#Passport", "424242424242"), None);
        assert_eq!(with("#Custom", "4242424242424417"), None);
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

    #[test]
    fn legacy_phase_0_json_deserializes_with_defaults() {
        let legacy = r##"{
            "name": "legacy-login",
            "kind": "#Login",
            "fields": { "username": "alice", "password": "secret" },
            "notes": "migrated",
            "deleted": false,
            "needsRotation": true
        }"##;
        let pt: ItemPlaintext = serde_json::from_str(legacy).unwrap();
        assert_eq!(pt.name, "legacy-login");
        assert_eq!(pt.kind.as_str(), "#Login");
        assert_eq!(pt.notes.as_deref(), Some("migrated"));
        assert!(!pt.deleted);
        assert!(pt.needs_rotation);
        assert_eq!(pt.tags, Vec::<String>::new());
        assert!(!pt.favorite);
        assert!(!pt.archived);
        assert_eq!(pt.created_at, 0);
        assert_eq!(pt.updated_at, 0);
        assert_eq!(pt.deleted_at, None);
        assert_eq!(pt.urls, Vec::new());
        assert_eq!(pt.sections, Vec::new());
        assert_eq!(pt.attachments, Vec::new());
        assert!(pt.is_active());
        assert!(!pt.is_trashed());
        assert!(!pt.has_totp());

        let minimal = r##"{"name":"s","kind":"#Secret","fields":{"value":"v"}}"##;
        let min_pt: ItemPlaintext = serde_json::from_str(minimal).unwrap();
        assert!(!min_pt.deleted);
        assert!(!min_pt.needs_rotation);
        assert!(min_pt.is_active());
    }

    #[test]
    fn rich_item_round_trips() {
        let device = DeviceKeys::generate();
        let vault = VaultRef::parse("at:space/did:plc:a/academy.rawkode.dern.vault/x").unwrap();
        let key = VaultKey::generate();
        let author = AuthorRef {
            did: "did:plc:a".into(),
            device: device.id(),
        };

        let mut pt = plaintext();
        pt.tags = vec!["work".into(), "prod".into()];
        pt.favorite = true;
        pt.created_at = 1_700_000_100;
        pt.updated_at = 1_700_000_200;
        pt.urls = vec![
            UrlBinding {
                url: "https://github.com/login".into(),
                mode: UrlMatchMode::Domain,
                label: Some("Primary".into()),
            },
            UrlBinding {
                url: "https://gist.github.com".into(),
                mode: UrlMatchMode::Host,
                label: None,
            },
            UrlBinding {
                url: "https://github.com/settings/tokens".into(),
                mode: UrlMatchMode::Exact,
                label: None,
            },
            UrlBinding {
                url: "https://api.github.com/v3".into(),
                mode: UrlMatchMode::StartsWith,
                label: None,
            },
            UrlBinding {
                url: "https://docs.github.com".into(),
                mode: UrlMatchMode::Never,
                label: None,
            },
        ];
        pt.sections = vec![CustomSection {
            title: "Recovery".into(),
            fields: [
                ("Backup code", "ABCD-1234", CustomFieldKind::Concealed),
                ("2FA", "JBSWY3DPEHPK3PXP", CustomFieldKind::Totp),
                ("Renewal", "2027-01-15", CustomFieldKind::Date),
                ("Card Exp", "08/28", CustomFieldKind::MonthYear),
                ("Support", "+1-555-0100", CustomFieldKind::Phone),
                ("Office", "123 Example St", CustomFieldKind::Address),
                ("Related", "root-aws", CustomFieldKind::Reference),
                ("Email", "sec@example.com", CustomFieldKind::Email),
                ("Portal", "https://portal.example.com", CustomFieldKind::Url),
                ("Note", "Owner approved", CustomFieldKind::Text),
            ]
            .into_iter()
            .map(|(label, value, kind)| CustomField {
                label: label.into(),
                value: value.into(),
                kind,
            })
            .collect(),
        }];
        pt.attachments = vec![AttachmentRef {
            blob_id: "bafkreihdwdcefgh4dqkjv67uzcmw7ojee6xedzdetojuzjevtenxquvyku".into(),
            filename: "recovery.pdf".into(),
            mime_type: "application/pdf".into(),
            size_bytes: 4096,
            sha256_ciphertext: Bytes(vec![0xab; 32]),
            blob_key: Bytes(vec![0xcd; 32]),
        }];
        assert!(pt.has_totp());
        assert!(pt.is_active());

        let rec = seal(
            &SealItem {
                vault: &vault,
                item_id: "rich-1",
                epoch: 1,
                key: &key,
                version: 1,
                prev: None,
                created_at: Some(1_700_000_200),
                author: &author,
            },
            device.signer(),
            &pt,
        )
        .unwrap();
        assert_eq!(open(&rec, &key).unwrap(), pt);
    }

    #[test]
    fn large_rich_item_pads_to_extended_bucket() {
        let device = DeviceKeys::generate();
        let vault = VaultRef::parse("at:space/did:plc:a/academy.rawkode.dern.vault/x").unwrap();
        let key = VaultKey::generate();
        let author = AuthorRef {
            did: "did:plc:a".into(),
            device: device.id(),
        };

        let mut large = plaintext();
        large.sections = vec![CustomSection {
            title: "Bulk".into(),
            fields: vec![CustomField {
                label: "Payload".into(),
                value: "x".repeat(70_000),
                kind: CustomFieldKind::Concealed,
            }],
        }];
        let large_rec = seal(
            &SealItem {
                vault: &vault,
                item_id: "rich-large",
                epoch: 1,
                key: &key,
                version: 1,
                prev: None,
                created_at: None,
                author: &author,
            },
            device.signer(),
            &large,
        )
        .unwrap();
        assert_eq!(large_rec.ct.as_slice().len(), 131_072 + 16);
        assert_eq!(open(&large_rec, &key).unwrap(), large);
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
        assert_eq!(kind_of("dern.index").unwrap().as_str(), ItemType::INDEX);
        assert_eq!(kind_of("dern.invite").unwrap().as_str(), ItemType::INVITE);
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
        assert_eq!(ItemType::internal(ItemType::INDEX).definition(), None);
        assert_eq!(ItemType::internal(ItemType::INVITE).definition(), None);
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
        pt.tags = vec!["secret-tag".into()];
        pt.favorite = true;
        pt.archived = true;
        pt.created_at = 10;
        pt.updated_at = 20;
        pt.deleted_at = Some(30);
        pt.urls = vec![UrlBinding {
            url: "https://secret.internal".into(),
            mode: UrlMatchMode::Exact,
            label: Some("internal".into()),
        }];
        pt.sections = vec![CustomSection {
            title: "Secret Section".into(),
            fields: vec![CustomField {
                label: "Token".into(),
                value: "s3cr3t".into(),
                kind: CustomFieldKind::Concealed,
            }],
        }];
        pt.attachments = vec![AttachmentRef {
            blob_id: "b1".into(),
            filename: "k.pem".into(),
            mime_type: "application/x-pem-file".into(),
            size_bytes: 512,
            sha256_ciphertext: Bytes(vec![1; 32]),
            blob_key: Bytes(vec![9; 32]),
        }];

        let mut standalone_att = pt.attachments[0].clone();
        standalone_att.zeroize();
        assert_eq!(standalone_att.blob_id, "");
        assert_eq!(standalone_att.blob_key.as_slice(), b"");
        assert_eq!(standalone_att.sha256_ciphertext.as_slice(), b"");

        pt.zeroize();
        assert_eq!(pt.name, "");
        assert_eq!(pt.kind.as_str(), "");
        assert!(pt.fields.is_empty());
        assert!(pt.notes.is_none());
        assert_eq!(pt.tags, Vec::<String>::new());
        assert!(!pt.favorite);
        assert!(!pt.archived);
        assert_eq!(pt.created_at, 0);
        assert_eq!(pt.updated_at, 0);
        assert!(pt.deleted_at.is_none());
        assert_eq!(pt.urls, Vec::new());
        assert_eq!(pt.sections, Vec::new());
        assert_eq!(pt.attachments, Vec::new());
    }

    #[test]
    fn item_plaintext_has_passkey_detects_standalone_and_attached() {
        let mut login = plaintext();
        assert!(!login.has_passkey());
        login.sections.push(CustomSection {
            title: PASSKEY_SECTION_TITLE.into(),
            fields: vec![
                CustomField {
                    label: "credentialId".into(),
                    value: "Y3JlZDE".into(),
                    kind: CustomFieldKind::Text,
                },
                CustomField {
                    label: "privateKey".into(),
                    value: "c2VjcmV0".into(),
                    kind: CustomFieldKind::Concealed,
                },
            ],
        });
        assert!(login.has_passkey());

        let mut standalone =
            ItemPlaintext::new("gh-pk", ItemType::parse(PASSKEY_ITEM_TYPE).unwrap());
        assert!(!standalone.has_passkey());
        standalone
            .fields
            .insert("credentialId".into(), "Y3JlZDI".into());
        standalone
            .fields
            .insert("privateKey".into(), "c2VjcmV0".into());
        assert!(standalone.has_passkey());
    }
}
