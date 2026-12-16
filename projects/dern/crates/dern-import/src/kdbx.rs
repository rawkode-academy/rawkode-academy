//! Direct encrypted `KeePassXC` / `KeePass2` (`.kdbx` v3 & v4) database importer.
//!
//! Enforces [`ImportLimits`] against unencrypted `KDBX3`/`KDBX4` outer headers
//! and the ciphertext length before running any key derivation, validates
//! XML/hex/raw keyfiles cleanly, delegates decryption and XML parsing to the
//! `keepass` crate, and maps groups, Recycle Bin state, history, bounded
//! attachments, custom fields, and `TOTP` secrets into an [`ImportBatch`].
//!
//! The `keepass` crate decompresses a gzip inner payload, and gzip-compressed
//! `Meta/Binaries`, in full and without an output cap, and it offers no hook
//! to bound them. So before handing the file to [`keepass::Database::open`],
//! [`payload`] derives the key, checks it, decrypts the payload and
//! decompresses it through a counter that stops at
//! `max_total_decompressed_bytes`. A database that would expand past the
//! limit is rejected before `keepass` inflates it. The key derivation runs a
//! second time inside `keepass`, which is the price of that bound.

use std::collections::HashMap;
use std::fmt;
use std::io::Cursor;

use base64::Engine as _;
use dern_core::item::{
    CustomField, CustomFieldKind, CustomSection, ItemPlaintext, ItemType, UrlMatchMode,
};
use dern_core::totp::{
    DEFAULT_TOTP_DIGITS, DEFAULT_TOTP_PERIOD_SECS, MAX_TOTP_DIGITS, MAX_TOTP_PERIOD_SECS,
    MIN_TOTP_DIGITS, MIN_TOTP_PERIOD_SECS, validate_totp_secret,
};
use keepass::DatabaseKey;
use keepass::db::{Entry, GroupId, GroupRef, Value};
use keepass::error::{
    BlockStreamError, CryptographyError, DatabaseFormatError, DatabaseKeyError, DatabaseOpenError,
    Kdbx3OpenError, Kdbx3OuterHeaderError, Kdbx4OpenError, Kdbx4OuterHeaderError,
};
use quick_xml::events::Event;
use quick_xml::{Reader, XmlVersion};
use sha2::{Digest as _, Sha256};
use zeroize::{Zeroize, Zeroizing};

use crate::error::{ImportError, Result};
use crate::model::{
    ImportBatch, ImportLimits, ImportSource, ImportWarning, ImportedAttachment, ImportedItem,
    WarningCode,
};
use crate::normalize::{
    normalize_login_url, normalize_totp, normalize_url_binding, sanitize_item_name,
    sanitize_vault_name,
};

const KDBX_MAGIC_1: [u8; 4] = [0x03, 0xD9, 0xA2, 0x9A];
const KDBX_MAGIC_2: [u8; 4] = [0x67, 0xFB, 0x4B, 0xB5];

const CIPHER_AES256_CBC: [u8; 16] = [
    0x31, 0xC1, 0xF2, 0xE6, 0xBF, 0x71, 0x43, 0x50, 0xBE, 0x58, 0x05, 0x21, 0x6A, 0xFC, 0x5A, 0xFF,
];
const CIPHER_TWOFISH_CBC: [u8; 16] = [
    0xAD, 0x68, 0xF2, 0x9F, 0x57, 0x6F, 0x4B, 0xB9, 0xA3, 0x6A, 0xD4, 0x7A, 0xF9, 0x65, 0x34, 0x6C,
];
const CIPHER_CHACHA20: [u8; 16] = [
    0xD6, 0x03, 0x8A, 0x2B, 0x8B, 0x6F, 0x4C, 0xB5, 0xA5, 0x24, 0x33, 0x9A, 0x31, 0xDB, 0xB5, 0x9A,
];

const KDF_AES_LEGACY: [u8; 16] = [
    0xC9, 0xD9, 0xF3, 0x9A, 0x62, 0x8A, 0x44, 0x60, 0xBF, 0x74, 0x0D, 0x08, 0xC1, 0x8A, 0x4F, 0xEA,
];
const KDF_AES_KDBX4: [u8; 16] = [
    0x7C, 0x02, 0xBB, 0x82, 0x79, 0xA7, 0x4A, 0xC0, 0x92, 0x7D, 0x11, 0x4A, 0x00, 0x64, 0x82, 0x38,
];
const KDF_ARGON2D: [u8; 16] = [
    0xEF, 0x63, 0x6D, 0xDF, 0x8C, 0x29, 0x44, 0x4B, 0x91, 0xF7, 0xA9, 0xA4, 0x03, 0xE3, 0x0A, 0x0C,
];
const KDF_ARGON2ID: [u8; 16] = [
    0x9E, 0x29, 0x8B, 0x19, 0x56, 0xDB, 0x47, 0x73, 0xB2, 0x3D, 0xFC, 0x3E, 0xC6, 0xF0, 0xA1, 0xE6,
];

mod payload;

const MAX_GROUP_DEPTH: usize = 128;
const MAX_ARGON2_PARALLELISM: u32 = 64;

/// Credentials required to unlock a `.kdbx` database.
#[derive(Clone, Default)]
pub struct KdbxCredentials<'a> {
    /// Master password (or `None` when unlocking with a keyfile only).
    pub password: Option<&'a str>,
    /// Optional raw, 64-char hex, bare, or XML keyfile bytes (`1.0` or `2.0`).
    pub keyfile: Option<&'a [u8]>,
}

impl fmt::Debug for KdbxCredentials<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KdbxCredentials")
            .field("has_password", &self.password.is_some())
            .field("has_keyfile", &self.keyfile.is_some())
            .finish()
    }
}

impl<'a> KdbxCredentials<'a> {
    /// Builds credentials with only a master password.
    #[must_use]
    pub const fn with_password(password: &'a str) -> Self {
        Self {
            password: Some(password),
            keyfile: None,
        }
    }

    /// Builds credentials with both a master password and a keyfile.
    #[must_use]
    pub const fn with_password_and_keyfile(password: &'a str, keyfile: &'a [u8]) -> Self {
        Self {
            password: Some(password),
            keyfile: Some(keyfile),
        }
    }

    /// Builds credentials with only a keyfile.
    #[must_use]
    pub const fn with_keyfile(keyfile: &'a [u8]) -> Self {
        Self {
            password: None,
            keyfile: Some(keyfile),
        }
    }
}

/// Imports an encrypted `.kdbx` v3 or v4 database using default security limits.
pub fn import_kdbx(bytes: &[u8], creds: &KdbxCredentials<'_>) -> Result<ImportBatch> {
    import_kdbx_with_limits(bytes, creds, &ImportLimits::default())
}

/// Imports an encrypted `.kdbx` v3 or v4 database enforcing `limits`.
pub fn import_kdbx_with_limits(
    bytes: &[u8],
    creds: &KdbxCredentials<'_>,
    limits: &ImportLimits,
) -> Result<ImportBatch> {
    let header = validate_kdbx_envelope_and_limits(bytes, limits)?;
    let composite_key = composite_key(creds)?;
    // keepass decompresses without an output cap, so the decompressed size
    // is bounded here first. See the module docs.
    payload::check_decompressed_size(bytes, &header, &composite_key, limits)?;
    let db_key = build_database_key(creds)?;
    let mut cursor = Cursor::new(bytes);
    let db = keepass::Database::open(&mut cursor, db_key).map_err(map_keepass_error)?;

    let mut tracker = TraversalTracker::new(limits);
    tracker.account_attachment_pool(&db)?;

    let default_vault = db
        .meta
        .database_name
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map_or_else(|| "Personal".to_owned(), sanitize_vault_name);
    let recycle_bin_id = db
        .meta
        .recyclebin_uuid
        .filter(|u| !u.is_nil() && db.meta.recyclebin_enabled != Some(false))
        .map(GroupId::from_uuid);

    let mut batch = ImportBatch::new(ImportSource::KeePassKdbx);
    collect_group_items(
        &db.root(),
        &[],
        0,
        &default_vault,
        recycle_bin_id,
        false,
        &mut tracker,
        &mut batch,
    )?;
    Ok(batch)
}

/// Outer cipher named by a KDBX header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OuterCipher {
    Aes256Cbc,
    TwofishCbc,
    ChaCha20,
}

/// Key derivation named by a KDBX header, after [`ImportLimits`] checks.
enum KeyDerivation {
    Aes {
        seed: Vec<u8>,
        rounds: u64,
    },
    Argon2 {
        argon2id: bool,
        version: u32,
        salt: Vec<u8>,
        lanes: u32,
        memory_bytes: u64,
        iterations: u64,
    },
}

/// The fields of a validated KDBX3 or KDBX4 outer header that decryption needs.
struct OuterHeader<'a> {
    major_version: u16,
    cipher: OuterCipher,
    compressed: bool,
    master_seed: &'a [u8],
    iv: &'a [u8],
    key_derivation: KeyDerivation,
    /// KDBX3 only: the plaintext that must open the decrypted payload.
    stream_start: &'a [u8],
    /// Offset of the first byte after the header fields.
    header_end: usize,
}

fn validate_kdbx_envelope_and_limits<'a>(
    bytes: &'a [u8],
    limits: &ImportLimits,
) -> Result<OuterHeader<'a>> {
    if bytes.len() < 12 {
        return Err(ImportError::malformed(
            "kdbx",
            "file shorter than 12-byte header",
        ));
    }
    if bytes[0..4] != KDBX_MAGIC_1 || bytes[4..8] != KDBX_MAGIC_2 {
        return Err(ImportError::malformed("kdbx", "invalid KDBX magic bytes"));
    }
    let file_len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if file_len > limits.max_total_decompressed_bytes {
        return Err(ImportError::security(
            "kdbx file size",
            format!(
                "file size {file_len} bytes exceeds limit {}",
                limits.max_total_decompressed_bytes
            ),
        ));
    }
    let _minor = u16::from_le_bytes([bytes[8], bytes[9]]);
    let major = u16::from_le_bytes([bytes[10], bytes[11]]);
    match major {
        3 => validate_kdbx3_outer_header(bytes, limits),
        4 => validate_kdbx4_outer_header(bytes, limits),
        other => Err(ImportError::Unsupported(format!(
            "KDBX major version {other} (only v3 and v4 are supported)"
        ))),
    }
}

fn parse_outer_cipher_uuid(uuid: &[u8]) -> Result<OuterCipher> {
    if uuid == CIPHER_AES256_CBC {
        Ok(OuterCipher::Aes256Cbc)
    } else if uuid == CIPHER_TWOFISH_CBC {
        Ok(OuterCipher::TwofishCbc)
    } else if uuid == CIPHER_CHACHA20 {
        Ok(OuterCipher::ChaCha20)
    } else {
        Err(ImportError::Unsupported(
            "KDBX outer cipher UUID is not AES-256-CBC, Twofish-CBC, or ChaCha20".into(),
        ))
    }
}

/// Returns whether the payload is gzip-compressed.
fn parse_compression_flag(data: &[u8], what: &'static str) -> Result<bool> {
    let raw = data
        .try_into()
        .map(u32::from_le_bytes)
        .map_err(|_| ImportError::malformed(what, "expected 4-byte compression id"))?;
    match raw {
        0 => Ok(false),
        1 => Ok(true),
        other => Err(ImportError::Unsupported(format!(
            "KDBX compression flag {other}"
        ))),
    }
}

fn validate_inner_stream_id(data: &[u8]) -> Result<()> {
    let id = data
        .try_into()
        .map(u32::from_le_bytes)
        .map_err(|_| ImportError::malformed("kdbx3 inner stream", "expected 4-byte stream id"))?;
    match id {
        0 | 2 | 3 => Ok(()),
        other => Err(ImportError::Unsupported(format!(
            "KDBX inner random stream id {other}"
        ))),
    }
}

fn read_kdbx3_tlv<'a>(
    bytes: &'a [u8],
    pos: usize,
    limits: &ImportLimits,
) -> Result<(u8, &'a [u8], usize)> {
    if pos > limits.max_metadata_bytes {
        return Err(ImportError::security(
            "kdbx3 header",
            "outer header exceeds metadata byte limit",
        ));
    }
    let id = *bytes
        .get(pos)
        .ok_or_else(|| ImportError::malformed("kdbx3 header", "unexpected EOF"))?;
    let len_slice = bytes
        .get(pos + 1..pos + 3)
        .ok_or_else(|| ImportError::malformed("kdbx3 header", "truncated field length"))?;
    let len = usize::from(u16::from_le_bytes([len_slice[0], len_slice[1]]));
    let data_start = pos + 3;
    let data_end = data_start
        .checked_add(len)
        .filter(|&end| end <= bytes.len())
        .ok_or_else(|| ImportError::malformed("kdbx3 header", "field length out of bounds"))?;
    Ok((id, &bytes[data_start..data_end], data_end))
}

fn parse_kdbx3_rounds(data: &[u8], limits: &ImportLimits) -> Result<u64> {
    let rounds = data
        .try_into()
        .map(u64::from_le_bytes)
        .map_err(|_| ImportError::malformed("kdbx3 rounds", "expected u64"))?;
    if rounds > limits.max_aes_kdf_rounds {
        return Err(ImportError::security(
            "KDBX AES-KDF rounds",
            format!(
                "rounds {rounds} exceeds limit {}",
                limits.max_aes_kdf_rounds
            ),
        ));
    }
    Ok(rounds)
}

fn validate_kdbx3_outer_header<'a>(
    bytes: &'a [u8],
    limits: &ImportLimits,
) -> Result<OuterHeader<'a>> {
    let mut pos = 12usize;
    let mut seen = [false; 11];
    let mut cipher = OuterCipher::Aes256Cbc;
    let mut compressed = false;
    let mut master_seed: &[u8] = &[];
    let mut transform_seed: &[u8] = &[];
    let mut transform_rounds = 0u64;
    let mut iv: &[u8] = &[];
    let mut stream_start: &[u8] = &[];

    loop {
        let (id, data, next_pos) = read_kdbx3_tlv(bytes, pos, limits)?;
        pos = next_pos;

        match id {
            0 => break,
            1 | 8 => {}
            2 => cipher = parse_outer_cipher_uuid(data)?,
            3 => compressed = parse_compression_flag(data, "kdbx3 compression")?,
            4 => master_seed = data,
            5 => {
                if data.len() != 32 {
                    return Err(ImportError::malformed(
                        "kdbx3 AES-KDF seed",
                        "TransformSeed must be 32 bytes",
                    ));
                }
                transform_seed = data;
            }
            6 => transform_rounds = parse_kdbx3_rounds(data, limits)?,
            7 => iv = data,
            9 => {
                if data.len() != 32 {
                    return Err(ImportError::malformed(
                        "kdbx3",
                        "StreamStartBytes must be 32 bytes",
                    ));
                }
                stream_start = data;
            }
            10 => validate_inner_stream_id(data)?,
            other => {
                return Err(ImportError::malformed(
                    "kdbx3 header",
                    format!("invalid outer header entry {other}"),
                ));
            }
        }
        seen[usize::from(id)] = true;
    }

    if !(seen[2]
        && seen[3]
        && seen[4]
        && seen[5]
        && seen[6]
        && seen[7]
        && seen[8]
        && seen[9]
        && seen[10])
    {
        return Err(ImportError::malformed(
            "kdbx3 header",
            "missing required outer header fields",
        ));
    }
    let body_len = u64::try_from(bytes.len().saturating_sub(pos)).unwrap_or(u64::MAX);
    if body_len == 0 {
        return Err(ImportError::malformed("kdbx3", "missing encrypted payload"));
    }
    if body_len > limits.max_total_decompressed_bytes {
        return Err(ImportError::security(
            "kdbx3 payload",
            "encrypted payload exceeds configured size limit",
        ));
    }
    Ok(OuterHeader {
        major_version: 3,
        cipher,
        compressed,
        master_seed,
        iv,
        key_derivation: KeyDerivation::Aes {
            seed: transform_seed.to_vec(),
            rounds: transform_rounds,
        },
        stream_start,
        header_end: pos,
    })
}

fn validate_kdbx4_outer_header<'a>(
    bytes: &'a [u8],
    limits: &ImportLimits,
) -> Result<OuterHeader<'a>> {
    let mut pos = 12usize;
    let mut cipher: Option<OuterCipher> = None;
    let mut compressed: Option<bool> = None;
    let mut master_seed: Option<&[u8]> = None;
    let mut iv: Option<&[u8]> = None;
    let mut kdf_params_raw: Option<&[u8]> = None;

    loop {
        if pos > limits.max_metadata_bytes {
            return Err(ImportError::security(
                "kdbx4 header",
                "outer header exceeds metadata byte limit",
            ));
        }
        let id = *bytes
            .get(pos)
            .ok_or_else(|| ImportError::malformed("kdbx4 header", "unexpected EOF"))?;
        let len_slice = bytes
            .get(pos + 1..pos + 5)
            .ok_or_else(|| ImportError::malformed("kdbx4 header", "truncated field length"))?;
        let len = usize::try_from(u32::from_le_bytes(len_slice.try_into().expect("4 bytes")))
            .map_err(|_| ImportError::malformed("kdbx4 header", "length overflow"))?;
        let data_start = pos + 5;
        let data_end = data_start
            .checked_add(len)
            .filter(|&end| end <= bytes.len())
            .ok_or_else(|| ImportError::malformed("kdbx4 header", "field length out of bounds"))?;
        let data = &bytes[data_start..data_end];
        pos = data_end;

        match id {
            0 => break,
            1 => {}
            2 => cipher = Some(parse_outer_cipher_uuid(data)?),
            3 => compressed = Some(parse_compression_flag(data, "kdbx4 compression")?),
            4 => master_seed = Some(data),
            7 => iv = Some(data),
            11 => kdf_params_raw = Some(data),
            12 => {
                let _ = parse_variant_dictionary_checked(data)?;
            }
            other => {
                return Err(ImportError::malformed(
                    "kdbx4 header",
                    format!("invalid outer header entry {other}"),
                ));
            }
        }
    }

    let (Some(cipher), Some(compressed), Some(master_seed), Some(iv)) =
        (cipher, compressed, master_seed, iv)
    else {
        return Err(ImportError::malformed(
            "kdbx4 header",
            "missing required outer header fields",
        ));
    };
    let kdf_raw =
        kdf_params_raw.ok_or_else(|| ImportError::malformed("kdbx4", "missing KdfParameters"))?;
    let kdf_dict = parse_variant_dictionary_checked(kdf_raw)?;
    validate_kdbx4_kdf_limits(&kdf_dict, limits)?;
    let key_derivation = kdbx4_key_derivation(&kdf_dict)?;

    let header_bytes = &bytes[..pos];
    let sha_slice = bytes
        .get(pos..pos + 32)
        .ok_or_else(|| ImportError::malformed("kdbx4", "missing header SHA-256"))?;
    let actual_header_sha: [u8; 32] = Sha256::digest(header_bytes).into();
    if !ct_eq(&actual_header_sha, sha_slice) {
        return Err(ImportError::malformed("kdbx4", "header SHA-256 mismatch"));
    }
    let _header_hmac = bytes
        .get(pos + 32..pos + 64)
        .ok_or_else(|| ImportError::malformed("kdbx4", "missing header HMAC"))?;

    let stream_len = u64::try_from(bytes.len().saturating_sub(pos + 64)).unwrap_or(u64::MAX);
    if stream_len > limits.max_total_decompressed_bytes {
        return Err(ImportError::security(
            "kdbx4 payload",
            "ciphertext stream exceeds configured size limit",
        ));
    }
    Ok(OuterHeader {
        major_version: 4,
        cipher,
        compressed,
        master_seed,
        iv,
        key_derivation,
        stream_start: &[],
        header_end: pos,
    })
}

#[derive(Clone)]
enum CheckedVariantValue {
    U32(u32),
    U64(u64),
    Bytes(Vec<u8>),
    Other,
}

fn parse_variant_dictionary_checked(raw: &[u8]) -> Result<HashMap<String, CheckedVariantValue>> {
    if raw.len() < 3 {
        return Err(ImportError::malformed(
            "kdbx4 VariantDictionary",
            "too short",
        ));
    }
    let version = u16::from_le_bytes([raw[0], raw[1]]);
    if (version >> 8) != 1 {
        return Err(ImportError::Unsupported(format!(
            "VariantDictionary major version {}",
            version >> 8
        )));
    }
    let mut pos = 2usize;
    let mut map = HashMap::new();
    loop {
        let ty = *raw
            .get(pos)
            .ok_or_else(|| ImportError::malformed("VariantDictionary", "unexpected EOF"))?;
        pos += 1;
        if ty == 0x00 {
            break;
        }
        let klen_slice = raw
            .get(pos..pos + 4)
            .ok_or_else(|| ImportError::malformed("VariantDictionary", "truncated key len"))?;
        let klen = usize::try_from(u32::from_le_bytes(klen_slice.try_into().expect("4 bytes")))
            .map_err(|_| ImportError::malformed("VariantDictionary", "key len overflow"))?;
        pos += 4;
        let kend = pos
            .checked_add(klen)
            .filter(|&e| e <= raw.len())
            .ok_or_else(|| ImportError::malformed("VariantDictionary", "key out of bounds"))?;
        let key = std::str::from_utf8(&raw[pos..kend])
            .map_err(|e| ImportError::malformed("VariantDictionary key UTF-8", e))?
            .to_owned();
        pos = kend;

        let vlen_slice = raw
            .get(pos..pos + 4)
            .ok_or_else(|| ImportError::malformed("VariantDictionary", "truncated val len"))?;
        let vlen = usize::try_from(u32::from_le_bytes(vlen_slice.try_into().expect("4 bytes")))
            .map_err(|_| ImportError::malformed("VariantDictionary", "val len overflow"))?;
        pos += 4;
        let vend = pos
            .checked_add(vlen)
            .filter(|&e| e <= raw.len())
            .ok_or_else(|| ImportError::malformed("VariantDictionary", "val out of bounds"))?;
        let val_bytes = &raw[pos..vend];
        pos = vend;

        let val =
            match ty {
                0x04 => {
                    CheckedVariantValue::U32(u32::from_le_bytes(val_bytes.try_into().map_err(
                        |_| ImportError::malformed("VariantDictionary u32", "expected 4B"),
                    )?))
                }
                0x05 => {
                    CheckedVariantValue::U64(u64::from_le_bytes(val_bytes.try_into().map_err(
                        |_| ImportError::malformed("VariantDictionary u64", "expected 8B"),
                    )?))
                }
                0x08 => {
                    if val_bytes.len() != 1 {
                        return Err(ImportError::malformed(
                            "VariantDictionary bool",
                            "expected 1B",
                        ));
                    }
                    CheckedVariantValue::Other
                }
                0x0C => {
                    let _ = i32::from_le_bytes(val_bytes.try_into().map_err(|_| {
                        ImportError::malformed("VariantDictionary i32", "expected 4B")
                    })?);
                    CheckedVariantValue::Other
                }
                0x0D => {
                    let _ = i64::from_le_bytes(val_bytes.try_into().map_err(|_| {
                        ImportError::malformed("VariantDictionary i64", "expected 8B")
                    })?);
                    CheckedVariantValue::Other
                }
                0x18 => {
                    let _ = std::str::from_utf8(val_bytes)
                        .map_err(|e| ImportError::malformed("VariantDictionary string UTF-8", e))?;
                    CheckedVariantValue::Other
                }
                0x42 => CheckedVariantValue::Bytes(val_bytes.to_vec()),
                other => {
                    return Err(ImportError::Unsupported(format!(
                        "VariantDictionary value type 0x{other:02x}"
                    )));
                }
            };
        map.insert(key, val);
    }
    Ok(map)
}

fn validate_kdbx4_kdf_limits(
    dict: &HashMap<String, CheckedVariantValue>,
    limits: &ImportLimits,
) -> Result<()> {
    let Some(CheckedVariantValue::Bytes(uuid)) = dict.get("$UUID") else {
        return Err(ImportError::malformed(
            "kdbx4 KdfParameters",
            "missing $UUID",
        ));
    };
    if uuid.as_slice() == KDF_AES_LEGACY || uuid.as_slice() == KDF_AES_KDBX4 {
        let Some(CheckedVariantValue::Bytes(seed)) = dict.get("S") else {
            return Err(ImportError::malformed("kdbx4 AES-KDF", "missing S seed"));
        };
        if seed.len() != 32 {
            return Err(ImportError::malformed(
                "kdbx4 AES-KDF",
                "seed must be 32 bytes",
            ));
        }
        let Some(CheckedVariantValue::U64(rounds)) = dict.get("R") else {
            return Err(ImportError::malformed("kdbx4 AES-KDF", "missing R rounds"));
        };
        if *rounds > limits.max_aes_kdf_rounds {
            return Err(ImportError::security(
                "KDBX4 AES-KDF rounds",
                format!(
                    "rounds {rounds} exceeds limit {}",
                    limits.max_aes_kdf_rounds
                ),
            ));
        }
        return Ok(());
    }
    if uuid.as_slice() != KDF_ARGON2D && uuid.as_slice() != KDF_ARGON2ID {
        return Err(ImportError::Unsupported("KDBX4 KDF algorithm UUID".into()));
    }

    let Some(CheckedVariantValue::Bytes(_salt)) = dict.get("S") else {
        return Err(ImportError::malformed("kdbx4 Argon2", "missing S salt"));
    };
    let Some(CheckedVariantValue::U32(lanes)) = dict.get("P") else {
        return Err(ImportError::malformed("kdbx4 Argon2", "missing P lanes"));
    };
    let Some(CheckedVariantValue::U64(mem_bytes)) = dict.get("M") else {
        return Err(ImportError::malformed("kdbx4 Argon2", "missing M memory"));
    };
    let Some(CheckedVariantValue::U64(iters)) = dict.get("I") else {
        return Err(ImportError::malformed(
            "kdbx4 Argon2",
            "missing I iterations",
        ));
    };
    match dict.get("V") {
        Some(CheckedVariantValue::U32(0x10 | 0x13)) => {}
        Some(CheckedVariantValue::U32(v)) => {
            return Err(ImportError::Unsupported(format!("Argon2 version 0x{v:x}")));
        }
        _ => {
            return Err(ImportError::malformed(
                "kdbx4 Argon2",
                "missing or invalid V version",
            ));
        }
    }

    if *mem_bytes > limits.max_kdf_memory_bytes {
        return Err(ImportError::security(
            "KDBX4 Argon2 memory",
            format!(
                "memory {mem_bytes} exceeds limit {}",
                limits.max_kdf_memory_bytes
            ),
        ));
    }
    let m_kib = u32::try_from(*mem_bytes / 1024)
        .map_err(|_| ImportError::security("KDBX4 Argon2 memory", "KiB overflow"))?;
    if *iters == 0 || *iters > limits.max_argon2_iterations || u32::try_from(*iters).is_err() {
        return Err(ImportError::security(
            "KDBX4 Argon2 iterations",
            format!("iterations {iters} out of allowed bounds"),
        ));
    }
    if mem_bytes.saturating_mul(*iters) > limits.max_argon2_memory_iteration_product {
        return Err(ImportError::security(
            "KDBX4 Argon2 cost",
            format!(
                "memory {mem_bytes} times iterations {iters} exceeds limit {}",
                limits.max_argon2_memory_iteration_product
            ),
        ));
    }
    if *lanes == 0 || *lanes > MAX_ARGON2_PARALLELISM {
        return Err(ImportError::security(
            "KDBX4 Argon2 parallelism",
            format!("lanes {lanes} out of allowed bounds"),
        ));
    }
    if u64::from(m_kib) < u64::from(*lanes) * 8 {
        return Err(ImportError::malformed(
            "KDBX4 Argon2 memory",
            "memory cost below Argon2 minimum for lane count",
        ));
    }
    Ok(())
}

/// Reads the key derivation from KDF parameters that
/// [`validate_kdbx4_kdf_limits`] has accepted.
fn kdbx4_key_derivation(dict: &HashMap<String, CheckedVariantValue>) -> Result<KeyDerivation> {
    let missing = || ImportError::malformed("kdbx4 KdfParameters", "missing parameter");
    let Some(CheckedVariantValue::Bytes(uuid)) = dict.get("$UUID") else {
        return Err(missing());
    };
    let bytes = |key: &str| match dict.get(key) {
        Some(CheckedVariantValue::Bytes(value)) => Ok(value.clone()),
        _ => Err(missing()),
    };
    let unsigned_64 = |key: &str| match dict.get(key) {
        Some(CheckedVariantValue::U64(value)) => Ok(*value),
        _ => Err(missing()),
    };
    let unsigned_32 = |key: &str| match dict.get(key) {
        Some(CheckedVariantValue::U32(value)) => Ok(*value),
        _ => Err(missing()),
    };
    if uuid.as_slice() == KDF_AES_LEGACY || uuid.as_slice() == KDF_AES_KDBX4 {
        return Ok(KeyDerivation::Aes {
            seed: bytes("S")?,
            rounds: unsigned_64("R")?,
        });
    }
    Ok(KeyDerivation::Argon2 {
        argon2id: uuid.as_slice() == KDF_ARGON2ID,
        version: unsigned_32("V")?,
        salt: bytes("S")?,
        lanes: unsigned_32("P")?,
        memory_bytes: unsigned_64("M")?,
        iterations: unsigned_64("I")?,
    })
}

/// The master password that unlocks the database, if any. An empty password
/// alongside a keyfile means the keyfile alone, as `KeePass` treats it.
fn effective_password<'a>(creds: &KdbxCredentials<'a>) -> Option<&'a str> {
    creds
        .password
        .filter(|password| !password.is_empty() || creds.keyfile.is_none())
}

fn require_credentials(creds: &KdbxCredentials<'_>) -> Result<()> {
    if creds.password.is_none() && creds.keyfile.is_none() {
        return Err(ImportError::malformed(
            "kdbx credentials",
            "must supply a master password and/or keyfile",
        ));
    }
    Ok(())
}

/// The composite key `keepass` builds from the same credentials:
/// SHA-256 over SHA-256(password) followed by the 32-byte keyfile key.
fn composite_key(creds: &KdbxCredentials<'_>) -> Result<Zeroizing<[u8; 32]>> {
    require_credentials(creds)?;
    let mut hasher = Sha256::new();
    if let Some(password) = effective_password(creds) {
        let password_hash = Zeroizing::new(<[u8; 32]>::from(Sha256::digest(password.as_bytes())));
        hasher.update(password_hash.as_ref());
    }
    if let Some(keyfile) = creds.keyfile {
        hasher.update(parse_keyfile(keyfile)?.as_ref());
    }
    Ok(Zeroizing::new(hasher.finalize().into()))
}

fn build_database_key(creds: &KdbxCredentials<'_>) -> Result<DatabaseKey> {
    require_credentials(creds)?;
    let mut db_key = DatabaseKey::new();
    if let Some(pw) = effective_password(creds) {
        db_key = db_key.with_password(pw);
    }
    if let Some(kf) = creds.keyfile {
        let kf_32 = parse_keyfile(kf)?;
        db_key = db_key
            .with_keyfile(&mut Cursor::new(kf_32.as_ref()))
            .map_err(|e| ImportError::malformed("kdbx keyfile", e))?;
    }
    Ok(db_key)
}

fn parse_keyfile(bytes: &[u8]) -> Result<Zeroizing<[u8; 32]>> {
    if bytes.is_empty() {
        return Err(ImportError::malformed("kdbx keyfile", "empty keyfile"));
    }
    if let Ok(text) = std::str::from_utf8(bytes)
        && text.trim_start().starts_with('<')
        && text.contains("<KeyFile")
        && let Some(parsed) = try_parse_xml_keyfile(text)?
    {
        return Ok(parsed);
    }
    if bytes.len() == 32 {
        let mut out = Zeroizing::new([0u8; 32]);
        out.copy_from_slice(bytes);
        return Ok(out);
    }
    if bytes.len() == 64 && bytes.iter().all(u8::is_ascii_hexdigit) {
        let hex_str = std::str::from_utf8(bytes).expect("checked ascii hex");
        return decode_hex_32(hex_str, "kdbx hex keyfile");
    }
    Ok(Zeroizing::new(Sha256::digest(bytes).into()))
}

fn try_parse_xml_keyfile(xml: &str) -> Result<Option<Zeroizing<[u8; 32]>>> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut in_data = false;
    let mut hash_attr: Option<String> = None;
    let mut data_text = Zeroizing::new(String::new());
    let mut buf = Vec::new();
    let mut saw_keyfile = false;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let name = e.local_name();
                if name.as_ref() == "KeyFile" {
                    saw_keyfile = true;
                } else if name.as_ref() == "Data" {
                    in_data = true;
                    for attr in e.attributes().flatten() {
                        if attr.key.local_name().as_ref() == "Hash" {
                            hash_attr = attr
                                .normalized_value(XmlVersion::default())
                                .ok()
                                .map(|v| v.trim().to_owned());
                        }
                    }
                }
            }
            Ok(Event::Text(t)) if in_data => {
                data_text.push_str(&t.xml10_content());
            }
            Ok(Event::End(e)) => {
                if e.local_name().as_ref() == "Data" {
                    in_data = false;
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(ImportError::malformed("kdbx xml keyfile", e)),
            _ => {}
        }
        buf.clear();
    }
    if !saw_keyfile || data_text.trim().is_empty() {
        return Ok(None);
    }
    if let Some(expected_hash) = hash_attr {
        let hex_clean: Zeroizing<String> =
            Zeroizing::new(data_text.chars().filter(|c| !c.is_whitespace()).collect());
        let key = decode_hex_32(&hex_clean, "kdbx v2 xml keyfile")?;
        let expected = decode_hex_bytes(&expected_hash, "kdbx v2 keyfile hash")?;
        if expected.len() != 4 {
            return Err(ImportError::malformed(
                "kdbx v2 keyfile",
                "Hash attribute must be 4 bytes (8 hex chars)",
            ));
        }
        let actual: [u8; 32] = Sha256::digest(key.as_ref()).into();
        if !ct_eq(&actual[..4], &expected) {
            return Err(ImportError::malformed(
                "kdbx v2 keyfile",
                "keyfile SHA-256 prefix hash mismatch",
            ));
        }
        return Ok(Some(key));
    }
    let b64_clean: Zeroizing<String> =
        Zeroizing::new(data_text.chars().filter(|c| !c.is_whitespace()).collect());
    let raw = Zeroizing::new(
        base64::engine::general_purpose::STANDARD
            .decode(b64_clean.as_bytes())
            .map_err(|e| ImportError::malformed("kdbx v1 xml keyfile", e))?,
    );
    let arr: [u8; 32] = raw.as_slice().try_into().map_err(|_| {
        ImportError::malformed("kdbx v1 xml keyfile", "decoded key is not 32 bytes")
    })?;
    Ok(Some(Zeroizing::new(arr)))
}

fn decode_hex_32(hex: &str, what: &'static str) -> Result<Zeroizing<[u8; 32]>> {
    let bytes = Zeroizing::new(decode_hex_bytes(hex, what)?);
    let arr: [u8; 32] = bytes
        .as_slice()
        .try_into()
        .map_err(|_| ImportError::malformed(what, "expected 32 bytes"))?;
    Ok(Zeroizing::new(arr))
}

fn decode_hex_bytes(hex: &str, what: &'static str) -> Result<Vec<u8>> {
    let clean = hex.trim();
    if !clean.len().is_multiple_of(2) || !clean.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(ImportError::malformed(what, "invalid hex bytes"));
    }
    let mut out = Vec::with_capacity(clean.len() / 2);
    for pair in clean.as_bytes().as_chunks::<2>().0 {
        let pair_str =
            std::str::from_utf8(pair.as_slice()).map_err(|e| ImportError::malformed(what, e))?;
        let byte = u8::from_str_radix(pair_str, 16).map_err(|e| ImportError::malformed(what, e))?;
        out.push(byte);
    }
    Ok(out)
}

fn map_keepass_error(err: DatabaseOpenError) -> ImportError {
    match err {
        DatabaseOpenError::Key(DatabaseKeyError::IncorrectKey) => {
            ImportError::Decrypt("kdbx database")
        }
        DatabaseOpenError::Key(other) => ImportError::malformed("kdbx credentials", other),
        DatabaseOpenError::Cryptography(CryptographyError::InvalidPadding(_)) => {
            ImportError::Decrypt("kdbx padding")
        }
        DatabaseOpenError::Cryptography(other) => {
            ImportError::malformed("kdbx cryptography", other)
        }
        DatabaseOpenError::UnsupportedVersion => {
            ImportError::Unsupported("KDBX database version".into())
        }
        DatabaseOpenError::Format(DatabaseFormatError::Kdbx3(e)) => match e {
            Kdbx3OpenError::BlockHashMismatch(_) => ImportError::Decrypt("kdbx3 hashed block"),
            Kdbx3OpenError::OuterHeader(
                Kdbx3OuterHeaderError::OuterCipher(_)
                | Kdbx3OuterHeaderError::InnerCipher(_)
                | Kdbx3OuterHeaderError::Compression(_),
            ) => ImportError::Unsupported(e.to_string()),
            other => ImportError::malformed("kdbx3", other),
        },
        DatabaseOpenError::Format(DatabaseFormatError::Kdbx4(e)) => match e {
            Kdbx4OpenError::BlockStream(BlockStreamError::BlockHashMismatch { .. }) => {
                ImportError::Decrypt("kdbx4 block HMAC")
            }
            Kdbx4OpenError::OuterHeader(
                Kdbx4OuterHeaderError::OuterCipherConfig(_)
                | Kdbx4OuterHeaderError::CompressionConfig(_)
                | Kdbx4OuterHeaderError::KdfConfig(_),
            ) => ImportError::Unsupported(e.to_string()),
            other => ImportError::malformed("kdbx4", other),
        },
        DatabaseOpenError::Io(e) => ImportError::Io(e),
        other => ImportError::malformed("kdbx", other),
    }
}

struct TraversalTracker<'a> {
    limits: &'a ImportLimits,
    total_entries: usize,
    metadata_bytes: usize,
    total_payload_bytes: u64,
}

impl<'a> TraversalTracker<'a> {
    const fn new(limits: &'a ImportLimits) -> Self {
        Self {
            limits,
            total_entries: 0,
            metadata_bytes: 0,
            total_payload_bytes: 0,
        }
    }

    fn account_attachment_pool(&mut self, db: &keepass::Database) -> Result<()> {
        let mut pool_bytes = 0u64;
        for att in db.iter_all_attachments() {
            let len = u64::try_from(att.data.get().len()).unwrap_or(u64::MAX);
            pool_bytes = pool_bytes.saturating_add(len);
            if pool_bytes > self.limits.max_total_decompressed_bytes {
                return Err(ImportError::security(
                    "kdbx attachments",
                    format!(
                        "total attachment pool exceeds {} bytes",
                        self.limits.max_total_decompressed_bytes
                    ),
                ));
            }
        }
        Ok(())
    }

    fn add_entry(&mut self) -> Result<()> {
        self.total_entries = self.total_entries.saturating_add(1);
        if self.total_entries > self.limits.max_archive_entries {
            return Err(ImportError::security(
                "kdbx entries",
                format!(
                    "entry count exceeds limit {}",
                    self.limits.max_archive_entries
                ),
            ));
        }
        Ok(())
    }

    fn add_metadata(&mut self, bytes: usize) -> Result<()> {
        self.metadata_bytes = self.metadata_bytes.saturating_add(bytes);
        if self.metadata_bytes > self.limits.max_metadata_bytes {
            return Err(ImportError::security(
                "kdbx metadata",
                format!(
                    "metadata payload exceeds limit {}",
                    self.limits.max_metadata_bytes
                ),
            ));
        }
        self.add_payload(u64::try_from(bytes).unwrap_or(u64::MAX))
    }

    fn add_payload(&mut self, bytes: u64) -> Result<()> {
        self.total_payload_bytes = self.total_payload_bytes.saturating_add(bytes);
        if self.total_payload_bytes > self.limits.max_total_decompressed_bytes {
            return Err(ImportError::security(
                "kdbx payload",
                format!(
                    "total decompressed payload exceeds {} bytes",
                    self.limits.max_total_decompressed_bytes
                ),
            ));
        }
        Ok(())
    }

    fn account_entry_metadata(&mut self, entry: &Entry) -> Result<()> {
        self.add_entry()?;
        let mut size = 0usize;
        for (k, v) in &entry.fields {
            size = size.saturating_add(k.len()).saturating_add(v.get().len());
        }
        for tag in &entry.tags {
            size = size.saturating_add(tag.len());
        }
        self.add_metadata(size)?;
        if let Some(history) = &entry.history {
            for hist in history.get_entries() {
                self.account_entry_metadata(hist)?;
            }
        }
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)] // Recursive group traversal propagates ancestors, Recycle Bin state, limits tracker, and output batch.
fn collect_group_items(
    group: &GroupRef<'_>,
    ancestors: &[String],
    depth: usize,
    default_vault: &str,
    recycle_bin_id: Option<GroupId>,
    in_recycle_bin: bool,
    tracker: &mut TraversalTracker<'_>,
    batch: &mut ImportBatch,
) -> Result<()> {
    if depth > MAX_GROUP_DEPTH {
        return Err(ImportError::security(
            "kdbx group depth",
            format!("group nesting exceeds {MAX_GROUP_DEPTH} levels"),
        ));
    }

    let group_meta_bytes = group.name.len()
        + group.notes.as_deref().map_or(0, str::len)
        + group.tags.iter().map(String::len).sum::<usize>();
    tracker.add_metadata(group_meta_bytes)?;

    let is_recycled = in_recycle_bin || recycle_bin_id == Some(group.id());
    let vault_name = resolve_group_vault_name(&group.name, ancestors, default_vault);

    for (idx, entry_ref) in group.entries().enumerate() {
        tracker.account_entry_metadata(&entry_ref)?;
        let item = convert_kdbx_entry(
            &vault_name,
            idx,
            &entry_ref,
            is_recycled,
            tracker,
            &mut batch.warnings,
        )?;
        batch.push_item(item);
    }

    let mut next_ancestors = ancestors.to_vec();
    next_ancestors.push(group.name.clone());
    for child in group.groups() {
        collect_group_items(
            &child,
            &next_ancestors,
            depth + 1,
            default_vault,
            recycle_bin_id,
            is_recycled,
            tracker,
            batch,
        )?;
    }
    Ok(())
}

fn resolve_group_vault_name(group_name: &str, ancestors: &[String], default_vault: &str) -> String {
    if ancestors.is_empty() {
        return default_vault.to_owned();
    }
    let mut parts: Vec<&str> = ancestors.iter().skip(1).map(String::as_str).collect();
    let trimmed = group_name.trim();
    if !trimmed.is_empty() {
        parts.push(trimmed);
    }
    if parts.is_empty() {
        default_vault.to_owned()
    } else {
        sanitize_vault_name(&parts.join(" / "))
    }
}

fn convert_kdbx_entry(
    vault_name: &str,
    idx: usize,
    entry_ref: &keepass::db::EntryRef<'_>,
    trashed: bool,
    tracker: &mut TraversalTracker<'_>,
    warnings: &mut Vec<ImportWarning>,
) -> Result<ImportedItem> {
    let pt = entry_to_plaintext(vault_name, idx, entry_ref, trashed, warnings);
    let mut imported = ImportedItem::new(vault_name, pt);

    if trashed {
        warnings.push(ImportWarning::new(
            Some(vault_name),
            Some(&imported.plaintext.name),
            WarningCode::NormalizedField,
            "KeePass entry was in the Recycle Bin and marked trashed",
        ));
    }

    let mut attachments: Vec<(&str, keepass::db::AttachmentRef<'_>)> =
        entry_ref.attachments_named().collect();
    attachments.sort_by(|a, b| a.0.cmp(b.0));

    for (filename, att) in attachments {
        let raw_slice = att.data.get().as_slice();
        if raw_slice.len() > tracker.limits.max_attachment_bytes {
            warnings.push(ImportWarning::new(
                Some(vault_name),
                Some(&imported.plaintext.name),
                WarningCode::OversizedEntrySkipped,
                format!("skipped oversized KDBX attachment {filename:?}"),
            ));
            continue;
        }
        tracker.add_payload(u64::try_from(raw_slice.len()).unwrap_or(u64::MAX))?;
        let data = Zeroizing::new(raw_slice.to_vec());
        match ImportedAttachment::new(filename, None, data) {
            Ok(att) => imported.attachments.push(att),
            Err(e) => warnings.push(ImportWarning::new(
                Some(vault_name),
                Some(&imported.plaintext.name),
                WarningCode::OversizedEntrySkipped,
                format!("skipped attachment {filename:?}: {e}"),
            )),
        }
    }

    if let Some(history) = &entry_ref.history {
        for (h_idx, hist) in history.get_entries().iter().enumerate() {
            let mut h_warnings = Vec::new();
            let h_pt = entry_to_plaintext(vault_name, h_idx, hist, trashed, &mut h_warnings);
            imported.history.push(h_pt);
        }
    }
    Ok(imported)
}

#[derive(Default)]
struct ExtractedKdbxFields {
    title: String,
    username: Zeroizing<String>,
    password: Zeroizing<String>,
    url: String,
    notes: Zeroizing<String>,
    totp: Zeroizing<String>,
    ssh_private: Zeroizing<String>,
    custom_fields: Vec<CustomField>,
}

impl Zeroize for ExtractedKdbxFields {
    fn zeroize(&mut self) {
        self.title.zeroize();
        self.username.zeroize();
        self.password.zeroize();
        self.url.zeroize();
        self.notes.zeroize();
        self.totp.zeroize();
        self.ssh_private.zeroize();
        while let Some(mut field) = self.custom_fields.pop() {
            field.zeroize();
        }
    }
}

impl Drop for ExtractedKdbxFields {
    fn drop(&mut self) {
        self.zeroize();
    }
}

fn extract_kdbx_strings(entry: &Entry) -> ExtractedKdbxFields {
    let mut out = ExtractedKdbxFields::default();
    let mut pairs: Vec<(&str, &Value<String>)> =
        entry.fields.iter().map(|(k, v)| (k.as_str(), v)).collect();
    pairs.sort_by(|a, b| a.0.cmp(b.0));

    let mut direct_otp: Option<Zeroizing<String>> = None;
    let mut totp_seed: Option<Zeroizing<String>> = None;
    let mut totp_settings: Option<String> = None;
    let mut time_otp_period: Option<String> = None;
    let mut time_otp_digits: Option<String> = None;
    let mut time_otp_alg: Option<String> = None;
    let mut extras: Vec<(&str, Zeroizing<String>, bool)> = Vec::new();

    for (key, val) in pairs {
        let text = val.get();
        let protected = val.is_protected();
        match key {
            "Title" => text.clone_into(&mut out.title),
            "UserName" => text.clone_into(&mut out.username),
            "Password" => text.clone_into(&mut out.password),
            "URL" => text.clone_into(&mut out.url),
            "Notes" => text.clone_into(&mut out.notes),
            "otp" => {
                if !text.trim().is_empty() {
                    direct_otp = Some(Zeroizing::new(text.to_owned()));
                }
            }
            "TOTP Seed" | "TimeOtp-Secret-Base32" | "TimeOtp-Secret" => {
                if totp_seed.is_none() && !text.trim().is_empty() {
                    totp_seed = Some(Zeroizing::new(text.to_owned()));
                }
            }
            "TOTP Settings" => totp_settings = Some(text.to_owned()),
            "TimeOtp-Period" => time_otp_period = Some(text.to_owned()),
            "TimeOtp-Length" => time_otp_digits = Some(text.to_owned()),
            "TimeOtp-Algorithm" => time_otp_alg = Some(text.to_owned()),
            "privateKey" | "SSHPrivateKey" => text.clone_into(&mut out.ssh_private),
            _ => {
                if !text.is_empty() || !key.is_empty() {
                    extras.push((key, Zeroizing::new(text.to_owned()), protected));
                }
            }
        }
    }

    let mut consumed_keeotp_settings = false;
    let mut consumed_time_otp_meta = false;

    if let Some(otp_val) = direct_otp.as_deref().and_then(|v| normalize_totp(v)) {
        out.totp = Zeroizing::new(otp_val);
    } else if let Some(seed_raw) = totp_seed.as_deref()
        && let Some(norm_seed) = normalize_totp(seed_raw)
    {
        if norm_seed.to_ascii_lowercase().starts_with("otpauth://") {
            out.totp = Zeroizing::new(norm_seed);
        } else if let Some(settings_raw) = totp_settings.as_deref()
            && let Some(uri) = build_totp_uri_from_settings(&norm_seed, settings_raw)
        {
            out.totp = Zeroizing::new(uri);
            consumed_keeotp_settings = true;
        } else if (time_otp_period.is_some() || time_otp_digits.is_some() || time_otp_alg.is_some())
            && let Some(uri) = build_totp_uri_from_time_otp(
                &norm_seed,
                time_otp_period.as_deref(),
                time_otp_digits.as_deref(),
                time_otp_alg.as_deref(),
            )
        {
            out.totp = Zeroizing::new(uri);
            consumed_time_otp_meta = true;
        } else {
            out.totp = Zeroizing::new(norm_seed);
        }
    }

    if !consumed_keeotp_settings && let Some(settings) = totp_settings {
        extras.push(("TOTP Settings", Zeroizing::new(settings), false));
    }
    if !consumed_time_otp_meta {
        if let Some(period) = time_otp_period {
            extras.push(("TimeOtp-Period", Zeroizing::new(period), false));
        }
        if let Some(digits) = time_otp_digits {
            extras.push(("TimeOtp-Length", Zeroizing::new(digits), false));
        }
        if let Some(alg) = time_otp_alg {
            extras.push(("TimeOtp-Algorithm", Zeroizing::new(alg), false));
        }
    }

    extras.sort_by(|a, b| a.0.cmp(b.0));
    for (key, mut value, protected) in extras {
        let kind = if protected {
            CustomFieldKind::Concealed
        } else if key.eq_ignore_ascii_case("totp") || key.to_ascii_lowercase().contains("otp") {
            CustomFieldKind::Totp
        } else {
            CustomFieldKind::Text
        };
        out.custom_fields.push(CustomField {
            label: key.to_owned(),
            value: std::mem::take(&mut *value),
            kind,
        });
    }

    out
}

fn build_totp_uri_from_settings(seed: &str, settings: &str) -> Option<String> {
    let mut parts = settings.split(';').map(str::trim);
    let period = parts
        .next()
        .filter(|s| !s.is_empty())
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(DEFAULT_TOTP_PERIOD_SECS);
    let digits = parts
        .next()
        .filter(|s| !s.is_empty())
        .and_then(|s| s.parse::<u8>().ok())
        .unwrap_or(DEFAULT_TOTP_DIGITS);
    let alg = parts
        .next()
        .filter(|s| !s.is_empty())
        .and_then(normalize_totp_algorithm_label);

    if !(MIN_TOTP_PERIOD_SECS..=MAX_TOTP_PERIOD_SECS).contains(&period)
        || !(MIN_TOTP_DIGITS..=MAX_TOTP_DIGITS).contains(&digits)
    {
        return None;
    }

    let mut uri = format!("otpauth://totp/KeePass?secret={seed}&period={period}&digits={digits}");
    if let Some(alg_name) = alg {
        uri.push_str("&algorithm=");
        uri.push_str(alg_name);
    }
    validate_totp_secret(&uri).ok()?;
    Some(uri)
}

fn build_totp_uri_from_time_otp(
    seed: &str,
    period_raw: Option<&str>,
    digits_raw: Option<&str>,
    alg_raw: Option<&str>,
) -> Option<String> {
    let period = period_raw
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or(Some(DEFAULT_TOTP_PERIOD_SECS), |s| s.parse::<u64>().ok())?;
    let digits = digits_raw
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or(Some(DEFAULT_TOTP_DIGITS), |s| s.parse::<u8>().ok())?;
    let alg = match alg_raw.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => Some(normalize_totp_algorithm_label(raw)?),
        None => None,
    };

    if !(MIN_TOTP_PERIOD_SECS..=MAX_TOTP_PERIOD_SECS).contains(&period)
        || !(MIN_TOTP_DIGITS..=MAX_TOTP_DIGITS).contains(&digits)
    {
        return None;
    }

    let mut uri = format!("otpauth://totp/KeePass?secret={seed}&period={period}&digits={digits}");
    if let Some(alg_name) = alg {
        uri.push_str("&algorithm=");
        uri.push_str(alg_name);
    }
    validate_totp_secret(&uri).ok()?;
    Some(uri)
}

fn normalize_totp_algorithm_label(raw: &str) -> Option<&'static str> {
    let compact: String = raw
        .trim()
        .chars()
        .filter(|c| *c != '-')
        .map(|c| c.to_ascii_uppercase())
        .collect();
    match compact.as_str() {
        "SHA1" | "HMACSHA1" => Some("SHA1"),
        "SHA256" | "HMACSHA256" => Some("SHA256"),
        "SHA512" | "HMACSHA512" => Some("SHA512"),
        _ => None,
    }
}

fn clean_entry_tags(raw_tags: &[String]) -> Vec<String> {
    let mut tags = Vec::new();
    for raw in raw_tags {
        let trimmed = raw.trim();
        if !trimmed.is_empty() && !tags.iter().any(|existing: &String| existing == trimmed) {
            tags.push(trimmed.to_owned());
        }
    }
    tags
}

fn entry_to_plaintext(
    vault_name: &str,
    idx: usize,
    entry: &Entry,
    trashed: bool,
    warnings: &mut Vec<ImportWarning>,
) -> ItemPlaintext {
    let mut fields = extract_kdbx_strings(entry);
    let name = sanitize_item_name(&fields.title, &format!("KeePass Entry {}", idx + 1));
    let kind_str = if !fields.ssh_private.trim().is_empty() {
        "#SshKey"
    } else if fields.username.trim().is_empty()
        && fields.password.is_empty()
        && fields.url.trim().is_empty()
        && fields.totp.is_empty()
    {
        "#Note"
    } else {
        "#Login"
    };
    let kind = ItemType::parse(kind_str).expect("core type is valid");
    let mut pt = ItemPlaintext::new(name.clone(), kind.clone());
    pt.tags = clean_entry_tags(&entry.tags);
    pt.created_at = entry
        .times
        .creation
        .and_then(|dt| u64::try_from(dt.and_utc().timestamp()).ok())
        .unwrap_or(0);
    pt.updated_at = entry
        .times
        .last_modification
        .and_then(|dt| u64::try_from(dt.and_utc().timestamp()).ok())
        .unwrap_or(0)
        .max(pt.created_at);
    if trashed {
        pt.deleted_at = Some(pt.updated_at.max(1));
    }
    if !fields.notes.trim().is_empty() {
        pt.notes = Some(fields.notes.to_string());
    }
    if let Some(binding) = normalize_url_binding(&fields.url, UrlMatchMode::Domain, None) {
        pt.urls.push(binding);
    }
    if !fields.custom_fields.is_empty() {
        pt.sections.push(CustomSection {
            title: "Imported Fields".into(),
            fields: std::mem::take(&mut fields.custom_fields),
        });
    }

    match kind.as_str() {
        "#SshKey" => {
            pt.fields.insert(
                "privateKey".into(),
                std::mem::take(&mut *fields.ssh_private),
            );
        }
        "#Note" => {
            pt.fields.insert(
                "text".into(),
                if fields.notes.trim().is_empty() {
                    name
                } else {
                    std::mem::take(&mut *fields.notes)
                },
            );
        }
        _ => {
            if !fields.username.trim().is_empty() {
                pt.fields
                    .insert("username".into(), std::mem::take(&mut *fields.username));
            }
            if fields.password.is_empty() {
                warnings.push(ImportWarning::new(
                    Some(vault_name),
                    Some(&name),
                    WarningCode::EmptySecret,
                    "KeePass entry has no password",
                ));
            } else {
                pt.fields
                    .insert("password".into(), std::mem::take(&mut *fields.password));
            }
            if let Some(u) = pt
                .urls
                .first()
                .map(|b| b.url.clone())
                .or_else(|| normalize_login_url(&fields.url))
            {
                pt.fields.insert("url".into(), u);
            }
            if !fields.totp.is_empty() {
                pt.fields
                    .insert("totp".into(), std::mem::take(&mut *fields.totp));
            }
        }
    }
    pt
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use super::*;

    fn to_hex(bytes: &[u8], upper: bool) -> String {
        let mut out = String::with_capacity(bytes.len() * 2);
        for &b in bytes {
            if upper {
                let _ = write!(out, "{b:02X}");
            } else {
                let _ = write!(out, "{b:02x}");
            }
        }
        out
    }

    fn argon2_parameters(
        memory_bytes: u64,
        iterations: u64,
    ) -> HashMap<String, CheckedVariantValue> {
        HashMap::from([
            (
                "$UUID".to_owned(),
                CheckedVariantValue::Bytes(KDF_ARGON2ID.to_vec()),
            ),
            ("S".to_owned(), CheckedVariantValue::Bytes(vec![0; 32])),
            ("P".to_owned(), CheckedVariantValue::U32(2)),
            ("M".to_owned(), CheckedVariantValue::U64(memory_bytes)),
            ("I".to_owned(), CheckedVariantValue::U64(iterations)),
            ("V".to_owned(), CheckedVariantValue::U32(0x13)),
        ])
    }

    #[test]
    fn argon2_memory_and_iterations_are_bounded_together() {
        const MIB: u64 = 1024 * 1024;
        let limits = ImportLimits::default();

        // Each value is within its own ceiling but their product is not.
        let worst_case =
            argon2_parameters(limits.max_kdf_memory_bytes, limits.max_argon2_iterations);
        assert!(matches!(
            validate_kdbx4_kdf_limits(&worst_case, &limits),
            Err(ImportError::Security { .. })
        ));
        for (memory, iterations) in [(1024 * MIB, 9), (1024 * MIB, 64), (64 * MIB, 129)] {
            let parameters = argon2_parameters(memory, iterations);
            assert!(
                matches!(
                    validate_kdbx4_kdf_limits(&parameters, &limits),
                    Err(ImportError::Security { .. })
                ),
                "{memory} bytes x {iterations}"
            );
        }

        // Settings that KeePass and KeePassXC produce still open.
        for (memory, iterations) in [
            (64 * MIB, 2),
            (64 * MIB, 100),
            (1024 * MIB, 8),
            (MIB, 1_000),
        ] {
            let parameters = argon2_parameters(memory, iterations);
            assert!(
                validate_kdbx4_kdf_limits(&parameters, &limits).is_ok(),
                "{memory} bytes x {iterations}"
            );
        }
    }

    #[test]
    fn mobile_limits_refuse_argon2_memory_a_phone_cannot_spare() {
        const MIB: u64 = 1024 * 1024;
        let limits = ImportLimits::mobile();

        // One pass over 1 GiB passes the product cap but not the memory cap.
        for (memory, iterations) in [(1024 * MIB, 1), (512 * MIB, 1), (64 * MIB, 65)] {
            let parameters = argon2_parameters(memory, iterations);
            assert!(
                matches!(
                    validate_kdbx4_kdf_limits(&parameters, &limits),
                    Err(ImportError::Security { .. })
                ),
                "{memory} bytes x {iterations}"
            );
        }
        for (memory, iterations) in [(64 * MIB, 2), (64 * MIB, 64), (256 * MIB, 16)] {
            let parameters = argon2_parameters(memory, iterations);
            assert!(
                validate_kdbx4_kdf_limits(&parameters, &limits).is_ok(),
                "{memory} bytes x {iterations}"
            );
        }
    }

    #[test]
    fn keyfile_formats_and_validation() {
        assert!(matches!(
            parse_keyfile(&[]),
            Err(ImportError::Malformed { .. })
        ));

        let raw = [0x42u8; 32];
        assert_eq!(*parse_keyfile(&raw).unwrap(), raw);

        let hex_lower = to_hex(&raw, false);
        assert_eq!(*parse_keyfile(hex_lower.as_bytes()).unwrap(), raw);
        let hex_upper = to_hex(&raw, true);
        assert_eq!(*parse_keyfile(hex_upper.as_bytes()).unwrap(), raw);

        let b64 = base64::engine::general_purpose::STANDARD.encode(raw);
        let v1_xml = format!(
            "<KeyFile><Meta><Version>1.00</Version></Meta><Key><Data>\n {b64} \n</Data></Key></KeyFile>"
        );
        assert_eq!(*parse_keyfile(v1_xml.as_bytes()).unwrap(), raw);

        let bad_v1_xml = "<KeyFile><Key><Data>AQID</Data></Key></KeyFile>";
        assert!(matches!(
            parse_keyfile(bad_v1_xml.as_bytes()),
            Err(ImportError::Malformed { .. })
        ));

        let prefix: [u8; 32] = Sha256::digest(raw).into();
        let hash_hex = to_hex(&prefix[..4], true);
        let v2_xml = format!(
            "<KeyFile><Meta><Version>2.0</Version></Meta><Key><Data Hash=\"{hash_hex}\">{hex_upper}</Data></Key></KeyFile>"
        );
        assert_eq!(*parse_keyfile(v2_xml.as_bytes()).unwrap(), raw);

        let bad_v2_xml = v2_xml.replace(&hash_hex, "DEADBEEF");
        assert!(matches!(
            parse_keyfile(bad_v2_xml.as_bytes()),
            Err(ImportError::Malformed { .. })
        ));

        let bare = b"some arbitrary bare keyfile";
        let expected_bare: [u8; 32] = Sha256::digest(bare).into();
        assert_eq!(*parse_keyfile(bare).unwrap(), expected_bare);
    }

    #[test]
    fn totp_settings_and_tag_cleanup() {
        assert_eq!(
            build_totp_uri_from_settings("JBSWY3DPEHPK3PXP", "30;6").as_deref(),
            Some("otpauth://totp/KeePass?secret=JBSWY3DPEHPK3PXP&period=30&digits=6")
        );
        assert_eq!(
            build_totp_uri_from_settings("JBSWY3DPEHPK3PXP", "60;8;SHA256").as_deref(),
            Some(
                "otpauth://totp/KeePass?secret=JBSWY3DPEHPK3PXP&period=60&digits=8&algorithm=SHA256"
            )
        );
        assert_eq!(
            build_totp_uri_from_time_otp(
                "JBSWY3DPEHPK3PXP",
                Some("45"),
                Some("7"),
                Some("HMAC-SHA-512"),
            )
            .as_deref(),
            Some(
                "otpauth://totp/KeePass?secret=JBSWY3DPEHPK3PXP&period=45&digits=7&algorithm=SHA512"
            )
        );
        assert!(build_totp_uri_from_settings("JBSWY3DPEHPK3PXP", "0;6").is_none());
        assert!(build_totp_uri_from_settings("JBSWY3DPEHPK3PXP", "30;9").is_none());

        assert_eq!(
            clean_entry_tags(&[String::new(), "   ".to_owned()]),
            Vec::<String>::new()
        );
        assert_eq!(
            clean_entry_tags(&[" a ".into(), String::new(), "b".into(), "a".into()]),
            vec!["a", "b"]
        );
    }

    #[test]
    fn credentials_debug_redacts_secrets() {
        let creds = KdbxCredentials::with_password_and_keyfile("super-secret-pw", b"secret-kf");
        let dbg = format!("{creds:?}");
        assert!(!dbg.contains("super-secret-pw"));
        assert!(!dbg.contains("secret-kf"));
        assert!(dbg.contains("has_password: true"));
        assert!(dbg.contains("has_keyfile: true"));
    }

    #[test]
    fn decode_hex_bytes_rejects_multibyte_utf8_without_panicking() {
        let res = decode_hex_bytes("aéb", "test hex");
        assert!(matches!(res, Err(ImportError::Malformed { .. })));
    }
}
