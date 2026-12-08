//! Sans-IO W3C `WebAuthn` Level 3 passkeys core and FIDO CXF portability.
//!
//! This module implements passkey credential storage, Rust-side RP ID and
//! origin validation via the Public Suffix List (`psl`), deterministic CTAP2
//! canonical CBOR and COSE key encoding, `WebAuthn` `create()` / `get()` ceremony
//! state outputs, standalone `#Passkey` / `#Login`-attached item conversions,
//! and FIDO Credential Exchange Format (`CXF`) import/export.
//!
//! Supported algorithms:
//!
//! * `ES256` (`-7`, ECDSA with NIST P-256 and SHA-256, default)
//! * `EdDSA` (`-8`, Ed25519)
//! * `RS256` (`-257`, RSASSA-PKCS1-v1_5 with SHA-256, import/assert only)

use std::collections::BTreeMap;
use std::fmt;
use std::net::Ipv4Addr;

use base64::Engine as _;
use p256::ecdsa::signature::{Signer as _, Verifier as _};
use p256::ecdsa::{DerSignature, SigningKey as P256SigningKey, VerifyingKey as P256VerifyingKey};
use p256::elliptic_curve::Generate as _;
use ring::rand::SystemRandom;
use ring::signature::{
    ECDSA_P256_SHA256_ASN1, ED25519, Ed25519KeyPair, KeyPair as _, RSA_PKCS1_2048_8192_SHA256,
    RSA_PKCS1_SHA256, RsaKeyPair, RsaPublicKeyComponents, UnparsedPublicKey,
};
use serde::{Deserialize, Serialize};
use url::{Host, Url};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::crypto::random;
use crate::encoding::{Bytes, b64, sha256, unb64};
use crate::item::{
    CustomField, CustomFieldKind, CustomSection, ItemPlaintext, ItemType, PASSKEY_ITEM_TYPE,
    PASSKEY_SECTION_TITLE, UrlBinding, UrlMatchMode,
};
use crate::{Error, Result};

/// Fixed 16-byte authenticator AAGUID advertised for Dern software passkeys.
pub const DERN_AAGUID: [u8; 16] = [
    0x64, 0x65, 0x72, 0x6e, 0x2d, 0x70, 0x61, 0x73, 0x73, 0x6b, 0x65, 0x79, 0x2d, 0x76, 0x31, 0x00,
];

/// Default ordered COSE algorithms proposed when a caller does not override them.
pub const DEFAULT_PUB_KEY_CRED_PARAMS: [i64; 2] = [-7, -8];

const PASSKEY_METADATA_SECTION: &str = "Passkey Metadata";
const MAX_CBOR_DEPTH: usize = 16;
const MAX_CREDENTIAL_ID_LEN: usize = 1024;
const MAX_USER_HANDLE_LEN: usize = 64;
const MAX_CXF_BYTES: usize = 16 * 1024 * 1024;

// WebAuthn authenticatorData flag bits (W3C WebAuthn Level 3 §6.1).
const FLAG_UP: u8 = 0x01;
const FLAG_UV: u8 = 0x04;
const FLAG_BE: u8 = 0x08;
const FLAG_BS: u8 = 0x10;
const FLAG_AT: u8 = 0x40;

// Canonical PKCS#8 DER prefixes / templates.
const ED25519_PKCS8_V2_PREFIX: &[u8] = &[
    0x30, 0x51, 0x02, 0x01, 0x01, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20,
];
const ED25519_PKCS8_V2_MID: &[u8] = &[0x81, 0x21, 0x00];
const ED25519_SPKI_PREFIX: &[u8] = &[
    0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
];

const P256_PKCS8_V1_PREFIX: &[u8] = &[
    0x30, 0x81, 0x87, 0x02, 0x01, 0x00, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02,
    0x01, 0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x04, 0x6d, 0x30, 0x6b, 0x02,
    0x01, 0x01, 0x04, 0x20,
];
const P256_PKCS8_V1_MID: &[u8] = &[0xa1, 0x44, 0x03, 0x42, 0x00];
const P256_SPKI_PREFIX: &[u8] = &[
    0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a,
    0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
];

// Raw DER OID value bytes (without tag/length).
const OID_EC_PUBLIC_KEY: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01];
const OID_PRIME256V1: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07];
const OID_ED25519: &[u8] = &[0x2b, 0x65, 0x70];
const OID_RSA_ENCRYPTION: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01];

/// COSE / `WebAuthn` signature algorithms supported by Dern passkeys.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
pub enum PasskeyAlgorithm {
    /// ECDSA over NIST P-256 with SHA-256 (COSE `-7`).
    #[default]
    #[serde(rename = "ES256")]
    Es256,
    /// `EdDSA` over Ed25519 (COSE `-8`).
    #[serde(rename = "EdDSA")]
    EdDsa,
    /// RSASSA-PKCS1-v1_5 with SHA-256 (COSE `-257`, import and assertion only).
    #[serde(rename = "RS256")]
    Rs256,
}

impl PasskeyAlgorithm {
    /// Returns the IANA COSE algorithm identifier.
    #[must_use]
    pub const fn cose_id(self) -> i64 {
        match self {
            Self::Es256 => -7,
            Self::EdDsa => -8,
            Self::Rs256 => -257,
        }
    }

    /// Parses an IANA COSE algorithm identifier.
    pub fn from_cose_id(id: i64) -> Result<Self> {
        match id {
            -7 => Ok(Self::Es256),
            -8 => Ok(Self::EdDsa),
            -257 => Ok(Self::Rs256),
            _ => Err(Error::Protocol(format!(
                "unsupported passkey COSE algorithm: {id}"
            ))),
        }
    }

    /// Canonical JWA / `WebAuthn` algorithm name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Es256 => "ES256",
            Self::EdDsa => "EdDSA",
            Self::Rs256 => "RS256",
        }
    }

    /// Parses a name or COSE ID string such as `"ES256"`, `"EdDSA"`, `"RS256"`, or `"-7"`.
    pub fn parse(s: &str) -> Result<Self> {
        let trimmed = s.trim();
        if trimmed.eq_ignore_ascii_case("es256") || trimmed == "-7" {
            Ok(Self::Es256)
        } else if trimmed.eq_ignore_ascii_case("eddsa")
            || trimmed.eq_ignore_ascii_case("ed25519")
            || trimmed == "-8"
        {
            Ok(Self::EdDsa)
        } else if trimmed.eq_ignore_ascii_case("rs256") || trimmed == "-257" {
            Ok(Self::Rs256)
        } else {
            Err(Error::malformed(
                "passkey algorithm",
                format!("unsupported algorithm {trimmed:?}"),
            ))
        }
    }
}

impl fmt::Display for PasskeyAlgorithm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl Zeroize for PasskeyAlgorithm {
    fn zeroize(&mut self) {
        *self = Self::default();
    }
}

const fn default_true() -> bool {
    true
}

/// A `WebAuthn` / FIDO2 passkey credential stored inside an encrypted vault item.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PasskeyCredential {
    /// Relying Party domain identifier (for example `"github.com"`).
    pub rp_id: String,
    /// Optional human-readable Relying Party display name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rp_name: Option<String>,
    /// Unique credential identifier (32 random bytes on creation, base64url on the wire).
    pub credential_id: Bytes,
    /// Opaque RP user handle (`user.id`).
    pub user_handle: Bytes,
    /// Account username (`user.name`).
    pub user_name: String,
    /// Optional human-readable user display name (`user.displayName`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_display_name: Option<String>,
    /// Signature algorithm.
    #[serde(default)]
    pub algorithm: PasskeyAlgorithm,
    /// PKCS#8 private key material, zeroized on drop.
    pub private_key: Bytes,
    /// Canonical CTAP2 CBOR `COSE_Key` public key.
    pub public_key_cose: Bytes,
    /// Signature counter (`0` for synced multi-device passkeys).
    #[serde(default)]
    pub sign_count: u32,
    /// Client creation timestamp in Unix seconds.
    #[serde(default)]
    pub created_at: u64,
    /// Last modification timestamp in Unix seconds.
    #[serde(default)]
    pub updated_at: u64,
    /// Whether the credential is backup-eligible (`BE=1` for synced passkeys).
    #[serde(default = "default_true")]
    pub backup_eligible: bool,
    /// Whether the credential is currently backed up / synced (`BS=1` for Dern vaults).
    #[serde(default = "default_true")]
    pub backed_up: bool,
}

impl fmt::Debug for PasskeyCredential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PasskeyCredential")
            .field("rp_id", &self.rp_id)
            .field("rp_name", &self.rp_name)
            .field("credential_id", &self.credential_id)
            .field("user_handle", &self.user_handle)
            .field("user_name", &self.user_name)
            .field("user_display_name", &self.user_display_name)
            .field("algorithm", &self.algorithm)
            .field("private_key", &"<redacted>")
            .field("public_key_cose", &self.public_key_cose)
            .field("sign_count", &self.sign_count)
            .field("created_at", &self.created_at)
            .field("updated_at", &self.updated_at)
            .field("backup_eligible", &self.backup_eligible)
            .field("backed_up", &self.backed_up)
            .finish()
    }
}

impl Zeroize for PasskeyCredential {
    fn zeroize(&mut self) {
        self.rp_id.zeroize();
        self.rp_name.zeroize();
        self.credential_id.0.zeroize();
        self.user_handle.0.zeroize();
        self.user_name.zeroize();
        self.user_display_name.zeroize();
        self.algorithm.zeroize();
        self.private_key.0.zeroize();
        self.public_key_cose.0.zeroize();
        self.sign_count.zeroize();
        self.created_at.zeroize();
        self.updated_at.zeroize();
        self.backup_eligible.zeroize();
        self.backed_up.zeroize();
    }
}

impl Drop for PasskeyCredential {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for PasskeyCredential {}

/// Inputs for building a [`PasskeyCredential`] from imported private key bytes.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PasskeyImport {
    /// Relying Party domain identifier.
    pub rp_id: String,
    /// Optional Relying Party display name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rp_name: Option<String>,
    /// Credential identifier bytes.
    pub credential_id: Bytes,
    /// User handle bytes.
    pub user_handle: Bytes,
    /// Account username (`user.name`).
    pub user_name: String,
    /// Optional user display name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_display_name: Option<String>,
    /// Expected algorithm, or `None` to infer from the PKCS#8 OID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub algorithm: Option<PasskeyAlgorithm>,
    /// PKCS#8 DER (or raw 32-byte key when `algorithm` is given).
    pub private_key: Bytes,
    /// Signature counter (`0` for synced passkeys).
    #[serde(default)]
    pub sign_count: u32,
    /// Creation timestamp in Unix seconds.
    #[serde(default)]
    pub created_at: u64,
    /// Last modification timestamp in Unix seconds.
    #[serde(default)]
    pub updated_at: u64,
    /// Backup eligibility flag (`true` by default).
    #[serde(default = "default_true")]
    pub backup_eligible: bool,
    /// Backup state flag (`true` by default).
    #[serde(default = "default_true")]
    pub backed_up: bool,
}

impl fmt::Debug for PasskeyImport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PasskeyImport")
            .field("rp_id", &self.rp_id)
            .field("rp_name", &self.rp_name)
            .field("credential_id", &self.credential_id)
            .field("user_handle", &self.user_handle)
            .field("user_name", &self.user_name)
            .field("user_display_name", &self.user_display_name)
            .field("algorithm", &self.algorithm)
            .field("private_key", &"<redacted>")
            .field("sign_count", &self.sign_count)
            .field("created_at", &self.created_at)
            .field("updated_at", &self.updated_at)
            .field("backup_eligible", &self.backup_eligible)
            .field("backed_up", &self.backed_up)
            .finish()
    }
}

impl Zeroize for PasskeyImport {
    fn zeroize(&mut self) {
        self.rp_id.zeroize();
        self.rp_name.zeroize();
        self.credential_id.0.zeroize();
        self.user_handle.0.zeroize();
        self.user_name.zeroize();
        self.user_display_name.zeroize();
        self.algorithm.zeroize();
        self.private_key.0.zeroize();
        self.sign_count.zeroize();
        self.created_at.zeroize();
        self.updated_at.zeroize();
        self.backup_eligible.zeroize();
        self.backed_up.zeroize();
    }
}

impl Drop for PasskeyImport {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for PasskeyImport {}

impl PasskeyCredential {
    /// Imports and validates a passkey credential from PKCS#8 DER (or raw 32-byte
    /// P-256 / Ed25519 private key bytes when `algorithm` is specified).
    pub fn from_import(input: &PasskeyImport) -> Result<Self> {
        let rp_id = validate_rp_id_allow_localhost(&input.rp_id, true)?;
        validate_user_and_cred_id(&input.credential_id, &input.user_handle, &input.user_name)?;
        validate_backup_flags(input.backup_eligible, input.backed_up)?;
        let parsed = normalize_private_key(input.algorithm, input.private_key.as_slice())?;
        Ok(Self {
            rp_id,
            rp_name: normalize_opt(input.rp_name.as_deref()),
            credential_id: input.credential_id.clone(),
            user_handle: input.user_handle.clone(),
            user_name: input.user_name.clone(),
            user_display_name: normalize_opt(input.user_display_name.as_deref()),
            algorithm: parsed.algorithm,
            private_key: Bytes(parsed.pkcs8_der.to_vec()),
            public_key_cose: Bytes(parsed.public_key_cose),
            sign_count: input.sign_count,
            created_at: input.created_at,
            updated_at: input.updated_at,
            backup_eligible: input.backup_eligible,
            backed_up: input.backed_up,
        })
    }

    /// Returns the unpadded base64url representation of `credential_id`.
    #[must_use]
    pub fn credential_id_b64(&self) -> String {
        b64(self.credential_id.as_slice())
    }

    /// Returns a sensible default display name (`"<rp_id> (<user_name>)"`).
    #[must_use]
    pub fn default_item_name(&self) -> String {
        format!("{} ({})", self.rp_id, self.user_name)
    }

    /// Encodes the credential's public key as an X.509 `SubjectPublicKeyInfo` DER document.
    pub fn public_key_spki(&self) -> Result<Bytes> {
        let parsed = parse_cose_public_key(self.public_key_cose.as_slice())?;
        Ok(Bytes(parsed.to_spki_der()))
    }

    /// Checks whether this credential matches `rp_id` and (if non-empty) `allow_credentials`.
    #[must_use]
    pub fn matches_rp_and_allow_list(&self, rp_id: &str, allow_credentials: &[Bytes]) -> bool {
        if !self.rp_id.eq_ignore_ascii_case(rp_id) {
            return false;
        }
        allow_credentials.is_empty()
            || allow_credentials
                .iter()
                .any(|id| id.as_slice() == self.credential_id.as_slice())
    }

    /// Converts this credential into a standalone `#Passkey` [`ItemPlaintext`].
    #[must_use]
    pub fn to_item_plaintext(&self, name: Option<&str>) -> ItemPlaintext {
        let item_name = name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map_or_else(|| self.default_item_name(), ToOwned::to_owned);
        let mut pt = ItemPlaintext::new(
            item_name,
            ItemType::parse(PASSKEY_ITEM_TYPE).expect("#Passkey is a valid CUE type"),
        );
        pt.fields.insert("rpId".into(), self.rp_id.clone());
        if let Some(rp_name) = normalize_opt(self.rp_name.as_deref()) {
            pt.fields.insert("rpName".into(), rp_name);
        }
        pt.fields.insert("userName".into(), self.user_name.clone());
        if let Some(display) = normalize_opt(self.user_display_name.as_deref()) {
            pt.fields.insert("userDisplayName".into(), display);
        }
        if !self.user_handle.as_slice().is_empty() {
            pt.fields
                .insert("userHandle".into(), b64(self.user_handle.as_slice()));
        }
        pt.fields
            .insert("credentialId".into(), self.credential_id_b64());
        pt.fields
            .insert("privateKey".into(), b64(self.private_key.as_slice()));
        pt.fields
            .insert("publicKey".into(), b64(self.public_key_cose.as_slice()));
        pt.fields
            .insert("signCount".into(), self.sign_count.to_string());
        pt.created_at = self.created_at;
        pt.updated_at = self.updated_at;
        if self.rp_id != "localhost" {
            pt.urls.push(UrlBinding {
                url: format!("https://{}", self.rp_id),
                mode: UrlMatchMode::Domain,
                label: self.rp_name.clone(),
            });
        }
        pt.sections.push(CustomSection {
            title: PASSKEY_METADATA_SECTION.into(),
            fields: vec![
                CustomField {
                    label: "algorithm".into(),
                    value: self.algorithm.name().into(),
                    kind: CustomFieldKind::Text,
                },
                CustomField {
                    label: "backupEligible".into(),
                    value: self.backup_eligible.to_string(),
                    kind: CustomFieldKind::Text,
                },
                CustomField {
                    label: "backedUp".into(),
                    value: self.backed_up.to_string(),
                    kind: CustomFieldKind::Text,
                },
            ],
        });
        pt
    }

    /// Parses a standalone `#Passkey` [`ItemPlaintext`] back into a [`PasskeyCredential`].
    pub fn from_item_plaintext(item: &ItemPlaintext) -> Result<Self> {
        if item.kind.as_str() != PASSKEY_ITEM_TYPE {
            return Err(Error::malformed(
                "passkey item",
                format!("expected {PASSKEY_ITEM_TYPE}, got {}", item.kind),
            ));
        }
        let meta = item
            .sections
            .iter()
            .find(|s| s.title == PASSKEY_METADATA_SECTION);
        let meta_get = |label: &str| -> Option<&str> {
            meta.and_then(|s| s.fields.iter().find(|f| f.label == label))
                .map(|f| f.value.as_str())
        };
        let req_field = |key: &str| -> Result<&str> {
            item.fields
                .get(key)
                .map(String::as_str)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| Error::malformed("passkey item", format!("missing {key}")))
        };

        let rp_id = req_field("rpId")?;
        let user_name = req_field("userName")?;
        let credential_id = Bytes(unb64(req_field("credentialId")?)?);
        let user_handle = match item.fields.get("userHandle") {
            Some(s) if !s.is_empty() => Bytes(unb64(s)?),
            _ => Bytes(Vec::new()),
        };
        let private_key_raw = Zeroizing::new(unb64(req_field("privateKey")?)?);
        let algorithm = meta_get("algorithm")
            .map(PasskeyAlgorithm::parse)
            .transpose()?;
        let backup_eligible = parse_opt_bool(meta_get("backupEligible"), true)?;
        let backed_up = parse_opt_bool(meta_get("backedUp"), true)?;
        let sign_count = match item.fields.get("signCount") {
            Some(s) if !s.is_empty() => s
                .parse::<u32>()
                .map_err(|e| Error::malformed("signCount", e))?,
            _ => 0,
        };

        let cred = Self::from_import(&PasskeyImport {
            rp_id: rp_id.to_owned(),
            rp_name: item.fields.get("rpName").cloned(),
            credential_id,
            user_handle,
            user_name: user_name.to_owned(),
            user_display_name: item.fields.get("userDisplayName").cloned(),
            algorithm,
            private_key: Bytes(private_key_raw.to_vec()),
            sign_count,
            created_at: item.created_at,
            updated_at: item.updated_at,
            backup_eligible,
            backed_up,
        })?;

        if let Some(pub_b64) = item.fields.get("publicKey").filter(|s| !s.is_empty()) {
            let expected = unb64(pub_b64)?;
            if expected != cred.public_key_cose.as_slice() {
                return Err(Error::malformed(
                    "passkey item",
                    "publicKey does not match privateKey",
                ));
            }
        }
        Ok(cred)
    }
}

/// Request to create a new `WebAuthn` Level 3 passkey credential.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PasskeyCreateRequest {
    /// Relying Party domain identifier (for example `"github.com"`).
    pub rp_id: String,
    /// Optional Relying Party display name (for example `"GitHub"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rp_name: Option<String>,
    /// Calling origin (for example `"https://github.com"`).
    pub origin: String,
    /// Opaque RP user handle (`user.id`, 1..=64 bytes).
    pub user_handle: Bytes,
    /// Account username (`user.name`).
    pub user_name: String,
    /// Optional user display name (`user.displayName`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_display_name: Option<String>,
    /// RP challenge bytes (non-empty).
    pub challenge: Bytes,
    /// Ordered COSE algorithm IDs from `pubKeyCredParams` (`-7` `ES256`, `-8` `EdDSA`).
    pub pub_key_cred_params: Vec<i64>,
    /// Credential IDs that must fail creation if already registered on this authenticator.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude_credentials: Vec<Bytes>,
    /// Existing credential IDs for `rp_id` held by this authenticator, checked against `exclude_credentials`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub existing_credential_ids: Vec<Bytes>,
    /// Cross-origin flag written to `clientDataJSON`.
    #[serde(default)]
    pub cross_origin: bool,
    /// User verification flag (`true` for unlocked Dern passkeys).
    #[serde(default = "default_true")]
    pub user_verified: bool,
}

impl PasskeyCreateRequest {
    /// Builds a create request with standard `ES256`/`EdDSA` parameters and `user_verified = true`.
    #[must_use]
    pub fn new(
        rp_id: impl Into<String>,
        origin: impl Into<String>,
        user_handle: Bytes,
        user_name: impl Into<String>,
        challenge: Bytes,
    ) -> Self {
        Self {
            rp_id: rp_id.into(),
            rp_name: None,
            origin: origin.into(),
            user_handle,
            user_name: user_name.into(),
            user_display_name: None,
            challenge,
            pub_key_cred_params: DEFAULT_PUB_KEY_CRED_PARAMS.to_vec(),
            exclude_credentials: Vec::new(),
            existing_credential_ids: Vec::new(),
            cross_origin: false,
            user_verified: true,
        }
    }
}

impl fmt::Debug for PasskeyCreateRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PasskeyCreateRequest")
            .field("rp_id", &self.rp_id)
            .field("rp_name", &self.rp_name)
            .field("origin", &self.origin)
            .field("user_handle", &self.user_handle)
            .field("user_name", &self.user_name)
            .field("user_display_name", &self.user_display_name)
            .field("challenge", &"<redacted>")
            .field("pub_key_cred_params", &self.pub_key_cred_params)
            .field("exclude_credentials", &self.exclude_credentials.len())
            .field(
                "existing_credential_ids",
                &self.existing_credential_ids.len(),
            )
            .field("cross_origin", &self.cross_origin)
            .field("user_verified", &self.user_verified)
            .finish()
    }
}

impl Zeroize for PasskeyCreateRequest {
    fn zeroize(&mut self) {
        self.rp_id.zeroize();
        self.rp_name.zeroize();
        self.origin.zeroize();
        self.user_handle.0.zeroize();
        self.user_name.zeroize();
        self.user_display_name.zeroize();
        self.challenge.0.zeroize();
        self.pub_key_cred_params.zeroize();
        while let Some(mut id) = self.exclude_credentials.pop() {
            id.0.zeroize();
        }
        while let Some(mut id) = self.existing_credential_ids.pop() {
            id.0.zeroize();
        }
        self.cross_origin.zeroize();
        self.user_verified.zeroize();
    }
}

impl Drop for PasskeyCreateRequest {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for PasskeyCreateRequest {}

/// Output of `WebAuthn` Level 3 credential creation (`navigator.credentials.create`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PasskeyCreateResponse {
    /// Newly generated credential ready to seal into a vault item.
    pub credential: PasskeyCredential,
    /// Credential identifier (`credential.credential_id`).
    pub credential_id: Bytes,
    /// Deterministic canonical CBOR `attestationObject` (`fmt: "none"`).
    pub attestation_object: Bytes,
    /// Raw `WebAuthn` `authenticatorData` bytes.
    pub authenticator_data: Bytes,
    /// Serialized `clientDataJSON` UTF-8 string.
    pub client_data_json: String,
    /// Canonical CBOR `COSE_Key` public key.
    pub public_key_cose: Bytes,
    /// X.509 `SubjectPublicKeyInfo` DER public key.
    pub public_key_spki: Bytes,
    /// Chosen COSE algorithm identifier (`-7` or `-8`).
    pub algorithm: i64,
    /// `WebAuthn` attachment (`"platform"`).
    pub authenticator_attachment: String,
    /// `WebAuthn` transports (`["internal", "hybrid"]`).
    pub transports: Vec<String>,
}

impl Zeroize for PasskeyCreateResponse {
    fn zeroize(&mut self) {
        self.credential.zeroize();
        self.credential_id.0.zeroize();
        self.attestation_object.0.zeroize();
        self.authenticator_data.0.zeroize();
        self.client_data_json.zeroize();
        self.public_key_cose.0.zeroize();
        self.public_key_spki.0.zeroize();
        self.algorithm.zeroize();
        self.authenticator_attachment.zeroize();
        while let Some(mut t) = self.transports.pop() {
            t.zeroize();
        }
    }
}

impl Drop for PasskeyCreateResponse {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for PasskeyCreateResponse {}

/// Request to sign a `WebAuthn` assertion (`navigator.credentials.get`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PasskeyGetRequest {
    /// Relying Party domain identifier.
    pub rp_id: String,
    /// Calling origin (for example `"https://github.com"`).
    pub origin: String,
    /// Server-provided `WebAuthn` challenge bytes.
    pub challenge: Bytes,
    /// Optional `allowCredentials` filter (empty means discoverable credential).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allow_credentials: Vec<Bytes>,
    /// Cross-origin flag encoded in `clientDataJSON`.
    #[serde(default)]
    pub cross_origin: bool,
    /// User verification flag (`true` for unlocked Dern passkeys).
    #[serde(default = "default_true")]
    pub user_verified: bool,
    /// Optional precomputed SHA-256 `clientDataHash` supplied by a native OS platform API.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_data_hash: Option<[u8; 32]>,
}

impl PasskeyGetRequest {
    /// Builds a standard assertion request with `user_verified = true`.
    #[must_use]
    pub fn new(rp_id: impl Into<String>, origin: impl Into<String>, challenge: Bytes) -> Self {
        Self {
            rp_id: rp_id.into(),
            origin: origin.into(),
            challenge,
            allow_credentials: Vec::new(),
            cross_origin: false,
            user_verified: true,
            client_data_hash: None,
        }
    }
}

impl Zeroize for PasskeyGetRequest {
    fn zeroize(&mut self) {
        self.rp_id.zeroize();
        self.origin.zeroize();
        self.challenge.0.zeroize();
        while let Some(mut id) = self.allow_credentials.pop() {
            id.0.zeroize();
        }
        self.cross_origin.zeroize();
        self.user_verified.zeroize();
        self.client_data_hash.zeroize();
    }
}

impl Drop for PasskeyGetRequest {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for PasskeyGetRequest {}

/// Output of `WebAuthn` Level 3 assertion signing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PasskeyAssertionResponse {
    /// Credential identifier that produced the signature.
    pub credential_id: Bytes,
    /// Relying Party domain identifier.
    pub rp_id: String,
    /// Opaque RP user handle (`userHandle`).
    pub user_handle: Bytes,
    /// Signed `WebAuthn` `authenticatorData` bytes.
    pub authenticator_data: Bytes,
    /// Serialized `clientDataJSON` UTF-8 string (empty if `client_data_hash` override was used).
    pub client_data_json: String,
    /// SHA-256 hash of `clientDataJSON` (or the native `clientDataHash` override).
    pub client_data_hash: [u8; 32],
    /// Signature bytes (`ASN.1 DER` for `ES256`, raw 64 bytes for `EdDSA`, PKCS#1 v1.5 for `RS256`).
    pub signature: Bytes,
    /// `WebAuthn` attachment (`"platform"`).
    pub authenticator_attachment: String,
}

/// Decoded structure of a `WebAuthn` `attestationObject`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedAttestation {
    /// Attestation statement format (for Dern passkeys, `"none"`).
    pub fmt: String,
    /// SHA-256 digest of the RP ID in `authData`.
    pub rp_id_hash: [u8; 32],
    /// Authenticator data flags byte.
    pub flags: u8,
    /// Signature counter.
    pub sign_count: u32,
    /// 16-byte authenticator AAGUID.
    pub aaguid: [u8; 16],
    /// Attested credential identifier.
    pub credential_id: Bytes,
    /// Canonical COSE public key bytes.
    pub public_key_cose: Bytes,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClientDataJson {
    #[serde(rename = "type")]
    ty: String,
    challenge: String,
    origin: String,
    cross_origin: bool,
}

fn normalize_opt(s: Option<&str>) -> Option<String> {
    s.map(str::trim)
        .filter(|v| !v.is_empty())
        .map(ToOwned::to_owned)
}

fn parse_opt_bool(s: Option<&str>, default: bool) -> Result<bool> {
    match s {
        None | Some("") => Ok(default),
        Some("true") => Ok(true),
        Some("false") => Ok(false),
        Some(other) => Err(Error::malformed(
            "passkey boolean",
            format!("expected true/false, got {other:?}"),
        )),
    }
}

fn validate_backup_flags(backup_eligible: bool, backed_up: bool) -> Result<()> {
    if backed_up && !backup_eligible {
        return Err(Error::Protocol(
            "backed_up cannot be true when backup_eligible is false".into(),
        ));
    }
    Ok(())
}

fn validate_user_and_cred_id(
    credential_id: &Bytes,
    user_handle: &Bytes,
    user_name: &str,
) -> Result<()> {
    if credential_id.as_slice().is_empty() || credential_id.as_slice().len() > MAX_CREDENTIAL_ID_LEN
    {
        return Err(Error::malformed("credentialId", "must be 1..=1024 bytes"));
    }
    if user_handle.as_slice().len() > MAX_USER_HANDLE_LEN {
        return Err(Error::malformed("userHandle", "must be at most 64 bytes"));
    }
    if user_name.trim().is_empty() {
        return Err(Error::malformed("userName", "must not be empty"));
    }
    Ok(())
}

// ── RP ID & Origin Validation ────────────────────────────────────────────────

fn is_valid_domain_syntax(domain: &str) -> bool {
    if domain.is_empty()
        || domain.len() > 253
        || domain.starts_with('.')
        || domain.ends_with('.')
        || domain.contains(':')
        || domain.parse::<Ipv4Addr>().is_ok()
    {
        return false;
    }
    domain.split('.').all(|label| {
        (1..=63).contains(&label.len())
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    })
}

fn validate_rp_id_allow_localhost(rp_id: &str, allow_localhost: bool) -> Result<String> {
    if !is_valid_domain_syntax(rp_id) {
        return Err(Error::Protocol(format!("invalid WebAuthn rpId: {rp_id:?}")));
    }
    let lower = rp_id.to_ascii_lowercase();
    if lower == "localhost" {
        return if allow_localhost {
            Ok(lower)
        } else {
            Err(Error::Protocol(
                "localhost rpId requires a localhost origin".into(),
            ))
        };
    }
    if psl::domain_str(&lower).is_none() {
        return Err(Error::Protocol(format!(
            "rpId {lower:?} is a public suffix or lacks a registrable domain"
        )));
    }
    Ok(lower)
}

/// Validates a `WebAuthn` Relying Party identifier against domain syntax and the Public Suffix List.
///
/// Rejects empty strings, IP literals, single-label TLDs, and public suffixes such as `co.uk`
/// or `github.io`. Returns the canonical lowercase RP ID.
pub fn validate_rp_id(rp_id: &str) -> Result<String> {
    validate_rp_id_allow_localhost(rp_id, false)
}

fn host_matches_rp(origin_host: &str, rp_id: &str) -> bool {
    let Some(host_etld1) = psl::domain_str(origin_host) else {
        return false;
    };
    let Some(rp_etld1) = psl::domain_str(rp_id) else {
        return false;
    };
    if host_etld1 != rp_etld1 {
        return false;
    }
    origin_host == rp_id
        || origin_host
            .strip_suffix(rp_id)
            .is_some_and(|prefix| prefix.ends_with('.'))
}

fn validate_android_origin(rp_id: &str, hash_part: &str) -> Result<()> {
    let _ = validate_rp_id(rp_id)?;
    if hash_part.is_empty()
        || hash_part.contains('=')
        || !hash_part
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(Error::Protocol(
            "malformed android:apk-key-hash origin".into(),
        ));
    }
    let decoded = unb64(hash_part)?;
    if decoded.len() != 32 {
        return Err(Error::Protocol(
            "android:apk-key-hash must decode to a 32-byte SHA-256 digest".into(),
        ));
    }
    Ok(())
}

fn is_valid_apple_identifier(id: &str) -> bool {
    !id.is_empty()
        && id.contains('.')
        && !id.starts_with('.')
        && !id.ends_with('.')
        && id.split('.').all(|part| {
            !part.is_empty()
                && !part.starts_with('-')
                && !part.ends_with('-')
                && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

fn validate_ios_origin(rp_id: &str, ios_rest: &str) -> Result<()> {
    let rp = validate_rp_id(rp_id)?;
    if ios_rest.is_empty()
        || ios_rest.bytes().any(|b| {
            b.is_ascii_whitespace()
                || b.is_ascii_control()
                || matches!(b, b'/' | b'?' | b'#' | b'@')
        })
    {
        return Err(Error::Protocol("malformed ios platform origin".into()));
    }
    if let Some(domain) = ios_rest.strip_prefix("webcredentials:") {
        if !is_valid_domain_syntax(domain) || !host_matches_rp(&domain.to_ascii_lowercase(), &rp) {
            return Err(Error::Protocol(format!(
                "ios webcredentials origin {domain:?} does not match rpId {rp:?}"
            )));
        }
        return Ok(());
    }
    if let Some(bundle_id) = ios_rest.strip_prefix("bundle-id:") {
        if !is_valid_apple_identifier(bundle_id) {
            return Err(Error::Protocol("invalid ios:bundle-id identifier".into()));
        }
        return Ok(());
    }
    if let Some(app_id) = ios_rest.strip_prefix("app-id:") {
        let Some((team, bundle)) = app_id.split_once('.') else {
            return Err(Error::Protocol("invalid ios:app-id identifier".into()));
        };
        if team.is_empty()
            || !team.bytes().all(|b| b.is_ascii_alphanumeric())
            || !is_valid_apple_identifier(bundle)
        {
            return Err(Error::Protocol("invalid ios:app-id identifier".into()));
        }
        return Ok(());
    }
    if !is_valid_apple_identifier(ios_rest) {
        return Err(Error::Protocol("invalid ios platform origin".into()));
    }
    Ok(())
}

/// Validates a `WebAuthn` `rpId` against `origin` using W3C `WebAuthn` Level 3 rules
/// and the Public Suffix List (`psl`).
///
/// Enforces:
/// * `https://` web origins (or `http://localhost[:port]`), rejecting paths,
///   trailing slashes, userinfo, queries, fragments, and IP literals.
/// * Validated native origins (`android:apk-key-hash:<32-byte-b64url>` and
///   `ios:...` associated-domain / bundle origins).
/// * Origin host matches `rp_id` or is a strict subdomain within the same eTLD+1.
/// * Public suffixes (such as `com`, `co.uk`, `github.io`) are always rejected.
pub fn validate_rp_and_origin(rp_id: &str, origin: &str) -> Result<()> {
    if origin.is_empty() || origin != origin.trim() {
        return Err(Error::Protocol("empty or whitespace-padded origin".into()));
    }
    if let Some(hash_part) = origin.strip_prefix("android:apk-key-hash:") {
        return validate_android_origin(rp_id, hash_part);
    }
    if let Some(ios_rest) = origin.strip_prefix("ios:") {
        return validate_ios_origin(rp_id, ios_rest);
    }

    if origin.ends_with('/') {
        return Err(Error::Protocol(format!(
            "origin must not end with '/': {origin:?}"
        )));
    }
    let parsed = Url::parse(origin).map_err(|e| Error::malformed("origin", e))?;
    if !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || parsed.path() != "/"
    {
        return Err(Error::Protocol(format!(
            "origin must contain only scheme, host, and optional port: {origin:?}"
        )));
    }

    let Some(Host::Domain(host_raw)) = parsed.host() else {
        return Err(Error::Protocol(format!(
            "origin host must be a domain name, not an IP address: {origin:?}"
        )));
    };
    let host = host_raw.to_ascii_lowercase();
    if !is_valid_domain_syntax(&host) {
        return Err(Error::Protocol(format!("invalid origin host: {host:?}")));
    }

    let rp = validate_rp_id_allow_localhost(rp_id, true)?;
    match parsed.scheme() {
        "http" => {
            if host == "localhost" && rp == "localhost" {
                Ok(())
            } else {
                Err(Error::Protocol(format!(
                    "insecure http origin is only permitted for localhost: {origin:?}"
                )))
            }
        }
        "https" => {
            if host == "localhost" || rp == "localhost" {
                if host == "localhost" && rp == "localhost" {
                    Ok(())
                } else {
                    Err(Error::Protocol(format!(
                        "localhost origin and rpId {rp:?} do not match"
                    )))
                }
            } else if host_matches_rp(&host, &rp) {
                Ok(())
            } else {
                Err(Error::Protocol(format!(
                    "origin {origin:?} is not authorized for rpId {rp:?}"
                )))
            }
        }
        other => Err(Error::Protocol(format!(
            "unsupported WebAuthn origin scheme {other:?}"
        ))),
    }
}

// ── CTAP2 Canonical CBOR Codec ───────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
enum CborValue {
    Int(i128),
    Bytes(Vec<u8>),
    Text(String),
    Array(Vec<Self>),
    Map(Vec<(Self, Self)>),
    Bool(bool),
    Null,
}

fn cbor_encode_uint(major: u8, val: u64, out: &mut Vec<u8>) {
    let tag = major << 5;
    if let Ok(small) = u8::try_from(val) {
        if small < 24 {
            out.push(tag | small);
        } else {
            out.push(tag | 0x18);
            out.push(small);
        }
    } else if let Ok(v16) = u16::try_from(val) {
        out.push(tag | 0x19);
        out.extend_from_slice(&v16.to_be_bytes());
    } else if let Ok(v32) = u32::try_from(val) {
        out.push(tag | 0x1a);
        out.extend_from_slice(&v32.to_be_bytes());
    } else {
        out.push(tag | 0x1b);
        out.extend_from_slice(&val.to_be_bytes());
    }
}

fn encode_cbor(val: &CborValue) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    encode_cbor_into(val, &mut out, 0)?;
    Ok(out)
}

fn encode_cbor_into(val: &CborValue, out: &mut Vec<u8>, depth: usize) -> Result<()> {
    if depth >= MAX_CBOR_DEPTH {
        return Err(Error::malformed("CBOR", "maximum nesting depth exceeded"));
    }
    match val {
        CborValue::Int(n) => {
            if *n >= 0 {
                let u = u64::try_from(*n)
                    .map_err(|_| Error::malformed("CBOR", "integer out of u64 range"))?;
                cbor_encode_uint(0, u, out);
            } else {
                let u = u64::try_from(-1 - *n)
                    .map_err(|_| Error::malformed("CBOR", "negative integer out of range"))?;
                cbor_encode_uint(1, u, out);
            }
        }
        CborValue::Bytes(b) => {
            cbor_encode_uint(2, u64::try_from(b.len()).expect("len fits u64"), out);
            out.extend_from_slice(b);
        }
        CborValue::Text(s) => {
            cbor_encode_uint(3, u64::try_from(s.len()).expect("len fits u64"), out);
            out.extend_from_slice(s.as_bytes());
        }
        CborValue::Array(items) => {
            cbor_encode_uint(4, u64::try_from(items.len()).expect("len fits u64"), out);
            for item in items {
                encode_cbor_into(item, out, depth + 1)?;
            }
        }
        CborValue::Map(entries) => {
            let mut encoded: Vec<(Vec<u8>, Vec<u8>)> = Vec::with_capacity(entries.len());
            for (k, v) in entries {
                let mut kb = Vec::new();
                encode_cbor_into(k, &mut kb, depth + 1)?;
                let mut vb = Vec::new();
                encode_cbor_into(v, &mut vb, depth + 1)?;
                encoded.push((kb, vb));
            }
            // CTAP2 canonical CBOR: shorter encoded key first, then bytewise lexical order.
            encoded.sort_by(|(a, _), (b, _)| (a.len(), a.as_slice()).cmp(&(b.len(), b.as_slice())));
            for pair in encoded.windows(2) {
                if pair[0].0 == pair[1].0 {
                    return Err(Error::malformed("CBOR", "duplicate map key"));
                }
            }
            cbor_encode_uint(5, u64::try_from(encoded.len()).expect("len fits u64"), out);
            for (kb, vb) in encoded {
                out.extend_from_slice(&kb);
                out.extend_from_slice(&vb);
            }
        }
        CborValue::Bool(false) => out.push(0xf4),
        CborValue::Bool(true) => out.push(0xf5),
        CborValue::Null => out.push(0xf6),
    }
    Ok(())
}

struct CborReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> CborReader<'a> {
    fn take_bytes(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self
            .pos
            .checked_add(n)
            .filter(|&e| e <= self.data.len())
            .ok_or_else(|| Error::malformed("CBOR", "unexpected end of input"))?;
        let slice = &self.data[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn read_uint_arg(&mut self, ai: u8) -> Result<u64> {
        match ai {
            0..=23 => Ok(u64::from(ai)),
            24 => {
                let v = self.take_bytes(1)?[0];
                if v < 24 {
                    return Err(Error::malformed("CBOR", "non-canonical 1-byte integer"));
                }
                Ok(u64::from(v))
            }
            25 => {
                let b: [u8; 2] = self.take_bytes(2)?.try_into().expect("2 bytes");
                let v = u64::from(u16::from_be_bytes(b));
                if u8::try_from(v).is_ok() {
                    return Err(Error::malformed("CBOR", "non-canonical 2-byte integer"));
                }
                Ok(v)
            }
            26 => {
                let b: [u8; 4] = self.take_bytes(4)?.try_into().expect("4 bytes");
                let v = u64::from(u32::from_be_bytes(b));
                if u16::try_from(v).is_ok() {
                    return Err(Error::malformed("CBOR", "non-canonical 4-byte integer"));
                }
                Ok(v)
            }
            27 => {
                let b: [u8; 8] = self.take_bytes(8)?.try_into().expect("8 bytes");
                let v = u64::from_be_bytes(b);
                if u32::try_from(v).is_ok() {
                    return Err(Error::malformed("CBOR", "non-canonical 8-byte integer"));
                }
                Ok(v)
            }
            31 => Err(Error::malformed("CBOR", "indefinite length not allowed")),
            _ => Err(Error::malformed("CBOR", "reserved additional info")),
        }
    }

    fn read_value(&mut self, depth: usize) -> Result<CborValue> {
        if depth >= MAX_CBOR_DEPTH {
            return Err(Error::malformed("CBOR", "maximum nesting depth exceeded"));
        }
        let initial = self.take_bytes(1)?[0];
        let major = initial >> 5;
        let ai = initial & 0x1f;
        match major {
            0 => Ok(CborValue::Int(i128::from(self.read_uint_arg(ai)?))),
            1 => {
                let arg = self.read_uint_arg(ai)?;
                Ok(CborValue::Int(-1 - i128::from(arg)))
            }
            2 => {
                let len = usize::try_from(self.read_uint_arg(ai)?)
                    .map_err(|_| Error::malformed("CBOR", "byte string length overflow"))?;
                Ok(CborValue::Bytes(self.take_bytes(len)?.to_vec()))
            }
            3 => {
                let len = usize::try_from(self.read_uint_arg(ai)?)
                    .map_err(|_| Error::malformed("CBOR", "text string length overflow"))?;
                let bytes = self.take_bytes(len)?;
                let text =
                    std::str::from_utf8(bytes).map_err(|e| Error::malformed("CBOR text", e))?;
                Ok(CborValue::Text(text.to_owned()))
            }
            4 => {
                let count = usize::try_from(self.read_uint_arg(ai)?)
                    .map_err(|_| Error::malformed("CBOR", "array length overflow"))?;
                if count > self.data.len() - self.pos {
                    return Err(Error::malformed(
                        "CBOR",
                        "array count exceeds remaining input",
                    ));
                }
                let mut items = Vec::with_capacity(count);
                for _ in 0..count {
                    items.push(self.read_value(depth + 1)?);
                }
                Ok(CborValue::Array(items))
            }
            5 => {
                let count = usize::try_from(self.read_uint_arg(ai)?)
                    .map_err(|_| Error::malformed("CBOR", "map length overflow"))?;
                if count * 2 > self.data.len() - self.pos {
                    return Err(Error::malformed(
                        "CBOR",
                        "map count exceeds remaining input",
                    ));
                }
                let mut prev_key: Option<&[u8]> = None;
                let mut entries = Vec::with_capacity(count);
                for _ in 0..count {
                    let k_start = self.pos;
                    let key = self.read_value(depth + 1)?;
                    let k_bytes = &self.data[k_start..self.pos];
                    if let Some(prev) = prev_key
                        && (prev.len(), prev) >= (k_bytes.len(), k_bytes)
                    {
                        return Err(Error::malformed(
                            "CBOR",
                            "map keys are not strictly CTAP2 canonically ordered",
                        ));
                    }
                    prev_key = Some(k_bytes);
                    let val = self.read_value(depth + 1)?;
                    entries.push((key, val));
                }
                Ok(CborValue::Map(entries))
            }
            7 => match ai {
                20 => Ok(CborValue::Bool(false)),
                21 => Ok(CborValue::Bool(true)),
                22 => Ok(CborValue::Null),
                _ => Err(Error::malformed("CBOR", "unsupported simple value")),
            },
            _ => Err(Error::malformed("CBOR", "unsupported CBOR major type")),
        }
    }
}

fn decode_canonical_cbor(bytes: &[u8]) -> Result<CborValue> {
    let mut reader = CborReader {
        data: bytes,
        pos: 0,
    };
    let val = reader.read_value(0)?;
    if reader.pos != bytes.len() {
        return Err(Error::malformed("CBOR", "trailing bytes after CBOR value"));
    }
    Ok(val)
}

// ── COSE Public Key & PKCS#8 Key Handling ────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
enum ParsedCosePublicKey {
    Es256 { x: [u8; 32], y: [u8; 32] },
    EdDsa { x: [u8; 32] },
    Rs256 { n: Vec<u8>, e: Vec<u8> },
}

impl ParsedCosePublicKey {
    fn to_cose_cbor(&self) -> Vec<u8> {
        let entries = match self {
            Self::Es256 { x, y } => vec![
                (CborValue::Int(1), CborValue::Int(2)),
                (CborValue::Int(3), CborValue::Int(-7)),
                (CborValue::Int(-1), CborValue::Int(1)),
                (CborValue::Int(-2), CborValue::Bytes(x.to_vec())),
                (CborValue::Int(-3), CborValue::Bytes(y.to_vec())),
            ],
            Self::EdDsa { x } => vec![
                (CborValue::Int(1), CborValue::Int(1)),
                (CborValue::Int(3), CborValue::Int(-8)),
                (CborValue::Int(-1), CborValue::Int(6)),
                (CborValue::Int(-2), CborValue::Bytes(x.to_vec())),
            ],
            Self::Rs256 { n, e } => vec![
                (CborValue::Int(1), CborValue::Int(3)),
                (CborValue::Int(3), CborValue::Int(-257)),
                (CborValue::Int(-1), CborValue::Bytes(n.clone())),
                (CborValue::Int(-2), CborValue::Bytes(e.clone())),
            ],
        };
        encode_cbor(&CborValue::Map(entries)).expect("COSE key map encodes deterministically")
    }

    fn to_spki_der(&self) -> Vec<u8> {
        match self {
            Self::Es256 { x, y } => {
                let mut out = Vec::with_capacity(P256_SPKI_PREFIX.len() + 65);
                out.extend_from_slice(P256_SPKI_PREFIX);
                out.push(0x04);
                out.extend_from_slice(x);
                out.extend_from_slice(y);
                out
            }
            Self::EdDsa { x } => {
                let mut out = Vec::with_capacity(ED25519_SPKI_PREFIX.len() + 32);
                out.extend_from_slice(ED25519_SPKI_PREFIX);
                out.extend_from_slice(x);
                out
            }
            Self::Rs256 { n, e } => {
                let mut rsa_pub_seq = Vec::new();
                der_write_uint(&mut rsa_pub_seq, n);
                der_write_uint(&mut rsa_pub_seq, e);
                let rsa_pub = der_wrap(0x30, &rsa_pub_seq);

                let mut bit_string_inner = Vec::with_capacity(1 + rsa_pub.len());
                bit_string_inner.push(0x00);
                bit_string_inner.extend_from_slice(&rsa_pub);
                let bit_string = der_wrap(0x03, &bit_string_inner);

                let mut alg_inner = Vec::new();
                alg_inner.extend_from_slice(&der_wrap(0x06, OID_RSA_ENCRYPTION));
                alg_inner.extend_from_slice(&[0x05, 0x00]); // NULL
                let alg_seq = der_wrap(0x30, &alg_inner);

                let mut spki_inner = Vec::with_capacity(alg_seq.len() + bit_string.len());
                spki_inner.extend_from_slice(&alg_seq);
                spki_inner.extend_from_slice(&bit_string);
                der_wrap(0x30, &spki_inner)
            }
        }
    }

    fn verify_signature(&self, signed_data: &[u8], signature: &[u8]) -> Result<()> {
        match self {
            Self::Es256 { x, y } => {
                let mut sec1 = [0u8; 65];
                sec1[0] = 0x04;
                sec1[1..33].copy_from_slice(x);
                sec1[33..65].copy_from_slice(y);
                let vk = P256VerifyingKey::from_sec1_bytes(&sec1)
                    .map_err(|_| Error::BadSignature("passkey ES256 public key"))?;
                let der_sig = DerSignature::from_bytes(signature)
                    .map_err(|_| Error::BadSignature("passkey ES256 signature DER"))?;
                vk.verify(signed_data, &der_sig)
                    .map_err(|_| Error::BadSignature("passkey ES256 assertion"))?;
                // Cross-check with ring's ASN.1 verifier for strict canonical DER checks.
                UnparsedPublicKey::new(&ECDSA_P256_SHA256_ASN1, &sec1)
                    .verify(signed_data, signature)
                    .map_err(|_| Error::BadSignature("passkey ES256 assertion"))
            }
            Self::EdDsa { x } => UnparsedPublicKey::new(&ED25519, x)
                .verify(signed_data, signature)
                .map_err(|_| Error::BadSignature("passkey EdDSA assertion")),
            Self::Rs256 { n, e } => RsaPublicKeyComponents { n, e }
                .verify(&RSA_PKCS1_2048_8192_SHA256, signed_data, signature)
                .map_err(|_| Error::BadSignature("passkey RS256 assertion")),
        }
    }
}

fn parse_cose_public_key(cose_bytes: &[u8]) -> Result<ParsedCosePublicKey> {
    let CborValue::Map(entries) = decode_canonical_cbor(cose_bytes)? else {
        return Err(Error::malformed("COSE_Key", "expected CBOR map"));
    };
    let find_int = |key: i128| -> Result<i64> {
        entries
            .iter()
            .find_map(|(k, v)| match (k, v) {
                (CborValue::Int(ki), CborValue::Int(vi)) if *ki == key => i64::try_from(*vi).ok(),
                _ => None,
            })
            .ok_or_else(|| Error::malformed("COSE_Key", format!("missing integer field {key}")))
    };
    let find_bytes = |key: i128| -> Result<&[u8]> {
        entries
            .iter()
            .find_map(|(k, v)| match (k, v) {
                (CborValue::Int(ki), CborValue::Bytes(b)) if *ki == key => Some(b.as_slice()),
                _ => None,
            })
            .ok_or_else(|| Error::malformed("COSE_Key", format!("missing byte field {key}")))
    };

    let kty = find_int(1)?;
    let alg = find_int(3)?;
    match (kty, alg) {
        (2, -7) => {
            if find_int(-1)? != 1 {
                return Err(Error::malformed(
                    "COSE_Key",
                    "ES256 key must use curve P-256 (1)",
                ));
            }
            let x: [u8; 32] = find_bytes(-2)?
                .try_into()
                .map_err(|_| Error::malformed("COSE_Key", "ES256 x must be 32 bytes"))?;
            let y: [u8; 32] = find_bytes(-3)?
                .try_into()
                .map_err(|_| Error::malformed("COSE_Key", "ES256 y must be 32 bytes"))?;
            let mut sec1 = [0u8; 65];
            sec1[0] = 0x04;
            sec1[1..33].copy_from_slice(&x);
            sec1[33..65].copy_from_slice(&y);
            P256VerifyingKey::from_sec1_bytes(&sec1)
                .map_err(|_| Error::malformed("COSE_Key", "invalid P-256 curve point"))?;
            Ok(ParsedCosePublicKey::Es256 { x, y })
        }
        (1, -8) => {
            if find_int(-1)? != 6 {
                return Err(Error::malformed(
                    "COSE_Key",
                    "EdDSA key must use curve Ed25519 (6)",
                ));
            }
            let x: [u8; 32] = find_bytes(-2)?
                .try_into()
                .map_err(|_| Error::malformed("COSE_Key", "Ed25519 x must be 32 bytes"))?;
            Ok(ParsedCosePublicKey::EdDsa { x })
        }
        (3, -257) => {
            let n = find_bytes(-1)?;
            let e = find_bytes(-2)?;
            if n.len() < 256 || n[0] == 0 || e.is_empty() || e[0] == 0 {
                return Err(Error::malformed(
                    "COSE_Key",
                    "invalid RSA modulus or exponent",
                ));
            }
            Ok(ParsedCosePublicKey::Rs256 {
                n: n.to_vec(),
                e: e.to_vec(),
            })
        }
        _ => Err(Error::Protocol(format!(
            "unsupported COSE key type/alg ({kty}, {alg})"
        ))),
    }
}

// ── Minimal ASN.1 DER Helpers (for PKCS#8 / SPKI / PKCS#1) ───────────────────

struct DerReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> DerReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn is_end(&self) -> bool {
        self.pos >= self.data.len()
    }

    fn peek_tag(&self) -> Option<u8> {
        self.data.get(self.pos).copied()
    }

    fn read_tlv(&mut self, expected_tag: u8) -> Result<&'a [u8]> {
        let (tag, content) = self.read_any_tlv()?;
        if tag != expected_tag {
            return Err(Error::malformed(
                "DER",
                format!("expected tag 0x{expected_tag:02x}, got 0x{tag:02x}"),
            ));
        }
        Ok(content)
    }

    fn read_any_tlv(&mut self) -> Result<(u8, &'a [u8])> {
        let tag = *self
            .data
            .get(self.pos)
            .ok_or_else(|| Error::malformed("DER", "unexpected EOF reading tag"))?;
        self.pos += 1;
        let len_first = *self
            .data
            .get(self.pos)
            .ok_or_else(|| Error::malformed("DER", "unexpected EOF reading length"))?;
        self.pos += 1;
        let len = if len_first < 0x80 {
            usize::from(len_first)
        } else {
            let num_octets = usize::from(len_first & 0x7f);
            if num_octets == 0 || num_octets > 4 {
                return Err(Error::malformed("DER", "invalid length encoding"));
            }
            let end = self
                .pos
                .checked_add(num_octets)
                .filter(|&e| e <= self.data.len())
                .ok_or_else(|| Error::malformed("DER", "truncated length"))?;
            let octets = &self.data[self.pos..end];
            if octets[0] == 0 {
                return Err(Error::malformed("DER", "non-canonical length"));
            }
            self.pos = end;
            let mut acc = 0usize;
            for &b in octets {
                acc = (acc << 8) | usize::from(b);
            }
            if acc < 0x80 {
                return Err(Error::malformed("DER", "non-canonical long-form length"));
            }
            acc
        };
        let end = self
            .pos
            .checked_add(len)
            .filter(|&e| e <= self.data.len())
            .ok_or_else(|| Error::malformed("DER", "truncated TLV payload"))?;
        let slice = &self.data[self.pos..end];
        self.pos = end;
        Ok((tag, slice))
    }
}

fn der_write_len(len: usize, out: &mut Vec<u8>) {
    if len < 0x80 {
        out.push(u8::try_from(len).expect("len < 128"));
    } else {
        let be = len.to_be_bytes();
        let first = be.iter().position(|&b| b != 0).unwrap_or(be.len() - 1);
        let slice = &be[first..];
        out.push(0x80 | u8::try_from(slice.len()).expect("len octets <= 8"));
        out.extend_from_slice(slice);
    }
}

fn der_wrap(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(content.len() + 6);
    out.push(tag);
    der_write_len(content.len(), &mut out);
    out.extend_from_slice(content);
    out
}

fn der_write_uint(out: &mut Vec<u8>, bytes_be: &[u8]) {
    let trimmed = match bytes_be.iter().position(|&b| b != 0) {
        Some(idx) => &bytes_be[idx..],
        None => &[0u8][..],
    };
    let mut payload = Vec::with_capacity(trimmed.len() + 1);
    if trimmed[0] & 0x80 != 0 {
        payload.push(0x00);
    }
    payload.extend_from_slice(trimmed);
    out.extend_from_slice(&der_wrap(0x02, &payload));
}

fn encode_ed25519_pkcs8_v2(seed: &[u8; 32], pub_key: &[u8; 32]) -> Zeroizing<Vec<u8>> {
    let mut out = Zeroizing::new(Vec::with_capacity(83));
    out.extend_from_slice(ED25519_PKCS8_V2_PREFIX);
    out.extend_from_slice(seed);
    out.extend_from_slice(ED25519_PKCS8_V2_MID);
    out.extend_from_slice(pub_key);
    out
}

fn encode_p256_pkcs8_v1(scalar: &[u8; 32], sec1_uncompressed: &[u8; 65]) -> Zeroizing<Vec<u8>> {
    let mut out = Zeroizing::new(Vec::with_capacity(138));
    out.extend_from_slice(P256_PKCS8_V1_PREFIX);
    out.extend_from_slice(scalar);
    out.extend_from_slice(P256_PKCS8_V1_MID);
    out.extend_from_slice(sec1_uncompressed);
    out
}

fn encode_rsa_pkcs8_v1(pkcs1_der: &[u8]) -> Zeroizing<Vec<u8>> {
    let mut alg_inner = Vec::new();
    alg_inner.extend_from_slice(&der_wrap(0x06, OID_RSA_ENCRYPTION));
    alg_inner.extend_from_slice(&[0x05, 0x00]);
    let alg_seq = der_wrap(0x30, &alg_inner);
    let priv_octet = der_wrap(0x04, pkcs1_der);

    let mut p8_inner = Zeroizing::new(Vec::with_capacity(3 + alg_seq.len() + priv_octet.len()));
    p8_inner.extend_from_slice(&[0x02, 0x01, 0x00]);
    p8_inner.extend_from_slice(&alg_seq);
    p8_inner.extend_from_slice(&priv_octet);
    Zeroizing::new(der_wrap(0x30, &p8_inner))
}

struct ParsedPrivateKey {
    algorithm: PasskeyAlgorithm,
    pkcs8_der: Zeroizing<Vec<u8>>,
    public_key_cose: Vec<u8>,
}

fn parse_p256_ec_private_key(
    ec_priv_der: &[u8],
    outer_pub: Option<&[u8]>,
) -> Result<ParsedPrivateKey> {
    let mut seq = DerReader::new(DerReader::new(ec_priv_der).read_tlv(0x30)?);
    let ver = seq.read_tlv(0x02)?;
    if ver != [1] {
        return Err(Error::malformed("ECPrivateKey", "unsupported version"));
    }
    let scalar_raw = seq.read_tlv(0x04)?;
    if scalar_raw.is_empty() || scalar_raw.len() > 32 {
        return Err(Error::malformed(
            "ECPrivateKey",
            "invalid P-256 scalar length",
        ));
    }
    let mut scalar = Zeroizing::new([0u8; 32]);
    scalar[32 - scalar_raw.len()..].copy_from_slice(scalar_raw);

    let mut embedded_pub: Option<&[u8]> = None;
    while !seq.is_end() {
        let (tag, inner) = seq.read_any_tlv()?;
        if tag == 0xa0 {
            let mut param_r = DerReader::new(inner);
            let oid = param_r.read_tlv(0x06)?;
            if oid != OID_PRIME256V1 || !param_r.is_end() {
                return Err(Error::malformed("ECPrivateKey", "curve is not P-256"));
            }
        } else if tag == 0xa1 {
            let mut pub_r = DerReader::new(inner);
            let bits = pub_r.read_tlv(0x03)?;
            if bits.first() != Some(&0x00) || !pub_r.is_end() {
                return Err(Error::malformed("ECPrivateKey", "invalid public key bits"));
            }
            embedded_pub = Some(&bits[1..]);
        } else {
            return Err(Error::malformed("ECPrivateKey", "unexpected ASN.1 field"));
        }
    }

    let signing = P256SigningKey::from_bytes((&*scalar).into())
        .map_err(|_| Error::malformed("P-256 private key", "scalar out of range"))?;
    let point = signing.verifying_key().to_sec1_point(false);
    let sec1: [u8; 65] = point
        .as_bytes()
        .try_into()
        .map_err(|_| Error::malformed("P-256 public key", "unexpected SEC1 point size"))?;
    if let Some(ep) = embedded_pub
        && ep != sec1
    {
        return Err(Error::malformed(
            "P-256 private key",
            "embedded public key does not match scalar",
        ));
    }
    if let Some(op) = outer_pub
        && op != sec1
    {
        return Err(Error::malformed(
            "P-256 private key",
            "outer public key does not match scalar",
        ));
    }
    let x: [u8; 32] = sec1[1..33].try_into().expect("32 bytes");
    let y: [u8; 32] = sec1[33..65].try_into().expect("32 bytes");
    let cose = ParsedCosePublicKey::Es256 { x, y }.to_cose_cbor();
    let pkcs8 = encode_p256_pkcs8_v1(&scalar, &sec1);
    Ok(ParsedPrivateKey {
        algorithm: PasskeyAlgorithm::Es256,
        pkcs8_der: pkcs8,
        public_key_cose: cose,
    })
}

fn parse_ed25519_pkcs8(pkcs8_der: &[u8]) -> Result<ParsedPrivateKey> {
    let pair = Ed25519KeyPair::from_pkcs8_maybe_unchecked(pkcs8_der)
        .map_err(|_| Error::malformed("Ed25519 PKCS#8", "invalid key"))?;
    let pub_bytes: [u8; 32] = pair
        .public_key()
        .as_ref()
        .try_into()
        .map_err(|_| Error::malformed("Ed25519", "unexpected public key length"))?;

    // Extract the 32-byte seed to re-encode canonically into RFC 8410 v2 DER.
    let mut top = DerReader::new(DerReader::new(pkcs8_der).read_tlv(0x30)?);
    let _ver = top.read_tlv(0x02)?;
    let _alg = top.read_tlv(0x30)?;
    let priv_wrap = top.read_tlv(0x04)?;
    let seed_slice = DerReader::new(priv_wrap).read_tlv(0x04)?;
    let mut seed = Zeroizing::new([0u8; 32]);
    let arr: [u8; 32] = seed_slice
        .try_into()
        .map_err(|_| Error::malformed("Ed25519 PKCS#8", "seed must be 32 bytes"))?;
    seed.copy_from_slice(&arr);

    let canonical_pkcs8 = encode_ed25519_pkcs8_v2(&seed, &pub_bytes);
    let cose = ParsedCosePublicKey::EdDsa { x: pub_bytes }.to_cose_cbor();
    Ok(ParsedPrivateKey {
        algorithm: PasskeyAlgorithm::EdDsa,
        pkcs8_der: canonical_pkcs8,
        public_key_cose: cose,
    })
}

fn parse_rsa_key(pkcs1_or_pkcs8_der: &[u8], is_pkcs8: bool) -> Result<ParsedPrivateKey> {
    let (pair, pkcs8) = if is_pkcs8 {
        let mut top = DerReader::new(DerReader::new(pkcs1_or_pkcs8_der).read_tlv(0x30)?);
        let ver = top.read_tlv(0x02)?;
        if ver != [0] && ver != [1] {
            return Err(Error::malformed("RSA PKCS#8", "unsupported version"));
        }
        let _alg = top.read_tlv(0x30)?;
        let pkcs1 = top.read_tlv(0x04)?;
        let pair = RsaKeyPair::from_der(pkcs1)
            .map_err(|_| Error::malformed("RSA PKCS#8", "invalid RSA key"))?;
        (pair, encode_rsa_pkcs8_v1(pkcs1))
    } else {
        let pair = RsaKeyPair::from_der(pkcs1_or_pkcs8_der)
            .map_err(|_| Error::malformed("RSA PKCS#1", "invalid RSA key"))?;
        (pair, encode_rsa_pkcs8_v1(pkcs1_or_pkcs8_der))
    };

    let comps = RsaPublicKeyComponents::<Vec<u8>>::from(pair.public());
    let cose = ParsedCosePublicKey::Rs256 {
        n: comps.n,
        e: comps.e,
    }
    .to_cose_cbor();
    Ok(ParsedPrivateKey {
        algorithm: PasskeyAlgorithm::Rs256,
        pkcs8_der: pkcs8,
        public_key_cose: cose,
    })
}

fn decode_pem_if_present(raw: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    let text = std::str::from_utf8(raw).ok()?.trim();
    if !text.starts_with("-----BEGIN ") {
        return None;
    }
    let body: Zeroizing<String> = Zeroizing::new(
        text.lines()
            .filter(|l| !l.starts_with("-----"))
            .map(str::trim)
            .collect(),
    );
    base64::engine::general_purpose::STANDARD
        .decode(body.as_bytes())
        .ok()
        .map(Zeroizing::new)
}

fn parse_raw_32_private_key(
    expected_alg: Option<PasskeyAlgorithm>,
    key_bytes: &[u8],
) -> Result<ParsedPrivateKey> {
    match expected_alg {
        Some(PasskeyAlgorithm::Es256) => {
            let mut scalar = Zeroizing::new([0u8; 32]);
            scalar.copy_from_slice(key_bytes);
            let signing = P256SigningKey::from_bytes((&*scalar).into())
                .map_err(|_| Error::malformed("P-256 raw key", "scalar out of range"))?;
            let point = signing.verifying_key().to_sec1_point(false);
            let sec1: [u8; 65] = point
                .as_bytes()
                .try_into()
                .map_err(|_| Error::malformed("P-256", "unexpected SEC1 length"))?;
            let x: [u8; 32] = sec1[1..33].try_into().expect("32 bytes");
            let y: [u8; 32] = sec1[33..65].try_into().expect("32 bytes");
            Ok(ParsedPrivateKey {
                algorithm: PasskeyAlgorithm::Es256,
                pkcs8_der: encode_p256_pkcs8_v1(&scalar, &sec1),
                public_key_cose: ParsedCosePublicKey::Es256 { x, y }.to_cose_cbor(),
            })
        }
        Some(PasskeyAlgorithm::EdDsa) => {
            let mut seed = Zeroizing::new([0u8; 32]);
            seed.copy_from_slice(key_bytes);
            let pair = Ed25519KeyPair::from_seed_unchecked(&*seed)
                .map_err(|_| Error::malformed("Ed25519 seed", "invalid seed"))?;
            let pub_bytes: [u8; 32] = pair
                .public_key()
                .as_ref()
                .try_into()
                .map_err(|_| Error::malformed("Ed25519", "unexpected public key length"))?;
            Ok(ParsedPrivateKey {
                algorithm: PasskeyAlgorithm::EdDsa,
                pkcs8_der: encode_ed25519_pkcs8_v2(&seed, &pub_bytes),
                public_key_cose: ParsedCosePublicKey::EdDsa { x: pub_bytes }.to_cose_cbor(),
            })
        }
        _ => Err(Error::malformed(
            "passkey private key",
            "32-byte raw key requires ES256 or EdDSA algorithm",
        )),
    }
}

fn parse_p256_pkcs8_body(top: &mut DerReader<'_>) -> Result<ParsedPrivateKey> {
    let ec_priv = top.read_tlv(0x04)?;
    let mut outer_pub = None;
    while !top.is_end() {
        let (tag, content) = top.read_any_tlv()?;
        if tag == 0x81 {
            if content.first() != Some(&0x00) {
                return Err(Error::malformed("PKCS#8", "invalid outer public key"));
            }
            outer_pub = Some(&content[1..]);
        } else if tag == 0xa1 {
            let bits = DerReader::new(content).read_tlv(0x03)?;
            if bits.first() != Some(&0x00) {
                return Err(Error::malformed("PKCS#8", "invalid outer public key"));
            }
            outer_pub = Some(&bits[1..]);
        }
    }
    parse_p256_ec_private_key(ec_priv, outer_pub)
}

fn normalize_private_key(
    expected_alg: Option<PasskeyAlgorithm>,
    raw_bytes: &[u8],
) -> Result<ParsedPrivateKey> {
    let decoded_pem = decode_pem_if_present(raw_bytes);
    let key_bytes = decoded_pem.as_deref().map_or(raw_bytes, Vec::as_slice);

    if key_bytes.len() == 32 {
        return parse_raw_32_private_key(expected_alg, key_bytes);
    }

    // Parse PKCS#8 PrivateKeyInfo / OneAsymmetricKey.
    let mut top = DerReader::new(DerReader::new(key_bytes).read_tlv(0x30)?);
    let version = top.read_tlv(0x02)?;
    if version == [0] || version == [1] {
        if top.peek_tag() == Some(0x30) {
            let alg_seq_bytes = top.read_tlv(0x30)?;
            let mut alg_r = DerReader::new(alg_seq_bytes);
            let oid = alg_r.read_tlv(0x06)?;
            let parsed = if oid == OID_EC_PUBLIC_KEY {
                let curve_oid = alg_r.read_tlv(0x06)?;
                if curve_oid != OID_PRIME256V1 || !alg_r.is_end() {
                    return Err(Error::malformed(
                        "PKCS#8 EC",
                        "only NIST P-256 is supported",
                    ));
                }
                parse_p256_pkcs8_body(&mut top)?
            } else if oid == OID_ED25519 {
                parse_ed25519_pkcs8(key_bytes)?
            } else if oid == OID_RSA_ENCRYPTION {
                parse_rsa_key(key_bytes, true)?
            } else {
                return Err(Error::Protocol("unsupported PKCS#8 key algorithm".into()));
            };
            if let Some(exp) = expected_alg
                && parsed.algorithm != exp
            {
                return Err(Error::Protocol(format!(
                    "expected {} private key, got {}",
                    exp, parsed.algorithm
                )));
            }
            return Ok(parsed);
        } else if version == [1] && expected_alg == Some(PasskeyAlgorithm::Es256) {
            // Bare SEC1 ECPrivateKey fallback.
            return parse_p256_ec_private_key(key_bytes, None);
        }
    }

    if expected_alg == Some(PasskeyAlgorithm::Rs256) {
        return parse_rsa_key(key_bytes, false);
    }
    Err(Error::malformed(
        "passkey private key",
        "unrecognized PKCS#8 DER key",
    ))
}

fn generate_key_pair(algorithm: PasskeyAlgorithm) -> Result<ParsedPrivateKey> {
    match algorithm {
        PasskeyAlgorithm::Es256 => {
            let signing = P256SigningKey::generate();
            let scalar = Zeroizing::new(<[u8; 32]>::from(signing.to_bytes()));
            let point = signing.verifying_key().to_sec1_point(false);
            let sec1: [u8; 65] = point
                .as_bytes()
                .try_into()
                .map_err(|_| Error::malformed("P-256", "unexpected SEC1 point length"))?;
            let x: [u8; 32] = sec1[1..33].try_into().expect("32 bytes");
            let y: [u8; 32] = sec1[33..65].try_into().expect("32 bytes");
            Ok(ParsedPrivateKey {
                algorithm: PasskeyAlgorithm::Es256,
                pkcs8_der: encode_p256_pkcs8_v1(&scalar, &sec1),
                public_key_cose: ParsedCosePublicKey::Es256 { x, y }.to_cose_cbor(),
            })
        }
        PasskeyAlgorithm::EdDsa => {
            let seed = Zeroizing::new(random::<32>());
            let pair = Ed25519KeyPair::from_seed_unchecked(&*seed)
                .map_err(|_| Error::Protocol("Ed25519 key generation failed".into()))?;
            let pub_bytes: [u8; 32] = pair
                .public_key()
                .as_ref()
                .try_into()
                .map_err(|_| Error::Protocol("Ed25519 public key length mismatch".into()))?;
            Ok(ParsedPrivateKey {
                algorithm: PasskeyAlgorithm::EdDsa,
                pkcs8_der: encode_ed25519_pkcs8_v2(&seed, &pub_bytes),
                public_key_cose: ParsedCosePublicKey::EdDsa { x: pub_bytes }.to_cose_cbor(),
            })
        }
        PasskeyAlgorithm::Rs256 => Err(Error::Protocol(
            "RS256 key generation is not supported; use ES256 or EdDSA".into(),
        )),
    }
}

fn sign_with_credential(cred: &PasskeyCredential, signed_data: &[u8]) -> Result<Vec<u8>> {
    let parsed = normalize_private_key(Some(cred.algorithm), cred.private_key.as_slice())?;
    if parsed.public_key_cose != cred.public_key_cose.as_slice() {
        return Err(Error::Protocol(
            "credential public_key_cose does not match private_key".into(),
        ));
    }
    match cred.algorithm {
        PasskeyAlgorithm::Es256 => {
            let mut top = DerReader::new(DerReader::new(&parsed.pkcs8_der).read_tlv(0x30)?);
            let _ver = top.read_tlv(0x02)?;
            let _alg = top.read_tlv(0x30)?;
            let ec_priv = top.read_tlv(0x04)?;
            let mut ec_seq = DerReader::new(DerReader::new(ec_priv).read_tlv(0x30)?);
            let _ec_ver = ec_seq.read_tlv(0x02)?;
            let scalar_raw = ec_seq.read_tlv(0x04)?;
            let mut scalar = Zeroizing::new([0u8; 32]);
            scalar[32 - scalar_raw.len()..].copy_from_slice(scalar_raw);
            let signing = P256SigningKey::from_bytes((&*scalar).into())
                .map_err(|_| Error::Protocol("invalid P-256 scalar".into()))?;
            let sig: p256::ecdsa::Signature = signing.sign(signed_data);
            Ok(sig.to_der().as_bytes().to_vec())
        }
        PasskeyAlgorithm::EdDsa => {
            let pair = Ed25519KeyPair::from_pkcs8(&parsed.pkcs8_der)
                .map_err(|_| Error::Protocol("invalid Ed25519 PKCS#8 key".into()))?;
            Ok(pair.sign(signed_data).as_ref().to_vec())
        }
        PasskeyAlgorithm::Rs256 => {
            let pair = RsaKeyPair::from_pkcs8(&parsed.pkcs8_der)
                .map_err(|_| Error::Protocol("invalid RSA PKCS#8 key".into()))?;
            let mut sig = vec![0u8; pair.public().modulus_len()];
            pair.sign(
                &RSA_PKCS1_SHA256,
                &SystemRandom::new(),
                signed_data,
                &mut sig,
            )
            .map_err(|_| Error::Protocol("RSA signing failed".into()))?;
            Ok(sig)
        }
    }
}

// ── W3C WebAuthn Level 3 Sans-IO Create & Get ────────────────────────────────

#[derive(Clone, Copy)]
enum BackupState {
    LocalOnly,
    Eligible,
    BackedUp,
}

impl BackupState {
    fn from_flags(backup_eligible: bool, backed_up: bool) -> Result<Self> {
        validate_backup_flags(backup_eligible, backed_up)?;
        Ok(match (backup_eligible, backed_up) {
            (false, false) => Self::LocalOnly,
            (true, false) => Self::Eligible,
            (true, true) => Self::BackedUp,
            (false, true) => unreachable!("validated above"),
        })
    }

    const fn flag_bits(self) -> u8 {
        match self {
            Self::LocalOnly => 0,
            Self::Eligible => FLAG_BE,
            Self::BackedUp => FLAG_BE | FLAG_BS,
        }
    }
}

fn build_auth_data_header(
    rp_id: &str,
    user_verified: bool,
    backup: BackupState,
    attested_credential_data: bool,
    sign_count: u32,
) -> Vec<u8> {
    let mut flags = FLAG_UP | backup.flag_bits();
    if user_verified {
        flags |= FLAG_UV;
    }
    if attested_credential_data {
        flags |= FLAG_AT;
    }
    let mut out = Vec::with_capacity(37);
    out.extend_from_slice(&sha256(rp_id.as_bytes()));
    out.push(flags);
    out.extend_from_slice(&sign_count.to_be_bytes());
    out
}

fn serialize_client_data_json(
    ty: &str,
    challenge: &[u8],
    origin: &str,
    cross_origin: bool,
) -> Result<String> {
    if challenge.is_empty() {
        return Err(Error::malformed("challenge", "must not be empty"));
    }
    let data = ClientDataJson {
        ty: ty.to_owned(),
        challenge: b64(challenge),
        origin: origin.to_owned(),
        cross_origin,
    };
    serde_json::to_string(&data).map_err(|e| Error::malformed("clientDataJSON", e))
}

fn select_create_algorithm(params: &[i64]) -> Result<PasskeyAlgorithm> {
    for &id in params {
        if id == PasskeyAlgorithm::Es256.cose_id() {
            return Ok(PasskeyAlgorithm::Es256);
        }
        if id == PasskeyAlgorithm::EdDsa.cose_id() {
            return Ok(PasskeyAlgorithm::EdDsa);
        }
    }
    Err(Error::Protocol(
        "pubKeyCredParams contains no supported passkey algorithm (ES256 or EdDSA)".into(),
    ))
}

/// Creates a new W3C `WebAuthn` Level 3 passkey credential and attestation response without IO.
///
/// Enforces `validate_rp_and_origin`, checks `excludeCredentials` against
/// `existing_credential_ids`, selects the first supported algorithm (`ES256` or `EdDSA`)
/// from `pubKeyCredParams`, builds deterministic canonical CTAP2 CBOR `attestationObject`
/// (`fmt: "none"`, `BE=1, BS=1, UP=1, UV=req.user_verified, AT=1`, `signCount=0`),
/// and returns `clientDataJSON` with `authenticatorAttachment = "platform"`.
pub fn create_credential(req: &PasskeyCreateRequest, now: u64) -> Result<PasskeyCreateResponse> {
    validate_rp_and_origin(&req.rp_id, &req.origin)?;
    let rp_id = validate_rp_id_allow_localhost(&req.rp_id, true)?;
    if req.user_handle.as_slice().is_empty()
        || req.user_handle.as_slice().len() > MAX_USER_HANDLE_LEN
    {
        return Err(Error::malformed("userHandle", "must be 1..=64 bytes"));
    }
    if req.user_name.trim().is_empty() {
        return Err(Error::malformed("userName", "must not be empty"));
    }
    for existing in &req.existing_credential_ids {
        if req
            .exclude_credentials
            .iter()
            .any(|excl| excl.as_slice() == existing.as_slice())
        {
            return Err(Error::Protocol(
                "matching credential already exists in excludeCredentials".into(),
            ));
        }
    }
    let algorithm = select_create_algorithm(&req.pub_key_cred_params)?;
    let client_data_json = serialize_client_data_json(
        "webauthn.create",
        req.challenge.as_slice(),
        &req.origin,
        req.cross_origin,
    )?;

    let cred_id = loop {
        let candidate = random::<32>();
        if !req
            .exclude_credentials
            .iter()
            .any(|excl| excl.as_slice() == candidate.as_slice())
        {
            break Bytes(candidate.to_vec());
        }
    };

    let key = generate_key_pair(algorithm)?;
    let mut auth_data =
        build_auth_data_header(&rp_id, req.user_verified, BackupState::BackedUp, true, 0);
    auth_data.extend_from_slice(&DERN_AAGUID);
    let id_len = u16::try_from(cred_id.as_slice().len())
        .map_err(|_| Error::malformed("credentialId", "length exceeds u16"))?;
    auth_data.extend_from_slice(&id_len.to_be_bytes());
    auth_data.extend_from_slice(cred_id.as_slice());
    auth_data.extend_from_slice(&key.public_key_cose);

    let attestation_object = encode_cbor(&CborValue::Map(vec![
        (
            CborValue::Text("fmt".into()),
            CborValue::Text("none".into()),
        ),
        (
            CborValue::Text("attStmt".into()),
            CborValue::Map(Vec::new()),
        ),
        (
            CborValue::Text("authData".into()),
            CborValue::Bytes(auth_data.clone()),
        ),
    ]))?;

    let credential = PasskeyCredential {
        rp_id,
        rp_name: normalize_opt(req.rp_name.as_deref()),
        credential_id: cred_id.clone(),
        user_handle: req.user_handle.clone(),
        user_name: req.user_name.clone(),
        user_display_name: normalize_opt(req.user_display_name.as_deref()),
        algorithm,
        private_key: Bytes(key.pkcs8_der.to_vec()),
        public_key_cose: Bytes(key.public_key_cose.clone()),
        sign_count: 0,
        created_at: now,
        updated_at: now,
        backup_eligible: true,
        backed_up: true,
    };
    let public_key_spki = credential.public_key_spki()?;

    Ok(PasskeyCreateResponse {
        credential,
        credential_id: cred_id,
        attestation_object: Bytes(attestation_object),
        authenticator_data: Bytes(auth_data),
        client_data_json,
        public_key_cose: Bytes(key.public_key_cose),
        public_key_spki,
        algorithm: algorithm.cose_id(),
        authenticator_attachment: "platform".to_owned(),
        transports: vec!["internal".to_owned(), "hybrid".to_owned()],
    })
}

/// Signs a W3C `WebAuthn` Level 3 assertion for `cred` against `req` without IO.
///
/// Validates `rp_id` and `origin`, verifies `cred.rp_id == req.rp_id`, honors
/// `allowCredentials`, constructs `authenticatorData` (`UP=1`, `UV=req.user_verified`,
/// `BE=cred.backup_eligible`, `BS=cred.backed_up`, `signCount`), and signs
/// `authData || clientDataHash` using zeroized buffers.
pub fn get_assertion(
    cred: &PasskeyCredential,
    req: &PasskeyGetRequest,
) -> Result<PasskeyAssertionResponse> {
    validate_rp_and_origin(&req.rp_id, &req.origin)?;
    let rp_id = validate_rp_id_allow_localhost(&req.rp_id, true)?;
    if !cred.rp_id.eq_ignore_ascii_case(&rp_id) {
        return Err(Error::NotAuthorized(format!(
            "credential belongs to rpId {:?}, not {rp_id:?}",
            cred.rp_id
        )));
    }
    if !req.allow_credentials.is_empty()
        && !req
            .allow_credentials
            .iter()
            .any(|id| id.as_slice() == cred.credential_id.as_slice())
    {
        return Err(Error::NotFound(
            "credential is not listed in allowCredentials".into(),
        ));
    }

    let (client_data_json, client_data_hash) = if let Some(hash) = req.client_data_hash {
        (String::new(), hash)
    } else {
        let json = serialize_client_data_json(
            "webauthn.get",
            req.challenge.as_slice(),
            &req.origin,
            req.cross_origin,
        )?;
        let hash = sha256(json.as_bytes());
        (json, hash)
    };

    let backup = BackupState::from_flags(cred.backup_eligible, cred.backed_up)?;
    let auth_data =
        build_auth_data_header(&rp_id, req.user_verified, backup, false, cred.sign_count);

    let mut signed_data = Zeroizing::new(Vec::with_capacity(auth_data.len() + 32));
    signed_data.extend_from_slice(&auth_data);
    signed_data.extend_from_slice(&client_data_hash);

    let signature = sign_with_credential(cred, &signed_data)?;
    Ok(PasskeyAssertionResponse {
        credential_id: cred.credential_id.clone(),
        rp_id,
        user_handle: cred.user_handle.clone(),
        authenticator_data: Bytes(auth_data),
        client_data_json,
        client_data_hash,
        signature: Bytes(signature),
        authenticator_attachment: "platform".to_owned(),
    })
}

/// Verifies a raw `WebAuthn` assertion signature against `public_key_cose`.
pub fn verify_assertion(
    public_key_cose: &[u8],
    expected_rp_id: &str,
    authenticator_data: &[u8],
    client_data_hash: &[u8; 32],
    signature: &[u8],
) -> Result<()> {
    if authenticator_data.len() < 37 {
        return Err(Error::malformed(
            "authenticatorData",
            "must be at least 37 bytes",
        ));
    }
    let expected_hash = sha256(expected_rp_id.to_ascii_lowercase().as_bytes());
    if authenticator_data[..32] != expected_hash {
        return Err(Error::BadSignature(
            "rpIdHash mismatch in authenticatorData",
        ));
    }
    let flags = authenticator_data[32];
    if flags & FLAG_UP == 0 {
        return Err(Error::BadSignature("UP flag not set in authenticatorData"));
    }
    if flags & FLAG_BS != 0 && flags & FLAG_BE == 0 {
        return Err(Error::Protocol(
            "BS flag set without BE flag in authenticatorData".into(),
        ));
    }

    let cose = parse_cose_public_key(public_key_cose)?;
    let mut signed_data = Vec::with_capacity(authenticator_data.len() + 32);
    signed_data.extend_from_slice(authenticator_data);
    signed_data.extend_from_slice(client_data_hash);
    cose.verify_signature(&signed_data, signature)
}

/// Verifies a full [`PasskeyAssertionResponse`] including `clientDataJSON`,
/// `rpId`, `origin`, `challenge`, and the cryptographic signature.
pub fn verify_assertion_response(
    public_key_cose: &[u8],
    expected_rp_id: &str,
    expected_origin: &str,
    expected_challenge: &[u8],
    resp: &PasskeyAssertionResponse,
) -> Result<()> {
    validate_rp_and_origin(expected_rp_id, expected_origin)?;
    let client_data: ClientDataJson = serde_json::from_str(&resp.client_data_json)
        .map_err(|e| Error::malformed("clientDataJSON", e))?;
    if client_data.ty != "webauthn.get" {
        return Err(Error::BadSignature(
            "clientDataJSON type is not webauthn.get",
        ));
    }
    if client_data.origin != expected_origin {
        return Err(Error::BadSignature("clientDataJSON origin mismatch"));
    }
    let challenge = unb64(&client_data.challenge)?;
    if challenge != expected_challenge {
        return Err(Error::BadSignature("clientDataJSON challenge mismatch"));
    }
    if sha256(resp.client_data_json.as_bytes()) != resp.client_data_hash {
        return Err(Error::BadSignature("clientDataHash mismatch"));
    }
    verify_assertion(
        public_key_cose,
        expected_rp_id,
        resp.authenticator_data.as_slice(),
        &resp.client_data_hash,
        resp.signature.as_slice(),
    )
}

/// Parses and validates a `WebAuthn` `attestationObject` (`fmt`, `attStmt`, `authData`,
/// `rpIdHash`, `AT` flag, `aaguid`, `credentialId`, and canonical `COSE_Key`).
pub fn verify_attestation_object(
    attestation_object: &[u8],
    expected_rp_id: &str,
) -> Result<ParsedAttestation> {
    let CborValue::Map(entries) = decode_canonical_cbor(attestation_object)? else {
        return Err(Error::malformed("attestationObject", "expected CBOR map"));
    };
    let fmt = entries
        .iter()
        .find_map(|(k, v)| match (k, v) {
            (CborValue::Text(ks), CborValue::Text(vs)) if ks == "fmt" => Some(vs.clone()),
            _ => None,
        })
        .ok_or_else(|| Error::malformed("attestationObject", "missing fmt"))?;
    let att_stmt_empty = entries.iter().any(|(k, v)| {
        matches!((k, v), (CborValue::Text(ks), CborValue::Map(m)) if ks == "attStmt" && m.is_empty())
    });
    if fmt == "none" && !att_stmt_empty {
        return Err(Error::malformed(
            "attestationObject",
            "none attestation requires empty attStmt map",
        ));
    }
    let auth_data = entries
        .iter()
        .find_map(|(k, v)| match (k, v) {
            (CborValue::Text(ks), CborValue::Bytes(b)) if ks == "authData" => Some(b.as_slice()),
            _ => None,
        })
        .ok_or_else(|| Error::malformed("attestationObject", "missing authData"))?;
    if auth_data.len() < 37 + 16 + 2 {
        return Err(Error::malformed(
            "authData",
            "too short for attested credential data",
        ));
    }
    let rp_id_hash: [u8; 32] = auth_data[..32].try_into().expect("32 bytes");
    if rp_id_hash != sha256(expected_rp_id.to_ascii_lowercase().as_bytes()) {
        return Err(Error::malformed("authData", "rpIdHash mismatch"));
    }
    let flags = auth_data[32];
    if flags & FLAG_AT == 0 {
        return Err(Error::malformed(
            "authData",
            "AT flag missing on attestation",
        ));
    }
    if flags & FLAG_BS != 0 && flags & FLAG_BE == 0 {
        return Err(Error::malformed("authData", "BS set without BE"));
    }
    let sign_count = u32::from_be_bytes(auth_data[33..37].try_into().expect("4 bytes"));
    let aaguid: [u8; 16] = auth_data[37..53].try_into().expect("16 bytes");
    let cred_len = usize::from(u16::from_be_bytes(
        auth_data[53..55].try_into().expect("2 bytes"),
    ));
    let cred_end = 55 + cred_len;
    if auth_data.len() <= cred_end {
        return Err(Error::malformed(
            "authData",
            "truncated credentialId or publicKey",
        ));
    }
    let credential_id = Bytes(auth_data[55..cred_end].to_vec());
    let cose_bytes = &auth_data[cred_end..];
    let _ = parse_cose_public_key(cose_bytes)?;
    Ok(ParsedAttestation {
        fmt,
        rp_id_hash,
        flags,
        sign_count,
        aaguid,
        credential_id,
        public_key_cose: Bytes(cose_bytes.to_vec()),
    })
}

// ── #Login Attach/Detach & Shared Rotation Helpers ───────────────────────────

fn passkey_section_from_credential(cred: &PasskeyCredential) -> CustomSection {
    let mut fields = vec![
        CustomField {
            label: "rpId".into(),
            value: cred.rp_id.clone(),
            kind: CustomFieldKind::Text,
        },
        CustomField {
            label: "userName".into(),
            value: cred.user_name.clone(),
            kind: CustomFieldKind::Text,
        },
        CustomField {
            label: "credentialId".into(),
            value: cred.credential_id_b64(),
            kind: CustomFieldKind::Text,
        },
        CustomField {
            label: "algorithm".into(),
            value: cred.algorithm.name().into(),
            kind: CustomFieldKind::Text,
        },
        CustomField {
            label: "privateKey".into(),
            value: b64(cred.private_key.as_slice()),
            kind: CustomFieldKind::Concealed,
        },
        CustomField {
            label: "publicKey".into(),
            value: b64(cred.public_key_cose.as_slice()),
            kind: CustomFieldKind::Text,
        },
        CustomField {
            label: "signCount".into(),
            value: cred.sign_count.to_string(),
            kind: CustomFieldKind::Text,
        },
        CustomField {
            label: "backupEligible".into(),
            value: cred.backup_eligible.to_string(),
            kind: CustomFieldKind::Text,
        },
        CustomField {
            label: "backedUp".into(),
            value: cred.backed_up.to_string(),
            kind: CustomFieldKind::Text,
        },
        CustomField {
            label: "createdAt".into(),
            value: cred.created_at.to_string(),
            kind: CustomFieldKind::Text,
        },
        CustomField {
            label: "updatedAt".into(),
            value: cred.updated_at.to_string(),
            kind: CustomFieldKind::Text,
        },
    ];
    if let Some(rp_name) = normalize_opt(cred.rp_name.as_deref()) {
        fields.push(CustomField {
            label: "rpName".into(),
            value: rp_name,
            kind: CustomFieldKind::Text,
        });
    }
    if let Some(display) = normalize_opt(cred.user_display_name.as_deref()) {
        fields.push(CustomField {
            label: "userDisplayName".into(),
            value: display,
            kind: CustomFieldKind::Text,
        });
    }
    if !cred.user_handle.as_slice().is_empty() {
        fields.push(CustomField {
            label: "userHandle".into(),
            value: b64(cred.user_handle.as_slice()),
            kind: CustomFieldKind::Text,
        });
    }
    CustomSection {
        title: PASSKEY_SECTION_TITLE.into(),
        fields,
    }
}

fn credential_from_section(section: &CustomSection) -> Result<PasskeyCredential> {
    let get = |label: &str| -> Option<&str> {
        section
            .fields
            .iter()
            .find(|f| f.label == label)
            .map(|f| f.value.as_str())
    };
    let req = |label: &str| -> Result<&str> {
        get(label)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| Error::malformed("passkey section", format!("missing {label}")))
    };

    let rp_id = req("rpId")?;
    let user_name = req("userName")?;
    let credential_id = Bytes(unb64(req("credentialId")?)?);
    let user_handle = match get("userHandle") {
        Some(s) if !s.is_empty() => Bytes(unb64(s)?),
        _ => Bytes(Vec::new()),
    };
    let private_key = Zeroizing::new(unb64(req("privateKey")?)?);
    let algorithm = get("algorithm").map(PasskeyAlgorithm::parse).transpose()?;
    let backup_eligible = parse_opt_bool(get("backupEligible"), true)?;
    let backed_up = parse_opt_bool(get("backedUp"), true)?;
    let sign_count = match get("signCount") {
        Some(s) if !s.is_empty() => s
            .parse::<u32>()
            .map_err(|e| Error::malformed("signCount", e))?,
        _ => 0,
    };
    let created_at = match get("createdAt") {
        Some(s) if !s.is_empty() => s
            .parse::<u64>()
            .map_err(|e| Error::malformed("createdAt", e))?,
        _ => 0,
    };
    let updated_at = match get("updatedAt") {
        Some(s) if !s.is_empty() => s
            .parse::<u64>()
            .map_err(|e| Error::malformed("updatedAt", e))?,
        _ => 0,
    };

    let cred = PasskeyCredential::from_import(&PasskeyImport {
        rp_id: rp_id.to_owned(),
        rp_name: get("rpName").map(ToOwned::to_owned),
        credential_id,
        user_handle,
        user_name: user_name.to_owned(),
        user_display_name: get("userDisplayName").map(ToOwned::to_owned),
        algorithm,
        private_key: Bytes(private_key.to_vec()),
        sign_count,
        created_at,
        updated_at,
        backup_eligible,
        backed_up,
    })?;
    if let Some(pub_b64) = get("publicKey").filter(|s| !s.is_empty())
        && unb64(pub_b64)? != cred.public_key_cose.as_slice()
    {
        return Err(Error::malformed(
            "passkey section",
            "publicKey does not match privateKey",
        ));
    }
    Ok(cred)
}

/// Attaches a [`PasskeyCredential`] to an existing user item (typically `#Login`)
/// using a dedicated [`PASSKEY_SECTION_TITLE`] custom section.
pub fn attach_passkey(item: &mut ItemPlaintext, cred: &PasskeyCredential) -> Result<()> {
    if item.kind.is_internal() || item.kind.as_str() == PASSKEY_ITEM_TYPE {
        return Err(Error::Protocol(format!(
            "cannot attach passkey section to {} item",
            item.kind
        )));
    }
    let cred_b64 = cred.credential_id_b64();
    let already_exists = item.sections.iter().any(|sec| {
        sec.title == PASSKEY_SECTION_TITLE
            && sec
                .fields
                .iter()
                .any(|f| f.label == "credentialId" && f.value == cred_b64)
    });
    if already_exists {
        return Err(Error::Protocol(format!(
            "passkey {cred_b64} is already attached to {:?}",
            item.name
        )));
    }
    item.sections.push(passkey_section_from_credential(cred));
    Ok(())
}

/// Detaches a passkey matching `credential_id` from an item's [`PASSKEY_SECTION_TITLE`] sections.
pub fn detach_passkey(
    item: &mut ItemPlaintext,
    credential_id: &[u8],
) -> Result<Option<PasskeyCredential>> {
    if item.kind.is_internal() || item.kind.as_str() == PASSKEY_ITEM_TYPE {
        return Err(Error::Protocol(format!(
            "cannot detach passkey section from {} item",
            item.kind
        )));
    }
    let target = b64(credential_id);
    let idx = item.sections.iter().position(|sec| {
        sec.title == PASSKEY_SECTION_TITLE
            && sec
                .fields
                .iter()
                .any(|f| f.label == "credentialId" && f.value == target)
    });
    match idx {
        Some(i) => {
            let section = item.sections.remove(i);
            let cred = credential_from_section(&section)?;
            Ok(Some(cred))
        }
        None => Ok(None),
    }
}

/// Extracts all passkeys stored on `item` (either a standalone `#Passkey` item or
/// any [`PASSKEY_SECTION_TITLE`] custom sections attached to a `#Login`).
pub fn item_passkeys(item: &ItemPlaintext) -> Result<Vec<PasskeyCredential>> {
    if item.kind.as_str() == PASSKEY_ITEM_TYPE {
        return Ok(vec![PasskeyCredential::from_item_plaintext(item)?]);
    }
    let mut out = Vec::new();
    for sec in &item.sections {
        if sec.title == PASSKEY_SECTION_TITLE {
            out.push(credential_from_section(sec)?);
        }
    }
    Ok(out)
}

/// Replaces an existing passkey on `item` (matched by `credential_id`), preserving other fields.
pub fn replace_passkey(item: &mut ItemPlaintext, cred: &PasskeyCredential) -> Result<()> {
    if item.kind.as_str() == PASSKEY_ITEM_TYPE {
        let existing = PasskeyCredential::from_item_plaintext(item)?;
        if existing.credential_id != cred.credential_id {
            return Err(Error::NotFound(
                "credentialId mismatch on #Passkey item".into(),
            ));
        }
        let mut replacement = cred.to_item_plaintext(Some(&item.name));
        replacement.notes.clone_from(&item.notes);
        replacement.tags.clone_from(&item.tags);
        replacement.favorite = item.favorite;
        replacement.archived = item.archived;
        replacement.needs_rotation = item.needs_rotation;
        replacement.deleted = item.deleted;
        replacement.deleted_at = item.deleted_at;
        replacement.attachments.clone_from(&item.attachments);
        *item = replacement;
        return Ok(());
    }
    let target = cred.credential_id_b64();
    let Some(sec) = item.sections.iter_mut().find(|sec| {
        sec.title == PASSKEY_SECTION_TITLE
            && sec
                .fields
                .iter()
                .any(|f| f.label == "credentialId" && f.value == target)
    }) else {
        return Err(Error::NotFound(format!(
            "passkey {target} not attached to {:?}",
            item.name
        )));
    };
    *sec = passkey_section_from_credential(cred);
    Ok(())
}

/// Flags a live passkey item (`#Passkey` or `#Login` with attached passkey) with
/// `needs_rotation = true` when shared vault membership shrinks.
///
/// Returns `true` if `item` is a non-deleted passkey-bearing item and is now flagged.
pub fn mark_passkey_needs_rotation(item: &mut ItemPlaintext) -> bool {
    if !item.deleted && item.has_passkey() {
        item.needs_rotation = true;
        true
    } else {
        false
    }
}

/// Flags all live passkey-bearing items in `items` with `needs_rotation = true`.
///
/// Returns the number of items flagged.
pub fn mark_passkeys_for_rotation<'a>(
    items: impl IntoIterator<Item = &'a mut ItemPlaintext>,
) -> usize {
    let mut count = 0;
    for item in items {
        if mark_passkey_needs_rotation(item) {
            count += 1;
        }
    }
    count
}

// ── FIDO Alliance Credential Exchange Format (CXF/CXP) ───────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CxfVersion {
    major: u16,
    minor: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CxfScope {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    urls: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CxfDocument {
    version: CxfVersion,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    exporter_rp_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    exporter_display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    timestamp: Option<u64>,
    accounts: Vec<CxfAccount>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CxfAccount {
    #[serde(default)]
    id: String,
    #[serde(default)]
    username: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    full_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    email: Option<String>,
    #[serde(default)]
    items: Vec<CxfItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CxfItem {
    #[serde(default)]
    id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    creation_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    modified_at: Option<u64>,
    #[serde(default)]
    title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    subtitle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    scope: Option<CxfScope>,
    #[serde(default)]
    credentials: Vec<serde_json::Value>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CxfPasskeyCred {
    #[serde(rename = "type")]
    ty: String,
    credential_id: String,
    rp_id: String,
    #[serde(default)]
    rp_name: Option<String>,
    #[serde(default)]
    user_handle: Option<String>,
    #[serde(default)]
    user_name: Option<String>,
    #[serde(default)]
    user_display_name: Option<String>,
    #[serde(alias = "privateKey")]
    key: String,
    #[serde(default)]
    public_key: Option<String>,
    #[serde(default)]
    sign_count: Option<u32>,
}

impl Zeroize for CxfPasskeyCred {
    fn zeroize(&mut self) {
        self.ty.zeroize();
        self.credential_id.zeroize();
        self.rp_id.zeroize();
        self.rp_name.zeroize();
        self.user_handle.zeroize();
        self.user_name.zeroize();
        self.user_display_name.zeroize();
        self.key.zeroize();
        self.public_key.zeroize();
        self.sign_count.zeroize();
    }
}

impl Drop for CxfPasskeyCred {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for CxfPasskeyCred {}

/// Exports passkey credentials as a FIDO Alliance Credential Exchange Format (CXF)
/// JSON document, compatible with 1Password, Apple Passwords, and Bitwarden.
pub fn export_cxf(credentials: &[PasskeyCredential], now: u64) -> Result<Zeroizing<String>> {
    export_cxf_for_account(credentials, &b64(b"dern-account"), "dern", now)
}

/// Exports passkey credentials as a FIDO CXF JSON document under explicit account metadata.
pub fn export_cxf_for_account(
    credentials: &[PasskeyCredential],
    account_id: &str,
    username: &str,
    now: u64,
) -> Result<Zeroizing<String>> {
    let mut items = Vec::with_capacity(credentials.len());
    for cred in credentials {
        let mut cred_map = BTreeMap::new();
        cred_map.insert("type".to_owned(), serde_json::json!("passkey"));
        cred_map.insert(
            "credentialId".to_owned(),
            serde_json::json!(cred.credential_id_b64()),
        );
        cred_map.insert("rpId".to_owned(), serde_json::json!(cred.rp_id));
        if let Some(rp_name) = &cred.rp_name {
            cred_map.insert("rpName".to_owned(), serde_json::json!(rp_name));
        }
        cred_map.insert(
            "userHandle".to_owned(),
            serde_json::json!(b64(cred.user_handle.as_slice())),
        );
        cred_map.insert("userName".to_owned(), serde_json::json!(cred.user_name));
        if let Some(display) = &cred.user_display_name {
            cred_map.insert("userDisplayName".to_owned(), serde_json::json!(display));
        }
        cred_map.insert(
            "key".to_owned(),
            serde_json::json!(b64(cred.private_key.as_slice())),
        );

        let scope = (cred.rp_id != "localhost").then(|| CxfScope {
            urls: vec![format!("https://{}", cred.rp_id)],
        });
        items.push(CxfItem {
            id: cred.credential_id_b64(),
            creation_at: Some(cred.created_at),
            modified_at: Some(cred.updated_at),
            title: cred.default_item_name(),
            subtitle: Some(cred.user_name.clone()),
            scope,
            credentials: vec![serde_json::Value::Object(serde_json::Map::from_iter(
                cred_map,
            ))],
        });
    }

    let doc = CxfDocument {
        version: CxfVersion { major: 1, minor: 0 },
        exporter_rp_id: Some("academy.rawkode.dern".to_owned()),
        exporter_display_name: Some("Dern".to_owned()),
        timestamp: Some(now),
        accounts: vec![CxfAccount {
            id: account_id.to_owned(),
            username: username.to_owned(),
            full_name: None,
            email: None,
            items,
        }],
    };
    let json = serde_json::to_string_pretty(&doc).map_err(|e| Error::malformed("cxf", e))?;
    Ok(Zeroizing::new(json))
}

/// Imports passkey credentials from a FIDO Alliance CXF JSON document.
///
/// Non-passkey credentials inside mixed items (such as `basic-auth` or `totp`)
/// are skipped cleanly. Every imported passkey validates its RP ID via `psl` and
/// recomputes its `COSE_Key` public key directly from the PKCS#8 private key.
pub fn import_cxf(json: &str) -> Result<Vec<PasskeyCredential>> {
    if json.len() > MAX_CXF_BYTES {
        return Err(Error::malformed("cxf", "document exceeds 16 MiB limit"));
    }
    let doc: CxfDocument = serde_json::from_str(json).map_err(|e| Error::malformed("cxf", e))?;
    if doc.version.major > 1 {
        return Err(Error::Protocol(format!(
            "unsupported CXF major version {}",
            doc.version.major
        )));
    }
    let mut out = Vec::new();
    for account in doc.accounts {
        for item in account.items {
            let created_at = item.creation_at.unwrap_or(0);
            let updated_at = item.modified_at.unwrap_or(created_at);
            for raw_cred in item.credentials {
                if raw_cred.get("type").and_then(|v| v.as_str()) != Some("passkey") {
                    continue;
                }
                let parsed: CxfPasskeyCred = serde_json::from_value(raw_cred)
                    .map_err(|e| Error::malformed("cxf passkey", e))?;
                let user_name = parsed
                    .user_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .or_else(|| {
                        item.subtitle
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                    })
                    .or_else(|| {
                        let u = account.username.trim();
                        (!u.is_empty()).then_some(u)
                    })
                    .ok_or_else(|| Error::malformed("cxf passkey", "missing userName"))?
                    .to_owned();
                let credential_id = Bytes(unb64(&parsed.credential_id)?);
                let user_handle = match parsed.user_handle.as_deref() {
                    Some(s) if !s.is_empty() => Bytes(unb64(s)?),
                    _ => Bytes(Vec::new()),
                };
                let key_bytes = Zeroizing::new(unb64(&parsed.key)?);
                let cred = PasskeyCredential::from_import(&PasskeyImport {
                    rp_id: parsed.rp_id.clone(),
                    rp_name: parsed.rp_name.clone(),
                    credential_id,
                    user_handle,
                    user_name,
                    user_display_name: parsed.user_display_name.clone(),
                    algorithm: None,
                    private_key: Bytes(key_bytes.to_vec()),
                    sign_count: parsed.sign_count.unwrap_or(0),
                    created_at,
                    updated_at,
                    backup_eligible: true,
                    backed_up: true,
                })?;
                if let Some(pub_b64) = parsed.public_key.as_deref().filter(|s| !s.is_empty())
                    && unb64(pub_b64)? != cred.public_key_cose.as_slice()
                {
                    return Err(Error::malformed(
                        "cxf passkey",
                        "publicKey does not match PKCS#8 private key",
                    ));
                }
                out.push(cred);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_create_req(params: Vec<i64>) -> PasskeyCreateRequest {
        PasskeyCreateRequest {
            rp_id: "github.com".into(),
            rp_name: Some("GitHub".into()),
            origin: "https://github.com".into(),
            user_handle: Bytes(vec![1, 2, 3, 4, 5, 6, 7, 8]),
            user_name: "alice".into(),
            user_display_name: Some("Alice Example".into()),
            challenge: Bytes(b"server-challenge-32-bytes-minimum".to_vec()),
            pub_key_cred_params: params,
            exclude_credentials: Vec::new(),
            existing_credential_ids: Vec::new(),
            cross_origin: false,
            user_verified: true,
        }
    }

    #[test]
    fn rp_and_origin_validation_enforces_psl_https_and_platforms() {
        // Valid HTTPS exact & subdomain origins.
        assert!(validate_rp_and_origin("github.com", "https://github.com").is_ok());
        assert!(validate_rp_and_origin("github.com", "https://gist.github.com").is_ok());
        assert!(validate_rp_and_origin("GitHub.com", "https://GIST.github.com:8443").is_ok());
        assert!(validate_rp_and_origin("alice.github.io", "https://alice.github.io").is_ok());
        assert!(validate_rp_and_origin("alice.github.io", "https://docs.alice.github.io").is_ok());

        // Localhost HTTP & HTTPS.
        assert!(validate_rp_and_origin("localhost", "http://localhost:3000").is_ok());
        assert!(validate_rp_and_origin("localhost", "https://localhost:8443").is_ok());

        // Android & iOS platform origins.
        let apk_hash = b64(&[0xab; 32]);
        assert!(
            validate_rp_and_origin("github.com", &format!("android:apk-key-hash:{apk_hash}"))
                .is_ok()
        );
        assert!(validate_rp_and_origin("github.com", "ios:bundle-id:com.github.app").is_ok());
        assert!(validate_rp_and_origin("github.com", "ios:app-id:TEAM123.com.github.app").is_ok());
        assert!(validate_rp_and_origin("github.com", "ios:webcredentials:gist.github.com").is_ok());

        // Reject public suffixes (`co.uk`, `github.io`, `com`, `pages.dev`).
        assert!(validate_rp_and_origin("co.uk", "https://example.co.uk").is_err());
        assert!(validate_rp_and_origin("github.io", "https://alice.github.io").is_err());
        assert!(validate_rp_and_origin("com", "https://example.com").is_err());
        assert!(validate_rp_and_origin("pages.dev", "https://app.pages.dev").is_err());
        assert!(
            validate_rp_and_origin("co.uk", &format!("android:apk-key-hash:{apk_hash}")).is_err()
        );
        assert!(validate_rp_and_origin("github.io", "ios:bundle-id:io.github.app").is_err());

        // Reject cross-site, parent RP, insecure HTTP, IP literals, paths/queries, malformed platform.
        assert!(validate_rp_and_origin("gist.github.com", "https://github.com").is_err());
        assert!(validate_rp_and_origin("github.com", "https://evilgithub.com").is_err());
        assert!(validate_rp_and_origin("alice.github.io", "https://bob.github.io").is_err());
        assert!(validate_rp_and_origin("github.com", "http://github.com").is_err());
        assert!(validate_rp_and_origin("github.com", "http://localhost:3000").is_err());
        assert!(validate_rp_and_origin("localhost", "https://github.com").is_err());
        assert!(validate_rp_and_origin("github.com", "https://github.com/login").is_err());
        assert!(validate_rp_and_origin("github.com", "https://github.com/").is_err());
        assert!(validate_rp_and_origin("github.com", "https://user@github.com").is_err());
        assert!(validate_rp_and_origin("127.0.0.1", "https://127.0.0.1").is_err());
        assert!(validate_rp_and_origin("github.com", "android:apk-key-hash:short").is_err());
        assert!(validate_rp_and_origin("github.com", "ios:").is_err());
        assert!(validate_rp_and_origin("github.com", "ios:webcredentials:evil.com").is_err());
    }

    #[test]
    fn create_and_assert_round_trip_for_es256_and_eddsa() {
        for (alg, params) in [
            (PasskeyAlgorithm::Es256, vec![-7, -8]),
            (PasskeyAlgorithm::EdDsa, vec![-8, -7]),
        ] {
            let created = create_credential(&sample_create_req(params), 1_700_000_100).unwrap();
            assert_eq!(created.credential.algorithm, alg);
            assert_eq!(created.algorithm, alg.cose_id());
            assert_eq!(created.authenticator_attachment, "platform");
            assert_eq!(created.credential.credential_id.as_slice().len(), 32);
            assert_eq!(created.credential.sign_count, 0);
            assert!(created.credential.backup_eligible);
            assert!(created.credential.backed_up);

            // Structural WebAuthn attestationObject verification.
            let att =
                verify_attestation_object(created.attestation_object.as_slice(), "github.com")
                    .unwrap();
            assert_eq!(att.fmt, "none");
            assert_eq!(att.flags, 0x5d); // UP(0x01)|UV(0x04)|BE(0x08)|BS(0x10)|AT(0x40)
            assert_eq!(att.sign_count, 0);
            assert_eq!(att.aaguid, DERN_AAGUID);
            assert_eq!(att.credential_id, created.credential_id);
            assert_eq!(att.public_key_cose, created.public_key_cose);

            // Assertion signing + end-to-end verification against COSE public key.
            let get_challenge = Bytes(b"login-challenge-fresh-nonce".to_vec());
            let mut get_req = PasskeyGetRequest::new(
                "github.com",
                "https://gist.github.com",
                get_challenge.clone(),
            );
            get_req.allow_credentials = vec![created.credential_id.clone()];
            let assertion = get_assertion(&created.credential, &get_req).unwrap();
            assert_eq!(assertion.authenticator_data.as_slice()[32], 0x1d); // UP|UV|BE|BS
            assert_eq!(assertion.user_handle, created.credential.user_handle);

            verify_assertion_response(
                created.public_key_cose.as_slice(),
                "github.com",
                "https://gist.github.com",
                get_challenge.as_slice(),
                &assertion,
            )
            .unwrap();

            // Tampering any signed field fails verification.
            let mut bad_sig = assertion.clone();
            bad_sig.signature.0[0] ^= 0xff;
            assert!(
                verify_assertion(
                    created.public_key_cose.as_slice(),
                    "github.com",
                    bad_sig.authenticator_data.as_slice(),
                    &bad_sig.client_data_hash,
                    bad_sig.signature.as_slice(),
                )
                .is_err()
            );
            assert!(
                verify_assertion(
                    created.public_key_cose.as_slice(),
                    "evil.com",
                    assertion.authenticator_data.as_slice(),
                    &assertion.client_data_hash,
                    assertion.signature.as_slice(),
                )
                .is_err()
            );
        }
    }

    #[test]
    fn exclude_and_allow_credentials_and_unsupported_params_are_enforced() {
        let existing_id = Bytes(vec![0x11; 32]);
        let mut req = sample_create_req(vec![-7]);
        req.exclude_credentials = vec![existing_id.clone()];
        req.existing_credential_ids = vec![existing_id.clone()];
        assert!(create_credential(&req, 1_700_000_000).is_err());

        // Unsupported pubKeyCredParams must reject.
        assert!(create_credential(&sample_create_req(vec![-999]), 1_700_000_000).is_err());
        assert!(create_credential(&sample_create_req(Vec::new()), 1_700_000_000).is_err());

        // allowCredentials mismatch must reject; empty allowCredentials (discoverable) succeeds.
        let created = create_credential(&sample_create_req(vec![-7]), 1_700_000_000).unwrap();
        let mut get_wrong =
            PasskeyGetRequest::new("github.com", "https://github.com", Bytes(b"c".to_vec()));
        get_wrong.allow_credentials = vec![Bytes(vec![0x22; 32])];
        assert!(get_assertion(&created.credential, &get_wrong).is_err());

        let get_discoverable =
            PasskeyGetRequest::new("github.com", "https://github.com", Bytes(b"c".to_vec()));
        assert!(get_assertion(&created.credential, &get_discoverable).is_ok());
    }

    #[test]
    fn rs256_pkcs8_import_signs_and_verifies_without_rsa_crate() {
        // Non-secret RSA-2048 PKCS#1 test vector from ring's own public test suite.
        const RSA_PKCS1_B64: &str = concat!(
            "MIIEpAIBAAKCAQEAzqgEdTJMHcg0eCeBjaWLrAadNBnGFKbqGsajtRDc1yzFFpVJ",
            "Ben++QjUXhMAat8n1Gen2DwRHRpd8V7yk3ca77kgAypbuYn45PXhsFCT0/Ew+YTA",
            "encqNoP03G+yipaBWzISPM3ROVTxnVuLJKED53GjTDKHVcZe1k4ZJP/QTTCyFCzC",
            "YvbgBI/vbbxlLyFHnqHEsdZtKPTUbvcYXjkMv6LgI4BYLzGIu5TrvwXTFIegmv8B",
            "/LtM1L/R8Kgzs4wRgTyENgu1PH1EgQMcQLrYcTu2uDXLCAmO0VujHuS6coqMjhD3",
            "KU4bQWO3ruVyd7/Ygab51D4CxpJao6BD+3+3jQIDJgRFAoIBAAmXY0xHfBoDnUTI",
            "ELKqo8eGKwuI03CCcuHhX2b8k4lwn4oR8+pqWvfv+i0BwYnFDw1by+P6Jy5Wz8Sk",
            "4dOIqdzWXfhiiQJVbItrtqZBcJtaNd0mIsc9RkC/oTWdDnbh8hn44z65vQtZ7BmO",
            "svzKrgNGvYtAHhLjxny2KVacGFouDzWi90FkTBzKXrsTnXeomilT/F4wBIwOYZ8H",
            "yNIdHla4rwcZPQ/fP0nNSfLvMTi1E4hi8UcL0tFuNKK553d6bIyNTLlLTotdYWzV",
            "OTdT57DzHMfaVZuo6Y2IiRTjNHc7r0mK2I2WMetf4y5TpBRb8LpUi/KwpQxj9nsU",
            "45ijSw0CgYEA82ThbvEgF+yVsZIwjAHgh87mGatQpdU3zAGEHckrMLzvDZ8sa71d",
            "wQvfW59sNUpPnyEFIMqnK09cNrjTPxAyTFWVYUGJHkW4S0n1nqW/rG/6OJAKylCZ",
            "r80C9qglfEHOW7LkFTgytcIvkes4n6IDXDz5szdFMcSDyzDOsAclmx0CgYEA2VwJ",
            "lfq9/LzP5j4PMmL4BoaatXHheT6XI0y7m9S2hyp2lTiZVc9s5yRTRaXfgCH32VGV",
            "Y6+8Jmf1MR+tCT3iwCzQaRCbYw1o4792f4p4imrderGZ8tj2pAt8GRDZ2rUqyA0N",
            "MzqsqzIakwnciE3dTbY3oMERWuPAjvpoP5nrczECgYEA1Pfvn5vpR7qdGzvOWeVg",
            "iDmh5GRVPhttET0PY2dYu7RzqJ+ZSYNurUC28xTu46wiRNe283noPzDhd4OtaNUI",
            "aJeInAUcJuFVikoiC/wkKZWGBkS116PvUTrGErnGwKICG7a5zefb0h/lhYdGx5Vj",
            "6bq30GtDqrQ6Clyvq0UZpmECgYA9sjhvF08uo+9La9FgF0nOLWr6i+NfBRF4Yh8W",
            "ojrTbroDwHMTY4kkGWnluH7bD8vPGgvW4a7pe64fLZeqvhmxfb59lJLNtooIl/Vy",
            "NQ6EbGaWYNyXjFBo2lmFJPyooTY1jT5fj2rVz3jZCJyT9HMYkWLOD4xJAqGZArYz",
            "s+aSbQKBgQDdyXEYPc80UMQ+Broq8yN57t6y1nhRP7cGt1oAYJgVQEH0sJ5r44XU",
            "sl2A7CQciZ5KmGoXsKEh2quRoeT8WhgCpwdN8/s/dmHw4cl3meNtId6TfMQglYXb",
            "MKVq8KIo4AEDbteSYl5TaM4QFXSi6XZ/BzOJSfCv3zWM7NGMbW8/VQ=="
        );
        let pkcs1 = unb64(&RSA_PKCS1_B64.replace('+', "-").replace('/', "_")).unwrap();
        let cred = PasskeyCredential::from_import(&PasskeyImport {
            rp_id: "legacy.example.com".into(),
            rp_name: Some("Legacy Corp".into()),
            credential_id: Bytes(vec![7; 32]),
            user_handle: Bytes(vec![8; 16]),
            user_name: "rsa-user".into(),
            user_display_name: None,
            algorithm: Some(PasskeyAlgorithm::Rs256),
            private_key: Bytes(pkcs1.clone()),
            sign_count: 0,
            created_at: 1_700_000_000,
            updated_at: 1_700_000_000,
            backup_eligible: true,
            backed_up: true,
        })
        .unwrap();
        assert_eq!(cred.algorithm, PasskeyAlgorithm::Rs256);

        let challenge = Bytes(b"rsa-challenge-bytes".to_vec());
        let assertion = get_assertion(
            &cred,
            &PasskeyGetRequest::new(
                "legacy.example.com",
                "https://legacy.example.com",
                challenge.clone(),
            ),
        )
        .unwrap();
        verify_assertion_response(
            cred.public_key_cose.as_slice(),
            "legacy.example.com",
            "https://legacy.example.com",
            challenge.as_slice(),
            &assertion,
        )
        .unwrap();

        // CXF round-trip preserves RS256 credential losslessly (infers RS256 from PKCS#8 OID).
        let cxf = export_cxf(std::slice::from_ref(&cred), 1_700_000_010).unwrap();
        let imported = import_cxf(&cxf).unwrap();
        assert_eq!(imported, vec![cred]);

        // Corrupted RSA key fails cleanly.
        assert!(
            PasskeyCredential::from_import(&PasskeyImport {
                rp_id: "example.com".into(),
                rp_name: None,
                credential_id: Bytes(vec![1; 32]),
                user_handle: Bytes(vec![2; 16]),
                user_name: "rsa-bad".into(),
                user_display_name: None,
                algorithm: Some(PasskeyAlgorithm::Rs256),
                private_key: Bytes(pkcs1[..64].to_vec()),
                sign_count: 0,
                created_at: 0,
                updated_at: 0,
                backup_eligible: true,
                backed_up: true,
            })
            .is_err()
        );
    }

    #[test]
    fn raw_32_byte_import_client_data_hash_override_and_replace_passkey() {
        // Raw 32-byte keys for both ES256 and EdDSA normalize into PKCS#8 DER.
        for alg in [PasskeyAlgorithm::Es256, PasskeyAlgorithm::EdDsa] {
            let raw = [0x42u8; 32];
            let cred = PasskeyCredential::from_import(&PasskeyImport {
                rp_id: "example.org".into(),
                rp_name: None,
                credential_id: Bytes(vec![9; 32]),
                user_handle: Bytes(vec![5; 16]),
                user_name: "raw-user".into(),
                user_display_name: None,
                algorithm: Some(alg),
                private_key: Bytes(raw.to_vec()),
                sign_count: 0,
                created_at: 10,
                updated_at: 20,
                backup_eligible: true,
                backed_up: true,
            })
            .unwrap();
            assert_eq!(cred.algorithm, alg);
            assert!(cred.private_key.as_slice().len() > 32);

            // Native OS bridge flow with precomputed clientDataHash.
            let hash = sha256(b"native-client-data");
            let mut req = PasskeyGetRequest::new(
                "example.org",
                "android:apk-key-hash:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
                Bytes(Vec::new()),
            );
            req.client_data_hash = Some(hash);
            let resp = get_assertion(&cred, &req).unwrap();
            assert_eq!(resp.client_data_json, "");
            verify_assertion(
                cred.public_key_cose.as_slice(),
                "example.org",
                resp.authenticator_data.as_slice(),
                &hash,
                resp.signature.as_slice(),
            )
            .unwrap();

            // replace_passkey updates metadata on both standalone #Passkey and attached #Login.
            let mut updated_cred = cred.clone();
            updated_cred.updated_at = 999;
            let mut standalone = cred.to_item_plaintext(None);
            replace_passkey(&mut standalone, &updated_cred).unwrap();
            assert_eq!(
                PasskeyCredential::from_item_plaintext(&standalone)
                    .unwrap()
                    .updated_at,
                999
            );

            let mut login = ItemPlaintext::new("example", ItemType::parse("#Login").unwrap());
            login.fields.insert("password".into(), "pw".into());
            attach_passkey(&mut login, &cred).unwrap();
            replace_passkey(&mut login, &updated_cred).unwrap();
            assert_eq!(item_passkeys(&login).unwrap()[0].updated_at, 999);
        }
    }

    #[test]
    fn item_plaintext_passkey_conversion_login_attach_detach_and_rotation() {
        let created = create_credential(&sample_create_req(vec![-8]), 1_700_000_500).unwrap();
        let cred = &created.credential;

        // 1. Standalone #Passkey conversion.
        let mut pt = cred.to_item_plaintext(None);
        assert_eq!(pt.kind.as_str(), "#Passkey");
        assert!(pt.has_passkey());
        assert_eq!(pt.created_at, 1_700_000_500);
        let round = PasskeyCredential::from_item_plaintext(&pt).unwrap();
        assert_eq!(&round, cred);
        assert_eq!(item_passkeys(&pt).unwrap(), vec![cred.clone()]);

        // 2. Manual #Passkey item without Passkey Metadata section still imports & infers alg.
        let mut manual = pt.clone();
        manual.sections.clear();
        assert_eq!(
            PasskeyCredential::from_item_plaintext(&manual).unwrap(),
            *cred
        );

        // 3. Attach onto existing #Login item without disturbing login fields.
        let mut login = ItemPlaintext::new("github", ItemType::parse("#Login").unwrap());
        login.fields.insert("username".into(), "alice".into());
        login.fields.insert("password".into(), "hunter2".into());
        assert!(!login.has_passkey());

        attach_passkey(&mut login, cred).unwrap();
        assert!(login.has_passkey());
        assert_eq!(login.fields.get("password").unwrap(), "hunter2");
        assert_eq!(item_passkeys(&login).unwrap(), vec![cred.clone()]);

        // Duplicate attach of same credential_id is rejected.
        assert!(attach_passkey(&mut login, cred).is_err());

        // Second distinct passkey on the same #Login works.
        let created2 = create_credential(&sample_create_req(vec![-7]), 1_700_000_600).unwrap();
        attach_passkey(&mut login, &created2.credential).unwrap();
        assert_eq!(item_passkeys(&login).unwrap().len(), 2);

        // Detach removes only the targeted passkey.
        let detached = detach_passkey(&mut login, cred.credential_id.as_slice())
            .unwrap()
            .unwrap();
        assert_eq!(detached, *cred);
        assert_eq!(
            item_passkeys(&login).unwrap(),
            vec![created2.credential.clone()]
        );
        assert!(
            detach_passkey(&mut login, cred.credential_id.as_slice())
                .unwrap()
                .is_none()
        );

        // 4. Shared team passkeys needs_rotation helper.
        let mut note = ItemPlaintext::new("note", ItemType::parse("#Note").unwrap());
        note.fields.insert("text".into(), "hello".into());
        assert!(!mark_passkey_needs_rotation(&mut note));
        assert!(!note.needs_rotation);

        let flagged = mark_passkeys_for_rotation([&mut pt, &mut login, &mut note]);
        assert_eq!(flagged, 2);
        assert!(pt.needs_rotation);
        assert!(login.needs_rotation);
        assert!(!note.needs_rotation);
    }

    #[test]
    fn cxf_round_trip_and_mixed_credentials() {
        let es = create_credential(&sample_create_req(vec![-7]), 1_700_000_111).unwrap();
        let ed = create_credential(&sample_create_req(vec![-8]), 1_700_000_222).unwrap();

        let json = export_cxf(
            &[es.credential.clone(), ed.credential.clone()],
            1_700_000_333,
        )
        .unwrap();
        let imported = import_cxf(&json).unwrap();
        assert_eq!(imported.len(), 2);
        assert_eq!(imported[0], es.credential);
        assert_eq!(imported[1], ed.credential);

        // Mixed CXF item containing basic-auth + passkey imports passkey and skips basic-auth.
        let mut parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        parsed["accounts"][0]["items"][0]["credentials"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({
                "type": "basic-auth",
                "username": "alice",
                "password": "secret"
            }));
        let mixed_imported = import_cxf(&serde_json::to_string(&parsed).unwrap()).unwrap();
        assert_eq!(mixed_imported.len(), 2);

        // Public-suffix rpId in CXF must be rejected.
        parsed["accounts"][0]["items"][0]["credentials"][0]["rpId"] = serde_json::json!("co.uk");
        assert!(import_cxf(&serde_json::to_string(&parsed).unwrap()).is_err());
    }

    #[test]
    fn canonical_cbor_rejects_malformed_and_non_canonical_inputs() {
        // Empty, truncated, indefinite length, non-canonical integer, duplicate/unsorted map keys.
        assert!(decode_canonical_cbor(&[]).is_err());
        assert!(decode_canonical_cbor(&[0x5f, 0xff]).is_err()); // indefinite bytes
        assert!(decode_canonical_cbor(&[0x18, 0x17]).is_err()); // 23 in 2 bytes
        assert!(decode_canonical_cbor(&[0x45, 0x01, 0x02]).is_err()); // truncated bytes
        // Map { 2: 1, 1: 1 } -> unsorted keys!
        assert!(decode_canonical_cbor(&[0xa2, 0x02, 0x01, 0x01, 0x01]).is_err());
        // Map { 1: 1, 1: 2 } -> duplicate keys!
        assert!(decode_canonical_cbor(&[0xa2, 0x01, 0x01, 0x01, 0x02]).is_err());
        // Huge length prefix must reject cleanly without OOM.
        assert!(
            decode_canonical_cbor(&[0x5b, 0x7f, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]).is_err()
        );
    }

    #[test]
    fn passkey_credential_zeroizes_on_zeroize_and_drop() {
        fn assert_zeroize_on_drop<T: Zeroize + ZeroizeOnDrop>() {}
        assert_zeroize_on_drop::<PasskeyCredential>();
        assert_zeroize_on_drop::<PasskeyCreateRequest>();
        assert_zeroize_on_drop::<PasskeyCreateResponse>();
        assert_zeroize_on_drop::<PasskeyGetRequest>();

        let mut created = create_credential(&sample_create_req(vec![-7]), 1_700_000_000).unwrap();
        assert!(
            !format!("{:?}", created.credential)
                .contains(&b64(created.credential.private_key.as_slice()))
        );
        created.credential.zeroize();
        assert_eq!(created.credential.private_key.as_slice(), b"");
        assert_eq!(created.credential.credential_id.as_slice(), b"");
        assert_eq!(created.credential.user_handle.as_slice(), b"");
        assert_eq!(created.credential.rp_id, "");
        assert_eq!(created.credential.user_name, "");
        assert_eq!(created.credential.sign_count, 0);
    }
}
