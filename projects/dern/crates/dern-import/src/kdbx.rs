//! Direct encrypted `KeePassXC` / `KeePass2` (`.kdbx` v3 & v4) database importer.
//!
//! Decrypts `.kdbx` binary files directly in memory using the user's master
//! password and/or optional XML/raw keyfile, verifying header digests/HMACs,
//! block hashes/HMACs, decompressing gzip payloads boundedly, zeroizing
//! protected inner stream values (`Salsa20` / `ChaCha20`), and extracting
//! groups, entries, attachments, TOTP secrets, and entry history.

use std::collections::HashMap;
use std::io::Read;

use aes::Aes256;
use aes::cipher::generic_array::GenericArray;
use aes::cipher::{
    BlockDecryptMut, BlockEncrypt, KeyInit, KeyIvInit, StreamCipher, block_padding::Pkcs7,
};
use argon2::{Algorithm, Argon2, AssociatedData, ParamsBuilder, Version};
use base64::Engine as _;
use cbc::Decryptor as CbcDecryptor;
use chacha20::ChaCha20;
use dern_core::item::{
    CustomField, CustomFieldKind, CustomSection, ItemPlaintext, ItemType, UrlMatchMode,
};
use flate2::read::GzDecoder;
use hmac::{Hmac, Mac};
use quick_xml::events::{BytesRef, Event};
use quick_xml::{Reader, XmlVersion};
use salsa20::Salsa20;
use sha2::{Digest as _, Sha256, Sha512};
use zeroize::{Zeroize, Zeroizing};

use crate::error::{ImportError, Result};
use crate::model::{
    ImportBatch, ImportLimits, ImportSource, ImportWarning, ImportedAttachment, ImportedItem,
    WarningCode,
};
use crate::normalize::{
    normalize_login_url, normalize_totp, normalize_url_binding, parse_iso_timestamp,
    parse_tag_list, sanitize_item_name, sanitize_vault_name,
};

const KDBX_MAGIC_1: [u8; 4] = [0x03, 0xD9, 0xA2, 0x9A];
const KDBX_MAGIC_2: [u8; 4] = [0x67, 0xFB, 0x4B, 0xB5];

const CIPHER_AES256_CBC: [u8; 16] = [
    0x31, 0xC1, 0xF2, 0xE6, 0xBF, 0x71, 0x43, 0x50, 0xBE, 0x58, 0x05, 0x21, 0x6A, 0xFC, 0x5A, 0xFF,
];
const CIPHER_CHACHA20: [u8; 16] = [
    0xD6, 0x03, 0x8A, 0x2B, 0x8B, 0x6F, 0x4C, 0xB5, 0xA5, 0x24, 0x33, 0x9A, 0x31, 0xDB, 0xB5, 0x9A,
];

const KDF_AES_KDBX4: [u8; 16] = [
    0xC9, 0xD9, 0xF3, 0x9A, 0x62, 0x8A, 0x44, 0x60, 0xBF, 0x74, 0x0D, 0x08, 0xC1, 0x8A, 0x4F, 0xEA,
];
const KDF_ARGON2D: [u8; 16] = [
    0xEF, 0x63, 0x6D, 0xDF, 0x8C, 0x29, 0x44, 0x4B, 0x91, 0xF7, 0xA9, 0xA4, 0x03, 0xE3, 0x0A, 0x0C,
];
const KDF_ARGON2ID: [u8; 16] = [
    0x9E, 0x29, 0x8B, 0x19, 0x56, 0xDB, 0x47, 0x73, 0xB2, 0x3D, 0xFC, 0x3E, 0xC6, 0xF0, 0xA1, 0xE6,
];

const SALSA20_NONCE: [u8; 8] = [0xE8, 0x30, 0x09, 0x4B, 0x97, 0x20, 0x5D, 0x2A];
/// Seconds between `0001-01-01T00:00:00Z` and `1970-01-01T00:00:00Z`.
const DOTNET_TO_UNIX_EPOCH_SECS: i64 = 62_135_596_800;

/// Credentials required to unlock a `.kdbx` database.
#[derive(Clone, Default)]
pub struct KdbxCredentials<'a> {
    /// Master password (or `None` when unlocking with a keyfile only).
    pub password: Option<&'a str>,
    /// Optional raw or XML keyfile bytes (`1.0` or `2.0`).
    pub keyfile: Option<&'a [u8]>,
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum OuterCipher {
    Aes256Cbc,
    ChaCha20,
}

impl OuterCipher {
    fn from_uuid(uuid: &[u8]) -> Result<Self> {
        if uuid == CIPHER_AES256_CBC {
            Ok(Self::Aes256Cbc)
        } else if uuid == CIPHER_CHACHA20 {
            Ok(Self::ChaCha20)
        } else {
            Err(ImportError::Unsupported(
                "KDBX outer cipher UUID is not AES-256-CBC or ChaCha20-IETF".into(),
            ))
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum InnerCipherKind {
    None,
    Salsa20,
    ChaCha20,
}

impl InnerCipherKind {
    fn from_id(id: u32) -> Result<Self> {
        match id {
            0 => Ok(Self::None),
            2 => Ok(Self::Salsa20),
            3 => Ok(Self::ChaCha20),
            other => Err(ImportError::Unsupported(format!(
                "KDBX inner random stream id {other}"
            ))),
        }
    }
}

enum InnerStream {
    None,
    Salsa20(Salsa20),
    ChaCha20(ChaCha20),
}

impl InnerStream {
    fn new(kind: InnerCipherKind, key: &[u8]) -> Result<Self> {
        match kind {
            InnerCipherKind::None => Ok(Self::None),
            InnerCipherKind::Salsa20 => {
                if key.is_empty() {
                    return Err(ImportError::malformed("KDBX inner stream", "missing key"));
                }
                let digest = Zeroizing::new(<[u8; 32]>::from(Sha256::digest(key)));
                let cipher = Salsa20::new(
                    GenericArray::from_slice(digest.as_ref()),
                    GenericArray::from_slice(&SALSA20_NONCE),
                );
                Ok(Self::Salsa20(cipher))
            }
            InnerCipherKind::ChaCha20 => {
                if key.is_empty() {
                    return Err(ImportError::malformed("KDBX inner stream", "missing key"));
                }
                let digest = Zeroizing::new(<[u8; 64]>::from(Sha512::digest(key)));
                let cipher = ChaCha20::new(
                    GenericArray::from_slice(&digest[..32]),
                    GenericArray::from_slice(&digest[32..44]),
                );
                Ok(Self::ChaCha20(cipher))
            }
        }
    }

    fn decrypt_protected_base64(&mut self, b64: &str) -> Result<Zeroizing<String>> {
        let trimmed = b64.trim();
        if trimmed.is_empty() {
            return Ok(Zeroizing::new(String::new()));
        }
        let mut raw = Zeroizing::new(
            base64::engine::general_purpose::STANDARD
                .decode(trimmed)
                .map_err(|e| ImportError::malformed("KDBX protected value base64", e))?,
        );
        match self {
            Self::None => {}
            Self::Salsa20(cipher) => cipher.apply_keystream(&mut raw),
            Self::ChaCha20(cipher) => cipher.apply_keystream(&mut raw),
        }
        let text = String::from_utf8(raw.to_vec())
            .map_err(|e| ImportError::malformed("KDBX protected UTF-8", e))?;
        Ok(Zeroizing::new(text))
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
    if bytes.len() < 12 {
        return Err(ImportError::malformed(
            "kdbx",
            "file shorter than 12-byte header",
        ));
    }
    if bytes[0..4] != KDBX_MAGIC_1 || bytes[4..8] != KDBX_MAGIC_2 {
        return Err(ImportError::malformed("kdbx", "invalid KDBX magic bytes"));
    }
    let _minor = u16::from_le_bytes([bytes[8], bytes[9]]);
    let major = u16::from_le_bytes([bytes[10], bytes[11]]);

    let composite = build_composite_key(creds)?;

    match major {
        3 => import_kdbx3(bytes, &composite, limits),
        4 => import_kdbx4(bytes, &composite, limits),
        other => Err(ImportError::Unsupported(format!(
            "KDBX major version {other} (only v3 and v4 are supported)"
        ))),
    }
}

fn build_composite_key(creds: &KdbxCredentials<'_>) -> Result<Zeroizing<[u8; 32]>> {
    if creds.password.is_none() && creds.keyfile.is_none() {
        return Err(ImportError::malformed(
            "kdbx credentials",
            "must supply a master password and/or keyfile",
        ));
    }
    let mut parts = Zeroizing::new(Vec::with_capacity(64));
    if let Some(pw) = creds.password
        && (!pw.is_empty() || creds.keyfile.is_none())
    {
        parts.extend_from_slice(&Sha256::digest(pw.as_bytes()));
    }
    if let Some(kf) = creds.keyfile {
        let kf_hash = parse_keyfile(kf)?;
        parts.extend_from_slice(kf_hash.as_ref());
    }
    Ok(Zeroizing::new(Sha256::digest(&parts).into()))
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
    if !clean.len().is_multiple_of(2) {
        return Err(ImportError::malformed(what, "odd hex length"));
    }
    let mut out = Vec::with_capacity(clean.len() / 2);
    for i in (0..clean.len()).step_by(2) {
        let byte = u8::from_str_radix(&clean[i..i + 2], 16)
            .map_err(|e| ImportError::malformed(what, e))?;
        out.push(byte);
    }
    Ok(out)
}

fn import_kdbx3(bytes: &[u8], composite: &[u8; 32], limits: &ImportLimits) -> Result<ImportBatch> {
    let mut pos = 12usize;
    let mut cipher = None;
    let mut compression = 0u32;
    let mut master_seed = None;
    let mut transform_seed = None;
    let mut transform_rounds = None;
    let mut iv = None;
    let mut protected_stream_key = Zeroizing::new(Vec::new());
    let mut stream_start_bytes = None;
    let mut inner_stream_id = 0u32;

    loop {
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
        let data = &bytes[data_start..data_end];
        pos = data_end;

        match id {
            0 => break,
            2 => cipher = Some(OuterCipher::from_uuid(data)?),
            3 => {
                compression =
                    u32::from_le_bytes(data.try_into().map_err(|_| {
                        ImportError::malformed("kdbx3 compression", "expected u32")
                    })?);
            }
            4 => master_seed = Some(data.to_vec()),
            5 => transform_seed = Some(data.to_vec()),
            6 => {
                transform_rounds =
                    Some(u64::from_le_bytes(data.try_into().map_err(|_| {
                        ImportError::malformed("kdbx3 rounds", "expected u64")
                    })?));
            }
            7 => iv = Some(data.to_vec()),
            8 => protected_stream_key = Zeroizing::new(data.to_vec()),
            9 => stream_start_bytes = Some(data.to_vec()),
            10 => {
                inner_stream_id =
                    u32::from_le_bytes(data.try_into().map_err(|_| {
                        ImportError::malformed("kdbx3 inner stream", "expected u32")
                    })?);
            }
            _ => {}
        }
    }

    let header_sha256: [u8; 32] = Sha256::digest(&bytes[..pos]).into();
    let cipher = cipher.ok_or_else(|| ImportError::malformed("kdbx3", "missing CipherID"))?;
    let master_seed =
        master_seed.ok_or_else(|| ImportError::malformed("kdbx3", "missing MasterSeed"))?;
    let transform_seed =
        transform_seed.ok_or_else(|| ImportError::malformed("kdbx3", "missing TransformSeed"))?;
    let rounds = transform_rounds
        .ok_or_else(|| ImportError::malformed("kdbx3", "missing TransformRounds"))?;
    let iv = iv.ok_or_else(|| ImportError::malformed("kdbx3", "missing EncryptionIV"))?;
    let stream_start = stream_start_bytes
        .ok_or_else(|| ImportError::malformed("kdbx3", "missing StreamStartBytes"))?;
    if stream_start.len() != 32 {
        return Err(ImportError::malformed(
            "kdbx3",
            "StreamStartBytes must be 32 bytes",
        ));
    }

    let transformed = derive_aes_kdf(composite, &transform_seed, rounds, limits)?;
    let mut master_input = Zeroizing::new(Vec::with_capacity(master_seed.len() + 32));
    master_input.extend_from_slice(&master_seed);
    master_input.extend_from_slice(transformed.as_ref());
    let master_key = Zeroizing::new(<[u8; 32]>::from(Sha256::digest(&master_input)));

    let decrypted = decrypt_outer_payload(cipher, &master_key, &iv, &bytes[pos..])?;
    if decrypted.len() < 32 || !ct_eq(&decrypted[..32], &stream_start) {
        return Err(ImportError::Decrypt("kdbx3 database"));
    }

    let payload_blocks = decode_kdbx3_hashed_blocks(&decrypted[32..], limits)?;
    let xml_bytes = decompress_if_gzip(&payload_blocks, compression, limits)?;
    let xml_str = Zeroizing::new(
        String::from_utf8(xml_bytes.to_vec())
            .map_err(|e| ImportError::malformed("kdbx3 XML UTF-8", e))?,
    );

    let inner_kind = InnerCipherKind::from_id(inner_stream_id)?;
    let mut inner_stream = InnerStream::new(inner_kind, &protected_stream_key)?;
    parse_kdbx_xml(
        &xml_str,
        &mut inner_stream,
        Vec::new(),
        Some(header_sha256),
        false,
        limits,
    )
}

fn decode_kdbx3_hashed_blocks(
    mut data: &[u8],
    limits: &ImportLimits,
) -> Result<Zeroizing<Vec<u8>>> {
    let mut out = Zeroizing::new(Vec::new());
    let mut expected_id = 0u32;
    loop {
        if data.len() < 40 {
            return Err(ImportError::malformed(
                "kdbx3 block",
                "truncated hashed block header",
            ));
        }
        let block_id = u32::from_le_bytes(data[0..4].try_into().expect("4 bytes"));
        if block_id != expected_id {
            return Err(ImportError::malformed(
                "kdbx3 block",
                "unexpected block sequence id",
            ));
        }
        let block_hash: [u8; 32] = data[4..36].try_into().expect("32 bytes");
        let block_size = u32::from_le_bytes(data[36..40].try_into().expect("4 bytes")) as usize;
        data = &data[40..];
        if block_size == 0 {
            if block_hash != [0u8; 32] {
                return Err(ImportError::malformed(
                    "kdbx3 block",
                    "non-zero hash on terminal block",
                ));
            }
            break;
        }
        if data.len() < block_size {
            return Err(ImportError::malformed(
                "kdbx3 block",
                "truncated hashed block payload",
            ));
        }
        let block_data = &data[..block_size];
        let actual: [u8; 32] = Sha256::digest(block_data).into();
        if !ct_eq(&actual, &block_hash) {
            return Err(ImportError::Decrypt("kdbx3 hashed block"));
        }
        if out.len().saturating_add(block_size) > limits.max_metadata_bytes {
            return Err(ImportError::security(
                "kdbx3 payload",
                "payload exceeds metadata byte limit",
            ));
        }
        out.extend_from_slice(block_data);
        data = &data[block_size..];
        expected_id = expected_id.saturating_add(1);
    }
    Ok(out)
}

fn import_kdbx4(bytes: &[u8], composite: &[u8; 32], limits: &ImportLimits) -> Result<ImportBatch> {
    let mut pos = 12usize;
    let mut cipher = None;
    let mut compression = 0u32;
    let mut master_seed = None;
    let mut iv = None;
    let mut kdf_params_raw = None;

    loop {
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
            2 => cipher = Some(OuterCipher::from_uuid(data)?),
            3 => {
                compression =
                    u32::from_le_bytes(data.try_into().map_err(|_| {
                        ImportError::malformed("kdbx4 compression", "expected u32")
                    })?);
            }
            4 => master_seed = Some(data.to_vec()),
            7 => iv = Some(data.to_vec()),
            11 => kdf_params_raw = Some(data.to_vec()),
            _ => {}
        }
    }

    let header_bytes = &bytes[..pos];
    let sha_slice = bytes
        .get(pos..pos + 32)
        .ok_or_else(|| ImportError::malformed("kdbx4", "missing header SHA-256"))?;
    let actual_header_sha: [u8; 32] = Sha256::digest(header_bytes).into();
    if !ct_eq(&actual_header_sha, sha_slice) {
        return Err(ImportError::malformed("kdbx4", "header SHA-256 mismatch"));
    }
    let header_hmac = bytes
        .get(pos + 32..pos + 64)
        .ok_or_else(|| ImportError::malformed("kdbx4", "missing header HMAC"))?;

    let cipher = cipher.ok_or_else(|| ImportError::malformed("kdbx4", "missing CipherID"))?;
    let master_seed =
        master_seed.ok_or_else(|| ImportError::malformed("kdbx4", "missing MasterSeed"))?;
    let iv = iv.ok_or_else(|| ImportError::malformed("kdbx4", "missing EncryptionIV"))?;
    let kdf_raw =
        kdf_params_raw.ok_or_else(|| ImportError::malformed("kdbx4", "missing KdfParameters"))?;

    let kdf_dict = parse_variant_dictionary(&kdf_raw)?;
    let transformed = derive_kdbx4_kdf(composite, &kdf_dict, limits)?;

    let mut key_buf = Zeroizing::new(Vec::with_capacity(master_seed.len() + 33));
    key_buf.extend_from_slice(&master_seed);
    key_buf.extend_from_slice(transformed.as_ref());
    let master_key = Zeroizing::new(<[u8; 32]>::from(Sha256::digest(&key_buf)));
    key_buf.push(0x01);
    let hmac_key_base = Zeroizing::new(<[u8; 64]>::from(Sha512::digest(&key_buf)));

    let header_hmac_key = kdbx4_block_hmac_key(&hmac_key_base, u64::MAX);
    let mut mac =
        <Hmac<Sha256> as Mac>::new_from_slice(header_hmac_key.as_ref()).expect("64-byte HMAC key");
    mac.update(header_bytes);
    mac.verify_slice(header_hmac)
        .map_err(|_| ImportError::Decrypt("kdbx4 header HMAC"))?;

    let encrypted = decode_kdbx4_hmac_blocks(&bytes[pos + 64..], &hmac_key_base, limits)?;
    let decrypted = decrypt_outer_payload(cipher, &master_key, &iv, &encrypted)?;
    let decompressed = decompress_if_gzip(&decrypted, compression, limits)?;

    let inner = parse_kdbx4_inner_header(&decompressed, limits)?;
    let xml_str = Zeroizing::new(
        String::from_utf8(decompressed[inner.xml_offset..].to_vec())
            .map_err(|e| ImportError::malformed("kdbx4 XML UTF-8", e))?,
    );
    let mut inner_stream = InnerStream::new(inner.kind, &inner.key)?;
    parse_kdbx_xml(
        &xml_str,
        &mut inner_stream,
        inner.binaries,
        None,
        true,
        limits,
    )
}

fn kdbx4_block_hmac_key(hmac_key_base: &[u8; 64], index: u64) -> Zeroizing<[u8; 64]> {
    let mut h = Sha512::new();
    h.update(index.to_le_bytes());
    h.update(hmac_key_base);
    Zeroizing::new(h.finalize().into())
}

fn decode_kdbx4_hmac_blocks(
    mut data: &[u8],
    hmac_key_base: &[u8; 64],
    limits: &ImportLimits,
) -> Result<Zeroizing<Vec<u8>>> {
    let mut out = Zeroizing::new(Vec::new());
    let mut index = 0u64;
    let max_total = usize::try_from(limits.max_total_decompressed_bytes).unwrap_or(usize::MAX);
    let mut terminated = false;

    while !data.is_empty() {
        if data.len() < 36 {
            return Err(ImportError::malformed(
                "kdbx4 block",
                "truncated HMAC block",
            ));
        }
        let expected_hmac = &data[0..32];
        let len_bytes = &data[32..36];
        let len = usize::try_from(u32::from_le_bytes(len_bytes.try_into().expect("4 bytes")))
            .map_err(|_| ImportError::malformed("kdbx4 block", "length overflow"))?;
        if len > limits.max_metadata_bytes.max(limits.max_attachment_bytes) {
            return Err(ImportError::security(
                "kdbx4 block",
                "block length exceeds security limit",
            ));
        }
        data = &data[36..];
        if data.len() < len {
            return Err(ImportError::malformed(
                "kdbx4 block",
                "truncated block ciphertext",
            ));
        }
        let ct = &data[..len];

        let key = kdbx4_block_hmac_key(hmac_key_base, index);
        let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(key.as_ref()).expect("64-byte key");
        mac.update(&index.to_le_bytes());
        mac.update(len_bytes);
        mac.update(ct);
        mac.verify_slice(expected_hmac)
            .map_err(|_| ImportError::Decrypt("kdbx4 block HMAC"))?;

        data = &data[len..];
        if len == 0 {
            terminated = true;
            break;
        }
        if out.len().saturating_add(len) > max_total {
            return Err(ImportError::security(
                "kdbx4 payload",
                "ciphertext payload exceeds maximum size limit",
            ));
        }
        out.extend_from_slice(ct);
        index = index.saturating_add(1);
    }

    if !terminated {
        return Err(ImportError::malformed(
            "kdbx4 stream",
            "missing terminating empty authenticated block",
        ));
    }
    Ok(out)
}

#[derive(Clone)]
enum VariantValue {
    U32(u32),
    U64(u64),
    I32(i32),
    I64(i64),
    Bytes(Vec<u8>),
    Other,
}

fn parse_variant_dictionary(raw: &[u8]) -> Result<HashMap<String, VariantValue>> {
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

        let val = match ty {
            0x04 => {
                VariantValue::U32(u32::from_le_bytes(val_bytes.try_into().map_err(|_| {
                    ImportError::malformed("VariantDictionary u32", "expected 4B")
                })?))
            }
            0x05 => {
                VariantValue::U64(u64::from_le_bytes(val_bytes.try_into().map_err(|_| {
                    ImportError::malformed("VariantDictionary u64", "expected 8B")
                })?))
            }
            0x08 => {
                let _ = val_bytes
                    .first()
                    .ok_or_else(|| ImportError::malformed("VariantDictionary bool", "empty"))?;
                VariantValue::Other
            }
            0x0C => {
                VariantValue::I32(i32::from_le_bytes(val_bytes.try_into().map_err(|_| {
                    ImportError::malformed("VariantDictionary i32", "expected 4B")
                })?))
            }
            0x0D => {
                VariantValue::I64(i64::from_le_bytes(val_bytes.try_into().map_err(|_| {
                    ImportError::malformed("VariantDictionary i64", "expected 8B")
                })?))
            }
            0x18 => {
                let _ = std::str::from_utf8(val_bytes)
                    .map_err(|e| ImportError::malformed("VariantDictionary string UTF-8", e))?;
                VariantValue::Other
            }
            0x42 => VariantValue::Bytes(val_bytes.to_vec()),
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

fn derive_aes_kdf(
    composite: &[u8; 32],
    seed: &[u8],
    rounds: u64,
    limits: &ImportLimits,
) -> Result<Zeroizing<[u8; 32]>> {
    if seed.len() != 32 {
        return Err(ImportError::malformed("AES-KDF seed", "must be 32 bytes"));
    }
    if rounds > limits.max_aes_kdf_rounds {
        return Err(ImportError::security(
            "KDBX AES-KDF rounds",
            format!(
                "rounds {rounds} exceeds limit {}",
                limits.max_aes_kdf_rounds
            ),
        ));
    }
    let cipher =
        Aes256::new_from_slice(seed).map_err(|e| ImportError::malformed("AES-KDF seed", e))?;
    let mut state = Zeroizing::new(*composite);
    let (left, right) = state.split_at_mut(16);
    let b_left = GenericArray::from_mut_slice(left);
    let b_right = GenericArray::from_mut_slice(right);
    for _ in 0..rounds {
        cipher.encrypt_block(b_left);
        cipher.encrypt_block(b_right);
    }
    Ok(Zeroizing::new(Sha256::digest(state.as_ref()).into()))
}

fn derive_kdbx4_kdf(
    composite: &[u8; 32],
    dict: &HashMap<String, VariantValue>,
    limits: &ImportLimits,
) -> Result<Zeroizing<[u8; 32]>> {
    let Some(VariantValue::Bytes(uuid)) = dict.get("$UUID") else {
        return Err(ImportError::malformed(
            "kdbx4 KdfParameters",
            "missing $UUID",
        ));
    };
    if uuid.as_slice() == KDF_AES_KDBX4 {
        let Some(VariantValue::Bytes(seed)) = dict.get("S") else {
            return Err(ImportError::malformed("kdbx4 AES-KDF", "missing S seed"));
        };
        let rounds = match dict.get("R") {
            Some(VariantValue::U64(r)) => *r,
            Some(VariantValue::I64(r)) if *r >= 0 => u64::try_from(*r).unwrap_or(0),
            _ => return Err(ImportError::malformed("kdbx4 AES-KDF", "missing R rounds")),
        };
        return derive_aes_kdf(composite, seed, rounds, limits);
    }

    let alg = if uuid.as_slice() == KDF_ARGON2D {
        Algorithm::Argon2d
    } else if uuid.as_slice() == KDF_ARGON2ID {
        Algorithm::Argon2id
    } else {
        return Err(ImportError::Unsupported("KDBX4 KDF algorithm UUID".into()));
    };
    derive_kdbx4_argon2(composite, alg, dict, limits)
}

fn derive_kdbx4_argon2(
    composite: &[u8; 32],
    alg: Algorithm,
    dict: &HashMap<String, VariantValue>,
    limits: &ImportLimits,
) -> Result<Zeroizing<[u8; 32]>> {
    let Some(VariantValue::Bytes(salt)) = dict.get("S") else {
        return Err(ImportError::malformed("kdbx4 Argon2", "missing S salt"));
    };
    let lanes = match dict.get("P") {
        Some(VariantValue::U32(p)) => *p,
        Some(VariantValue::I32(p)) if *p > 0 => u32::try_from(*p).unwrap_or(1),
        _ => return Err(ImportError::malformed("kdbx4 Argon2", "missing P lanes")),
    };
    let mem_bytes = match dict.get("M") {
        Some(VariantValue::U64(m)) => *m,
        Some(VariantValue::I64(m)) if *m > 0 => u64::try_from(*m).unwrap_or(0),
        _ => return Err(ImportError::malformed("kdbx4 Argon2", "missing M memory")),
    };
    let iters = match dict.get("I") {
        Some(VariantValue::U64(i)) => *i,
        Some(VariantValue::I64(i)) if *i > 0 => u64::try_from(*i).unwrap_or(0),
        _ => {
            return Err(ImportError::malformed(
                "kdbx4 Argon2",
                "missing I iterations",
            ));
        }
    };
    let version = match dict.get("V") {
        Some(VariantValue::U32(0x10)) => Version::V0x10,
        Some(VariantValue::U32(0x13)) | None => Version::V0x13,
        Some(VariantValue::U32(v)) => {
            return Err(ImportError::Unsupported(format!("Argon2 version 0x{v:x}")));
        }
        _ => return Err(ImportError::malformed("kdbx4 Argon2", "invalid V version")),
    };

    if mem_bytes > limits.max_kdf_memory_bytes {
        return Err(ImportError::security(
            "KDBX4 Argon2 memory",
            format!(
                "memory {mem_bytes} exceeds limit {}",
                limits.max_kdf_memory_bytes
            ),
        ));
    }
    if iters == 0 || iters > limits.max_argon2_iterations {
        return Err(ImportError::security(
            "KDBX4 Argon2 iterations",
            format!("iterations {iters} out of allowed bounds"),
        ));
    }
    if lanes == 0 || lanes > 64 {
        return Err(ImportError::security(
            "KDBX4 Argon2 parallelism",
            format!("lanes {lanes} out of allowed bounds"),
        ));
    }

    let m_kib = u32::try_from(mem_bytes / 1024)
        .map_err(|_| ImportError::security("KDBX4 Argon2 memory", "KiB overflow"))?;
    let t_cost = u32::try_from(iters)
        .map_err(|_| ImportError::security("KDBX4 Argon2 iterations", "u32 overflow"))?;

    let mut builder = ParamsBuilder::new();
    builder
        .m_cost(m_kib)
        .t_cost(t_cost)
        .p_cost(lanes)
        .output_len(32);
    if let Some(VariantValue::Bytes(ad)) = dict.get("A")
        && !ad.is_empty()
    {
        let assoc = AssociatedData::new(ad)
            .map_err(|e| ImportError::malformed("KDBX4 Argon2 associated data", e))?;
        builder.data(assoc);
    }
    let params = builder
        .build()
        .map_err(|e| ImportError::malformed("KDBX4 Argon2 params", e))?;
    let ctx = if let Some(VariantValue::Bytes(secret)) = dict.get("K")
        && !secret.is_empty()
    {
        Argon2::new_with_secret(secret, alg, version, params)
            .map_err(|e| ImportError::malformed("KDBX4 Argon2 secret", e))?
    } else {
        Argon2::new(alg, version, params)
    };
    let mut out = Zeroizing::new([0u8; 32]);
    ctx.hash_password_into(composite, salt, out.as_mut())
        .map_err(|e| ImportError::malformed("KDBX4 Argon2 hash", e))?;
    Ok(out)
}

fn decrypt_outer_payload(
    cipher: OuterCipher,
    key: &[u8; 32],
    iv: &[u8],
    ciphertext: &[u8],
) -> Result<Zeroizing<Vec<u8>>> {
    match cipher {
        OuterCipher::Aes256Cbc => {
            if iv.len() != 16 {
                return Err(ImportError::malformed(
                    "KDBX AES-CBC IV",
                    "must be 16 bytes",
                ));
            }
            if ciphertext.is_empty() || !ciphertext.len().is_multiple_of(16) {
                return Err(ImportError::Decrypt("kdbx AES-CBC ciphertext length"));
            }
            let mut buf = Zeroizing::new(ciphertext.to_vec());
            let dec = CbcDecryptor::<Aes256>::new_from_slices(key, iv)
                .map_err(|e| ImportError::malformed("KDBX AES-CBC key/iv", e))?;
            let plain_len = dec
                .decrypt_padded_mut::<Pkcs7>(&mut buf)
                .map_err(|_| ImportError::Decrypt("kdbx AES-CBC padding"))?
                .len();
            buf.truncate(plain_len);
            Ok(buf)
        }
        OuterCipher::ChaCha20 => {
            if iv.len() != 12 {
                return Err(ImportError::malformed(
                    "KDBX ChaCha20 IV",
                    "must be 12 bytes",
                ));
            }
            let mut buf = Zeroizing::new(ciphertext.to_vec());
            let mut stream = ChaCha20::new_from_slices(key, iv)
                .map_err(|e| ImportError::malformed("KDBX ChaCha20 key/iv", e))?;
            stream.apply_keystream(&mut buf);
            Ok(buf)
        }
    }
}

fn decompress_if_gzip(
    data: &[u8],
    compression_flags: u32,
    limits: &ImportLimits,
) -> Result<Zeroizing<Vec<u8>>> {
    match compression_flags {
        0 => Ok(Zeroizing::new(data.to_vec())),
        1 => {
            let max_bytes =
                usize::try_from(limits.max_total_decompressed_bytes).unwrap_or(usize::MAX);
            let mut decoder = GzDecoder::new(data).take((max_bytes as u64).saturating_add(1));
            let mut out = Zeroizing::new(Vec::new());
            decoder.read_to_end(&mut out)?;
            if out.len() > max_bytes {
                return Err(ImportError::security(
                    "kdbx gzip decompression",
                    format!("decompressed payload exceeds {max_bytes} bytes"),
                ));
            }
            Ok(out)
        }
        other => Err(ImportError::Unsupported(format!(
            "KDBX compression flag {other}"
        ))),
    }
}

struct ParsedInnerHeader {
    kind: InnerCipherKind,
    key: Zeroizing<Vec<u8>>,
    binaries: Vec<Zeroizing<Vec<u8>>>,
    xml_offset: usize,
}

fn parse_kdbx4_inner_header(data: &[u8], limits: &ImportLimits) -> Result<ParsedInnerHeader> {
    let mut pos = 0usize;
    let mut stream_id = 0u32;
    let mut stream_key = Zeroizing::new(Vec::new());
    let mut binaries = Vec::new();

    loop {
        let ty = *data
            .get(pos)
            .ok_or_else(|| ImportError::malformed("kdbx4 inner header", "unexpected EOF"))?;
        let len_slice = data
            .get(pos + 1..pos + 5)
            .ok_or_else(|| ImportError::malformed("kdbx4 inner header", "truncated length"))?;
        let len = usize::try_from(u32::from_le_bytes(len_slice.try_into().expect("4 bytes")))
            .map_err(|_| ImportError::malformed("kdbx4 inner header", "length overflow"))?;
        let start = pos + 5;
        let end = start
            .checked_add(len)
            .filter(|&e| e <= data.len())
            .ok_or_else(|| ImportError::malformed("kdbx4 inner header", "item out of bounds"))?;
        let item_data = &data[start..end];
        pos = end;

        match ty {
            0x00 => break,
            0x01 => {
                stream_id = u32::from_le_bytes(item_data.try_into().map_err(|_| {
                    ImportError::malformed("kdbx4 inner stream id", "expected u32")
                })?);
            }
            0x02 => {
                stream_key = Zeroizing::new(item_data.to_vec());
            }
            0x03 => {
                if item_data.is_empty() {
                    return Err(ImportError::malformed(
                        "kdbx4 inner binary",
                        "missing flags byte",
                    ));
                }
                let payload = &item_data[1..];
                if payload.len() > limits.max_attachment_bytes {
                    binaries.push(Zeroizing::new(Vec::new()));
                } else {
                    binaries.push(Zeroizing::new(payload.to_vec()));
                }
            }
            _ => {}
        }
    }

    let kind = InnerCipherKind::from_id(stream_id)?;
    Ok(ParsedInnerHeader {
        kind,
        key: stream_key,
        binaries,
        xml_offset: pos,
    })
}

#[derive(Default, Clone)]
struct ParsedKdbxEntry {
    uuid: String,
    strings: Vec<(String, String, bool)>,
    tags: Vec<String>,
    binaries: Vec<(String, String)>,
    created_at: u64,
    updated_at: u64,
    history: Vec<Self>,
}

impl Zeroize for ParsedKdbxEntry {
    fn zeroize(&mut self) {
        self.uuid.zeroize();
        for (k, v, _) in &mut self.strings {
            k.zeroize();
            v.zeroize();
        }
        self.strings.clear();
        self.tags.clear();
        self.binaries.clear();
        while let Some(mut h) = self.history.pop() {
            h.zeroize();
        }
    }
}

impl Drop for ParsedKdbxEntry {
    fn drop(&mut self) {
        self.zeroize();
    }
}

#[derive(Default)]
struct XmlGroupFrame {
    uuid: String,
    name: String,
    entries: Vec<ParsedKdbxEntry>,
    children: Vec<Self>,
}

#[derive(Default)]
struct MetaBinEntry {
    id: String,
    compressed: bool,
    b64: String,
}

#[allow(clippy::too_many_lines)] // XML state machine with explicit stack for Meta, Groups, Entries, and History.
fn parse_kdbx_xml(
    xml: &str,
    inner_stream: &mut InnerStream,
    inner_binaries: Vec<Zeroizing<Vec<u8>>>,
    expected_kdbx3_header_sha: Option<[u8; 32]>,
    binary_timestamps: bool,
    limits: &ImportLimits,
) -> Result<ImportBatch> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    let mut buf = Vec::new();

    let mut path: Vec<String> = Vec::new();
    let mut db_name = String::new();
    let mut recycle_bin_uuid = String::new();
    let mut header_hash_b64 = None;
    let mut meta_binaries: Vec<MetaBinEntry> = Vec::new();
    let mut cur_meta_bin: Option<MetaBinEntry> = None;

    let mut group_stack: Vec<XmlGroupFrame> = Vec::new();
    let mut root_group: Option<XmlGroupFrame> = None;
    let mut entry_stack: Vec<ParsedKdbxEntry> = Vec::new();

    let mut cur_str_key = String::new();
    let mut cur_str_val = Zeroizing::new(String::new());
    let mut cur_str_protected = false;
    let mut cur_bin_key = String::new();
    let mut cur_bin_ref = String::new();
    let mut cur_text = String::new();
    let mut in_deleted_objects = false;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let tag = e.local_name().as_ref().to_owned();
                path.push(tag.clone());
                cur_text.clear();

                if tag == "DeletedObjects" {
                    in_deleted_objects = true;
                } else if !in_deleted_objects {
                    match tag.as_str() {
                        "Group" if path.iter().any(|p| p == "Root") => {
                            group_stack.push(XmlGroupFrame::default());
                        }
                        "Entry" if !group_stack.is_empty() => {
                            entry_stack.push(ParsedKdbxEntry::default());
                        }
                        "String" if !entry_stack.is_empty() => {
                            cur_str_key.clear();
                            cur_str_val.clear();
                            cur_str_protected = false;
                        }
                        "Value"
                            if !entry_stack.is_empty()
                                && path.iter().rev().nth(1).is_some_and(|p| p == "String") =>
                        {
                            for attr in e.attributes().flatten() {
                                if attr.key.local_name().as_ref() == "Protected"
                                    && let Ok(v) = attr.normalized_value(XmlVersion::default())
                                    && v.eq_ignore_ascii_case("true")
                                {
                                    cur_str_protected = true;
                                }
                            }
                        }
                        "Binary" if path.iter().any(|p| p == "Meta") => {
                            let mut entry = MetaBinEntry::default();
                            for attr in e.attributes().flatten() {
                                let k = attr.key.local_name();
                                if let Ok(v) = attr.normalized_value(XmlVersion::default()) {
                                    if k.as_ref() == "ID" {
                                        entry.id = v.into_owned();
                                    } else if k.as_ref() == "Compressed" {
                                        entry.compressed = v.eq_ignore_ascii_case("true");
                                    }
                                }
                            }
                            cur_meta_bin = Some(entry);
                        }
                        "Binary" if !entry_stack.is_empty() => {
                            cur_bin_key.clear();
                            cur_bin_ref.clear();
                        }
                        "Value"
                            if !entry_stack.is_empty()
                                && path.iter().rev().nth(1).is_some_and(|p| p == "Binary") =>
                        {
                            for attr in e.attributes().flatten() {
                                if attr.key.local_name().as_ref() == "Ref"
                                    && let Ok(v) = attr.normalized_value(XmlVersion::default())
                                {
                                    cur_bin_ref = v.into_owned();
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            Ok(Event::Empty(e)) => {
                let tag_name = e.local_name();
                let tag = tag_name.as_ref();
                if !in_deleted_objects
                    && tag == "Value"
                    && !entry_stack.is_empty()
                    && path.last().is_some_and(|p| p == "Binary")
                {
                    for attr in e.attributes().flatten() {
                        if attr.key.local_name().as_ref() == "Ref"
                            && let Ok(v) = attr.normalized_value(XmlVersion::default())
                        {
                            cur_bin_ref = v.into_owned();
                        }
                    }
                }
            }
            Ok(Event::Text(t)) => {
                append_xml_text(
                    &t.xml10_content(),
                    &path,
                    &mut cur_str_val,
                    &mut cur_meta_bin,
                    &mut cur_text,
                );
            }
            Ok(Event::CData(c)) => {
                append_xml_text(
                    &c.xml10_content(),
                    &path,
                    &mut cur_str_val,
                    &mut cur_meta_bin,
                    &mut cur_text,
                );
            }
            Ok(Event::GeneralRef(r)) => {
                let resolved = resolve_xml_general_ref(&r)?;
                append_xml_text(
                    &resolved,
                    &path,
                    &mut cur_str_val,
                    &mut cur_meta_bin,
                    &mut cur_text,
                );
            }
            Ok(Event::End(e)) => {
                let tag = e.local_name().as_ref().to_owned();
                if tag == "DeletedObjects" {
                    in_deleted_objects = false;
                } else if !in_deleted_objects {
                    let parent = path.iter().rev().nth(1).map(String::as_str);
                    if path.iter().any(|p| p == "Meta") {
                        match tag.as_str() {
                            "DatabaseName" => cur_text.trim().clone_into(&mut db_name),
                            "RecycleBinUuid" => cur_text.trim().clone_into(&mut recycle_bin_uuid),
                            "HeaderHash" => header_hash_b64 = Some(cur_text.trim().to_owned()),
                            "Binary" => {
                                if let Some(mb) = cur_meta_bin.take() {
                                    meta_binaries.push(mb);
                                }
                            }
                            _ => {}
                        }
                    } else if let Some(entry) = entry_stack.last_mut() {
                        match tag.as_str() {
                            "UUID" if parent == Some("Entry") => {
                                cur_text.trim().clone_into(&mut entry.uuid);
                            }
                            "Tags" if parent == Some("Entry") => {
                                entry.tags = parse_tag_list(&cur_text);
                            }
                            "CreationTime" if parent == Some("Times") => {
                                entry.created_at =
                                    parse_kdbx_time(cur_text.trim(), binary_timestamps);
                            }
                            "LastModificationTime" if parent == Some("Times") => {
                                entry.updated_at =
                                    parse_kdbx_time(cur_text.trim(), binary_timestamps);
                            }
                            "Key" if parent == Some("String") => {
                                cur_text.trim().clone_into(&mut cur_str_key);
                            }
                            "String" => {
                                let final_val = if cur_str_protected {
                                    inner_stream.decrypt_protected_base64(&cur_str_val)?
                                } else {
                                    cur_str_val.clone()
                                };
                                entry.strings.push((
                                    cur_str_key.clone(),
                                    final_val.to_string(),
                                    cur_str_protected,
                                ));
                                cur_str_key.clear();
                                cur_str_val.clear();
                                cur_str_protected = false;
                            }
                            "Key" if parent == Some("Binary") => {
                                cur_text.trim().clone_into(&mut cur_bin_key);
                            }
                            "Binary" => {
                                if !cur_bin_key.is_empty() && !cur_bin_ref.is_empty() {
                                    entry
                                        .binaries
                                        .push((cur_bin_key.clone(), cur_bin_ref.clone()));
                                }
                                cur_bin_key.clear();
                                cur_bin_ref.clear();
                            }
                            "Entry" => {
                                let finished = entry_stack.pop().expect("checked non-empty");
                                if let Some(parent_entry) = entry_stack.last_mut() {
                                    parent_entry.history.push(finished);
                                } else if let Some(grp) = group_stack.last_mut() {
                                    grp.entries.push(finished);
                                }
                            }
                            _ => {}
                        }
                    } else if let Some(grp) = group_stack.last_mut() {
                        match tag.as_str() {
                            "UUID" if parent == Some("Group") => {
                                cur_text.trim().clone_into(&mut grp.uuid);
                            }
                            "Name" if parent == Some("Group") => {
                                cur_text.trim().clone_into(&mut grp.name);
                            }
                            "Group" => {
                                let finished = group_stack.pop().expect("checked non-empty");
                                if let Some(parent_grp) = group_stack.last_mut() {
                                    parent_grp.children.push(finished);
                                } else {
                                    root_group = Some(finished);
                                }
                            }
                            _ => {}
                        }
                    }
                }
                cur_text.clear();
                path.pop();
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(ImportError::malformed("kdbx XML", e)),
            _ => {}
        }
        buf.clear();
    }

    if let Some(expected_sha) = expected_kdbx3_header_sha
        && let Some(b64) = header_hash_b64
        && let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(b64.trim())
        && decoded.len() == 32
        && !ct_eq(&decoded, &expected_sha)
    {
        return Err(ImportError::malformed(
            "kdbx3 HeaderHash",
            "header hash mismatch",
        ));
    }

    let mut binary_pool: HashMap<String, Zeroizing<Vec<u8>>> = HashMap::new();
    for (idx, data) in inner_binaries.into_iter().enumerate() {
        binary_pool.insert(idx.to_string(), data);
    }
    for mb in meta_binaries {
        let decoded = Zeroizing::new(
            base64::engine::general_purpose::STANDARD
                .decode(mb.b64.trim())
                .map_err(|e| ImportError::malformed("kdbx3 Meta Binary base64", e))?,
        );
        let final_bytes = if mb.compressed {
            decompress_if_gzip(&decoded, 1, limits)?
        } else {
            decoded
        };
        binary_pool.insert(mb.id, final_bytes);
    }

    let mut batch = ImportBatch::new(ImportSource::KeePassKdbx);
    let default_vault = if db_name.trim().is_empty() {
        "Personal".to_owned()
    } else {
        sanitize_vault_name(&db_name)
    };

    if let Some(root) = root_group {
        collect_group_items(
            &root,
            &[],
            &default_vault,
            &recycle_bin_uuid,
            false,
            &binary_pool,
            &mut batch,
        );
    }
    Ok(batch)
}

fn parse_kdbx_time(raw: &str, binary_timestamps: bool) -> u64 {
    if raw.is_empty() {
        return 0;
    }
    if binary_timestamps
        && let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(raw)
        && bytes.len() == 8
    {
        let secs_since_0001 = i64::from_le_bytes(bytes.try_into().expect("8 bytes"));
        return u64::try_from(secs_since_0001.saturating_sub(DOTNET_TO_UNIX_EPOCH_SECS))
            .unwrap_or(0);
    }
    parse_iso_timestamp(raw).unwrap_or(0)
}

fn collect_group_items(
    group: &XmlGroupFrame,
    ancestors: &[String],
    default_vault: &str,
    recycle_bin_uuid: &str,
    in_recycle_bin: bool,
    binary_pool: &HashMap<String, Zeroizing<Vec<u8>>>,
    batch: &mut ImportBatch,
) {
    let is_recycled =
        in_recycle_bin || (!recycle_bin_uuid.is_empty() && group.uuid == recycle_bin_uuid);
    let vault_name = if ancestors.is_empty() {
        default_vault.to_owned()
    } else {
        let mut parts: Vec<&str> = ancestors.iter().skip(1).map(String::as_str).collect();
        if !group.name.trim().is_empty() {
            parts.push(group.name.trim());
        }
        if parts.is_empty() {
            default_vault.to_owned()
        } else {
            sanitize_vault_name(&parts.join(" / "))
        }
    };

    for (idx, entry) in group.entries.iter().enumerate() {
        let item = convert_kdbx_entry(
            &vault_name,
            idx,
            entry,
            is_recycled,
            binary_pool,
            &mut batch.warnings,
        );
        batch.push_item(item);
    }

    let mut next_ancestors = ancestors.to_vec();
    next_ancestors.push(group.name.clone());
    for child in &group.children {
        collect_group_items(
            child,
            &next_ancestors,
            default_vault,
            recycle_bin_uuid,
            is_recycled,
            binary_pool,
            batch,
        );
    }
}

fn convert_kdbx_entry(
    vault_name: &str,
    idx: usize,
    entry: &ParsedKdbxEntry,
    trashed: bool,
    binary_pool: &HashMap<String, Zeroizing<Vec<u8>>>,
    warnings: &mut Vec<ImportWarning>,
) -> ImportedItem {
    let pt = entry_to_plaintext(vault_name, idx, entry, trashed, warnings);
    let mut imported = ImportedItem::new(vault_name, pt);

    for (filename, ref_id) in &entry.binaries {
        if let Some(bytes) = binary_pool.get(ref_id) {
            if bytes.is_empty() {
                warnings.push(ImportWarning::new(
                    Some(vault_name),
                    Some(&imported.plaintext.name),
                    WarningCode::OversizedEntrySkipped,
                    format!("skipped oversized KDBX attachment {filename:?}"),
                ));
                continue;
            }
            match ImportedAttachment::new(filename, None, bytes.clone()) {
                Ok(att) => imported.attachments.push(att),
                Err(e) => warnings.push(ImportWarning::new(
                    Some(vault_name),
                    Some(&imported.plaintext.name),
                    WarningCode::OversizedEntrySkipped,
                    format!("skipped attachment {filename:?}: {e}"),
                )),
            }
        }
    }

    for (h_idx, hist) in entry.history.iter().enumerate() {
        let mut h_warnings = Vec::new();
        let h_pt = entry_to_plaintext(vault_name, h_idx, hist, trashed, &mut h_warnings);
        imported.history.push(h_pt);
    }
    imported
}

#[derive(Default)]
struct ExtractedKdbxFields {
    title: String,
    username: String,
    password: String,
    url: String,
    notes: String,
    totp: String,
    ssh_private: String,
    custom_fields: Vec<CustomField>,
}

fn extract_kdbx_strings(strings: &[(String, String, bool)]) -> ExtractedKdbxFields {
    let mut out = ExtractedKdbxFields::default();
    for (k, v, protected) in strings {
        match k.as_str() {
            "Title" => out.title.clone_from(v),
            "UserName" => out.username.clone_from(v),
            "Password" => out.password.clone_from(v),
            "URL" => out.url.clone_from(v),
            "Notes" => out.notes.clone_from(v),
            "otp" | "TOTP Seed" | "TimeOtp-Secret-Base32" | "TimeOtp-Secret" => {
                if out.totp.is_empty()
                    && let Some(t) = normalize_totp(v)
                {
                    out.totp = t;
                }
            }
            "privateKey" | "SSHPrivateKey" => {
                out.ssh_private.clone_from(v);
            }
            _ => {
                if !v.is_empty() || !k.is_empty() {
                    let kind = if *protected {
                        CustomFieldKind::Concealed
                    } else if k.eq_ignore_ascii_case("totp")
                        || k.to_ascii_lowercase().contains("otp")
                    {
                        CustomFieldKind::Totp
                    } else {
                        CustomFieldKind::Text
                    };
                    out.custom_fields.push(CustomField {
                        label: k.clone(),
                        value: v.clone(),
                        kind,
                    });
                }
            }
        }
    }
    out
}

fn entry_to_plaintext(
    vault_name: &str,
    idx: usize,
    entry: &ParsedKdbxEntry,
    trashed: bool,
    warnings: &mut Vec<ImportWarning>,
) -> ItemPlaintext {
    let fields = extract_kdbx_strings(&entry.strings);
    let name = sanitize_item_name(&fields.title, &format!("KeePass Entry {}", idx + 1));
    let kind_str = if !fields.ssh_private.trim().is_empty() {
        "#SshKey"
    } else if fields.username.trim().is_empty()
        && fields.password.is_empty()
        && fields.url.trim().is_empty()
    {
        "#Note"
    } else {
        "#Login"
    };
    let kind = ItemType::parse(kind_str).expect("core type is valid");
    let mut pt = ItemPlaintext::new(name.clone(), kind.clone());
    pt.tags.clone_from(&entry.tags);
    pt.created_at = entry.created_at;
    pt.updated_at = entry.updated_at.max(entry.created_at);
    if trashed {
        pt.deleted_at = Some(pt.updated_at.max(1));
    }
    if !fields.notes.trim().is_empty() {
        pt.notes = Some(fields.notes.clone());
    }
    if let Some(binding) = normalize_url_binding(&fields.url, UrlMatchMode::Domain, None) {
        pt.urls.push(binding);
    }
    if !fields.custom_fields.is_empty() {
        pt.sections.push(CustomSection {
            title: "Imported Fields".into(),
            fields: fields.custom_fields,
        });
    }

    match kind.as_str() {
        "#SshKey" => {
            pt.fields.insert("privateKey".into(), fields.ssh_private);
        }
        "#Note" => {
            pt.fields.insert(
                "text".into(),
                if fields.notes.trim().is_empty() {
                    name
                } else {
                    fields.notes
                },
            );
        }
        _ => {
            if !fields.username.trim().is_empty() {
                pt.fields.insert("username".into(), fields.username);
            }
            if fields.password.is_empty() {
                warnings.push(ImportWarning::new(
                    Some(vault_name),
                    Some(&name),
                    WarningCode::EmptySecret,
                    "KeePass entry has no password",
                ));
            } else {
                pt.fields.insert("password".into(), fields.password);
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
                pt.fields.insert("totp".into(), fields.totp);
            }
        }
    }
    pt
}

fn append_xml_text(
    txt: &str,
    path: &[String],
    cur_str_val: &mut Zeroizing<String>,
    cur_meta_bin: &mut Option<MetaBinEntry>,
    cur_text: &mut String,
) {
    if path.last().is_some_and(|p| p == "Value")
        && path.iter().rev().nth(1).is_some_and(|p| p == "String")
    {
        cur_str_val.push_str(txt);
    } else if let Some(mb) = cur_meta_bin.as_mut()
        && path.last().is_some_and(|p| p == "Binary")
    {
        mb.b64.push_str(txt);
    } else {
        cur_text.push_str(txt);
    }
}

fn resolve_xml_general_ref(r: &BytesRef<'_>) -> Result<String> {
    if let Some(ch) = r
        .resolve_char_ref()
        .map_err(|e| ImportError::malformed("kdbx xml char ref", e))?
    {
        return Ok(ch.to_string());
    }
    Ok(match r.as_ref() {
        "amp" => "&".to_owned(),
        "lt" => "<".to_owned(),
        "gt" => ">".to_owned(),
        "quot" => "\"".to_owned(),
        "apos" => "'".to_owned(),
        other => format!("&{other};"),
    })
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
