//! Bounds how far a KDBX payload decompresses before `keepass` opens it.
//!
//! `keepass` inflates the gzip payload and every compressed `Meta/Binaries`
//! entry with no output cap. This module repeats its key derivation, key
//! check and decryption, then inflates the same data through a counter that
//! stops at `max_total_decompressed_bytes`, so a decompression bomb is
//! rejected while it is still small. It mirrors `keepass` 0.18 byte for
//! byte: the same composite key, ciphers, block streams and gzip decoder.

use std::io::Read;

use aes::Aes256;
use aes::cipher::{BlockDecryptMut, BlockEncrypt, KeyInit, KeyIvInit, block_padding::Pkcs7};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use chacha20::cipher::StreamCipher;
use flate2::read::GzDecoder;
use hmac::{Hmac, Mac};
use quick_xml::events::Event;
use quick_xml::{Reader, XmlVersion};
use sha2::{Digest as _, Sha256, Sha512};
use zeroize::Zeroizing;

use super::{KeyDerivation, OuterCipher, OuterHeader};
use crate::error::{ImportError, Result};
use crate::model::ImportLimits;

type HmacSha256 = Hmac<Sha256>;

/// Size of the scratch buffer gzip output is read through.
const INFLATE_CHUNK_BYTES: usize = 64 * 1024;

/// Derives the key from `composite_key`, checks it, decrypts the payload and
/// fails with [`ImportError::Security`] when the gzip payload, plus every
/// compressed binary in its XML, would inflate past
/// `limits.max_total_decompressed_bytes`.
pub(super) fn check_decompressed_size(
    bytes: &[u8],
    header: &OuterHeader<'_>,
    composite_key: &[u8; 32],
    limits: &ImportLimits,
) -> Result<()> {
    let transformed_key = transform_key(&header.key_derivation, composite_key)?;
    let master_key = Zeroizing::new(<[u8; 32]>::from(
        Sha256::new()
            .chain_update(header.master_seed)
            .chain_update(transformed_key.as_ref())
            .finalize(),
    ));

    let budget = limits.max_total_decompressed_bytes;
    let (inner, xml_start) = if header.major_version == 3 {
        let blocks = decrypt_kdbx3(bytes, header, &master_key)?;
        (inflate_if_compressed(blocks, header.compressed, budget)?, 0)
    } else {
        let compressed = decrypt_kdbx4(bytes, header, &transformed_key, &master_key)?;
        let inner = inflate_if_compressed(compressed, header.compressed, budget)?;
        let xml_start = kdbx4_inner_header_length(&inner)?;
        (inner, xml_start)
    };

    let used = u64::try_from(inner.len()).unwrap_or(u64::MAX);
    let xml = inner.get(xml_start..).unwrap_or_default();
    check_compressed_binaries(xml, budget.saturating_sub(used))
}

fn transform_key(
    key_derivation: &KeyDerivation,
    composite_key: &[u8; 32],
) -> Result<Zeroizing<[u8; 32]>> {
    match key_derivation {
        KeyDerivation::Aes { seed, rounds } => {
            let cipher = Aes256::new_from_slice(seed)
                .map_err(|_| ImportError::malformed("kdbx AES-KDF", "seed must be 32 bytes"))?;
            let mut first = aes::Block::clone_from_slice(&composite_key[..16]);
            let mut second = aes::Block::clone_from_slice(&composite_key[16..]);
            for _ in 0..*rounds {
                cipher.encrypt_block(&mut first);
                cipher.encrypt_block(&mut second);
            }
            let transformed = Sha256::new()
                .chain_update(first)
                .chain_update(second)
                .finalize();
            Ok(Zeroizing::new(transformed.into()))
        }
        KeyDerivation::Argon2 {
            argon2id,
            version,
            salt,
            lanes,
            memory_bytes,
            iterations,
        } => {
            let config = rust_argon2::Config {
                ad: &[],
                hash_length: 32,
                lanes: *lanes,
                mem_cost: u32::try_from(memory_bytes / 1024)
                    .map_err(|_| ImportError::security("KDBX4 Argon2 memory", "KiB overflow"))?,
                secret: &[],
                thread_mode: rust_argon2::ThreadMode::Parallel,
                time_cost: u32::try_from(*iterations).map_err(|_| {
                    ImportError::security("KDBX4 Argon2 iterations", "iterations overflow")
                })?,
                variant: if *argon2id {
                    rust_argon2::Variant::Argon2id
                } else {
                    rust_argon2::Variant::Argon2d
                },
                version: if *version == 0x10 {
                    rust_argon2::Version::Version10
                } else {
                    rust_argon2::Version::Version13
                },
            };
            let hash = Zeroizing::new(
                rust_argon2::hash_raw(composite_key, salt, &config)
                    .map_err(|e| ImportError::malformed("kdbx4 Argon2", e))?,
            );
            let mut transformed = Zeroizing::new([0u8; 32]);
            transformed.copy_from_slice(&hash);
            Ok(transformed)
        }
    }
}

/// Decrypts a KDBX3 payload, checks its stream start bytes and returns the
/// concatenated data of its hashed blocks.
fn decrypt_kdbx3(
    bytes: &[u8],
    header: &OuterHeader<'_>,
    master_key: &[u8; 32],
) -> Result<Zeroizing<Vec<u8>>> {
    let encrypted = bytes
        .get(header.header_end..)
        .ok_or_else(|| ImportError::malformed("kdbx3", "missing encrypted payload"))?;
    let payload = decrypt_outer(header.cipher, master_key, header.iv, encrypted)?;
    let start = payload
        .get(..header.stream_start.len())
        .ok_or(ImportError::Decrypt("kdbx database"))?;
    if !super::ct_eq(start, header.stream_start) {
        return Err(ImportError::Decrypt("kdbx database"));
    }

    let mut blocks = Zeroizing::new(Vec::new());
    let mut position = header.stream_start.len();
    loop {
        let block_hash = payload
            .get(position + 4..position + 36)
            .ok_or_else(|| ImportError::malformed("kdbx3 hashed block", "unexpected EOF"))?;
        let size_bytes = payload
            .get(position + 36..position + 40)
            .ok_or_else(|| ImportError::malformed("kdbx3 hashed block", "unexpected EOF"))?;
        let size = block_length(size_bytes)?;
        if size == 0 {
            break;
        }
        let data = position
            .checked_add(40 + size)
            .and_then(|end| payload.get(position + 40..end))
            .ok_or_else(|| ImportError::malformed("kdbx3 hashed block", "unexpected EOF"))?;
        if !super::ct_eq(&Sha256::digest(data), block_hash) {
            return Err(ImportError::Decrypt("kdbx3 hashed block"));
        }
        blocks.extend_from_slice(data);
        position += 40 + size;
    }
    Ok(blocks)
}

/// Checks the KDBX4 header HMAC, which proves the key, then reads the
/// HMAC block stream and decrypts it.
fn decrypt_kdbx4(
    bytes: &[u8],
    header: &OuterHeader<'_>,
    transformed_key: &[u8; 32],
    master_key: &[u8; 32],
) -> Result<Zeroizing<Vec<u8>>> {
    let header_data = &bytes[..header.header_end];
    let header_hmac = bytes
        .get(header.header_end + 32..header.header_end + 64)
        .ok_or_else(|| ImportError::malformed("kdbx4", "missing header HMAC"))?;
    let hmac_key = Zeroizing::new(<[u8; 64]>::from(
        Sha512::new()
            .chain_update(header.master_seed)
            .chain_update(transformed_key)
            .chain_update([0x01])
            .finalize(),
    ));
    block_mac(u64::MAX, &hmac_key)
        .chain_update(header_data)
        .verify_slice(header_hmac)
        .map_err(|_| ImportError::Decrypt("kdbx database"))?;

    let stream = &bytes[header.header_end + 64..];
    let mut encrypted = Zeroizing::new(Vec::new());
    let mut position = 0usize;
    let mut block_index = 0u64;
    while position < stream.len() {
        let block_hmac = stream
            .get(position..position + 32)
            .ok_or_else(|| ImportError::malformed("kdbx4 block stream", "unexpected EOF"))?;
        let size_bytes = stream
            .get(position + 32..position + 36)
            .ok_or_else(|| ImportError::malformed("kdbx4 block stream", "unexpected EOF"))?;
        let size = block_length(size_bytes)?;
        let block = position
            .checked_add(36 + size)
            .and_then(|end| stream.get(position + 36..end))
            .ok_or_else(|| ImportError::malformed("kdbx4 block stream", "unexpected EOF"))?;
        block_mac(block_index, &hmac_key)
            .chain_update(block_index.to_le_bytes())
            .chain_update(size_bytes)
            .chain_update(block)
            .verify_slice(block_hmac)
            .map_err(|_| ImportError::Decrypt("kdbx4 block HMAC"))?;
        position += 36 + size;
        block_index += 1;
        if size == 0 {
            break;
        }
        encrypted.extend_from_slice(block);
    }
    decrypt_outer(header.cipher, master_key, header.iv, &encrypted)
}

fn block_mac(block_index: u64, hmac_key: &[u8; 64]) -> HmacSha256 {
    let block_key = Zeroizing::new(<[u8; 64]>::from(
        Sha512::new()
            .chain_update(block_index.to_le_bytes())
            .chain_update(hmac_key)
            .finalize(),
    ));
    <HmacSha256 as Mac>::new_from_slice(block_key.as_ref()).expect("HMAC accepts any key length")
}

fn block_length(size_bytes: &[u8]) -> Result<usize> {
    let size = u32::from_le_bytes(
        size_bytes
            .try_into()
            .map_err(|_| ImportError::malformed("kdbx block", "expected 4-byte length"))?,
    );
    usize::try_from(size).map_err(|_| ImportError::malformed("kdbx block", "length overflow"))
}

fn decrypt_outer(
    cipher: OuterCipher,
    key: &[u8; 32],
    iv: &[u8],
    encrypted: &[u8],
) -> Result<Zeroizing<Vec<u8>>> {
    let mut buffer = Zeroizing::new(encrypted.to_vec());
    let invalid_iv = |_| ImportError::malformed("kdbx outer cipher", "invalid key or IV length");
    let plaintext_length = match cipher {
        OuterCipher::Aes256Cbc => cbc::Decryptor::<Aes256>::new_from_slices(key, iv)
            .map_err(invalid_iv)?
            .decrypt_padded_mut::<Pkcs7>(&mut buffer)
            .map_err(|_| ImportError::Decrypt("kdbx padding"))?
            .len(),
        OuterCipher::TwofishCbc => cbc::Decryptor::<twofish::Twofish>::new_from_slices(key, iv)
            .map_err(invalid_iv)?
            .decrypt_padded_mut::<Pkcs7>(&mut buffer)
            .map_err(|_| ImportError::Decrypt("kdbx padding"))?
            .len(),
        OuterCipher::ChaCha20 => {
            chacha20::ChaCha20::new_from_slices(key, iv)
                .map_err(invalid_iv)?
                .apply_keystream(&mut buffer);
            buffer.len()
        }
    };
    buffer.truncate(plaintext_length);
    Ok(buffer)
}

fn inflate_if_compressed(
    data: Zeroizing<Vec<u8>>,
    compressed: bool,
    budget: u64,
) -> Result<Zeroizing<Vec<u8>>> {
    if !compressed {
        return Ok(data);
    }
    let mut inflated = Zeroizing::new(Vec::new());
    let mut decoder = GzDecoder::new(data.as_slice());
    let mut chunk = Zeroizing::new(vec![0u8; INFLATE_CHUNK_BYTES]);
    loop {
        let read = decoder
            .read(&mut chunk)
            .map_err(|e| ImportError::malformed("kdbx gzip payload", e))?;
        if read == 0 {
            return Ok(inflated);
        }
        inflated.extend_from_slice(&chunk[..read]);
        if u64::try_from(inflated.len()).unwrap_or(u64::MAX) > budget {
            return Err(decompressed_too_large(budget));
        }
    }
}

/// Counts the bytes a gzip stream inflates to, stopping once it passes
/// `budget`. A stream that turns out corrupt still counts what it produced
/// before the error, since `keepass` holds that much before it fails.
fn inflated_length(data: &[u8], budget: u64) -> Result<u64> {
    let mut decoder = GzDecoder::new(data);
    let mut chunk = vec![0u8; INFLATE_CHUNK_BYTES];
    let mut total = 0u64;
    loop {
        let Ok(read) = decoder.read(&mut chunk) else {
            return Ok(total);
        };
        if read == 0 {
            return Ok(total);
        }
        total = total.saturating_add(u64::try_from(read).unwrap_or(u64::MAX));
        if total > budget {
            return Err(decompressed_too_large(budget));
        }
    }
}

fn decompressed_too_large(budget: u64) -> ImportError {
    ImportError::security(
        "kdbx decompressed size",
        format!("payload inflates past the limit of {budget} bytes"),
    )
}

/// Length of the KDBX4 inner header, after which the XML document starts.
fn kdbx4_inner_header_length(inner: &[u8]) -> Result<usize> {
    let mut position = 0usize;
    loop {
        let field_type = *inner
            .get(position)
            .ok_or_else(|| ImportError::malformed("kdbx4 inner header", "unexpected EOF"))?;
        let length = block_length(
            inner
                .get(position + 1..position + 5)
                .ok_or_else(|| ImportError::malformed("kdbx4 inner header", "unexpected EOF"))?,
        )?;
        position = position
            .checked_add(5 + length)
            .filter(|&end| end <= inner.len())
            .ok_or_else(|| ImportError::malformed("kdbx4 inner header", "unexpected EOF"))?;
        if field_type == 0 {
            return Ok(position);
        }
    }
}

/// Fails when the `Binary` elements marked compressed in `xml` would
/// together inflate past `budget`. Any `Binary` element counts, wherever it
/// sits, which covers every one `keepass` decompresses.
fn check_compressed_binaries(xml: &[u8], budget: u64) -> Result<()> {
    let mut reader = Reader::from_reader(xml);
    let mut remaining = budget;
    let mut content: Option<String> = None;
    loop {
        let event = reader
            .read_event()
            .map_err(|e| ImportError::malformed("kdbx xml", e))?;
        match event {
            Event::Start(element) if element.local_name().as_ref() == "Binary" => {
                let compressed = element.attributes().flatten().any(|attribute| {
                    attribute.key.local_name().as_ref() == "Compressed"
                        && attribute
                            .normalized_value(XmlVersion::default())
                            .is_ok_and(|value| {
                                let value = value.trim().to_ascii_lowercase();
                                value == "true" || value == "1"
                            })
                });
                content = compressed.then(String::new);
            }
            Event::Text(text) => {
                if let Some(content) = content.as_mut() {
                    content.push_str(&text);
                }
            }
            Event::CData(data) => {
                if let Some(content) = content.as_mut() {
                    content.push_str(&data);
                }
            }
            Event::GeneralRef(reference) => {
                if let Some(content) = content.as_mut() {
                    content.push(resolve_reference(&reference)?);
                }
            }
            Event::End(element) if element.local_name().as_ref() == "Binary" => {
                if let Some(content) = content.take() {
                    let base64: String = content
                        .chars()
                        .filter(|c| !c.is_ascii_whitespace())
                        .collect();
                    // keepass rejects text that is not base64, so it inflates nothing.
                    if let Ok(data) = STANDARD.decode(base64) {
                        remaining -= inflated_length(&data, remaining)?;
                    }
                }
            }
            Event::Eof => return Ok(()),
            _ => {}
        }
    }
}

fn resolve_reference(reference: &quick_xml::events::BytesRef<'_>) -> Result<char> {
    if let Some(character) = reference
        .resolve_char_ref()
        .map_err(|e| ImportError::malformed("kdbx xml reference", e))?
    {
        return Ok(character);
    }
    match &*reference.xml10_content() {
        "amp" => Ok('&'),
        "lt" => Ok('<'),
        "gt" => Ok('>'),
        "quot" => Ok('"'),
        "apos" => Ok('\''),
        other => Err(ImportError::malformed(
            "kdbx xml reference",
            format!("unknown entity {other}"),
        )),
    }
}
