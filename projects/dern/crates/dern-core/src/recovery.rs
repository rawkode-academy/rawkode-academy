//! Recovery kits and Two-Secret Key Derivation (2SKD).
//!
//! Two recovery schemes are supported:
//!
//! * **2SKD ([`SecretKey`] + Master Password):** the client combines a
//!   memorized Master Password (stretched with Argon2id using a `did`-bound
//!   salt) and a high-entropy [`SecretKey`] (`DERN-A1-...`) via HKDF-SHA256 to
//!   derive the Master Unlock Key (`MUK`). `MUK` seals the account's root and
//!   account keys inside a signed [`RecoveryRecord`]. Neither the Secret Key
//!   nor the Master Password ever leaves the client or reaches the PDS.
//! * **Legacy [`RecoveryKit`]:** a printed 256-bit hex secret from which account
//!   keys are derived directly, preserved for existing accounts and known-answer
//!   tests.

use std::fmt::Write as _;

use argon2::{Algorithm, Argon2, Params, Version};
use hkdf::Hkdf;
use qrcode::{Color, EcLevel, QrCode};
use sha2::Sha256;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::crypto::{SymmetricKey, VerifyingKey, random};
use crate::encoding::{Bytes, Transcript, hex};
use crate::keys::AccountKeys;
use crate::nsid;
use crate::records::{Argon2Params, RecoveryRecord, types};
use crate::{Error, Result};

/// Minimum Argon2id salt length accepted for 2SKD.
const MIN_SALT_LEN: usize = 16;
/// Maximum Argon2id salt length accepted for 2SKD.
const MAX_SALT_LEN: usize = 64;

/// Crockford Base32 alphabet (32 symbols; excludes I, L, O, U).
const CROCKFORD_ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// Bech32m polymod generator polynomials (BIP-350).
const BECH32_GEN: [u32; 5] = [
    0x3b6a_57b2,
    0x2650_8e6d,
    0x1ea1_19fa,
    0x3d42_33dd,
    0x2a14_62b3,
];
/// Bech32m checksum constant (BIP-350).
const BECH32M_CONST: u32 = 0x2bc8_30a3;
/// Human-readable part mixed into the Bech32m checksum for `DERN-A1` secret keys.
const SECRET_KEY_HRP: &[u8] = b"dern-a1";
/// Number of 5-bit Crockford symbols carrying the 128-bit secret (2 padding bits).
const SECRET_KEY_DATA_SYMS: usize = 26;
/// Number of 5-bit Bech32m checksum symbols (30 bits).
const SECRET_KEY_CHECKSUM_SYMS: usize = 6;
/// Total Crockford symbols in a `DERN-A1` secret key body.
const SECRET_KEY_TOTAL_SYMS: usize = SECRET_KEY_DATA_SYMS + SECRET_KEY_CHECKSUM_SYMS;

/// A 2SKD Secret Key (`DERN-A1-...`): 128 random bits encoded in Crockford
/// Base32 with a 30-bit Bech32m BCH checksum. Shown once / exported on an
/// Emergency Kit PDF; never transmitted to any PDS.
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct SecretKey([u8; 16]);

impl SecretKey {
    /// Current version tag of this Secret Key format.
    pub const VERSION: &'static str = "A1";

    /// Generates a fresh 128-bit Secret Key from the OS CSPRNG.
    #[must_use]
    pub fn generate() -> Self {
        Self(random())
    }

    /// Wraps raw 128-bit key bytes.
    #[must_use]
    pub fn from_bytes(bytes: [u8; 16]) -> Self {
        Self(bytes)
    }

    /// Returns the raw 16-byte secret.
    #[must_use]
    pub fn expose(&self) -> &[u8; 16] {
        &self.0
    }

    /// Formats the Secret Key as `DERN-A1-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX`
    /// using uppercase Crockford Base32 and a 30-bit Bech32m checksum.
    ///
    /// Uses only QR Alphanumeric characters (`A-Z`, `0-9`, `-`) for compact
    /// QR codes and clean transcription.
    #[must_use]
    pub fn display(&self) -> Zeroizing<String> {
        let data = encode_5bit(&self.0);
        let checksum = bech32m_checksum(SECRET_KEY_HRP, data.as_slice());
        let mut syms = Zeroizing::new([0u8; SECRET_KEY_TOTAL_SYMS]);
        syms[..SECRET_KEY_DATA_SYMS].copy_from_slice(data.as_slice());
        syms[SECRET_KEY_DATA_SYMS..].copy_from_slice(&checksum);

        let mut out = Zeroizing::new(String::with_capacity(48));
        out.push_str("DERN-");
        out.push_str(Self::VERSION);
        for chunk in syms.as_chunks::<4>().0 {
            out.push('-');
            for &sym in chunk {
                out.push(char::from(CROCKFORD_ALPHABET[usize::from(sym)]));
            }
        }
        out
    }

    /// Parses a `DERN-A1-...` Secret Key, ignoring case, spaces and hyphens,
    /// normalizing Crockford aliases (`I`/`L` -> `1`, `O` -> `0`), and strictly
    /// validating the Bech32m checksum and canonical padding bits.
    pub fn parse(s: &str) -> Result<Self> {
        let stripped: Zeroizing<String> = Zeroizing::new(
            s.trim()
                .chars()
                .filter(|c| !matches!(c, '-' | ' '))
                .map(|c| c.to_ascii_uppercase())
                .collect(),
        );
        let after_brand = stripped
            .strip_prefix("DERN")
            .ok_or_else(|| Error::malformed("secret key", "must start with DERN-A1-"))?;
        let body = after_brand.strip_prefix(Self::VERSION).ok_or_else(|| {
            Error::malformed(
                "secret key",
                "unsupported or missing secret key version (expected A1)",
            )
        })?;
        if body.len() != SECRET_KEY_TOTAL_SYMS {
            return Err(Error::malformed(
                "secret key",
                format!(
                    "expected {SECRET_KEY_TOTAL_SYMS} Crockford Base32 characters after DERN-A1-"
                ),
            ));
        }

        let mut syms = Zeroizing::new([0u8; SECRET_KEY_TOTAL_SYMS]);
        for (slot, ch) in syms.iter_mut().zip(body.bytes()) {
            *slot = decode_crockford_char(ch).ok_or_else(|| {
                Error::malformed("secret key", "invalid Crockford Base32 character")
            })?;
        }
        if !verify_bech32m_checksum(SECRET_KEY_HRP, syms.as_slice()) {
            return Err(Error::malformed("secret key", "checksum mismatch"));
        }
        let raw = decode_5bit(&syms[..SECRET_KEY_DATA_SYMS])?;
        Ok(Self(*raw))
    }
}

impl PartialEq for SecretKey {
    fn eq(&self, other: &Self) -> bool {
        let diff = self
            .0
            .iter()
            .zip(other.0.iter())
            .fold(0u8, |acc, (a, b)| acc | (a ^ b));
        diff == 0
    }
}

impl Eq for SecretKey {}

impl std::fmt::Debug for SecretKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretKey(..)")
    }
}

fn decode_crockford_char(b: u8) -> Option<u8> {
    match b {
        b'0' | b'O' | b'o' => Some(0),
        b'1' | b'I' | b'i' | b'L' | b'l' => Some(1),
        b'2'..=b'9' => Some(b - b'0'),
        b'A'..=b'H' => Some(10 + (b - b'A')),
        b'J'..=b'K' => Some(18 + (b - b'J')),
        b'M'..=b'N' => Some(20 + (b - b'M')),
        b'P'..=b'T' => Some(22 + (b - b'P')),
        b'V'..=b'Z' => Some(27 + (b - b'V')),
        b'a'..=b'h' => Some(10 + (b - b'a')),
        b'j'..=b'k' => Some(18 + (b - b'j')),
        b'm'..=b'n' => Some(20 + (b - b'm')),
        b'p'..=b't' => Some(22 + (b - b'p')),
        b'v'..=b'z' => Some(27 + (b - b'v')),
        _ => None,
    }
}

fn encode_5bit(bytes: &[u8; 16]) -> Zeroizing<[u8; SECRET_KEY_DATA_SYMS]> {
    let mut out = Zeroizing::new([0u8; SECRET_KEY_DATA_SYMS]);
    let mut acc: u32 = 0;
    let mut bits: u32 = 0;
    let mut idx = 0usize;
    for &byte in bytes {
        acc = (acc << 8) | u32::from(byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out[idx] = ((acc >> bits) & 0x1f) as u8;
            idx += 1;
        }
    }
    if bits > 0 {
        out[idx] = ((acc << (5 - bits)) & 0x1f) as u8;
    }
    out
}

fn decode_5bit(syms: &[u8]) -> Result<Zeroizing<[u8; 16]>> {
    if syms.len() != SECRET_KEY_DATA_SYMS {
        return Err(Error::malformed("secret key", "wrong symbol count"));
    }
    // 26 * 5 = 130 bits; the last 2 padding bits must be zero.
    if syms[SECRET_KEY_DATA_SYMS - 1] & 0b11 != 0 {
        return Err(Error::malformed("secret key", "non-canonical padding bits"));
    }
    let mut out = Zeroizing::new([0u8; 16]);
    let mut acc: u32 = 0;
    let mut bits: u32 = 0;
    let mut idx = 0usize;
    for (i, &sym) in syms.iter().enumerate() {
        if i + 1 < SECRET_KEY_DATA_SYMS {
            acc = (acc << 5) | u32::from(sym);
            bits += 5;
            while bits >= 8 {
                bits -= 8;
                out[idx] = ((acc >> bits) & 0xff) as u8;
                idx += 1;
            }
        } else {
            acc = (acc << 3) | u32::from(sym >> 2);
            out[idx] = (acc & 0xff) as u8;
            idx += 1;
        }
    }
    debug_assert_eq!(idx, 16);
    Ok(out)
}

fn bech32_polymod(values: &[u8]) -> u32 {
    let mut chk: u32 = 1;
    for &v in values {
        let top = chk >> 25;
        chk = ((chk & 0x01ff_ffff) << 5) ^ u32::from(v);
        for (i, &g) in BECH32_GEN.iter().enumerate() {
            if (top >> i) & 1 != 0 {
                chk ^= g;
            }
        }
    }
    chk
}

fn push_hrp_expanded(hrp: &[u8], out: &mut Vec<u8>) {
    for &b in hrp {
        out.push(b >> 5);
    }
    out.push(0);
    for &b in hrp {
        out.push(b & 0x1f);
    }
}

fn bech32m_checksum(hrp: &[u8], data: &[u8]) -> [u8; SECRET_KEY_CHECKSUM_SYMS] {
    let mut values = Zeroizing::new(Vec::with_capacity(
        hrp.len() * 2 + 1 + data.len() + SECRET_KEY_CHECKSUM_SYMS,
    ));
    push_hrp_expanded(hrp, &mut values);
    values.extend_from_slice(data);
    values.extend_from_slice(&[0u8; SECRET_KEY_CHECKSUM_SYMS]);
    let polymod = bech32_polymod(&values) ^ BECH32M_CONST;
    let mut checksum = [0u8; SECRET_KEY_CHECKSUM_SYMS];
    for (i, slot) in checksum.iter_mut().enumerate() {
        *slot = ((polymod >> (5 * (SECRET_KEY_CHECKSUM_SYMS - 1 - i))) & 0x1f) as u8;
    }
    checksum
}

fn verify_bech32m_checksum(hrp: &[u8], all_syms: &[u8]) -> bool {
    let mut values = Zeroizing::new(Vec::with_capacity(hrp.len() * 2 + 1 + all_syms.len()));
    push_hrp_expanded(hrp, &mut values);
    values.extend_from_slice(all_syms);
    bech32_polymod(&values) == BECH32M_CONST
}

/// Derives the 2SKD Master Unlock Key (`MUK`) from `did`, `master_password`,
/// `secret_key`, `salt`, and `params`:
///
/// `MUK = HKDF-SHA256(Argon2id(master_password, salt = HKDF("dern/v2/pwhash", did || salt)) || secret_key, "dern/v2/muk")`
pub fn derive_muk(
    did: &str,
    master_password: &str,
    secret_key: &SecretKey,
    salt: &[u8],
    params: Argon2Params,
) -> Result<SymmetricKey> {
    if master_password.is_empty() {
        return Err(Error::Protocol("master password must not be empty".into()));
    }
    if !(MIN_SALT_LEN..=MAX_SALT_LEN).contains(&salt.len()) {
        return Err(Error::malformed(
            "recovery record",
            format!("salt must be {MIN_SALT_LEN}..={MAX_SALT_LEN} bytes"),
        ));
    }
    params.validate()?;

    let mut pwhash_input = Transcript::new("dern/v2/pwhash");
    pwhash_input.append_str("did", did).append("salt", salt);
    let hk_salt = Hkdf::<Sha256>::new(Some(b"dern/v2/pwhash"), pwhash_input.as_bytes());
    let mut pwhash_salt = [0u8; 32];
    hk_salt
        .expand(b"dern/v2/pwhash", &mut pwhash_salt)
        .expect("32 bytes is a valid HKDF length");

    let a2_params = Params::new(params.m_cost, params.t_cost, params.p_cost, Some(32))
        .map_err(|e| Error::port("argon2", e))?;
    let mut pwhash = Zeroizing::new([0u8; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, a2_params)
        .hash_password_into(master_password.as_bytes(), &pwhash_salt, pwhash.as_mut())
        .map_err(|e| Error::port("argon2", e))?;

    let mut ikm = Zeroizing::new([0u8; 48]);
    ikm[..32].copy_from_slice(pwhash.as_ref());
    ikm[32..].copy_from_slice(secret_key.expose());
    let hk_muk = Hkdf::<Sha256>::new(Some(b"dern/v2/muk"), ikm.as_ref());
    let mut muk = Zeroizing::new([0u8; 32]);
    hk_muk
        .expand(b"dern/v2/muk", muk.as_mut())
        .expect("32 bytes is a valid HKDF length");
    Ok(SymmetricKey::from_bytes(*muk))
}

/// Seals `account` under a 2SKD Master Unlock Key derived using default
/// [`Argon2Params::DEFAULT`] cost parameters and a fresh random salt, and signs
/// the resulting [`RecoveryRecord`] with `account.root()`.
pub fn seal_recovery(
    did: &str,
    account: &AccountKeys,
    master_password: &str,
    secret_key: &SecretKey,
    now: u64,
) -> Result<RecoveryRecord> {
    seal_recovery_with_params(
        did,
        account,
        master_password,
        secret_key,
        now,
        Argon2Params::DEFAULT,
    )
}

/// Seals `account` under a 2SKD Master Unlock Key with explicit validated
/// [`Argon2Params`] and a fresh random salt, signing the resulting
/// [`RecoveryRecord`] with `account.root()`.
pub fn seal_recovery_with_params(
    did: &str,
    account: &AccountKeys,
    master_password: &str,
    secret_key: &SecretKey,
    now: u64,
    params: Argon2Params,
) -> Result<RecoveryRecord> {
    let salt: [u8; 16] = random();
    let muk = derive_muk(did, master_password, secret_key, &salt, params)?;
    let root_key = account.root().verifying_key().to_bytes();
    let mut rec = RecoveryRecord {
        ty: types::RECOVERY.into(),
        did: did.into(),
        root_key,
        salt: Bytes::from(salt),
        argon2: params,
        nonce: Bytes::default(),
        ct: Bytes::default(),
        created_at: now,
        sig: Bytes::default(),
    };
    let exported = account.export();
    let (nonce, ct) = muk.seal(&rec.aad(), exported.as_slice());
    rec.nonce = nonce;
    rec.ct = ct;
    rec.sig = account.root().sign(rec.transcript().as_bytes());
    Ok(rec)
}

/// Verifies a [`RecoveryRecord`] against `expected_did` and `expected_root`
/// and decrypts the sealed [`AccountKeys`] using `master_password` and
/// `secret_key`.
pub fn open_recovery(
    record: &RecoveryRecord,
    expected_did: &str,
    expected_root: &VerifyingKey,
    master_password: &str,
    secret_key: &SecretKey,
) -> Result<AccountKeys> {
    if record.ty != nsid::RECOVERY {
        return Err(Error::Malformed {
            what: "recovery record",
            detail: format!(
                "unexpected $type {:?}, expected {:?}",
                record.ty,
                nsid::RECOVERY
            ),
        });
    }
    if record.did != expected_did {
        return Err(Error::NotAuthorized(format!(
            "recovery record belongs to {}, expected {}",
            record.did, expected_did
        )));
    }
    if record.root_key.as_slice() != expected_root.as_slice() {
        return Err(Error::RootKeyChanged {
            did: expected_did.into(),
        });
    }
    // Verify the root signature before running Argon2id so untrusted records
    // cannot force expensive KDF work or parameter tampering.
    expected_root.verify(
        "recovery record",
        record.transcript().as_bytes(),
        &record.sig,
    )?;

    let muk = derive_muk(
        expected_did,
        master_password,
        secret_key,
        record.salt.as_slice(),
        record.argon2,
    )?;
    let plain = muk.open(
        "recovery record",
        &record.nonce,
        &record.aad(),
        record.ct.as_slice(),
    )?;
    let keys = AccountKeys::import(plain.as_slice())?;
    if keys.root().verifying_key() != *expected_root {
        return Err(Error::Protocol(
            "sealed account keys do not match recovery record root key".into(),
        ));
    }
    Ok(keys)
}

/// Rotates the Master Password (keeping the same [`SecretKey`] and the same
/// underlying [`AccountKeys`] and vaults): opens `record` with the old `MUK`
/// and re-seals it under a fresh salt and the new `MUK`.
pub fn rewrap_recovery(
    record: &RecoveryRecord,
    expected_did: &str,
    expected_root: &VerifyingKey,
    old_master_password: &str,
    new_master_password: &str,
    secret_key: &SecretKey,
    now: u64,
) -> Result<RecoveryRecord> {
    rewrap_recovery_with_secret_key(
        record,
        expected_did,
        expected_root,
        old_master_password,
        secret_key,
        new_master_password,
        secret_key,
        now,
    )
}

/// Rotates both the Master Password and/or [`SecretKey`] without changing the
/// underlying [`AccountKeys`] or re-encrypting any vaults.
#[allow(clippy::too_many_arguments)]
pub fn rewrap_recovery_with_secret_key(
    record: &RecoveryRecord,
    expected_did: &str,
    expected_root: &VerifyingKey,
    old_master_password: &str,
    old_secret_key: &SecretKey,
    new_master_password: &str,
    new_secret_key: &SecretKey,
    now: u64,
) -> Result<RecoveryRecord> {
    let account = open_recovery(
        record,
        expected_did,
        expected_root,
        old_master_password,
        old_secret_key,
    )?;
    seal_recovery_with_params(
        expected_did,
        &account,
        new_master_password,
        new_secret_key,
        now,
        record.argon2,
    )
}

fn pdf_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '(' => out.push_str("\\("),
            ')' => out.push_str("\\)"),
            '\\' => out.push_str("\\\\"),
            c if c.is_ascii() && !c.is_ascii_control() => out.push(c),
            c if c.is_ascii_control() => {}
            _ => out.push('?'),
        }
    }
    out
}

fn wrap_chunks(s: &str, width: usize) -> Vec<String> {
    if s.is_empty() {
        return vec![String::new()];
    }
    let mut lines = Vec::new();
    let mut cur = String::new();
    for ch in s.chars() {
        cur.push(ch);
        if cur.chars().count() >= width {
            lines.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}

#[allow(clippy::cast_precision_loss)] // PDF coordinates are small (< 1000 pt)
fn write_pdf_metadata_and_secret_box(
    content: &mut String,
    did: &str,
    handle: &str,
    sk_display: &str,
    root_fingerprint: &str,
) -> f32 {
    let safe_handle = pdf_escape(handle);
    let safe_did = pdf_escape(did);
    let safe_fp = pdf_escape(root_fingerprint);

    let _ = writeln!(content, "0 0 0 rg 0 0 0 RG 1 w");
    let _ = writeln!(content, "BT /F1 22 Tf 54 738 Td (Dern Emergency Kit) Tj ET");
    let _ = writeln!(
        content,
        "BT /F1 10 Tf 54 718 Td (Keep this document offline in a safe place. Never share your Secret Key or Master Password.) Tj ET"
    );
    let _ = writeln!(content, "54 706 m 558 706 l S");

    let mut y = 682.0f32;
    let _ = writeln!(content, "BT /F1 10 Tf 54 {y:.1} Td (Handle:) Tj ET");
    for line in wrap_chunks(&safe_handle, 68) {
        let _ = writeln!(content, "BT /F2 10 Tf 160 {y:.1} Td ({line}) Tj ET");
        y -= 14.0;
    }
    y -= 4.0;
    let _ = writeln!(content, "BT /F1 10 Tf 54 {y:.1} Td (Account DID:) Tj ET");
    for line in wrap_chunks(&safe_did, 68) {
        let _ = writeln!(content, "BT /F2 10 Tf 160 {y:.1} Td ({line}) Tj ET");
        y -= 14.0;
    }
    y -= 4.0;
    let _ = writeln!(
        content,
        "BT /F1 10 Tf 54 {y:.1} Td (Root Fingerprint:) Tj ET"
    );
    for line in wrap_chunks(&safe_fp, 64) {
        let _ = writeln!(content, "BT /F2 10 Tf 160 {y:.1} Td ({line}) Tj ET");
        y -= 14.0;
    }

    let box_top = (y - 16.0).min(588.0);
    let box_bottom = box_top - 58.0;
    let _ = writeln!(content, "0.97 0.97 0.97 rg 54 {box_bottom:.1} 504 58 re B");
    let _ = writeln!(content, "0 0 0 rg");
    let _ = writeln!(
        content,
        "BT /F1 10 Tf 66 {:.1} Td (Secret Key \\(DERN-A1\\):) Tj ET",
        box_top - 18.0
    );
    let _ = writeln!(
        content,
        "BT /F2 11 Tf 66 {:.1} Td ({sk_display}) Tj ET",
        box_top - 40.0
    );
    box_bottom
}

#[allow(clippy::cast_precision_loss)] // PDF coordinates are small (< 1000 pt)
fn write_pdf_qr_and_writein(content: &mut String, qr: QrCode, box_bottom: f32) {
    let qr_modules = qr.width();
    let qr_colors = qr.into_colors();
    let quiet = 4usize;
    let mod_size = (156.0f32 / (qr_modules + 2 * quiet) as f32).clamp(2.5, 4.5);
    let total_size = mod_size * (qr_modules + 2 * quiet) as f32;
    let qr_x = 54.0f32;
    let qr_top = box_bottom - 24.0;
    let qr_bottom = qr_top - total_size;

    let _ = writeln!(
        content,
        "1 1 1 rg {qr_x:.2} {qr_bottom:.2} {total_size:.2} {total_size:.2} re f"
    );
    let _ = writeln!(content, "0 0 0 rg");
    for row in 0..qr_modules {
        for col in 0..qr_modules {
            if qr_colors[row * qr_modules + col] == Color::Dark {
                let x = qr_x + (col + quiet) as f32 * mod_size;
                let y_rect = qr_top - (row + quiet + 1) as f32 * mod_size;
                let _ = writeln!(
                    content,
                    "{x:.2} {y_rect:.2} {mod_size:.2} {mod_size:.2} re f"
                );
            }
        }
    }
    let _ = writeln!(
        content,
        "0 0 0 RG {qr_x:.2} {qr_bottom:.2} {total_size:.2} {total_size:.2} re S"
    );

    let caption_x = qr_x + total_size + 20.0;
    let _ = writeln!(
        content,
        "BT /F1 11 Tf {caption_x:.1} {:.1} Td (Recovery Instructions) Tj ET",
        qr_top - 22.0
    );
    let _ = writeln!(
        content,
        "BT /F1 9 Tf {caption_x:.1} {:.1} Td (1. Sign in to your atproto account.) Tj ET",
        qr_top - 42.0
    );
    let _ = writeln!(
        content,
        "BT /F1 9 Tf {caption_x:.1} {:.1} Td (2. Scan the QR code or enter your Secret Key.) Tj ET",
        qr_top - 58.0
    );
    let _ = writeln!(
        content,
        "BT /F1 9 Tf {caption_x:.1} {:.1} Td (3. Enter the Master Password you wrote below.) Tj ET",
        qr_top - 74.0
    );

    let pw_label_y = (qr_bottom - 34.0).max(150.0);
    let _ = writeln!(
        content,
        "BT /F1 11 Tf 54 {pw_label_y:.1} Td (Master Password \\(write in by hand -- never stored digitally\\):) Tj ET"
    );
    let pw_box_y = pw_label_y - 46.0;
    let _ = writeln!(content, "54 {pw_box_y:.1} 504 38 re S");
    let pw_line_y = pw_box_y + 10.0;
    let _ = writeln!(content, "66 {pw_line_y:.1} m 546 {pw_line_y:.1} l S");
}

fn assemble_pdf_1_4(content: &[u8]) -> Zeroizing<Vec<u8>> {
    let mut pdf = Zeroizing::new(Vec::with_capacity(content.len() + 1024));
    pdf.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");

    let mut offsets = [0usize; 6];
    let objects: [&[u8]; 5] = [
        b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n",
        b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n",
        b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R /F2 5 0 R >> >> /Contents 6 0 R >>\nendobj\n",
        b"4 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n",
        b"5 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>\nendobj\n",
    ];
    for (i, obj) in objects.iter().enumerate() {
        offsets[i] = pdf.len();
        pdf.extend_from_slice(obj);
    }

    offsets[5] = pdf.len();
    let stream_header = Zeroizing::new(format!(
        "6 0 obj\n<< /Length {} >>\nstream\n",
        content.len()
    ));
    pdf.extend_from_slice(stream_header.as_bytes());
    pdf.extend_from_slice(content);
    pdf.extend_from_slice(b"endstream\nendobj\n");

    let xref_offset = pdf.len();
    let mut xref = String::with_capacity(256);
    let _ = writeln!(xref, "xref");
    let _ = writeln!(xref, "0 7");
    let _ = writeln!(xref, "0000000000 65535 f ");
    for off in offsets {
        let _ = writeln!(xref, "{off:010} 00000 n ");
    }
    let _ = writeln!(xref, "trailer");
    let _ = writeln!(xref, "<< /Size 7 /Root 1 0 R >>");
    let _ = writeln!(xref, "startxref");
    let _ = writeln!(xref, "{xref_offset}");
    let _ = writeln!(xref, "%%EOF");
    pdf.extend_from_slice(xref.as_bytes());
    pdf
}

/// Generates a self-contained, minimal PDF 1.4 Emergency Kit document
/// containing a vector QR code for `secret_key`, the formatted Secret Key,
/// account `handle`, `did`, `root_fingerprint`, and a blank write-in box for
/// the user to record their Master Password by hand offline.
#[must_use]
pub fn emergency_kit_pdf(
    did: &str,
    handle: &str,
    secret_key: &SecretKey,
    root_fingerprint: &str,
) -> Zeroizing<Vec<u8>> {
    let sk_display = secret_key.display();
    let qr = QrCode::with_error_correction_level(sk_display.as_bytes(), EcLevel::M)
        .expect("47-char secret key fits in a QR code");
    let mut content = Zeroizing::new(String::with_capacity(16_384));
    let box_bottom = write_pdf_metadata_and_secret_box(
        &mut content,
        did,
        handle,
        sk_display.as_str(),
        root_fingerprint,
    );
    drop(sk_display);
    write_pdf_qr_and_writein(&mut content, qr, box_bottom);
    assemble_pdf_1_4(content.as_bytes())
}

/// A legacy recovery kit. Displayed once; never stored by Dern.
#[derive(Clone)]
pub struct RecoveryKit(SymmetricKey);

impl RecoveryKit {
    /// Generates a fresh kit.
    #[must_use]
    pub fn generate() -> Self {
        Self(SymmetricKey::generate())
    }

    /// Human-readable form: `DERN-` followed by 16 groups of 4 hex digits.
    #[must_use]
    pub fn display(&self) -> Zeroizing<String> {
        let h = Zeroizing::new(hex(self.0.expose()));
        let groups: Vec<&str> = (0..16).map(|i| &h[i * 4..i * 4 + 4]).collect();
        Zeroizing::new(format!("DERN-{}", groups.join("-")))
    }

    /// Parses the human-readable form, ignoring case, spaces and dashes.
    pub fn parse(s: &str) -> Result<Self> {
        let trimmed = s.trim();
        let body = trimmed
            .strip_prefix("DERN")
            .or_else(|| trimmed.strip_prefix("dern"))
            .unwrap_or(trimmed);
        let cleaned: Zeroizing<String> =
            Zeroizing::new(body.chars().filter(|c| !matches!(c, '-' | ' ')).collect());
        if cleaned.len() != 64 || !cleaned.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(Error::malformed("recovery kit", "expected 64 hex digits"));
        }
        let mut key = Zeroizing::new([0u8; 32]);
        for (i, byte) in key.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&cleaned[i * 2..i * 2 + 2], 16)
                .map_err(|e| Error::malformed("recovery kit", e))?;
        }
        Ok(Self(SymmetricKey::from_bytes(*key)))
    }

    /// Derives the account keys for this kit.
    #[must_use]
    pub fn account_keys(&self) -> AccountKeys {
        let hk = Hkdf::<Sha256>::new(Some(b"dern/v1/account"), self.0.expose());
        let mut seeds = Zeroizing::new([0u8; 64]);
        hk.expand(b"dern/v1/account/root+kem", seeds.as_mut())
            .expect("64 bytes is a valid HKDF length");
        AccountKeys::import(seeds.as_ref()).expect("64 bytes of seeds")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAST_TEST_PARAMS: Argon2Params = Argon2Params {
        m_cost: Argon2Params::MIN_M_COST,
        t_cost: 1,
        p_cost: 1,
    };

    #[test]
    fn kit_round_trips_and_derives_stable_keys() {
        let kit = RecoveryKit::generate();
        let parsed = RecoveryKit::parse(&kit.display().to_lowercase()).unwrap();
        assert_eq!(
            parsed.account_keys().root().verifying_key(),
            kit.account_keys().root().verifying_key()
        );
        assert_ne!(
            RecoveryKit::generate()
                .account_keys()
                .root()
                .verifying_key(),
            kit.account_keys().root().verifying_key()
        );
        assert!(RecoveryKit::parse("DERN-zz").is_err());
    }

    #[test]
    fn secret_key_round_trips_and_rejects_checksum_or_version_errors() {
        let sk = SecretKey::generate();
        let shown = sk.display();
        assert!(shown.starts_with("DERN-A1-"));
        assert_eq!(SecretKey::parse(&shown).unwrap(), sk);

        let noisy = shown.to_lowercase().replace('-', " ");
        assert_eq!(SecretKey::parse(&noisy).unwrap(), sk);

        // Crockford aliases O->0 and I/L->1 are accepted in the body while keeping checksum.
        let fixed = SecretKey::from_bytes([0x00; 16]).display();
        let (prefix, body) = fixed.split_at("DERN-A1-".len());
        let aliased = format!("{prefix}{}", body.replace('0', "O"));
        assert_eq!(
            SecretKey::parse(&aliased).unwrap(),
            SecretKey::from_bytes([0x00; 16])
        );
        let ones = SecretKey::from_bytes([0xff; 16]).display();
        let (p1, b1) = ones.split_at("DERN-A1-".len());
        let aliased_ones = format!("{p1}{}", b1.replace('1', "l"));
        assert_eq!(
            SecretKey::parse(&aliased_ones).unwrap(),
            SecretKey::from_bytes([0xff; 16])
        );

        // Flipping any non-alias character breaks the Bech32m checksum.
        let mut chars: Vec<char> = shown.chars().collect();
        let last = chars.len() - 1;
        chars[last] = if chars[last] == 'Q' { 'R' } else { 'Q' };
        let mutated: String = chars.into_iter().collect();
        assert!(SecretKey::parse(&mutated).is_err());

        // Reject legacy kits, wrong version, forbidden Crockford 'U', and bad padding bits.
        assert!(SecretKey::parse(&RecoveryKit::generate().display()).is_err());
        assert!(SecretKey::parse(&shown.replacen("A1", "A2", 1)).is_err());
        let mut with_u = shown.as_str().to_owned();
        with_u.pop();
        with_u.push('U');
        assert!(SecretKey::parse(&with_u).is_err());
    }

    #[test]
    fn two_secret_key_derivation_seals_opens_and_rewraps() {
        let did = "did:plc:alice";
        let account = AccountKeys::generate();
        let sk = SecretKey::generate();
        let rec = seal_recovery_with_params(
            did,
            &account,
            "correct-horse-battery-staple",
            &sk,
            1_700_000_000,
            FAST_TEST_PARAMS,
        )
        .unwrap();
        let root_vk = account.root().verifying_key();

        let opened =
            open_recovery(&rec, did, &root_vk, "correct-horse-battery-staple", &sk).unwrap();
        assert_eq!(opened.export().as_slice(), account.export().as_slice());

        // Wrong password, wrong secret key, wrong DID, or wrong root key fails.
        assert!(open_recovery(&rec, did, &root_vk, "wrong-password", &sk).is_err());
        assert!(
            open_recovery(
                &rec,
                did,
                &root_vk,
                "correct-horse-battery-staple",
                &SecretKey::generate()
            )
            .is_err()
        );
        assert!(
            open_recovery(
                &rec,
                "did:plc:bob",
                &root_vk,
                "correct-horse-battery-staple",
                &sk
            )
            .is_err()
        );
        assert!(
            open_recovery(
                &rec,
                did,
                &AccountKeys::generate().root().verifying_key(),
                "correct-horse-battery-staple",
                &sk
            )
            .is_err()
        );
        assert!(seal_recovery_with_params(did, &account, "", &sk, 1, FAST_TEST_PARAMS).is_err());

        // Tampering with salt or Argon2 params fails signature check before Argon2.
        let mut tampered_params = rec.clone();
        tampered_params.argon2.m_cost = 8;
        assert!(
            open_recovery(
                &tampered_params,
                did,
                &root_vk,
                "correct-horse-battery-staple",
                &sk
            )
            .is_err()
        );

        // Master Password rotation preserves AccountKeys and invalidates old password.
        let rotated = rewrap_recovery(
            &rec,
            did,
            &root_vk,
            "correct-horse-battery-staple",
            "new-strong-master-passphrase",
            &sk,
            1_700_000_500,
        )
        .unwrap();
        assert_ne!(rotated.salt, rec.salt);
        assert!(
            open_recovery(&rotated, did, &root_vk, "correct-horse-battery-staple", &sk).is_err()
        );
        let opened2 =
            open_recovery(&rotated, did, &root_vk, "new-strong-master-passphrase", &sk).unwrap();
        assert_eq!(opened2.export().as_slice(), account.export().as_slice());
    }

    #[test]
    fn emergency_kit_pdf_is_valid_pdf_1_4_with_metadata_qr_and_writein() {
        let sk = SecretKey::generate();
        let did = "did:plc:alice123456";
        let handle = "alice.bsky.social";
        let fp = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let pdf = emergency_kit_pdf(did, handle, &sk, fp);
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.starts_with("%PDF-1.4\n"));
        assert!(text.ends_with("%%EOF\n"));
        assert!(text.contains(sk.display().as_str()));
        assert!(text.contains(did));
        assert!(text.contains(handle));
        assert!(text.contains(fp));
        assert!(text.contains("Master Password"));
        assert!(text.contains(" re f\n"));

        // Verify startxref points to the xref table in the raw PDF byte buffer.
        let marker = "startxref\n";
        let pos = text.rfind(marker).unwrap() + marker.len();
        let rest = &text[pos..];
        let xref_off: usize = rest.lines().next().unwrap().trim().parse().unwrap();
        assert_eq!(&pdf[xref_off..xref_off + 5], b"xref\n");

        // Escapes PDF string injection characters safely.
        let injected = emergency_kit_pdf(did, "bad) Tj\n(evil", &sk, fp);
        let inj_text = String::from_utf8_lossy(&injected);
        assert!(inj_text.contains("(bad\\) Tj\\(evil)"));
        assert!(!inj_text.contains("(bad) Tj"));
    }
}
