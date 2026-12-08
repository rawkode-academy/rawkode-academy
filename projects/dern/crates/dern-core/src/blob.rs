//! Chunked streaming encryption for file attachments.
//!
//! Files are split into fixed 64 KiB padded blocks (`4`-byte big-endian length
//! prefix plus up to `65_532` bytes of payload, zero-padded to `65_536` bytes),
//! each encrypted with `XChaCha20-Poly1305` under a fresh 256-bit `blob_key`
//! and authenticated with `(vault, item_id, blob_id, chunk_index, is_final)`
//! in the AEAD associated data. The entire ciphertext stream is also bound by
//! its SHA-256 digest inside the encrypted [`crate::item::ItemPlaintext`].

use std::io::{Read, Write};

use sha2::{Digest as _, Sha256};
use zeroize::Zeroizing;

use crate::crypto::SymmetricKey;
use crate::encoding::{Bytes, Transcript};
use crate::{Error, Result};

/// Padded plaintext size of each blob chunk (64 KiB).
pub const BLOB_PADDED_CHUNK_SIZE: usize = 64 * 1024;
/// Maximum user payload bytes inside one padded chunk (`65_536 - 4`).
pub const BLOB_CHUNK_PAYLOAD_MAX: usize = BLOB_PADDED_CHUNK_SIZE - 4;
/// Wire size of one encrypted chunk: 24-byte `XNonce` + 64 KiB padded block + 16-byte tag.
pub const BLOB_ENCRYPTED_CHUNK_SIZE: usize = 24 + BLOB_PADDED_CHUNK_SIZE + 16;
/// Maximum plaintext attachment size supported (32 MiB).
pub const MAX_BLOB_PLAINTEXT_BYTES: usize = 32 * 1024 * 1024;
/// Maximum number of chunks for an attachment bounded by [`MAX_BLOB_PLAINTEXT_BYTES`].
pub const MAX_BLOB_CHUNKS: usize = MAX_BLOB_PLAINTEXT_BYTES.div_ceil(BLOB_CHUNK_PAYLOAD_MAX) + 1;
/// Maximum encrypted ciphertext byte size accepted on download/decryption.
pub const MAX_BLOB_CIPHERTEXT_BYTES: usize = MAX_BLOB_CHUNKS * BLOB_ENCRYPTED_CHUNK_SIZE;

/// Domain context binding a blob into its vault, item, and blob identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlobContext<'a> {
    /// Vault space reference (`at:space/...`).
    pub vault: &'a str,
    /// Owning item identifier.
    pub item_id: &'a str,
    /// Unique blob identifier (`rkey` of `academy.rawkode.dern.blob`).
    pub blob_id: &'a str,
}

/// Output of [`encrypt_blob_chunks`] for an attachment upload.
#[derive(Debug, Clone)]
pub struct EncryptedBlob {
    /// Fresh random 256-bit symmetric key (wiped on drop).
    pub blob_key: SymmetricKey,
    /// Complete concatenated encrypted chunks ready for blob upload.
    pub ciphertext: Vec<u8>,
    /// SHA-256 digest of [`Self::ciphertext`].
    pub sha256_ciphertext: [u8; 32],
    /// Plaintext byte length before chunk padding.
    pub size_bytes: u64,
    /// Number of 64 KiB encrypted chunks emitted.
    pub chunk_count: u64,
}

/// Summary returned by [`encrypt_blob_stream`].
#[derive(Debug, Clone)]
pub struct EncryptedBlobSummary {
    /// Fresh random 256-bit symmetric key (wiped on drop).
    pub blob_key: SymmetricKey,
    /// SHA-256 digest of the written ciphertext stream.
    pub sha256_ciphertext: [u8; 32],
    /// Plaintext byte length before chunk padding.
    pub size_bytes: u64,
    /// Ciphertext byte length written to the sink.
    pub ciphertext_bytes: u64,
    /// Number of 64 KiB encrypted chunks emitted.
    pub chunk_count: u64,
}

/// Builds the AEAD associated data binding a chunk to `(vault, item_id, blob_id, chunk_index, is_final)`.
#[must_use]
pub fn blob_chunk_aad(
    vault: &str,
    item_id: &str,
    blob_id: &str,
    chunk_index: u64,
    is_final: bool,
) -> Vec<u8> {
    let mut t = Transcript::new("dern/v2/blob-chunk-aad");
    t.append_str("vault", vault)
        .append_str("itemId", item_id)
        .append_str("blobId", blob_id)
        .append_u64("chunkIndex", chunk_index)
        .append_u64("isFinal", u64::from(is_final));
    t.as_bytes().to_vec()
}

fn ct_eq_32(a: &[u8; 32], b: &[u8; 32]) -> bool {
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn read_chunk_with_peek(
    reader: &mut impl Read,
    peek: &mut Option<u8>,
    buf: &mut [u8],
) -> Result<(usize, bool)> {
    let mut pos = 0usize;
    if let Some(b) = peek.take() {
        buf[0] = b;
        pos = 1;
    }
    while pos < buf.len() {
        match reader.read(&mut buf[pos..]) {
            Ok(0) => return Ok((pos, true)),
            Ok(n) => pos += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(Error::port("blob read", e)),
        }
    }
    let mut one = [0u8; 1];
    loop {
        match reader.read(&mut one) {
            Ok(0) => return Ok((pos, true)),
            Ok(_) => {
                *peek = Some(one[0]);
                return Ok((pos, false));
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(Error::port("blob read", e)),
        }
    }
}

fn read_exact_or_eof(reader: &mut impl Read, buf: &mut [u8]) -> Result<usize> {
    let mut pos = 0usize;
    while pos < buf.len() {
        match reader.read(&mut buf[pos..]) {
            Ok(0) => break,
            Ok(n) => pos += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(Error::port("blob read", e)),
        }
    }
    Ok(pos)
}

fn seal_chunk(
    ctx: &BlobContext<'_>,
    key: &SymmetricKey,
    chunk_index: u64,
    is_final: bool,
    data: &[u8],
) -> Vec<u8> {
    let mut padded = Zeroizing::new(vec![0u8; BLOB_PADDED_CHUNK_SIZE]);
    let len_u32 = u32::try_from(data.len()).expect("bounded by BLOB_CHUNK_PAYLOAD_MAX");
    padded[..4].copy_from_slice(&len_u32.to_be_bytes());
    padded[4..4 + data.len()].copy_from_slice(data);
    let aad = blob_chunk_aad(ctx.vault, ctx.item_id, ctx.blob_id, chunk_index, is_final);
    let (nonce, ct) = key.seal(&aad, &padded);
    let mut out = Vec::with_capacity(BLOB_ENCRYPTED_CHUNK_SIZE);
    out.extend_from_slice(nonce.as_slice());
    out.extend_from_slice(ct.as_slice());
    out
}

fn open_chunk(
    ctx: &BlobContext<'_>,
    key: &SymmetricKey,
    chunk_index: u64,
    is_final: bool,
    encrypted: &[u8],
) -> Result<Zeroizing<Vec<u8>>> {
    if encrypted.len() != BLOB_ENCRYPTED_CHUNK_SIZE {
        return Err(Error::Decrypt("blob chunk length"));
    }
    let nonce = Bytes::from(&encrypted[..24]);
    let aad = blob_chunk_aad(ctx.vault, ctx.item_id, ctx.blob_id, chunk_index, is_final);
    let padded = key.open("blob chunk", &nonce, &aad, &encrypted[24..])?;
    if padded.len() != BLOB_PADDED_CHUNK_SIZE {
        return Err(Error::Decrypt("blob padded chunk length"));
    }
    let len_bytes: [u8; 4] = padded[..4].try_into().expect("4 bytes");
    let len = u32::from_be_bytes(len_bytes) as usize;
    if len > BLOB_CHUNK_PAYLOAD_MAX {
        return Err(Error::Decrypt("blob chunk payload length"));
    }
    if padded[4 + len..].iter().any(|&b| b != 0) {
        return Err(Error::Decrypt("blob chunk padding"));
    }
    Ok(Zeroizing::new(padded[4..4 + len].to_vec()))
}

/// Streams plaintext from `reader`, encrypting 64 KiB padded `XChaCha20-Poly1305`
/// chunks under a fresh 256-bit key into `writer`.
pub fn encrypt_blob_stream(
    ctx: &BlobContext<'_>,
    reader: &mut impl Read,
    writer: &mut impl Write,
) -> Result<EncryptedBlobSummary> {
    let key = SymmetricKey::generate();
    let mut hasher = Sha256::new();
    let mut chunk_buf = Zeroizing::new(vec![0u8; BLOB_CHUNK_PAYLOAD_MAX]);
    let mut peek = None;
    let mut chunk_index = 0u64;
    let mut total_plain = 0usize;
    let mut total_ct = 0u64;

    loop {
        let (n, is_final) = read_chunk_with_peek(reader, &mut peek, &mut chunk_buf)?;
        total_plain = total_plain
            .checked_add(n)
            .filter(|&tot| tot <= MAX_BLOB_PLAINTEXT_BYTES)
            .ok_or_else(|| {
                Error::Protocol(format!(
                    "attachment exceeds maximum size of {MAX_BLOB_PLAINTEXT_BYTES} bytes"
                ))
            })?;
        let sealed = seal_chunk(ctx, &key, chunk_index, is_final, &chunk_buf[..n]);
        hasher.update(&sealed);
        writer
            .write_all(&sealed)
            .map_err(|e| Error::port("blob write", e))?;
        total_ct = total_ct
            .checked_add(sealed.len() as u64)
            .ok_or_else(|| Error::Protocol("blob ciphertext length overflow".into()))?;
        chunk_index += 1;
        if is_final {
            break;
        }
    }

    let sha256_ciphertext: [u8; 32] = hasher.finalize().into();
    Ok(EncryptedBlobSummary {
        blob_key: key,
        sha256_ciphertext,
        size_bytes: total_plain as u64,
        ciphertext_bytes: total_ct,
        chunk_count: chunk_index,
    })
}

/// Encrypts plaintext from `reader` into chunked 64 KiB padded `XChaCha20-Poly1305`
/// ciphertext under a fresh 256-bit `blob_key`.
pub fn encrypt_blob_chunks(ctx: &BlobContext<'_>, reader: &mut impl Read) -> Result<EncryptedBlob> {
    let mut ciphertext = Vec::new();
    let summary = encrypt_blob_stream(ctx, reader, &mut ciphertext)?;
    Ok(EncryptedBlob {
        blob_key: summary.blob_key,
        ciphertext,
        sha256_ciphertext: summary.sha256_ciphertext,
        size_bytes: summary.size_bytes,
        chunk_count: summary.chunk_count,
    })
}

/// Verifies `expected_sha256` over the complete ciphertext stream and decrypts
/// every 64 KiB padded chunk, returning the recovered plaintext bytes.
pub fn decrypt_blob_chunks(
    ctx: &BlobContext<'_>,
    blob_key: &SymmetricKey,
    expected_sha256: &[u8; 32],
    ciphertext: &[u8],
) -> Result<Zeroizing<Vec<u8>>> {
    if ciphertext.is_empty()
        || ciphertext.len() > MAX_BLOB_CIPHERTEXT_BYTES
        || !ciphertext.len().is_multiple_of(BLOB_ENCRYPTED_CHUNK_SIZE)
    {
        return Err(Error::Decrypt("blob ciphertext framing"));
    }
    let actual_sha: [u8; 32] = Sha256::digest(ciphertext).into();
    if !ct_eq_32(&actual_sha, expected_sha256) {
        return Err(Error::Decrypt("blob sha256 mismatch"));
    }
    let (chunks, rem) = ciphertext.as_chunks::<BLOB_ENCRYPTED_CHUNK_SIZE>();
    if !rem.is_empty() {
        return Err(Error::Decrypt("blob ciphertext framing"));
    }
    let total_chunks = chunks.len();
    let mut out = Zeroizing::new(Vec::new());
    for (idx, chunk) in chunks.iter().enumerate() {
        let is_final = idx + 1 == total_chunks;
        let plain = open_chunk(ctx, blob_key, idx as u64, is_final, chunk)?;
        out.extend_from_slice(&plain);
    }
    if out.len() > MAX_BLOB_PLAINTEXT_BYTES {
        return Err(Error::Protocol(format!(
            "decrypted blob exceeds maximum size of {MAX_BLOB_PLAINTEXT_BYTES} bytes"
        )));
    }
    Ok(out)
}

/// Streams ciphertext from `reader` into `writer`, authenticating every chunk
/// and verifying the full-stream `expected_sha256` digest at EOF.
pub fn decrypt_blob_stream(
    ctx: &BlobContext<'_>,
    blob_key: &SymmetricKey,
    expected_sha256: &[u8; 32],
    reader: &mut impl Read,
    writer: &mut impl Write,
) -> Result<u64> {
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; BLOB_ENCRYPTED_CHUNK_SIZE];
    let mut peek_buf = vec![0u8; BLOB_ENCRYPTED_CHUNK_SIZE];
    let first = read_exact_or_eof(reader, &mut buf)?;
    if first != BLOB_ENCRYPTED_CHUNK_SIZE {
        return Err(Error::Decrypt("blob ciphertext framing"));
    }
    let mut chunk_index = 0u64;
    let mut total_plain = 0u64;
    let mut total_ct = 0usize;

    loop {
        let next_len = read_exact_or_eof(reader, &mut peek_buf)?;
        if next_len != 0 && next_len != BLOB_ENCRYPTED_CHUNK_SIZE {
            return Err(Error::Decrypt("blob ciphertext framing"));
        }
        let is_final = next_len == 0;
        total_ct = total_ct
            .checked_add(BLOB_ENCRYPTED_CHUNK_SIZE)
            .filter(|&c| c <= MAX_BLOB_CIPHERTEXT_BYTES)
            .ok_or(Error::Decrypt("blob exceeds maximum ciphertext size"))?;
        hasher.update(&buf);
        let plain = open_chunk(ctx, blob_key, chunk_index, is_final, &buf)?;
        total_plain = total_plain
            .checked_add(plain.len() as u64)
            .filter(|&p| p <= MAX_BLOB_PLAINTEXT_BYTES as u64)
            .ok_or(Error::Decrypt("blob exceeds maximum plaintext size"))?;
        writer
            .write_all(&plain)
            .map_err(|e| Error::port("blob write", e))?;
        chunk_index += 1;
        if is_final {
            break;
        }
        buf.copy_from_slice(&peek_buf);
    }

    let actual_sha: [u8; 32] = hasher.finalize().into();
    if !ct_eq_32(&actual_sha, expected_sha256) {
        return Err(Error::Decrypt("blob sha256 mismatch"));
    }
    Ok(total_plain)
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    fn ctx<'a>() -> BlobContext<'a> {
        BlobContext {
            vault: "at:space/did:plc:aaaaaaaaaaaaaaaaaaaaaaaa/academy.rawkode.dern.vault/team",
            item_id: "item-1",
            blob_id: "blob-1",
        }
    }

    #[test]
    fn round_trips_empty_exact_chunk_and_multichunk_with_fixed_padding() {
        for size in [
            0usize,
            1,
            42,
            BLOB_CHUNK_PAYLOAD_MAX - 1,
            BLOB_CHUNK_PAYLOAD_MAX,
            BLOB_CHUNK_PAYLOAD_MAX + 1,
            BLOB_CHUNK_PAYLOAD_MAX * 2 + 123,
        ] {
            let plain: Vec<u8> = (0..size).map(|i| u8::try_from(i % 251).unwrap()).collect();
            let enc = encrypt_blob_chunks(&ctx(), &mut Cursor::new(&plain)).unwrap();
            let expected_chunks = if size == 0 {
                1
            } else {
                size.div_ceil(BLOB_CHUNK_PAYLOAD_MAX)
            };
            assert_eq!(enc.chunk_count, expected_chunks as u64);
            assert_eq!(enc.size_bytes, size as u64);
            assert_eq!(
                enc.ciphertext.len(),
                expected_chunks * BLOB_ENCRYPTED_CHUNK_SIZE
            );

            let dec = decrypt_blob_chunks(
                &ctx(),
                &enc.blob_key,
                &enc.sha256_ciphertext,
                &enc.ciphertext,
            )
            .unwrap();
            assert_eq!(dec.as_slice(), plain.as_slice());

            let mut streamed = Vec::new();
            let stream_len = decrypt_blob_stream(
                &ctx(),
                &enc.blob_key,
                &enc.sha256_ciphertext,
                &mut Cursor::new(&enc.ciphertext),
                &mut streamed,
            )
            .unwrap();
            assert_eq!(stream_len, size as u64);
            assert_eq!(streamed, plain);
        }
    }

    #[test]
    fn rejects_sha256_mismatch_tampering_reordering_truncation_and_context_swap() {
        let plain = vec![0x7Au8; BLOB_CHUNK_PAYLOAD_MAX * 2 + 100];
        let enc = encrypt_blob_chunks(&ctx(), &mut Cursor::new(&plain)).unwrap();
        assert_eq!(enc.chunk_count, 3);

        // Wrong SHA-256 fails.
        let mut wrong_sha = enc.sha256_ciphertext;
        wrong_sha[0] ^= 1;
        assert!(decrypt_blob_chunks(&ctx(), &enc.blob_key, &wrong_sha, &enc.ciphertext).is_err());

        // Wrong key fails.
        assert!(
            decrypt_blob_chunks(
                &ctx(),
                &SymmetricKey::generate(),
                &enc.sha256_ciphertext,
                &enc.ciphertext
            )
            .is_err()
        );

        // Context swap (vault / item_id / blob_id) fails.
        let mut wrong_vault = ctx();
        wrong_vault.vault =
            "at:space/did:plc:aaaaaaaaaaaaaaaaaaaaaaaa/academy.rawkode.dern.vault/other";
        assert!(
            decrypt_blob_chunks(
                &wrong_vault,
                &enc.blob_key,
                &enc.sha256_ciphertext,
                &enc.ciphertext
            )
            .is_err()
        );
        let mut wrong_item = ctx();
        wrong_item.item_id = "item-2";
        assert!(
            decrypt_blob_chunks(
                &wrong_item,
                &enc.blob_key,
                &enc.sha256_ciphertext,
                &enc.ciphertext
            )
            .is_err()
        );
        let mut wrong_blob = ctx();
        wrong_blob.blob_id = "blob-2";
        assert!(
            decrypt_blob_chunks(
                &wrong_blob,
                &enc.blob_key,
                &enc.sha256_ciphertext,
                &enc.ciphertext
            )
            .is_err()
        );

        // Reordering chunk 0 and chunk 1 fails even if SHA-256 is updated!
        let mut reordered = enc.ciphertext.clone();
        let (first, rest) = reordered.split_at_mut(BLOB_ENCRYPTED_CHUNK_SIZE);
        let second = &mut rest[..BLOB_ENCRYPTED_CHUNK_SIZE];
        first.swap_with_slice(second);
        let reordered_sha: [u8; 32] = Sha256::digest(&reordered).into();
        assert!(decrypt_blob_chunks(&ctx(), &enc.blob_key, &reordered_sha, &reordered).is_err());

        // Truncation of final chunk fails (`is_final` AAD mismatch) even if SHA-256 is updated!
        let truncated = enc.ciphertext[..BLOB_ENCRYPTED_CHUNK_SIZE * 2].to_vec();
        let truncated_sha: [u8; 32] = Sha256::digest(&truncated).into();
        assert!(decrypt_blob_chunks(&ctx(), &enc.blob_key, &truncated_sha, &truncated).is_err());

        // Single bitflip in ciphertext fails.
        let mut flipped = enc.ciphertext.clone();
        flipped[30] ^= 0x01;
        assert!(
            decrypt_blob_chunks(&ctx(), &enc.blob_key, &enc.sha256_ciphertext, &flipped).is_err()
        );
    }

    #[test]
    fn enforces_max_plaintext_size_cap() {
        let mut too_big = std::io::repeat(0x41).take((MAX_BLOB_PLAINTEXT_BYTES + 1) as u64);
        assert!(encrypt_blob_chunks(&ctx(), &mut too_big).is_err());
    }
}
