//! Sans-IO W3C `WebAuthn` Level 3 passkeys core and FIDO CXF portability.
//!
//! This module implements passkey credential storage, Rust-side RP ID and
//! origin validation via the Public Suffix List (`psl`), deterministic CTAP2
//! canonical CBOR and COSE key encoding via `ciborium` + `coset`, `WebAuthn`
//! `create()` / `get()` ceremonies via `passkey-authenticator` +
//! `passkey-crypto`, standalone `#Passkey` / `#Login`-attached item
//! conversions, and FIDO Credential Exchange Format (`CXF`) import/export.
//!
//! Supported algorithms:
//!
//! * `ML-DSA-44` (`-48`, FIPS 204 post-quantum, preferred when advertised)
//! * `ML-DSA-65` (`-49`, FIPS 204 post-quantum, preferred when advertised)
//! * `ML-DSA-87` (`-50`, FIPS 204 post-quantum, preferred when advertised)
//! * `ES256` (`-7`, ECDSA with NIST P-256 and SHA-256, default)
//! * `EdDSA` (`-8`, Ed25519)
//! * `RS256` (`-257`, RSASSA-PKCS1-v1_5 with SHA-256, import/assert only)

use std::collections::BTreeMap;
use std::fmt;
use std::future::Future;
use std::net::Ipv4Addr;

use ciborium::Value as CborValue;
use coset::{
    AsCborValue as _, CborOrdering, CborSerializable as _, CoseKey, CoseKeyBuilder, Label,
    MlDsaVariant,
    iana::{self, EnumI64 as _},
};
use der::asn1::{AnyRef, BitStringRef, Null, OctetStringRef, UintRef};
use der::{Decode as _, DecodeValue, Encode as _, EncodeValue, Header, Length, Reader, Writer};
use der::{SecretDocument, Sequence, pem};
use futures_util::FutureExt as _;
use ml_dsa::pkcs8::spki::AssociatedAlgorithmIdentifier as _;
use ml_dsa::{
    EncodedVerifyingKey, Keypair as _, MlDsa44, MlDsa65, MlDsa87, MlDsaParams, Seed as MlDsaSeed,
    Signature as MlDsaSignature, SigningKey as MlDsaSigningKey, VerifyingKey as MlDsaVerifyingKey,
};
use p256::ecdsa::signature::{Signer as _, Verifier as _};
use p256::ecdsa::{DerSignature, SigningKey as P256SigningKey, VerifyingKey as P256VerifyingKey};
use p256::pkcs8::AssociatedOid as _;
use passkey_authenticator::{
    Authenticator, CredentialIdLength, CredentialStore, DiscoverabilitySupport, StoreInfo, UiHint,
    UserCheck, UserValidationMethod,
};
use passkey_crypto::rust_crypto::{RustCryptoBackend, RustCryptoPublicKey, RustCryptoSecretKey};
use passkey_crypto::{Pkcs8 as _, PublicKeyT as _, SecretKeyT as _};
use passkey_types::ctap2::{
    Aaguid, AuthenticatorData, Ctap2Error, Flags, StatusCode, get_assertion, make_credential,
};
use passkey_types::{Passkey as CtapPasskey, webauthn};
use pkcs8::{DecodePrivateKey as _, EncodePrivateKey as _, ObjectIdentifier, PrivateKeyInfoRef};
use ring::rand::SystemRandom;
use ring::signature::{
    ECDSA_P256_SHA256_ASN1, ED25519, Ed25519KeyPair, KeyPair as _, RSA_PKCS1_2048_8192_SHA256,
    RSA_PKCS1_SHA256, RsaKeyPair, RsaPublicKeyComponents, UnparsedPublicKey,
};
use sec1::{EcParameters, EcPrivateKey};
use serde::{Deserialize, Serialize};
use spki::{AlgorithmIdentifierRef, SubjectPublicKeyInfoRef};
use url::{Host, Url};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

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
/// The custom field that holds [`PasskeyCredential::extensions`].
const EXTENSIONS_LABEL: &str = "fido2Extensions";
const MAX_CBOR_DEPTH: usize = 16;
const MAX_CREDENTIAL_ID_LEN: usize = 1024;
const MAX_USER_HANDLE_LEN: usize = 64;
const MAX_CXF_BYTES: usize = 16 * 1024 * 1024;

// WebAuthn authenticatorData flag bits (W3C WebAuthn Level 3 §6.1).
const FLAG_UP: u8 = 0x01;
const FLAG_BE: u8 = 0x08;
const FLAG_BS: u8 = 0x10;
const FLAG_AT: u8 = 0x40;

const OID_EC_PUBLIC_KEY: ObjectIdentifier = p256::elliptic_curve::ALGORITHM_OID;
const OID_PRIME256V1: ObjectIdentifier = p256::NistP256::OID;
const OID_ED25519: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.3.101.112");
const OID_RSA_ENCRYPTION: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.1");
const OID_ML_DSA_44: ObjectIdentifier = MlDsa44::ALGORITHM_IDENTIFIER.oid;
const OID_ML_DSA_65: ObjectIdentifier = MlDsa65::ALGORITHM_IDENTIFIER.oid;
const OID_ML_DSA_87: ObjectIdentifier = MlDsa87::ALGORITHM_IDENTIFIER.oid;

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
    /// FIPS 204 `ML-DSA-44` post-quantum signature (COSE `-48`).
    #[serde(rename = "ML-DSA-44")]
    MlDsa44,
    /// FIPS 204 `ML-DSA-65` post-quantum signature (COSE `-49`).
    #[serde(rename = "ML-DSA-65")]
    MlDsa65,
    /// FIPS 204 `ML-DSA-87` post-quantum signature (COSE `-50`).
    #[serde(rename = "ML-DSA-87")]
    MlDsa87,
}

impl PasskeyAlgorithm {
    /// Returns the IANA COSE algorithm identifier.
    #[must_use]
    pub const fn cose_id(self) -> i64 {
        match self {
            Self::Es256 => iana::Algorithm::ES256 as i64,
            Self::EdDsa => iana::Algorithm::EdDSA as i64,
            Self::Rs256 => iana::Algorithm::RS256 as i64,
            Self::MlDsa44 => iana::Algorithm::ML_DSA_44 as i64,
            Self::MlDsa65 => iana::Algorithm::ML_DSA_65 as i64,
            Self::MlDsa87 => iana::Algorithm::ML_DSA_87 as i64,
        }
    }

    /// Parses an IANA COSE algorithm identifier.
    pub fn from_cose_id(id: i64) -> Result<Self> {
        match iana::Algorithm::from_i64(id) {
            Some(alg) => Self::from_iana(alg),
            None => Err(Error::Protocol(format!(
                "unsupported passkey COSE algorithm: {id}"
            ))),
        }
    }

    fn from_iana(alg: iana::Algorithm) -> Result<Self> {
        match alg {
            iana::Algorithm::ES256 => Ok(Self::Es256),
            iana::Algorithm::EdDSA => Ok(Self::EdDsa),
            iana::Algorithm::RS256 => Ok(Self::Rs256),
            iana::Algorithm::ML_DSA_44 => Ok(Self::MlDsa44),
            iana::Algorithm::ML_DSA_65 => Ok(Self::MlDsa65),
            iana::Algorithm::ML_DSA_87 => Ok(Self::MlDsa87),
            other => Err(Error::Protocol(format!(
                "unsupported passkey COSE algorithm: {}",
                other as i64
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
            Self::MlDsa44 => "ML-DSA-44",
            Self::MlDsa65 => "ML-DSA-65",
            Self::MlDsa87 => "ML-DSA-87",
        }
    }

    /// Parses a name or COSE ID string such as `"ES256"`, `"EdDSA"`, `"RS256"`,
    /// `"ML-DSA-44"`, `"ML-DSA-65"`, `"ML-DSA-87"`, `"-7"`, or `"-49"`.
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
        } else if trimmed.eq_ignore_ascii_case("ml-dsa-44")
            || trimmed.eq_ignore_ascii_case("mldsa44")
            || trimmed == "-48"
        {
            Ok(Self::MlDsa44)
        } else if trimmed.eq_ignore_ascii_case("ml-dsa-65")
            || trimmed.eq_ignore_ascii_case("mldsa65")
            || trimmed == "-49"
        {
            Ok(Self::MlDsa65)
        } else if trimmed.eq_ignore_ascii_case("ml-dsa-87")
            || trimmed.eq_ignore_ascii_case("mldsa87")
            || trimmed == "-50"
        {
            Ok(Self::MlDsa87)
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
    /// The CXF `fido2Extensions` object an imported passkey came with, as
    /// JSON. It can hold secrets (`hmac-secret` / PRF seeds). Dern keeps it so
    /// an import loses nothing, but doesn't answer extensions with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extensions: Option<String>,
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
            .field(
                "extensions",
                &self.extensions.as_ref().map(|_| "<redacted>"),
            )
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
        self.extensions.zeroize();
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
    /// P-256 / Ed25519 / ML-DSA private key bytes when `algorithm` is specified).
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
            extensions: None,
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
        Ok(Bytes(parsed.to_spki_der()?))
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
        let mut metadata = vec![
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
        ];
        metadata.extend(extensions_field(self));
        pt.sections.push(CustomSection {
            title: PASSKEY_METADATA_SECTION.into(),
            fields: metadata,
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

        let mut cred = Self::from_import(&PasskeyImport {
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
        cred.extensions = meta_get(EXTENSIONS_LABEL).map(ToOwned::to_owned);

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
    /// Ordered COSE algorithm IDs from `pubKeyCredParams` (`-48`..`-50` ML-DSA, `-7` `ES256`, `-8` `EdDSA`).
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
    /// Chosen COSE algorithm identifier (`-48`..`-50`, `-7`, or `-8`).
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
    #[serde(default, deserialize_with = "present_cross_origin")]
    cross_origin: Option<bool>,
}

// Distinguish an omitted native field from an explicit null or a non-boolean.
fn present_cross_origin<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<bool>, D::Error> {
    bool::deserialize(deserializer).map(Some)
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

// ── CTAP2 Canonical CBOR Codec (ciborium) ────────────────────────────────────

fn validate_ctap2_cbor_value(val: &CborValue, depth: usize) -> Result<()> {
    if depth >= MAX_CBOR_DEPTH {
        return Err(Error::malformed("CBOR", "maximum nesting depth exceeded"));
    }
    match val {
        CborValue::Integer(_)
        | CborValue::Bytes(_)
        | CborValue::Text(_)
        | CborValue::Bool(_)
        | CborValue::Null => Ok(()),
        CborValue::Array(items) => {
            for item in items {
                validate_ctap2_cbor_value(item, depth + 1)?;
            }
            Ok(())
        }
        CborValue::Map(entries) => {
            let mut prev_key: Option<Vec<u8>> = None;
            for (k, v) in entries {
                validate_ctap2_cbor_value(k, depth + 1)?;
                validate_ctap2_cbor_value(v, depth + 1)?;
                let mut kb = Vec::new();
                ciborium::ser::into_writer(k, &mut kb).map_err(|e| Error::malformed("CBOR", e))?;
                if let Some(prev) = &prev_key
                    && (prev.len(), prev.as_slice()) >= (kb.len(), kb.as_slice())
                {
                    return Err(Error::malformed(
                        "CBOR",
                        "map keys are not strictly CTAP2 canonically ordered",
                    ));
                }
                prev_key = Some(kb);
            }
            Ok(())
        }
        CborValue::Float(_) | CborValue::Tag(_, _) | _ => {
            Err(Error::malformed("CBOR", "unsupported CBOR value type"))
        }
    }
}

fn decode_canonical_cbor(bytes: &[u8]) -> Result<CborValue> {
    if bytes.is_empty() {
        return Err(Error::malformed("CBOR", "unexpected end of input"));
    }
    let mut cursor = bytes;
    let val: CborValue =
        ciborium::de::from_reader_with_recursion_limit(&mut cursor, MAX_CBOR_DEPTH)
            .map_err(|e| Error::malformed("CBOR", e))?;
    if !cursor.is_empty() {
        return Err(Error::malformed("CBOR", "trailing bytes after CBOR value"));
    }
    validate_ctap2_cbor_value(&val, 0)?;
    let mut canonical = Vec::with_capacity(bytes.len());
    ciborium::ser::into_writer(&val, &mut canonical).map_err(|e| Error::malformed("CBOR", e))?;
    if canonical != bytes {
        return Err(Error::malformed("CBOR", "non-canonical CBOR encoding"));
    }
    Ok(val)
}

fn canonicalize_cose_key(mut key: CoseKey) -> Result<Vec<u8>> {
    key.canonicalize(CborOrdering::LengthFirstLexicographic);
    let bytes = key.to_vec().map_err(|e| Error::malformed("COSE_Key", e))?;
    let _ = decode_canonical_cbor(&bytes)?;
    Ok(bytes)
}

// ── COSE Public Key & PKCS#8 / SPKI Key Handling ─────────────────────────────

struct RsaPublicKeyAsn1<'a> {
    modulus: UintRef<'a>,
    public_exponent: UintRef<'a>,
}

impl EncodeValue for RsaPublicKeyAsn1<'_> {
    fn value_len(&self) -> der::Result<Length> {
        self.modulus.encoded_len()? + self.public_exponent.encoded_len()?
    }

    fn encode_value(&self, writer: &mut impl Writer) -> der::Result<()> {
        self.modulus.encode(writer)?;
        self.public_exponent.encode(writer)?;
        Ok(())
    }
}

impl<'a> DecodeValue<'a> for RsaPublicKeyAsn1<'a> {
    type Error = der::Error;

    fn decode_value<R: Reader<'a>>(reader: &mut R, _header: Header) -> der::Result<Self> {
        Ok(Self {
            modulus: reader.decode()?,
            public_exponent: reader.decode()?,
        })
    }
}

impl<'a> Sequence<'a> for RsaPublicKeyAsn1<'a> {}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ParsedCosePublicKey {
    Es256 { x: [u8; 32], y: [u8; 32] },
    EdDsa { x: [u8; 32] },
    Rs256 { n: Vec<u8>, e: Vec<u8> },
    MlDsa44 { pk: Vec<u8> },
    MlDsa65 { pk: Vec<u8> },
    MlDsa87 { pk: Vec<u8> },
}

impl ParsedCosePublicKey {
    fn to_cose_key(&self) -> CoseKey {
        match self {
            Self::Es256 { x, y } => {
                CoseKeyBuilder::new_ec2_pub_key(iana::EllipticCurve::P_256, x.to_vec(), y.to_vec())
                    .algorithm(iana::Algorithm::ES256)
                    .build()
            }
            Self::EdDsa { x } => CoseKeyBuilder::new_okp_key()
                .algorithm(iana::Algorithm::EdDSA)
                .param(
                    iana::OkpKeyParameter::Crv.to_i64(),
                    CborValue::from(iana::EllipticCurve::Ed25519.to_i64()),
                )
                .param(
                    iana::OkpKeyParameter::X.to_i64(),
                    CborValue::from(x.as_slice()),
                )
                .build(),
            Self::Rs256 { n, e } => CoseKeyBuilder::default()
                .key_type(iana::KeyType::RSA)
                .algorithm(iana::Algorithm::RS256)
                .param(
                    iana::RsaKeyParameter::N.to_i64(),
                    CborValue::Bytes(n.clone()),
                )
                .param(
                    iana::RsaKeyParameter::E.to_i64(),
                    CborValue::Bytes(e.clone()),
                )
                .build(),
            Self::MlDsa44 { pk } => {
                CoseKeyBuilder::new_mldsa_pub_key(MlDsaVariant::MlDsa44, pk.clone()).build()
            }
            Self::MlDsa65 { pk } => {
                CoseKeyBuilder::new_mldsa_pub_key(MlDsaVariant::MlDsa65, pk.clone()).build()
            }
            Self::MlDsa87 { pk } => {
                CoseKeyBuilder::new_mldsa_pub_key(MlDsaVariant::MlDsa87, pk.clone()).build()
            }
        }
    }

    fn to_cose_cbor(&self) -> Vec<u8> {
        canonicalize_cose_key(self.to_cose_key()).expect("COSE key map encodes deterministically")
    }

    fn to_spki_der(&self) -> Result<Vec<u8>> {
        match self {
            Self::Es256 { .. }
            | Self::EdDsa { .. }
            | Self::MlDsa44 { .. }
            | Self::MlDsa65 { .. }
            | Self::MlDsa87 { .. } => RustCryptoPublicKey::der_from_cose_key(&self.to_cose_key())
                .map_err(|_| Error::malformed("COSE_Key", "failed to encode SPKI DER")),
            Self::Rs256 { n, e } => {
                let rsa_pub_der = RsaPublicKeyAsn1 {
                    modulus: UintRef::new(n).map_err(|err| Error::malformed("RSA modulus", err))?,
                    public_exponent: UintRef::new(e)
                        .map_err(|err| Error::malformed("RSA exponent", err))?,
                }
                .to_der()
                .map_err(|err| Error::malformed("RSA SPKI", err))?;
                let spki = SubjectPublicKeyInfoRef {
                    algorithm: AlgorithmIdentifierRef {
                        oid: OID_RSA_ENCRYPTION,
                        parameters: Some(AnyRef::from(Null)),
                    },
                    subject_public_key: BitStringRef::from_bytes(&rsa_pub_der)
                        .map_err(|err| Error::malformed("RSA SPKI", err))?,
                };
                spki.to_der()
                    .map_err(|err| Error::malformed("RSA SPKI", err))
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
            Self::MlDsa44 { pk } => verify_ml_dsa_sig::<MlDsa44>(
                pk,
                signed_data,
                signature,
                "passkey ML-DSA-44 assertion",
            ),
            Self::MlDsa65 { pk } => verify_ml_dsa_sig::<MlDsa65>(
                pk,
                signed_data,
                signature,
                "passkey ML-DSA-65 assertion",
            ),
            Self::MlDsa87 { pk } => verify_ml_dsa_sig::<MlDsa87>(
                pk,
                signed_data,
                signature,
                "passkey ML-DSA-87 assertion",
            ),
        }
    }
}

fn verify_ml_dsa_sig<P: MlDsaParams>(
    pk_bytes: &[u8],
    signed_data: &[u8],
    signature: &[u8],
    label: &'static str,
) -> Result<()> {
    let encoded_vk =
        EncodedVerifyingKey::<P>::try_from(pk_bytes).map_err(|_| Error::BadSignature(label))?;
    let vk = MlDsaVerifyingKey::<P>::decode(&encoded_vk);
    let sig = MlDsaSignature::<P>::try_from(signature).map_err(|_| Error::BadSignature(label))?;
    vk.verify(signed_data, &sig)
        .map_err(|_| Error::BadSignature(label))
}

fn find_cose_int(cose: &CoseKey, label: i64) -> Result<i64> {
    cose.params
        .iter()
        .find_map(|(k, v)| match (k, v) {
            (Label::Int(ki), CborValue::Integer(vi)) if *ki == label => i64::try_from(*vi).ok(),
            _ => None,
        })
        .ok_or_else(|| Error::malformed("COSE_Key", format!("missing integer field {label}")))
}

fn find_cose_bytes(cose: &CoseKey, label: i64) -> Result<&[u8]> {
    cose.params
        .iter()
        .find_map(|(k, v)| match (k, v) {
            (Label::Int(ki), CborValue::Bytes(b)) if *ki == label => Some(b.as_slice()),
            _ => None,
        })
        .ok_or_else(|| Error::malformed("COSE_Key", format!("missing byte field {label}")))
}

fn parse_cose_ec2(cose: &CoseKey) -> Result<ParsedCosePublicKey> {
    if cose.params.len() != 3 {
        return Err(Error::malformed(
            "COSE_Key",
            "unexpected parameters in ES256 COSE_Key",
        ));
    }
    if find_cose_int(cose, iana::Ec2KeyParameter::Crv.to_i64())?
        != iana::EllipticCurve::P_256.to_i64()
    {
        return Err(Error::malformed(
            "COSE_Key",
            "ES256 key must use curve P-256 (1)",
        ));
    }
    let x: [u8; 32] = find_cose_bytes(cose, iana::Ec2KeyParameter::X.to_i64())?
        .try_into()
        .map_err(|_| Error::malformed("COSE_Key", "ES256 x must be 32 bytes"))?;
    let y: [u8; 32] = find_cose_bytes(cose, iana::Ec2KeyParameter::Y.to_i64())?
        .try_into()
        .map_err(|_| Error::malformed("COSE_Key", "ES256 y must be 32 bytes"))?;
    RustCryptoPublicKey::der_from_cose_key(cose)
        .map_err(|_| Error::malformed("COSE_Key", "invalid P-256 curve point"))?;
    Ok(ParsedCosePublicKey::Es256 { x, y })
}

fn parse_cose_okp(cose: &CoseKey) -> Result<ParsedCosePublicKey> {
    if cose.params.len() != 2 {
        return Err(Error::malformed(
            "COSE_Key",
            "unexpected parameters in EdDSA COSE_Key",
        ));
    }
    if find_cose_int(cose, iana::OkpKeyParameter::Crv.to_i64())?
        != iana::EllipticCurve::Ed25519.to_i64()
    {
        return Err(Error::malformed(
            "COSE_Key",
            "EdDSA key must use curve Ed25519 (6)",
        ));
    }
    let x: [u8; 32] = find_cose_bytes(cose, iana::OkpKeyParameter::X.to_i64())?
        .try_into()
        .map_err(|_| Error::malformed("COSE_Key", "Ed25519 x must be 32 bytes"))?;
    RustCryptoPublicKey::der_from_cose_key(cose)
        .map_err(|_| Error::malformed("COSE_Key", "invalid Ed25519 public key"))?;
    Ok(ParsedCosePublicKey::EdDsa { x })
}

fn parse_cose_rsa(cose: &CoseKey) -> Result<ParsedCosePublicKey> {
    if cose.params.len() != 2 {
        return Err(Error::malformed(
            "COSE_Key",
            "unexpected parameters in RS256 COSE_Key",
        ));
    }
    let n = find_cose_bytes(cose, iana::RsaKeyParameter::N.to_i64())?;
    let e = find_cose_bytes(cose, iana::RsaKeyParameter::E.to_i64())?;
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

fn parse_cose_akp(cose: &CoseKey, alg: iana::Algorithm) -> Result<ParsedCosePublicKey> {
    if cose.params.len() != 1 {
        return Err(Error::malformed(
            "COSE_Key",
            "unexpected parameters in ML-DSA COSE_Key",
        ));
    }
    let pk = find_cose_bytes(cose, iana::AkpKeyParameter::Pub.to_i64())?.to_vec();
    RustCryptoPublicKey::der_from_cose_key(cose)
        .map_err(|_| Error::malformed("COSE_Key", "invalid ML-DSA verifying key"))?;
    match alg {
        iana::Algorithm::ML_DSA_44 => Ok(ParsedCosePublicKey::MlDsa44 { pk }),
        iana::Algorithm::ML_DSA_65 => Ok(ParsedCosePublicKey::MlDsa65 { pk }),
        iana::Algorithm::ML_DSA_87 => Ok(ParsedCosePublicKey::MlDsa87 { pk }),
        _ => unreachable!("matched ML-DSA variant"),
    }
}

fn parse_cose_public_key(cose_bytes: &[u8]) -> Result<ParsedCosePublicKey> {
    let val = decode_canonical_cbor(cose_bytes)?;
    let cose = CoseKey::from_cbor_value(val).map_err(|e| Error::malformed("COSE_Key", e))?;
    if !cose.key_id.is_empty() || !cose.key_ops.is_empty() || !cose.base_iv.is_empty() {
        return Err(Error::malformed(
            "COSE_Key",
            "unexpected optional COSE key parameters",
        ));
    }
    let Some(coset::Algorithm::Assigned(alg)) = cose.alg else {
        return Err(Error::malformed(
            "COSE_Key",
            "missing or unrecognized COSE algorithm",
        ));
    };
    let coset::KeyType::Assigned(kty) = cose.kty else {
        return Err(Error::malformed(
            "COSE_Key",
            "missing or unrecognized COSE key type",
        ));
    };

    match (kty, alg) {
        (iana::KeyType::EC2, iana::Algorithm::ES256) => parse_cose_ec2(&cose),
        (iana::KeyType::OKP, iana::Algorithm::EdDSA) => parse_cose_okp(&cose),
        (iana::KeyType::RSA, iana::Algorithm::RS256) => parse_cose_rsa(&cose),
        (
            iana::KeyType::AKP,
            iana::Algorithm::ML_DSA_44 | iana::Algorithm::ML_DSA_65 | iana::Algorithm::ML_DSA_87,
        ) => parse_cose_akp(&cose, alg),
        _ => Err(Error::Protocol(format!(
            "unsupported COSE key type/alg ({}, {})",
            kty as i64, alg as i64
        ))),
    }
}

// ── PKCS#8 / SPKI / SEC1 / PKCS#1 Key Normalization ──────────────────────────

struct ParsedPrivateKey {
    algorithm: PasskeyAlgorithm,
    pkcs8_der: Zeroizing<Vec<u8>>,
    public_key_cose: Vec<u8>,
}

fn encode_ed25519_pkcs8_v2(seed: &[u8; 32], pub_key: &[u8; 32]) -> Result<Zeroizing<Vec<u8>>> {
    let seed_octet =
        OctetStringRef::new(seed).map_err(|e| Error::malformed("Ed25519 PKCS#8", e))?;
    let inner_der = Zeroizing::new(
        seed_octet
            .to_der()
            .map_err(|e| Error::malformed("Ed25519 PKCS#8", e))?,
    );
    let info = PrivateKeyInfoRef {
        algorithm: AlgorithmIdentifierRef {
            oid: OID_ED25519,
            parameters: None,
        },
        private_key: OctetStringRef::new(&inner_der)
            .map_err(|e| Error::malformed("Ed25519 PKCS#8", e))?,
        public_key: Some(
            BitStringRef::from_bytes(pub_key).map_err(|e| Error::malformed("Ed25519 PKCS#8", e))?,
        ),
    };
    let doc =
        SecretDocument::encode_msg(&info).map_err(|e| Error::malformed("Ed25519 PKCS#8", e))?;
    Ok(Zeroizing::new(doc.as_bytes().to_vec()))
}

fn encode_rsa_pkcs8_v1(pkcs1_der: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    let info = PrivateKeyInfoRef::new(
        AlgorithmIdentifierRef {
            oid: OID_RSA_ENCRYPTION,
            parameters: Some(AnyRef::from(Null)),
        },
        OctetStringRef::new(pkcs1_der).map_err(|e| Error::malformed("RSA PKCS#8", e))?,
    );
    let doc = SecretDocument::encode_msg(&info).map_err(|e| Error::malformed("RSA PKCS#8", e))?;
    Ok(Zeroizing::new(doc.as_bytes().to_vec()))
}

fn decode_pem_if_present(raw: &[u8]) -> Result<Option<(String, Zeroizing<Vec<u8>>)>> {
    let Ok(text) = std::str::from_utf8(raw) else {
        return Ok(None);
    };
    let trimmed = text.trim();
    if !trimmed.starts_with("-----BEGIN ") {
        return Ok(None);
    }
    let (label, der_bytes) =
        pem::decode_vec(trimmed.as_bytes()).map_err(|e| Error::malformed("PEM private key", e))?;
    Ok(Some((label.to_owned(), Zeroizing::new(der_bytes))))
}

fn parsed_p256_from_scalar(
    scalar: &[u8; 32],
    embedded_pub: Option<&[u8]>,
    outer_pub: Option<&[u8]>,
) -> Result<ParsedPrivateKey> {
    let signing = P256SigningKey::from_bytes(scalar.into())
        .map_err(|_| Error::malformed("P-256 private key", "scalar out of range"))?;
    let point = signing.verifying_key().to_sec1_point(false);
    let sec1: [u8; 65] = point
        .as_bytes()
        .try_into()
        .map_err(|_| Error::malformed("P-256 public key", "unexpected SEC1 point length"))?;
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
    let secret = p256::SecretKey::from_bytes(scalar.into())
        .map_err(|_| Error::malformed("P-256 private key", "scalar out of range"))?;
    let doc = secret
        .to_pkcs8_der()
        .map_err(|e| Error::malformed("P-256 PKCS#8", e))?;
    Ok(ParsedPrivateKey {
        algorithm: PasskeyAlgorithm::Es256,
        pkcs8_der: Zeroizing::new(doc.as_bytes().to_vec()),
        public_key_cose: ParsedCosePublicKey::Es256 { x, y }.to_cose_cbor(),
    })
}

fn parse_p256_ec_private_key(
    ec_priv_der: &[u8],
    outer_pub: Option<&[u8]>,
) -> Result<ParsedPrivateKey> {
    let ec =
        EcPrivateKey::from_der(ec_priv_der).map_err(|e| Error::malformed("ECPrivateKey", e))?;
    if let Some(EcParameters::NamedCurve(oid)) = ec.parameters
        && oid != OID_PRIME256V1
    {
        return Err(Error::malformed("ECPrivateKey", "curve is not P-256"));
    }
    if ec.private_key.is_empty() || ec.private_key.len() > 32 {
        return Err(Error::malformed(
            "ECPrivateKey",
            "invalid P-256 scalar length",
        ));
    }
    let mut scalar = Zeroizing::new([0u8; 32]);
    scalar[32 - ec.private_key.len()..].copy_from_slice(ec.private_key);
    parsed_p256_from_scalar(&scalar, ec.public_key, outer_pub)
}

fn parse_ed25519_pkcs8(info: &PrivateKeyInfoRef<'_>, pkcs8_der: &[u8]) -> Result<ParsedPrivateKey> {
    if info.algorithm.parameters.is_some() {
        return Err(Error::malformed(
            "Ed25519 PKCS#8",
            "unexpected algorithm parameters",
        ));
    }
    let pair = Ed25519KeyPair::from_pkcs8_maybe_unchecked(pkcs8_der)
        .map_err(|_| Error::malformed("Ed25519 PKCS#8", "invalid key"))?;
    let pub_bytes: [u8; 32] = pair
        .public_key()
        .as_ref()
        .try_into()
        .map_err(|_| Error::malformed("Ed25519", "unexpected public key length"))?;
    if let Some(outer_pk) = info.public_key
        && outer_pk.as_bytes() != Some(pub_bytes.as_slice())
    {
        return Err(Error::malformed(
            "Ed25519 PKCS#8",
            "outer public key does not match private key",
        ));
    }
    let seed_octet = <&OctetStringRef>::from_der(info.private_key.as_bytes())
        .map_err(|e| Error::malformed("Ed25519 PKCS#8", e))?;
    let mut seed = Zeroizing::new([0u8; 32]);
    let arr: [u8; 32] = seed_octet
        .as_bytes()
        .try_into()
        .map_err(|_| Error::malformed("Ed25519 PKCS#8", "seed must be 32 bytes"))?;
    seed.copy_from_slice(&arr);

    let canonical = encode_ed25519_pkcs8_v2(&seed, &pub_bytes)?;
    Ok(ParsedPrivateKey {
        algorithm: PasskeyAlgorithm::EdDsa,
        pkcs8_der: canonical,
        public_key_cose: ParsedCosePublicKey::EdDsa { x: pub_bytes }.to_cose_cbor(),
    })
}

fn parse_rsa_pkcs1(pkcs1_der: &[u8]) -> Result<ParsedPrivateKey> {
    let pair = RsaKeyPair::from_der(pkcs1_der)
        .map_err(|_| Error::malformed("RSA private key", "invalid PKCS#1 DER key"))?;
    let comps = RsaPublicKeyComponents::<Vec<u8>>::from(pair.public());
    if comps.n.len() < 256 || comps.n[0] == 0 || comps.e.is_empty() || comps.e[0] == 0 {
        return Err(Error::malformed(
            "RSA private key",
            "invalid RSA modulus or exponent",
        ));
    }
    Ok(ParsedPrivateKey {
        algorithm: PasskeyAlgorithm::Rs256,
        pkcs8_der: encode_rsa_pkcs8_v1(pkcs1_der)?,
        public_key_cose: ParsedCosePublicKey::Rs256 {
            n: comps.n,
            e: comps.e,
        }
        .to_cose_cbor(),
    })
}

fn parse_rsa_pkcs8(info: &PrivateKeyInfoRef<'_>) -> Result<ParsedPrivateKey> {
    if let Some(params) = info.algorithm.parameters
        && !params.is_null()
    {
        return Err(Error::malformed(
            "RSA PKCS#8",
            "invalid algorithm parameters",
        ));
    }
    if info.public_key.is_some() {
        return Err(Error::malformed(
            "RSA PKCS#8",
            "unexpected outer public key in RSA PKCS#8",
        ));
    }
    parse_rsa_pkcs1(info.private_key.as_bytes())
}

fn parse_ml_dsa_seed(seed_bytes: &[u8; 32], alg: PasskeyAlgorithm) -> Result<ParsedPrivateKey> {
    let seed = MlDsaSeed::from(*seed_bytes);
    match alg {
        PasskeyAlgorithm::MlDsa44 => {
            let sk = MlDsaSigningKey::<MlDsa44>::from_seed(&seed);
            let pk = sk.verifying_key().encode().as_slice().to_vec();
            let doc = sk
                .to_pkcs8_der()
                .map_err(|e| Error::malformed("ML-DSA-44 PKCS#8", e))?;
            Ok(ParsedPrivateKey {
                algorithm: alg,
                pkcs8_der: Zeroizing::new(doc.as_bytes().to_vec()),
                public_key_cose: ParsedCosePublicKey::MlDsa44 { pk }.to_cose_cbor(),
            })
        }
        PasskeyAlgorithm::MlDsa65 => {
            let sk = MlDsaSigningKey::<MlDsa65>::from_seed(&seed);
            let pk = sk.verifying_key().encode().as_slice().to_vec();
            let doc = sk
                .to_pkcs8_der()
                .map_err(|e| Error::malformed("ML-DSA-65 PKCS#8", e))?;
            Ok(ParsedPrivateKey {
                algorithm: alg,
                pkcs8_der: Zeroizing::new(doc.as_bytes().to_vec()),
                public_key_cose: ParsedCosePublicKey::MlDsa65 { pk }.to_cose_cbor(),
            })
        }
        PasskeyAlgorithm::MlDsa87 => {
            let sk = MlDsaSigningKey::<MlDsa87>::from_seed(&seed);
            let pk = sk.verifying_key().encode().as_slice().to_vec();
            let doc = sk
                .to_pkcs8_der()
                .map_err(|e| Error::malformed("ML-DSA-87 PKCS#8", e))?;
            Ok(ParsedPrivateKey {
                algorithm: alg,
                pkcs8_der: Zeroizing::new(doc.as_bytes().to_vec()),
                public_key_cose: ParsedCosePublicKey::MlDsa87 { pk }.to_cose_cbor(),
            })
        }
        _ => unreachable!("only ML-DSA algorithms passed here"),
    }
}

fn parse_ml_dsa_pkcs8<P>(
    info: &PrivateKeyInfoRef<'_>,
    pkcs8_der: &[u8],
    alg: PasskeyAlgorithm,
) -> Result<ParsedPrivateKey>
where
    P: MlDsaParams + ml_dsa::pkcs8::spki::AssociatedAlgorithmIdentifier<Params = AnyRef<'static>>,
{
    if info.algorithm.parameters.is_some() {
        return Err(Error::malformed(
            "ML-DSA PKCS#8",
            "unexpected algorithm parameters",
        ));
    }
    let sk = MlDsaSigningKey::<P>::from_pkcs8_der(pkcs8_der)
        .map_err(|e| Error::malformed("ML-DSA PKCS#8", e))?;
    let pk = sk.verifying_key().encode().as_slice().to_vec();
    if let Some(outer_pk) = info.public_key
        && outer_pk.as_bytes() != Some(pk.as_slice())
    {
        return Err(Error::malformed(
            "ML-DSA PKCS#8",
            "outer public key does not match private key",
        ));
    }
    let doc = sk
        .to_pkcs8_der()
        .map_err(|e| Error::malformed("ML-DSA PKCS#8", e))?;
    let cose = match alg {
        PasskeyAlgorithm::MlDsa44 => ParsedCosePublicKey::MlDsa44 { pk },
        PasskeyAlgorithm::MlDsa65 => ParsedCosePublicKey::MlDsa65 { pk },
        PasskeyAlgorithm::MlDsa87 => ParsedCosePublicKey::MlDsa87 { pk },
        _ => unreachable!("only ML-DSA algorithms passed here"),
    }
    .to_cose_cbor();
    Ok(ParsedPrivateKey {
        algorithm: alg,
        pkcs8_der: Zeroizing::new(doc.as_bytes().to_vec()),
        public_key_cose: cose,
    })
}

fn parse_raw_32_private_key(
    expected_alg: Option<PasskeyAlgorithm>,
    key_bytes: &[u8],
) -> Result<ParsedPrivateKey> {
    let mut raw = Zeroizing::new([0u8; 32]);
    raw.copy_from_slice(key_bytes);
    match expected_alg {
        Some(PasskeyAlgorithm::Es256) => parsed_p256_from_scalar(&raw, None, None),
        Some(PasskeyAlgorithm::EdDsa) => {
            let pair = Ed25519KeyPair::from_seed_unchecked(&*raw)
                .map_err(|_| Error::malformed("Ed25519 private key", "invalid 32-byte seed"))?;
            let pub_bytes: [u8; 32] = pair
                .public_key()
                .as_ref()
                .try_into()
                .map_err(|_| Error::malformed("Ed25519", "unexpected public key length"))?;
            let pkcs8_der = encode_ed25519_pkcs8_v2(&raw, &pub_bytes)?;
            Ok(ParsedPrivateKey {
                algorithm: PasskeyAlgorithm::EdDsa,
                pkcs8_der,
                public_key_cose: ParsedCosePublicKey::EdDsa { x: pub_bytes }.to_cose_cbor(),
            })
        }
        Some(
            alg @ (PasskeyAlgorithm::MlDsa44
            | PasskeyAlgorithm::MlDsa65
            | PasskeyAlgorithm::MlDsa87),
        ) => parse_ml_dsa_seed(&raw, alg),
        Some(PasskeyAlgorithm::Rs256) | None => Err(Error::malformed(
            "passkey private key",
            "32-byte raw key requires ES256, EdDSA, or ML-DSA algorithm",
        )),
    }
}

fn parse_pkcs8_private_key(key_bytes: &[u8]) -> Result<ParsedPrivateKey> {
    let info = PrivateKeyInfoRef::from_der(key_bytes)
        .map_err(|e| Error::malformed("passkey PKCS#8", e))?;
    match info.algorithm.oid {
        OID_EC_PUBLIC_KEY => {
            info.algorithm
                .assert_parameters_oid(OID_PRIME256V1)
                .map_err(|_| Error::malformed("PKCS#8 EC", "EC key is not P-256"))?;
            let outer_pub = match info.public_key {
                Some(ref bits) => Some(bits.as_bytes().ok_or_else(|| {
                    Error::malformed("PKCS#8 EC", "non-byte-aligned outer public key")
                })?),
                None => None,
            };
            parse_p256_ec_private_key(info.private_key.as_bytes(), outer_pub)
        }
        OID_ED25519 => parse_ed25519_pkcs8(&info, key_bytes),
        OID_RSA_ENCRYPTION => parse_rsa_pkcs8(&info),
        OID_ML_DSA_44 => parse_ml_dsa_pkcs8::<MlDsa44>(&info, key_bytes, PasskeyAlgorithm::MlDsa44),
        OID_ML_DSA_65 => parse_ml_dsa_pkcs8::<MlDsa65>(&info, key_bytes, PasskeyAlgorithm::MlDsa65),
        OID_ML_DSA_87 => parse_ml_dsa_pkcs8::<MlDsa87>(&info, key_bytes, PasskeyAlgorithm::MlDsa87),
        _ => Err(Error::Protocol("unsupported PKCS#8 key algorithm".into())),
    }
}

fn check_expected_alg(
    expected_alg: Option<PasskeyAlgorithm>,
    parsed: ParsedPrivateKey,
) -> Result<ParsedPrivateKey> {
    if let Some(exp) = expected_alg
        && parsed.algorithm != exp
    {
        return Err(Error::Protocol(format!(
            "expected {} private key, got {}",
            exp, parsed.algorithm
        )));
    }
    Ok(parsed)
}

fn normalize_private_key(
    expected_alg: Option<PasskeyAlgorithm>,
    raw_bytes: &[u8],
) -> Result<ParsedPrivateKey> {
    let pem_decoded = decode_pem_if_present(raw_bytes)?;
    let (pem_label, key_bytes): (Option<&str>, &[u8]) = match pem_decoded.as_ref() {
        Some((label, der)) => (Some(label.as_str()), der.as_slice()),
        None => (None, raw_bytes),
    };

    if let Some(label) = pem_label {
        let parsed = match label {
            "PRIVATE KEY" => parse_pkcs8_private_key(key_bytes)?,
            "EC PRIVATE KEY" => parse_p256_ec_private_key(key_bytes, None)?,
            "RSA PRIVATE KEY" => parse_rsa_pkcs1(key_bytes)?,
            _ => {
                return Err(Error::malformed(
                    "PEM private key",
                    format!("unsupported PEM label {label:?}"),
                ));
            }
        };
        return check_expected_alg(expected_alg, parsed);
    }

    if key_bytes.len() == 32 {
        return parse_raw_32_private_key(expected_alg, key_bytes);
    }

    match parse_pkcs8_private_key(key_bytes) {
        Ok(parsed) => check_expected_alg(expected_alg, parsed),
        Err(_) if expected_alg == Some(PasskeyAlgorithm::Es256) => {
            parse_p256_ec_private_key(key_bytes, None)
        }
        Err(_) if expected_alg == Some(PasskeyAlgorithm::Rs256) => parse_rsa_pkcs1(key_bytes),
        Err(err) => Err(err),
    }
}

fn sign_with_parsed_key(
    alg: PasskeyAlgorithm,
    parsed: &ParsedPrivateKey,
    signed_data: &[u8],
) -> Result<Vec<u8>> {
    match alg {
        PasskeyAlgorithm::Es256 => {
            let secret = p256::SecretKey::from_pkcs8_der(&parsed.pkcs8_der)
                .map_err(|_| Error::Protocol("invalid P-256 PKCS#8 key".into()))?;
            let signing = P256SigningKey::from(secret);
            let sig: p256::ecdsa::Signature = signing.sign(signed_data);
            Ok(sig.to_der().as_bytes().to_vec())
        }
        PasskeyAlgorithm::EdDsa
        | PasskeyAlgorithm::MlDsa44
        | PasskeyAlgorithm::MlDsa65
        | PasskeyAlgorithm::MlDsa87 => {
            let mut secret = RustCryptoSecretKey::from_pkcs8(&parsed.pkcs8_der)
                .map_err(|_| Error::Protocol("invalid PKCS#8 signing key".into()))?;
            Ok(secret.sign(signed_data))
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

// ── passkey-authenticator Adapter & Sans-IO WebAuthn Create / Get ────────────

fn wipe_ctap_passkey(pk: &mut CtapPasskey) {
    for (_, val) in &mut pk.key.params {
        if let CborValue::Bytes(bytes) = val {
            bytes.zeroize();
        }
    }
    pk.credential_id.zeroize();
    pk.rp_id.zeroize();
    if let Some(uh) = &mut pk.user_handle {
        uh.zeroize();
    }
    if let Some(name) = &mut pk.username {
        name.zeroize();
    }
    if let Some(display) = &mut pk.user_display_name {
        display.zeroize();
    }
}

struct DernUserValidation {
    presence: bool,
    verification: bool,
}

#[async_trait::async_trait]
impl UserValidationMethod for DernUserValidation {
    type PasskeyItem = CtapPasskey;

    async fn check_user<'a>(
        &self,
        hint: UiHint<'a, Self::PasskeyItem>,
        _presence: bool,
        _verification: bool,
    ) -> std::result::Result<UserCheck, Ctap2Error> {
        match hint {
            UiHint::InformExcludedCredentialFound(_) => Err(Ctap2Error::CredentialExcluded),
            UiHint::InformNoCredentialsFound => Err(Ctap2Error::NoCredentials),
            UiHint::RequestNewCredential(_, _) | UiHint::RequestExistingCredential(_) => {
                Ok(UserCheck {
                    presence: self.presence,
                    verification: self.verification,
                })
            }
        }
    }

    fn is_presence_enabled(&self) -> bool {
        self.presence
    }

    fn is_verification_enabled(&self) -> Option<bool> {
        Some(self.verification)
    }
}

struct DernCredentialStore {
    credentials: Vec<CtapPasskey>,
    saved: Option<CtapPasskey>,
    excluded_ids: Vec<Vec<u8>>,
}

impl DernCredentialStore {
    fn new(credentials: Vec<CtapPasskey>, excluded_ids: Vec<Vec<u8>>) -> Self {
        Self {
            credentials,
            saved: None,
            excluded_ids,
        }
    }

    fn take_saved(&mut self) -> Result<CtapPasskey> {
        self.saved.take().ok_or_else(|| {
            Error::Protocol("authenticator did not persist created credential".into())
        })
    }
}

impl Drop for DernCredentialStore {
    fn drop(&mut self) {
        for pk in &mut self.credentials {
            wipe_ctap_passkey(pk);
        }
        if let Some(pk) = &mut self.saved {
            wipe_ctap_passkey(pk);
        }
        for id in &mut self.excluded_ids {
            id.zeroize();
        }
    }
}

#[async_trait::async_trait]
impl CredentialStore for DernCredentialStore {
    type PasskeyItem = CtapPasskey;

    async fn find_credentials(
        &self,
        ids: Option<&[webauthn::PublicKeyCredentialDescriptor]>,
        rp_id: &str,
        _user_handle: Option<&[u8]>,
    ) -> std::result::Result<Vec<Self::PasskeyItem>, StatusCode> {
        let matched: Vec<CtapPasskey> = self
            .credentials
            .iter()
            .filter(|pk| {
                pk.rp_id.eq_ignore_ascii_case(rp_id)
                    && match ids {
                        Some(list) => list.iter().any(|d| {
                            d.is_known() && d.id.as_slice() == pk.credential_id.as_slice()
                        }),
                        None => true,
                    }
            })
            .cloned()
            .collect();
        if matched.is_empty() {
            Err(Ctap2Error::NoCredentials.into())
        } else {
            Ok(matched)
        }
    }

    async fn save_credential(
        &mut self,
        mut cred: CtapPasskey,
        _user: make_credential::PublicKeyCredentialUserEntity,
        _rp: make_credential::PublicKeyCredentialRpEntity,
        _options: make_credential::Options,
    ) -> std::result::Result<(), StatusCode> {
        if self
            .excluded_ids
            .iter()
            .any(|id| id.as_slice() == cred.credential_id.as_slice())
        {
            wipe_ctap_passkey(&mut cred);
            return Err(Ctap2Error::CredentialExcluded.into());
        }
        if let Some(prev) = &mut self.saved {
            wipe_ctap_passkey(prev);
        }
        self.saved = Some(cred);
        Ok(())
    }

    async fn update_credential(
        &mut self,
        cred: &Self::PasskeyItem,
    ) -> std::result::Result<(), StatusCode> {
        if let Some(existing) = self
            .credentials
            .iter_mut()
            .find(|pk| pk.credential_id.as_slice() == cred.credential_id.as_slice())
        {
            existing.counter = cred.counter;
        }
        Ok(())
    }

    async fn get_info(&self) -> StoreInfo {
        StoreInfo {
            discoverability: DiscoverabilitySupport::ForcedDiscoverable,
        }
    }
}

fn block_on_ready<F: Future>(fut: F) -> Result<F::Output> {
    fut.now_or_never().ok_or_else(|| {
        Error::Protocol("sans-IO passkey authenticator yielded pending future".into())
    })
}

fn map_ctap_error(status: StatusCode) -> Error {
    match status {
        StatusCode::Known(Ctap2Error::CredentialExcluded) => {
            Error::Protocol("matching credential already exists in excludeCredentials".into())
        }
        StatusCode::Known(Ctap2Error::UnsupportedAlgorithm) => Error::Protocol(
            "pubKeyCredParams contains no supported passkey algorithm (ML-DSA-44/65/87, ES256, or EdDSA)"
                .into(),
        ),
        StatusCode::Known(Ctap2Error::NoCredentials) => {
            Error::NotFound("matching credential not found".into())
        }
        StatusCode::Known(Ctap2Error::OperationDenied) => {
            Error::NotAuthorized("passkey operation denied by user validation".into())
        }
        other => Error::Protocol(format!("CTAP2 authenticator error: {other:?}")),
    }
}

fn build_authenticator(
    store: DernCredentialStore,
    user_verified: bool,
) -> Result<Authenticator<DernCredentialStore, DernUserValidation, RustCryptoBackend>> {
    let mut auth = Authenticator::new(
        Aaguid(DERN_AAGUID),
        store,
        DernUserValidation {
            presence: true,
            verification: user_verified,
        },
        RustCryptoBackend,
    );
    auth.set_make_credential_id_length(CredentialIdLength::from(32));
    auth.set_algorithms(&[
        iana::Algorithm::ML_DSA_44,
        iana::Algorithm::ML_DSA_65,
        iana::Algorithm::ML_DSA_87,
        iana::Algorithm::ES256,
        iana::Algorithm::EdDSA,
    ])
    .map_err(|e| map_ctap_error(e.into()))?;
    Ok(auth)
}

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

    fn flags(self, user_verified: bool) -> Flags {
        let mut flags = Flags::UP;
        if user_verified {
            flags |= Flags::UV;
        }
        match self {
            Self::LocalOnly => {}
            Self::Eligible => flags |= Flags::BE,
            Self::BackedUp => flags |= Flags::BE | Flags::BS,
        }
        flags
    }
}

/// The `clientDataJSON` an assertion for `rp_id` from `origin` over
/// `challenge` carries, exactly as [`get_assertion`] builds it when the
/// request has no `client_data_hash` (same-origin). A provider that must
/// prove user verification over the client data hash before it asserts
/// builds the JSON with this, hashes it with SHA-256 and asserts with that
/// hash, returning this JSON to the caller.
///
/// # Errors
/// A relying party or origin [`validate_rp_and_origin`] refuses, or an
/// empty challenge.
pub fn assertion_client_data_json(rp_id: &str, challenge: &[u8], origin: &str) -> Result<String> {
    validate_rp_and_origin(rp_id, origin)?;
    serialize_client_data_json("webauthn.get", challenge, origin, false)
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
        cross_origin: Some(cross_origin),
    };
    serde_json::to_string(&data).map_err(|e| Error::malformed("clientDataJSON", e))
}

fn build_ctap_make_credential_request(
    req: &PasskeyCreateRequest,
    rp_id: &str,
    client_data_hash: [u8; 32],
) -> make_credential::Request {
    let pub_key_cred_params = req
        .pub_key_cred_params
        .iter()
        .filter_map(|&id| {
            iana::Algorithm::from_i64(id)
                .filter(|alg| PasskeyAlgorithm::from_iana(*alg).is_ok())
                .map(webauthn::PublicKeyCredentialParameters::from)
        })
        .collect();

    let exclude_list = (!req.exclude_credentials.is_empty()).then(|| {
        req.exclude_credentials
            .iter()
            .map(|id| webauthn::PublicKeyCredentialDescriptor {
                ty: webauthn::PublicKeyCredentialType::PublicKey,
                id: id.as_slice().to_vec().into(),
                transports: None,
            })
            .collect()
    });

    make_credential::Request {
        client_data_hash: client_data_hash.to_vec().into(),
        rp: make_credential::PublicKeyCredentialRpEntity {
            id: rp_id.to_owned(),
            name: normalize_opt(req.rp_name.as_deref()),
        },
        user: webauthn::PublicKeyCredentialUserEntity {
            id: req.user_handle.as_slice().to_vec().into(),
            display_name: normalize_opt(req.user_display_name.as_deref())
                .unwrap_or_else(|| req.user_name.clone()),
            name: req.user_name.clone(),
        },
        pub_key_cred_params,
        exclude_list,
        extensions: None,
        options: make_credential::Options {
            rk: true,
            up: true,
            uv: req.user_verified,
        },
        pin_auth: None,
        pin_protocol: None,
    }
}

fn finish_created_credential(
    req: &PasskeyCreateRequest,
    rp_id: String,
    now: u64,
    client_data_json: String,
    attachment: webauthn::AuthenticatorAttachment,
    ctap_resp: &make_credential::Response,
    created_ctap: &CtapPasskey,
) -> Result<PasskeyCreateResponse> {
    let secret_key = RustCryptoSecretKey::from_cose_key(&created_ctap.key)
        .map_err(|_| Error::Protocol("failed to decode generated passkey".into()))?;
    let pkcs8_der = Zeroizing::new(
        secret_key
            .to_pkcs8()
            .map_err(|e| Error::Protocol(format!("failed to encode PKCS#8 key: {e}")))?,
    );
    let pub_cose = secret_key.public_key().to_cose_key();
    let algorithm = match pub_cose.alg {
        Some(coset::Algorithm::Assigned(alg)) => PasskeyAlgorithm::from_iana(alg)?,
        _ => {
            return Err(Error::Protocol(
                "generated key missing COSE algorithm".into(),
            ));
        }
    };
    let public_key_cose = canonicalize_cose_key(pub_cose)?;
    let cred_id = Bytes(created_ctap.credential_id.to_vec());
    let credential = PasskeyCredential {
        rp_id,
        rp_name: normalize_opt(req.rp_name.as_deref()),
        credential_id: cred_id.clone(),
        user_handle: req.user_handle.clone(),
        user_name: req.user_name.clone(),
        user_display_name: normalize_opt(req.user_display_name.as_deref()),
        algorithm,
        private_key: Bytes(pkcs8_der.to_vec()),
        public_key_cose: Bytes(public_key_cose.clone()),
        sign_count: 0,
        created_at: now,
        updated_at: now,
        backup_eligible: true,
        backed_up: true,
        extensions: None,
    };
    let public_key_spki = credential.public_key_spki()?;
    let authenticator_attachment = match attachment {
        webauthn::AuthenticatorAttachment::Platform => "platform".to_owned(),
        webauthn::AuthenticatorAttachment::CrossPlatform => "cross-platform".to_owned(),
    };

    Ok(PasskeyCreateResponse {
        credential,
        credential_id: cred_id,
        attestation_object: Bytes(ctap_resp.as_webauthn_bytes().to_vec()),
        authenticator_data: Bytes(ctap_resp.auth_data.to_vec()),
        client_data_json,
        public_key_cose: Bytes(public_key_cose),
        public_key_spki,
        algorithm: algorithm.cose_id(),
        authenticator_attachment,
        transports: vec!["internal".to_owned(), "hybrid".to_owned()],
    })
}

/// Creates a new W3C `WebAuthn` Level 3 passkey credential and attestation response without IO.
///
/// Enforces `validate_rp_and_origin`, checks `excludeCredentials` against
/// `existing_credential_ids`, prefers post-quantum `ML-DSA` (`-48`/`-49`/`-50`)
/// whenever advertised in `pubKeyCredParams` (falling back to `ES256`/`EdDSA`),
/// drives `passkey_authenticator::Authenticator::make_credential` to build
/// deterministic canonical CTAP2 CBOR `attestationObject`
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

    let client_data_json = serialize_client_data_json(
        "webauthn.create",
        req.challenge.as_slice(),
        &req.origin,
        req.cross_origin,
    )?;
    let client_data_hash = sha256(client_data_json.as_bytes());

    let stub_credentials: Vec<CtapPasskey> = req
        .existing_credential_ids
        .iter()
        .map(|id| CtapPasskey {
            key: CoseKey::default(),
            rp_id: rp_id.clone(),
            credential_id: id.as_slice().to_vec().into(),
            user_handle: Some(req.user_handle.as_slice().to_vec().into()),
            username: Some(req.user_name.clone()),
            user_display_name: normalize_opt(req.user_display_name.as_deref()),
            counter: None,
            extensions: passkey_types::CredentialExtensions::default(),
        })
        .collect();
    let excluded_ids: Vec<Vec<u8>> = req
        .exclude_credentials
        .iter()
        .map(|b| b.as_slice().to_vec())
        .collect();

    let store = DernCredentialStore::new(stub_credentials, excluded_ids);
    let mut auth = build_authenticator(store, req.user_verified)?;
    let ctap_req = build_ctap_make_credential_request(req, &rp_id, client_data_hash);
    let ctap_resp = block_on_ready(auth.make_credential(ctap_req))?.map_err(map_ctap_error)?;
    let attachment = auth.attachment_type();
    let mut created_ctap = auth.store_mut().take_saved()?;

    let result = finish_created_credential(
        req,
        rp_id,
        now,
        client_data_json,
        attachment,
        &ctap_resp,
        &created_ctap,
    );
    wipe_ctap_passkey(&mut created_ctap);
    result
}

fn sign_assertion_with_authenticator(
    cred: &PasskeyCredential,
    req: &PasskeyGetRequest,
    rp_id: &str,
    parsed: &ParsedPrivateKey,
    client_data_hash: [u8; 32],
) -> Result<(Vec<u8>, Vec<u8>)> {
    let secret_key = RustCryptoSecretKey::from_pkcs8(&parsed.pkcs8_der)
        .map_err(|_| Error::Protocol("invalid PKCS#8 signing key".into()))?;
    let ctap_cred = CtapPasskey {
        key: secret_key.to_cose_key(),
        rp_id: rp_id.to_owned(),
        credential_id: cred.credential_id.as_slice().to_vec().into(),
        user_handle: (!cred.user_handle.as_slice().is_empty())
            .then(|| cred.user_handle.as_slice().to_vec().into()),
        username: Some(cred.user_name.clone()),
        user_display_name: cred.user_display_name.clone(),
        // Authenticator::get_assertion increments `Some(counter)` by 1.
        counter: cred.sign_count.checked_sub(1),
        extensions: passkey_types::CredentialExtensions::default(),
    };
    let store = DernCredentialStore::new(vec![ctap_cred], Vec::new());
    let mut auth = build_authenticator(store, req.user_verified)?;
    let allow_list = (!req.allow_credentials.is_empty()).then(|| {
        req.allow_credentials
            .iter()
            .map(|id| webauthn::PublicKeyCredentialDescriptor {
                ty: webauthn::PublicKeyCredentialType::PublicKey,
                id: id.as_slice().to_vec().into(),
                transports: None,
            })
            .collect()
    });
    let ctap_req = get_assertion::Request {
        rp_id: rp_id.to_owned(),
        client_data_hash: client_data_hash.to_vec().into(),
        allow_list,
        extensions: None,
        options: get_assertion::Options {
            up: true,
            uv: req.user_verified,
        },
        pin_auth: None,
        pin_protocol: None,
    };
    let resp = block_on_ready(auth.get_assertion(ctap_req))?.map_err(map_ctap_error)?;
    Ok((resp.auth_data.to_vec(), resp.signature.to_vec()))
}

fn sign_assertion_direct(
    cred: &PasskeyCredential,
    req: &PasskeyGetRequest,
    rp_id: &str,
    backup: BackupState,
    parsed: &ParsedPrivateKey,
    client_data_hash: [u8; 32],
) -> Result<(Vec<u8>, Vec<u8>)> {
    let mut auth = AuthenticatorData::new(
        rp_id,
        (cred.sign_count != 0).then_some(cred.sign_count),
        &RustCryptoBackend,
    );
    auth.flags = backup.flags(req.user_verified);
    let auth_bytes = auth.to_vec();
    let mut signed_data = Zeroizing::new(Vec::with_capacity(auth_bytes.len() + 32));
    signed_data.extend_from_slice(&auth_bytes);
    signed_data.extend_from_slice(&client_data_hash);
    let sig = sign_with_parsed_key(cred.algorithm, parsed, &signed_data)?;
    Ok((auth_bytes, sig))
}

/// Signs a W3C `WebAuthn` Level 3 assertion for `cred` against `req` without IO.
///
/// Validates `rp_id` and `origin`, verifies `cred.rp_id == req.rp_id`, honors
/// `allowCredentials`, constructs `authenticatorData` (`UP=1`, `UV=req.user_verified`,
/// `BE=cred.backup_eligible`, `BS=cred.backed_up`, `signCount`), and signs
/// `authData || clientDataHash` via `passkey-authenticator` / `passkey-crypto`
/// (or `ring` for imported `RS256` keys) using zeroized buffers.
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
    let parsed = normalize_private_key(Some(cred.algorithm), cred.private_key.as_slice())?;
    if parsed.public_key_cose != cred.public_key_cose.as_slice() {
        return Err(Error::Protocol(
            "credential public_key_cose does not match private_key".into(),
        ));
    }

    let (auth_data, signature) =
        if cred.algorithm != PasskeyAlgorithm::Rs256 && cred.backup_eligible && cred.backed_up {
            sign_assertion_with_authenticator(cred, req, &rp_id, &parsed, client_data_hash)?
        } else {
            sign_assertion_direct(cred, req, &rp_id, backup, &parsed, client_data_hash)?
        };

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

// The caller has already validated the locally configured origin. Compare only
// equivalent encodings of that same APK certificate, never another signer or
// the RP website. Keep the original clientDataJSON intact for signature checks.
pub(crate) fn verify_client_origin(expected: &str, received: &str, rp: &str) -> Result<()> {
    use base64::Engine as _;
    use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};

    const APK: &str = "android:apk-key-hash:";
    if received == expected {
        return Ok(());
    }
    let Some(expected_hash) = expected.strip_prefix(APK) else {
        return Err(Error::BadSignature("clientDataJSON origin mismatch"));
    };
    let Some(hash) = received.strip_prefix(APK) else {
        // Report only fixed categories. Never echo provider-controlled data.
        return Err(Error::BadSignature(
            if received == format!("https://{rp}") {
                "clientDataJSON origin mismatch (RP website instead of Android app)"
            } else if received.starts_with("https://") {
                "clientDataJSON origin mismatch (other HTTPS origin)"
            } else {
                "clientDataJSON origin mismatch (unrecognized Android origin)"
            },
        ));
    };
    if matches!(hash.len(), 43 | 44) {
        for engine in [URL_SAFE_NO_PAD, URL_SAFE, STANDARD_NO_PAD, STANDARD] {
            if let Ok(bytes) = engine.decode(hash)
                && bytes.len() == 32
            {
                if b64(&bytes) == expected_hash {
                    return Ok(());
                }
                return Err(Error::BadSignature(
                    "clientDataJSON origin mismatch (different Android signing certificate)",
                ));
            }
        }
    }
    Err(Error::BadSignature(
        "clientDataJSON origin mismatch (malformed Android certificate hash)",
    ))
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
    verify_client_origin(expected_origin, &client_data.origin, expected_rp_id)?;
    // Android Credential Manager can omit crossOrigin for an APK-bound assertion.
    // Verify the original signed JSON bytes, never a normalized replacement.
    if client_data.cross_origin.is_none() && !expected_origin.starts_with("android:apk-key-hash:") {
        return Err(Error::BadSignature("clientDataJSON missing crossOrigin"));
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

/// Extract the credential key from a platform registration. The registration
/// is local and a fresh signed assertion must still prove possession. Platforms
/// may use non-canonical map ordering for the outer attestation object.
pub fn registration_key(raw: &[u8], rp: &str, id: &[u8]) -> Result<Bytes> {
    if raw.len() > 65536 || id.is_empty() || id.len() > 1023 {
        return Err(Error::Protocol("invalid registration size".into()));
    }
    let mut input = raw;
    let value: CborValue =
        ciborium::de::from_reader_with_recursion_limit(&mut input, MAX_CBOR_DEPTH)
            .map_err(|e| Error::malformed("registration", e))?;
    let mut fields = value
        .as_map()
        .ok_or_else(|| Error::malformed("registration", "expected map"))?
        .iter()
        .filter(|(k, _)| k.as_text() == Some("authData"));
    let data = fields
        .next()
        .and_then(|(_, v)| v.as_bytes())
        .ok_or_else(|| Error::malformed("registration", "missing authData"))?;
    if !input.is_empty()
        || fields.next().is_some()
        || data.len() <= 55 + id.len()
        || data[..32] != sha256(rp.as_bytes())
        || data[32] & (FLAG_AT | FLAG_UP | 4) != FLAG_AT | FLAG_UP | 4
        || usize::from(u16::from_be_bytes([data[53], data[54]])) != id.len()
        || &data[55..55 + id.len()] != id
    {
        return Err(Error::Protocol("registration binding mismatch".into()));
    }
    let bytes = &data[55 + id.len()..];
    let mut rest = bytes;
    let _: CborValue = ciborium::de::from_reader_with_recursion_limit(&mut rest, MAX_CBOR_DEPTH)
        .map_err(|e| Error::malformed("registration key", e))?;
    let key = &bytes[..bytes.len() - rest.len()];
    if data[32] & 0x80 != 0 {
        let ext: CborValue =
            ciborium::de::from_reader_with_recursion_limit(&mut rest, MAX_CBOR_DEPTH)
                .map_err(|e| Error::malformed("registration extensions", e))?;
        if ext.as_map().is_none() {
            return Err(Error::Protocol("invalid registration extensions".into()));
        }
    }
    if !rest.is_empty() {
        return Err(Error::Protocol("trailing registration data".into()));
    }
    parse_cose_public_key(key)?;
    Ok(Bytes(key.to_vec()))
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
    fields.extend(extensions_field(cred));
    CustomSection {
        title: PASSKEY_SECTION_TITLE.into(),
        fields,
    }
}

/// The concealed field that keeps [`PasskeyCredential::extensions`].
fn extensions_field(cred: &PasskeyCredential) -> Option<CustomField> {
    cred.extensions.as_ref().map(|json| CustomField {
        label: EXTENSIONS_LABEL.into(),
        value: json.clone(),
        kind: CustomFieldKind::Concealed,
    })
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

    let mut cred = PasskeyCredential::from_import(&PasskeyImport {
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
    cred.extensions = get(EXTENSIONS_LABEL).map(ToOwned::to_owned);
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

#[derive(Debug, Clone, Serialize)]
struct CxfVersion {
    major: u16,
    minor: u16,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct CxfScope {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    urls: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct CxfDocument {
    version: CxfVersion,
    #[serde(skip_serializing_if = "Option::is_none")]
    exporter_rp_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    exporter_display_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    timestamp: Option<u64>,
    accounts: Vec<CxfAccount>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct CxfAccount {
    id: String,
    username: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    full_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    email: Option<String>,
    items: Vec<CxfItem>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct CxfItem {
    id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    creation_at: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    modified_at: Option<u64>,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    subtitle: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    scope: Option<CxfScope>,
    credentials: Vec<serde_json::Value>,
}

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
        cred_map.insert("username".to_owned(), serde_json::json!(cred.user_name));
        if let Some(display) = &cred.user_display_name {
            cred_map.insert("userDisplayName".to_owned(), serde_json::json!(display));
        }
        cred_map.insert(
            "key".to_owned(),
            serde_json::json!(b64(cred.private_key.as_slice())),
        );
        if let Some(extensions) = cred
            .extensions
            .as_deref()
            .and_then(|json| serde_json::from_str(json).ok())
        {
            cred_map.insert("fido2Extensions".to_owned(), extensions);
        }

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

/// Why Dern can't keep a passkey from a CXF document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CxfPasskeyProblem {
    /// A value every passkey needs is missing or isn't text.
    Missing(&'static str),
    /// A binary value isn't base64url, or has a length `WebAuthn` forbids.
    Unreadable(&'static str),
    /// The relying party is not a domain a passkey can belong to.
    RelyingParty,
    /// The private key is not a PKCS#8 key of an algorithm Dern signs with.
    PrivateKey,
    /// The document's public key is not the private key's.
    PublicKeyMismatch,
}

impl fmt::Display for CxfPasskeyProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing(field) => write!(f, "missing {field}"),
            Self::Unreadable(field) => write!(f, "unreadable {field}"),
            Self::RelyingParty => f.write_str("rpId is not a registrable domain"),
            Self::PrivateKey => f.write_str("the private key is of a kind Dern can't use"),
            Self::PublicKeyMismatch => f.write_str("publicKey does not match PKCS#8 private key"),
        }
    }
}

/// One passkey of a CXF document, with where the exporting app kept it.
#[derive(Debug, Clone)]
pub struct CxfPasskey {
    /// The exporting account's username, e-mail address or name, or empty.
    pub account: String,
    /// The collections (vaults or folders) that held it, each with the
    /// titles of the ones around it: `"Work / Servers"`.
    pub collections: Vec<String>,
    /// The exporting app's title for the item it was in.
    pub title: String,
    /// The relying party as the document says it, readable or not.
    pub rp_id: String,
    /// The credential, or why this one can't be kept.
    pub credential: std::result::Result<PasskeyCredential, CxfPasskeyProblem>,
}

/// Wipes every string of a parsed JSON document.
struct WipedJson(serde_json::Value);

impl Drop for WipedJson {
    fn drop(&mut self) {
        wipe_json(&mut self.0);
    }
}

fn wipe_json(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::String(s) => s.zeroize(),
        serde_json::Value::Array(values) => values.iter_mut().for_each(wipe_json),
        serde_json::Value::Object(map) => map.values_mut().for_each(wipe_json),
        _ => {}
    }
}

/// The trimmed text at `key`, unless it is missing, not text or blank.
fn json_text<'a>(value: &'a serde_json::Value, key: &str) -> Option<&'a str> {
    value
        .get(key)?
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// The entries of the array at `key`; none when it isn't one.
fn json_list<'a>(
    value: &'a serde_json::Value,
    key: &str,
) -> impl Iterator<Item = &'a serde_json::Value> {
    value
        .get(key)
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
}

/// Decodes base64url, or the standard alphabet some exporters use instead.
fn cxf_bytes(
    field: &'static str,
    text: &str,
) -> std::result::Result<Zeroizing<Vec<u8>>, CxfPasskeyProblem> {
    let url_safe = Zeroizing::new(text.replace('+', "-").replace('/', "_"));
    unb64(&url_safe)
        .map(Zeroizing::new)
        .map_err(|_| CxfPasskeyProblem::Unreadable(field))
}

/// Which collections hold each item, by account id and item id.
type CxfCollections = BTreeMap<(String, String), Vec<String>>;

fn collect_cxf_collections(
    out: &mut CxfCollections,
    account_id: &str,
    parent: &str,
    collection: &serde_json::Value,
) {
    let title = json_text(collection, "title").unwrap_or_default();
    let path = match (parent, title) {
        ("", title) => title.to_owned(),
        (parent, "") => parent.to_owned(),
        (parent, title) => format!("{parent} / {title}"),
    };
    if !path.is_empty() {
        for link in json_list(collection, "items") {
            let Some(item) = json_text(link, "item") else {
                continue;
            };
            let owner = json_text(link, "account").unwrap_or(account_id);
            let titles = out.entry((owner.to_owned(), item.to_owned())).or_default();
            if !titles.contains(&path) {
                titles.push(path.clone());
            }
        }
    }
    for sub in json_list(collection, "subCollections") {
        collect_cxf_collections(out, account_id, &path, sub);
    }
}

fn read_cxf_credential(
    account: &serde_json::Value,
    item: &serde_json::Value,
    raw: &serde_json::Value,
) -> std::result::Result<PasskeyCredential, CxfPasskeyProblem> {
    let required =
        |field: &'static str| json_text(raw, field).ok_or(CxfPasskeyProblem::Missing(field));
    let rp_id = required("rpId")?;
    let rp_id =
        validate_rp_id_allow_localhost(rp_id, true).map_err(|_| CxfPasskeyProblem::RelyingParty)?;
    let credential_id = cxf_bytes("credentialId", required("credentialId")?)?;
    if credential_id.is_empty() || credential_id.len() > MAX_CREDENTIAL_ID_LEN {
        return Err(CxfPasskeyProblem::Unreadable("credentialId"));
    }
    let user_handle = match json_text(raw, "userHandle") {
        Some(text) => cxf_bytes("userHandle", text)?,
        None => Zeroizing::default(),
    };
    if user_handle.len() > MAX_USER_HANDLE_LEN {
        return Err(CxfPasskeyProblem::Unreadable("userHandle"));
    }
    let key = json_text(raw, "key")
        .or_else(|| json_text(raw, "privateKey"))
        .ok_or(CxfPasskeyProblem::Missing("key"))?;
    let key = cxf_bytes("key", key)?;
    let display_name = json_text(raw, "userDisplayName");
    // CXF says `username`; Dern exported `userName` once, and so may others.
    // The name is only a label, so a passkey without one is still kept.
    let user_name = json_text(raw, "username")
        .or_else(|| json_text(raw, "userName"))
        .or(display_name)
        .or_else(|| json_text(item, "subtitle"))
        .or_else(|| json_text(account, "username"))
        .unwrap_or(&rp_id)
        .to_owned();
    let seconds = |field: &str| item.get(field).and_then(serde_json::Value::as_u64);
    let created_at = seconds("creationAt").unwrap_or(0);
    let mut credential = PasskeyCredential::from_import(&PasskeyImport {
        rp_name: json_text(raw, "rpName").map(ToOwned::to_owned),
        credential_id: Bytes(credential_id.to_vec()),
        user_handle: Bytes(user_handle.to_vec()),
        user_name,
        user_display_name: display_name.map(ToOwned::to_owned),
        algorithm: None,
        private_key: Bytes(key.to_vec()),
        sign_count: raw
            .get("signCount")
            .and_then(serde_json::Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or(0),
        created_at,
        updated_at: seconds("modifiedAt").unwrap_or(created_at),
        backup_eligible: true,
        backed_up: true,
        rp_id,
    })
    // Everything else was checked above.
    .map_err(|_| CxfPasskeyProblem::PrivateKey)?;
    if let Some(public_key) = json_text(raw, "publicKey")
        && *cxf_bytes("publicKey", public_key)? != credential.public_key_cose.as_slice()
    {
        return Err(CxfPasskeyProblem::PublicKeyMismatch);
    }
    credential.extensions = raw
        .get("fido2Extensions")
        .filter(|v| v.as_object().is_some_and(|map| !map.is_empty()))
        .map(ToString::to_string);
    Ok(credential)
}

/// Reads every passkey of a FIDO Alliance CXF JSON document on its own, so one
/// that Dern can't keep never hides the others. Credentials of other types are
/// left out, and so are unknown members. Fails only when the document itself
/// can't be read.
///
/// Every credential has a valid relying party, by the public suffix list, and
/// a public key recomputed from its private key.
pub fn read_cxf_passkeys(json: &str) -> Result<Vec<CxfPasskey>> {
    if json.len() > MAX_CXF_BYTES {
        return Err(Error::malformed("cxf", "document exceeds 16 MiB limit"));
    }
    let doc = WipedJson(serde_json::from_str(json).map_err(|_| {
        // serde_json's own text can quote the document.
        Error::malformed("cxf", "not a JSON document")
    })?);
    let doc = &doc.0;
    let major = doc
        .get("version")
        .and_then(|version| version.get("major"))
        .and_then(serde_json::Value::as_u64)
        .ok_or_else(|| Error::malformed("cxf", "missing version"))?;
    if major > 1 {
        return Err(Error::Protocol(format!(
            "unsupported CXF major version {major}"
        )));
    }
    if !doc.get("accounts").is_some_and(serde_json::Value::is_array) {
        return Err(Error::malformed("cxf", "missing accounts"));
    }
    let mut collections = CxfCollections::new();
    for account in json_list(doc, "accounts") {
        let id = json_text(account, "id").unwrap_or_default();
        for collection in json_list(account, "collections") {
            collect_cxf_collections(&mut collections, id, "", collection);
        }
    }
    let mut out = Vec::new();
    for account in json_list(doc, "accounts") {
        let account_id = json_text(account, "id").unwrap_or_default();
        let account_name = ["username", "email", "fullName"]
            .iter()
            .find_map(|key| json_text(account, key))
            .unwrap_or_default();
        for item in json_list(account, "items") {
            let item_id = json_text(item, "id").unwrap_or_default();
            for raw in json_list(item, "credentials") {
                if json_text(raw, "type") != Some("passkey") {
                    continue;
                }
                out.push(CxfPasskey {
                    account: account_name.to_owned(),
                    collections: collections
                        .get(&(account_id.to_owned(), item_id.to_owned()))
                        .cloned()
                        .unwrap_or_default(),
                    title: json_text(item, "title").unwrap_or_default().to_owned(),
                    rp_id: json_text(raw, "rpId").unwrap_or_default().to_owned(),
                    credential: read_cxf_credential(account, item, raw),
                });
            }
        }
    }
    Ok(out)
}

/// Imports the passkeys of a FIDO Alliance CXF JSON document, all or none:
/// [`read_cxf_passkeys`], failing on the first one that can't be kept.
pub fn import_cxf(json: &str) -> Result<Vec<PasskeyCredential>> {
    read_cxf_passkeys(json)?
        .into_iter()
        .map(|passkey| {
            passkey
                .credential
                .map_err(|problem| Error::malformed("cxf passkey", problem))
        })
        .collect()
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
    fn registration_key_binds_rp_credential_and_attestation() {
        let req = sample_create_req(vec![-7]);
        let created = create_credential(&req, 1_700_000_100).unwrap();
        let raw = created.attestation_object.as_slice();
        let id = created.credential_id.as_slice();
        assert_eq!(
            registration_key(raw, &req.rp_id, id).unwrap(),
            created.public_key_cose
        );
        assert!(registration_key(raw, "other.example", id).is_err());
        assert!(registration_key(raw, &req.rp_id, b"wrong").is_err());
        for n in 0..raw.len() {
            assert!(registration_key(&raw[..n], &req.rp_id, id).is_err());
        }
    }

    #[test]
    fn assertion_client_data_json_is_what_an_assertion_without_a_hash_signs() {
        let created = create_credential(&sample_create_req(vec![-7]), 1_700_000_100).unwrap();
        let challenge = Bytes(b"login-challenge-fresh-nonce".to_vec());
        let origin = "android:apk-key-hash:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
        let json = assertion_client_data_json("github.com", challenge.as_slice(), origin).unwrap();

        let built = get_assertion(
            &created.credential,
            &PasskeyGetRequest::new("github.com", origin, challenge.clone()),
        )
        .unwrap();
        assert_eq!(built.client_data_json, json);

        // Asserting over the JSON's hash signs the same client data and
        // leaves the JSON to the provider.
        let mut hashed = PasskeyGetRequest::new("github.com", origin, Bytes(Vec::new()));
        hashed.client_data_hash = Some(sha256(json.as_bytes()));
        let signed = get_assertion(&created.credential, &hashed).unwrap();
        assert_eq!(signed.client_data_hash, built.client_data_hash);
        assert_eq!(signed.client_data_json, "");

        assert!(assertion_client_data_json("github.com", &[], origin).is_err());
        assert!(
            assertion_client_data_json("github.com", challenge.as_slice(), "https://evil.example")
                .is_err()
        );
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

        // A public-suffix rpId in CXF must be rejected.
        parsed["accounts"][0]["items"][0]["credentials"][0]["rpId"] = serde_json::json!("co.uk");
        assert!(import_cxf(&serde_json::to_string(&parsed).unwrap()).is_err());
    }

    /// A document shaped as the CXF specification says, with the vault names
    /// and member spellings Dern's own export does not have.
    fn spec_shaped_cxf(count: usize) -> serde_json::Value {
        let items: Vec<_> = (0..count)
            .map(|n| {
                let made = create_credential(&sample_create_req(vec![-7]), 1_700_000_111).unwrap();
                serde_json::json!({
                    "id": format!("item-{n}"),
                    "creationAt": 1_700_000_111,
                    "title": format!("Site {n}"),
                    "unknownMember": {"a": [1, null]},
                    "credentials": [{
                        "type": "passkey",
                        "credentialId": made.credential.credential_id_b64(),
                        "rpId": format!("site{n}.example.com"),
                        "username": format!("user{n}"),
                        "userDisplayName": null,
                        "userHandle": b64(&[7; 16]),
                        "key": b64(made.credential.private_key.as_slice()),
                    }, {"type": "basic-auth", "password": "x"}],
                })
            })
            .collect();
        serde_json::json!({
            "version": {"major": 1, "minor": 0},
            "exporterRpId": "example.org",
            "timestamp": 1_700_000_333,
            "accounts": [{
                "id": "account",
                "username": "",
                "email": "alice@example.com",
                "collections": [
                    {"id": "a", "title": "Personal", "items": [{"item": "item-0"}],
                     "subCollections": [
                        {"id": "b", "title": "Games", "items": [{"item": "item-1", "account": "account"}]}
                    ]},
                    {"id": "c", "title": "Work", "items": [{"item": "item-0"}, {"item": "gone"}]},
                ],
                "items": items,
            }],
        })
    }

    #[test]
    fn one_unreadable_cxf_passkey_never_hides_the_others() {
        let mut doc = spec_shaped_cxf(37);
        {
            let mut cred = |n: usize| doc["accounts"][0]["items"][n]["credentials"][0].take();
            let mut broken: Vec<_> = (2..8).map(&mut cred).collect();
            broken[0]["key"] = serde_json::json!("AAAA");
            broken[1]["rpId"] = serde_json::json!("co.uk");
            broken[2]["credentialId"] = serde_json::json!("not base64!");
            broken[3].as_object_mut().unwrap().remove("key");
            // A name is only a label: without one the passkey is still kept.
            broken[4]["username"] = serde_json::json!("");
            // Some exporters use the standard base64 alphabet, padded.
            broken[5]["userHandle"] = serde_json::json!("+/+/+w==");
            for (n, cred) in broken.into_iter().enumerate() {
                doc["accounts"][0]["items"][n + 2]["credentials"][0] = cred;
            }
        }
        let read = read_cxf_passkeys(&doc.to_string()).unwrap();
        assert_eq!(read.len(), 37);
        let problems: Vec<_> = read
            .iter()
            .enumerate()
            .filter_map(|(n, p)| Some((n, *p.credential.as_ref().err()?)))
            .collect();
        assert_eq!(
            problems,
            [
                (2, CxfPasskeyProblem::PrivateKey),
                (3, CxfPasskeyProblem::RelyingParty),
                (4, CxfPasskeyProblem::Unreadable("credentialId")),
                (5, CxfPasskeyProblem::Missing("key")),
            ]
        );
        assert_eq!(read[0].credential.as_ref().unwrap().user_name, "user0");
        assert_eq!(
            read[6].credential.as_ref().unwrap().user_name,
            "site6.example.com"
        );
        assert_eq!(
            read[7].credential.as_ref().unwrap().user_handle.as_slice(),
            [0xfb, 0xff, 0xbf, 0xfb]
        );
        // Where each was kept, and by whom.
        assert_eq!(read[0].collections, ["Personal", "Work"]);
        assert_eq!(read[1].collections, ["Personal / Games"]);
        assert_eq!(read[2].collections, Vec::<String>::new());
        assert_eq!(read[3].rp_id, "co.uk");
        assert_eq!(read[0].account, "alice@example.com");
        // The all-or-none import still refuses the document.
        assert!(import_cxf(&doc.to_string()).is_err());
        assert_eq!(
            import_cxf(&spec_shaped_cxf(3).to_string()).unwrap().len(),
            3
        );
    }

    #[test]
    fn a_cxf_passkey_keeps_its_extensions_in_items_and_exports() {
        let mut doc = spec_shaped_cxf(1);
        let extensions = serde_json::json!({
            "hmacCredentials": {"algorithm": "hmac-sha-256", "credWithUV": "c2VjcmV0"}
        });
        doc["accounts"][0]["items"][0]["credentials"][0]["fido2Extensions"] = extensions.clone();
        let cred = import_cxf(&doc.to_string()).unwrap().remove(0);
        assert!(!format!("{cred:?}").contains("c2VjcmV0"));

        let mut item = cred.to_item_plaintext(None);
        assert_eq!(PasskeyCredential::from_item_plaintext(&item).unwrap(), cred);
        replace_passkey(&mut item, &cred).unwrap();
        assert_eq!(PasskeyCredential::from_item_plaintext(&item).unwrap(), cred);
        let mut login = ItemPlaintext::new("Site", ItemType::parse("#Login").unwrap());
        attach_passkey(&mut login, &cred).unwrap();
        assert_eq!(item_passkeys(&login).unwrap(), std::slice::from_ref(&cred));
        assert!(
            item.sections
                .iter()
                .chain(&login.sections)
                .flat_map(|s| &s.fields)
                .filter(|f| f.value.contains("c2VjcmV0"))
                .all(|f| f.kind == CustomFieldKind::Concealed)
        );

        let exported = export_cxf(&[cred], 1).unwrap();
        let exported: serde_json::Value = serde_json::from_str(&exported).unwrap();
        assert_eq!(
            exported["accounts"][0]["items"][0]["credentials"][0]["fido2Extensions"],
            extensions
        );
    }

    #[test]
    fn a_cxf_document_that_is_not_one_is_refused_without_quoting_it() {
        for text in [
            "",
            "{\"secret",
            "[]",
            "{\"accounts\":[]}",
            "{\"version\":{\"major\":1},\"accounts\":\"secret\"}",
            "{\"version\":{\"major\":2},\"accounts\":[]}",
        ] {
            let error = read_cxf_passkeys(text).unwrap_err().to_string();
            assert!(!error.contains("secret"), "{error}");
        }
        assert!(
            read_cxf_passkeys("{\"version\":{\"major\":1,\"minor\":0},\"accounts\":[]}")
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn canonical_cbor_rejects_malformed_and_non_canonical_inputs() {
        // Empty, truncated, trailing, indefinite length, non-canonical int/len, duplicate/unsorted map keys.
        assert!(decode_canonical_cbor(&[]).is_err());
        assert!(decode_canonical_cbor(&[0x01, 0x02]).is_err()); // trailing bytes
        assert!(decode_canonical_cbor(&[0x5f, 0xff]).is_err()); // indefinite bytes
        assert!(decode_canonical_cbor(&[0x9f, 0xff]).is_err()); // indefinite array
        assert!(decode_canonical_cbor(&[0xbf, 0xff]).is_err()); // indefinite map
        assert!(decode_canonical_cbor(&[0x18, 0x17]).is_err()); // 23 in 2 bytes
        assert!(decode_canonical_cbor(&[0x58, 0x01, 0xaa]).is_err()); // 1-byte bstr with long len
        assert!(decode_canonical_cbor(&[0x45, 0x01, 0x02]).is_err()); // truncated bytes
        assert!(decode_canonical_cbor(&[0xf7]).is_err()); // undefined simple value
        assert!(decode_canonical_cbor(&[0xf9, 0x3c, 0x00]).is_err()); // float
        assert!(decode_canonical_cbor(&[0xc2, 0x41, 0x01]).is_err()); // tag
        // Map { 2: 1, 1: 1 } -> unsorted keys!
        assert!(decode_canonical_cbor(&[0xa2, 0x02, 0x01, 0x01, 0x01]).is_err());
        // Map { 1: 1, 1: 2 } -> duplicate keys!
        assert!(decode_canonical_cbor(&[0xa2, 0x01, 0x01, 0x01, 0x02]).is_err());
        // Nesting beyond MAX_CBOR_DEPTH must reject.
        let mut deep = vec![0x81u8; MAX_CBOR_DEPTH + 1];
        deep.push(0x00);
        assert!(decode_canonical_cbor(&deep).is_err());
        // Huge length prefix must reject cleanly without OOM.
        assert!(
            decode_canonical_cbor(&[0x5b, 0x7f, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]).is_err()
        );

        // COSE_Key validation rejects trailing bytes, unsorted/duplicate keys, leaked private keys, wrong crv, kid.
        let created = create_credential(&sample_create_req(vec![-8]), 1_700_000_000).unwrap();
        let mut with_trailing = created.public_key_cose.as_slice().to_vec();
        with_trailing.push(0x00);
        assert!(parse_cose_public_key(&with_trailing).is_err());

        // Valid Ed25519 COSE key with extra private param `D = -4` (`0x23`).
        let mut raw_cose = decode_canonical_cbor(created.public_key_cose.as_slice())
            .unwrap()
            .into_map()
            .unwrap();
        let mut leaked_priv = raw_cose.clone();
        leaked_priv.push((CborValue::from(-4), CborValue::Bytes(vec![0x11; 32])));
        let mut leaked_bytes = Vec::new();
        ciborium::ser::into_writer(&CborValue::Map(leaked_priv), &mut leaked_bytes).unwrap();
        assert!(parse_cose_public_key(&leaked_bytes).is_err());

        // Optional `kid` (`2`) must be rejected.
        let mut with_kid = raw_cose.clone();
        with_kid.insert(1, (CborValue::from(2), CborValue::Bytes(b"k".to_vec())));
        let mut kid_bytes = Vec::new();
        ciborium::ser::into_writer(&CborValue::Map(with_kid), &mut kid_bytes).unwrap();
        assert!(parse_cose_public_key(&kid_bytes).is_err());

        // Wrong curve (`P-256` curve `1` inside OKP EdDSA key).
        if let Some((_, crv_val)) = raw_cose.iter_mut().find(|(k, _)| *k == CborValue::from(-1)) {
            *crv_val = CborValue::from(1);
        }
        let mut bad_crv_bytes = Vec::new();
        ciborium::ser::into_writer(&CborValue::Map(raw_cose), &mut bad_crv_bytes).unwrap();
        assert!(parse_cose_public_key(&bad_crv_bytes).is_err());

        // Duplicate keys in COSE_Key map (`{1: 1, 1: 1, 3: -8, -1: 6, -2: b'...32...'}`).
        let dup_cose = CborValue::Map(vec![
            (CborValue::from(1), CborValue::from(1)),
            (CborValue::from(1), CborValue::from(1)),
            (CborValue::from(3), CborValue::from(-8)),
            (CborValue::from(-1), CborValue::from(6)),
            (CborValue::from(-2), CborValue::Bytes(vec![0x01; 32])),
        ]);
        let mut dup_bytes = Vec::new();
        ciborium::ser::into_writer(&dup_cose, &mut dup_bytes).unwrap();
        assert!(parse_cose_public_key(&dup_bytes).is_err());
    }

    fn assert_ml_dsa_create_and_spki(
        alg: PasskeyAlgorithm,
        expected_oid: ObjectIdentifier,
        expected_pk_len: usize,
    ) -> PasskeyCreateResponse {
        let mut req = sample_create_req(vec![alg.cose_id()]);
        req.user_verified = true;
        let created = create_credential(&req, 1_700_001_000).unwrap();
        assert_eq!(created.credential.algorithm, alg);
        assert_eq!(created.algorithm, alg.cose_id());
        assert_eq!(created.authenticator_attachment, "platform");
        assert_eq!(created.credential_id.as_slice().len(), 32);
        assert_eq!(PasskeyAlgorithm::parse(alg.name()).unwrap(), alg);
        assert_eq!(PasskeyAlgorithm::from_cose_id(alg.cose_id()).unwrap(), alg);

        let att =
            verify_attestation_object(created.attestation_object.as_slice(), "github.com").unwrap();
        assert_eq!(att.fmt, "none");
        assert_eq!(att.flags, 0x5d);
        assert_eq!(att.credential_id, created.credential_id);
        assert_eq!(att.public_key_cose, created.public_key_cose);
        let cose = CoseKey::from_slice(created.public_key_cose.as_slice()).unwrap();
        assert_eq!(cose.kty, coset::KeyType::Assigned(iana::KeyType::AKP));
        let pk_bytes = find_cose_bytes(&cose, iana::AkpKeyParameter::Pub.to_i64()).unwrap();
        assert_eq!(pk_bytes.len(), expected_pk_len);

        let spki = SubjectPublicKeyInfoRef::from_der(created.public_key_spki.as_slice()).unwrap();
        assert_eq!(spki.algorithm.oid, expected_oid);
        assert!(spki.algorithm.parameters.is_none());
        assert_eq!(spki.subject_public_key.as_bytes().unwrap(), pk_bytes);

        let imported_inferred = PasskeyCredential::from_import(&PasskeyImport {
            rp_id: "github.com".into(),
            rp_name: Some("GitHub".into()),
            credential_id: created.credential_id.clone(),
            user_handle: created.credential.user_handle.clone(),
            user_name: "alice".into(),
            user_display_name: Some("Alice Example".into()),
            algorithm: None,
            private_key: created.credential.private_key.clone(),
            sign_count: 0,
            created_at: 1_700_001_000,
            updated_at: 1_700_001_000,
            backup_eligible: true,
            backed_up: true,
        })
        .unwrap();
        assert_eq!(imported_inferred, created.credential);
        created
    }

    fn assert_ml_dsa_seed_and_assertions(alg: PasskeyAlgorithm, created: &PasskeyCreateResponse) {
        let raw_cred = PasskeyCredential::from_import(&PasskeyImport {
            rp_id: "example.com".into(),
            rp_name: None,
            credential_id: Bytes(vec![0x55; 32]),
            user_handle: Bytes(vec![0x66; 16]),
            user_name: "pqc-user".into(),
            user_display_name: None,
            algorithm: Some(alg),
            private_key: Bytes(vec![0x37u8; 32]),
            sign_count: 3,
            created_at: 100,
            updated_at: 200,
            backup_eligible: false,
            backed_up: false,
        })
        .unwrap();
        assert_eq!(raw_cred.algorithm, alg);
        assert_eq!(raw_cred.private_key.as_slice().len(), 54);

        let local_hash = sha256(b"local-only-ml-dsa");
        let mut local_get =
            PasskeyGetRequest::new("example.com", "https://example.com", Bytes(Vec::new()));
        local_get.client_data_hash = Some(local_hash);
        local_get.user_verified = false;
        let local_assertion = get_assertion(&raw_cred, &local_get).unwrap();
        assert_eq!(local_assertion.authenticator_data.as_slice()[32], 0x01);
        assert_eq!(
            &local_assertion.authenticator_data.as_slice()[33..37],
            &3u32.to_be_bytes()
        );
        verify_assertion(
            raw_cred.public_key_cose.as_slice(),
            "example.com",
            local_assertion.authenticator_data.as_slice(),
            &local_hash,
            local_assertion.signature.as_slice(),
        )
        .unwrap();

        let get_challenge = Bytes(b"pqc-webauthn-assertion-challenge".to_vec());
        let mut get_req =
            PasskeyGetRequest::new("github.com", "https://github.com", get_challenge.clone());
        get_req.allow_credentials = vec![created.credential_id.clone()];
        let assertion = get_assertion(&created.credential, &get_req).unwrap();
        assert_eq!(assertion.authenticator_data.as_slice()[32], 0x1d);
        verify_assertion_response(
            created.public_key_cose.as_slice(),
            "github.com",
            "https://github.com",
            get_challenge.as_slice(),
            &assertion,
        )
        .unwrap();

        let mut tampered = assertion;
        tampered.signature.0[0] ^= 0xff;
        assert!(
            verify_assertion_response(
                created.public_key_cose.as_slice(),
                "github.com",
                "https://github.com",
                get_challenge.as_slice(),
                &tampered,
            )
            .is_err()
        );

        let pt = created.credential.to_item_plaintext(None);
        assert_eq!(
            PasskeyCredential::from_item_plaintext(&pt).unwrap(),
            created.credential
        );
        let cxf = export_cxf(std::slice::from_ref(&created.credential), 1_700_001_050).unwrap();
        assert_eq!(import_cxf(&cxf).unwrap(), vec![created.credential.clone()]);
    }

    #[test]
    fn create_assert_spki_pkcs8_and_cxf_round_trip_for_ml_dsa_variants() {
        for (alg, expected_oid, expected_pk_len) in [
            (PasskeyAlgorithm::MlDsa44, OID_ML_DSA_44, 1312usize),
            (PasskeyAlgorithm::MlDsa65, OID_ML_DSA_65, 1952usize),
            (PasskeyAlgorithm::MlDsa87, OID_ML_DSA_87, 2592usize),
        ] {
            let created = assert_ml_dsa_create_and_spki(alg, expected_oid, expected_pk_len);
            assert_ml_dsa_seed_and_assertions(alg, &created);
        }
    }

    #[test]
    fn ml_dsa_is_preferred_when_rp_advertises_ml_dsa_with_classical_algs() {
        for (params, expected) in [
            (vec![-7, -48], PasskeyAlgorithm::MlDsa44),
            (vec![-8, -7, -49], PasskeyAlgorithm::MlDsa65),
            (vec![-257, -7, -8, -50], PasskeyAlgorithm::MlDsa87),
            (vec![-49, -48], PasskeyAlgorithm::MlDsa65),
            (vec![-999, -49, -7], PasskeyAlgorithm::MlDsa65),
            (vec![-999, -7], PasskeyAlgorithm::Es256),
            (vec![-7, -8], PasskeyAlgorithm::Es256),
            (vec![-8, -7], PasskeyAlgorithm::EdDsa),
        ] {
            let created = create_credential(&sample_create_req(params), 1_700_000_000).unwrap();
            assert_eq!(created.credential.algorithm, expected);
            assert_eq!(created.algorithm, expected.cose_id());
        }

        // user_verified = false clears UV flag in attestation and assertion.
        let mut req = sample_create_req(vec![-49]);
        req.user_verified = false;
        let created = create_credential(&req, 1_700_000_000).unwrap();
        assert_eq!(created.authenticator_data.as_slice()[32], 0x59); // UP|BE|BS|AT (no UV)
        let mut get_req =
            PasskeyGetRequest::new("github.com", "https://github.com", Bytes(b"c".to_vec()));
        get_req.user_verified = false;
        let assertion = get_assertion(&created.credential, &get_req).unwrap();
        assert_eq!(assertion.authenticator_data.as_slice()[32], 0x19); // UP|BE|BS (no UV)
    }

    #[test]
    fn pem_and_pkcs8_v2_and_spki_validation() {
        // PEM PRIVATE KEY round-trip for P-256 and ML-DSA-65.
        for alg_id in [-7i64, -49i64] {
            let created =
                create_credential(&sample_create_req(vec![alg_id]), 1_700_000_000).unwrap();
            let pem_str = der::pem::encode_string(
                "PRIVATE KEY",
                der::pem::LineEnding::LF,
                created.credential.private_key.as_slice(),
            )
            .unwrap();
            let imported = PasskeyCredential::from_import(&PasskeyImport {
                rp_id: "github.com".into(),
                rp_name: Some("GitHub".into()),
                credential_id: created.credential_id.clone(),
                user_handle: created.credential.user_handle.clone(),
                user_name: "alice".into(),
                user_display_name: Some("Alice Example".into()),
                algorithm: None,
                private_key: Bytes(pem_str.into_bytes()),
                sign_count: 0,
                created_at: 1_700_000_000,
                updated_at: 1_700_000_000,
                backup_eligible: true,
                backed_up: true,
            })
            .unwrap();
            assert_eq!(imported, created.credential);

            // Corrupt PKCS#8 v2 outer public key must be rejected.
            let mut info =
                PrivateKeyInfoRef::from_der(created.credential.private_key.as_slice()).unwrap();
            let mut fake_pub = vec![0xaa; 65];
            fake_pub[0] = 0x04;
            let fake_bits = BitStringRef::from_bytes(&fake_pub).unwrap();
            info.public_key = Some(fake_bits);
            let bad_v2 = info.to_der().unwrap();
            assert!(normalize_private_key(Some(created.credential.algorithm), &bad_v2).is_err());
        }

        // Ed25519 PKCS#8 v2 mismatched outer public key must be rejected.
        let ed = create_credential(&sample_create_req(vec![-8]), 1_700_000_000).unwrap();
        let mut bad_ed = ed.credential.private_key.as_slice().to_vec();
        let last = bad_ed.len() - 1;
        bad_ed[last] ^= 0xff;
        assert!(normalize_private_key(Some(PasskeyAlgorithm::EdDsa), &bad_ed).is_err());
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
